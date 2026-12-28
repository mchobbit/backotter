//! The parts of a FAT12/16/32 volume that hold anything, as byte spans of
//! its partition: its metadata (the reserved sectors with the boot sector,
//! `FSInfo` and backup boot sector; every FAT; FAT12/16's root directory),
//! its allocated clusters (a FAT entry that is neither free nor bad, in
//! any FAT copy), and whatever lies past the last whole cluster.  What
//! `other::esp_image` keeps of an ESP that isn't mounted: a free cluster's
//! old bytes (an earlier install's files) are nothing the file system
//! holds, and load writes zeros there.
//!
//! Read-only, nothing on the disk trusted, every read bounded.  These are
//! errors: a boot sector that isn't a sane FAT's (exFAT and NTFS included),
//! a FAT that can't be read whole or is bigger than `FAT_READ_MAX`, and a
//! chain in the active FAT that loops, is cross-linked, runs into a free or
//! bad cluster or leaves the volume.  The caller then keeps the whole
//! partition instead: this never guesses which clusters hold data.

use super::{Kind, Volume};
use crate::bytes::{ByteSource, le16, sub, u8_at};

/// The most bytes of one FAT copy this reads: an imaged ESP is at most
/// 4 GiB, and with 512-byte clusters its FAT32 is 32 MiB.  Only one copy is
/// in memory at a time.
pub const FAT_READ_MAX: u64 = 32 << 20;

/// The most bytes of a FAT read at once.
const STEP: u64 = 1 << 20;

/// What of a volume is in use (`used`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Used {
    pub kind: Kind,
    pub cluster_bytes: u64,
    /// Its data clusters (numbered 2 to clusters + 1).
    pub clusters: u32,
    /// Clusters some FAT copy says are in use (neither free nor bad).
    pub allocated: u32,
    /// Clusters the active FAT marks bad (not kept, unless another copy has
    /// them in use).
    pub bad: u32,
    /// (offset, length) in the partition: sorted, apart, none empty.
    pub spans: Vec<(u64, u64)>,
}

/// A bit for each cluster, by its number.
struct Bits(Vec<u64>);

impl Bits {
    /// Bits 0 to N - 1, all clear.
    fn new(n: usize) -> Self {
        Self(vec![0; n.div_ceil(64)])
    }

    fn get(&self, i: usize) -> bool {
        self.0.get(i / 64).is_some_and(|w| (w >> (i % 64)) & 1 == 1)
    }

    fn set(&mut self, i: usize) {
        if let Some(w) = self.0.get_mut(i / 64) {
            *w |= 1 << (i % 64);
        }
    }
}

/// Cluster C's entry in FAT (one copy's bytes): None past its end.
fn entry(kind: Kind, fat: &[u8], c: usize) -> Option<u32> {
    // autorewritten
    let word = |at: usize| {
        let bytes = fat.get(at..)?.first_chunk()?;
        Some(u32::from(u16::from_le_bytes(*bytes)))
    };
    match kind {
        // Two entries share three bytes: the even one has the low 12 bits.
        Kind::Fat12 if c % 2 == 0 => Some(word(c + c / 2)? & 0xfff),
        Kind::Fat12 => Some(word(c + c / 2)? >> 4),
        Kind::Fat16 => word(c * 2),
        Kind::Fat32 => {
            let bytes = fat.get(c * 4..)?.first_chunk()?;
            // The top 4 bits are reserved.
            Some(u32::from_le_bytes(*bytes) & 0x0fff_ffff)
        }
    }
}

/// The bad-cluster mark and the least end-of-chain mark.
fn marks(kind: Kind) -> (u32, u32) {
    match kind {
        Kind::Fat12 => (0xff7, 0xff8),
        Kind::Fat16 => (0xfff7, 0xfff8),
        Kind::Fat32 => (0x0fff_fff7, 0x0fff_fff8),
    }
}

/// The first NEED bytes of V's FAT copy K (from 0), read in `STEP`s.
fn read_fat(v: &Volume<'_>, k: u64, need: u64) -> Result<Vec<u8>, String> {
    // autorewritten
    // Can't overflow: at most 4 copies, of a 32-bit number of sectors each.
    let start = v.fat_start + k * v.fat_bytes;
    let mut fat = Vec::with_capacity(need as usize);
    let mut done = 0;
    while done < need {
        let len = STEP.min(need - done);
        let piece = v
            .src
            .read_exact_at(start + done, len as usize)
            .ok_or_else(|| format!("FAT {k} can't be read"))?;
        fat.extend_from_slice(&piece);
        done += len;
    }
    Ok(fat)
}

/// SRC's used spans, or why it isn't a FAT volume this can tell them of.
pub fn used(src: &dyn ByteSource) -> Result<Used, String> {
    let b = src
        .read_exact_at(0, 512)
        .ok_or("its first sector can't be read")?;
    if matches!(sub(&b, 3, 8), b"NTFS    " | b"EXFAT   ") {
        return Err("it is NTFS or exFAT, not FAT".into());
    }
    let v = Volume::open(src)?;
    let reserved = u64::from(le16(&b, 14));
    let fats = u64::from(u8_at(&b, 16));
    let root_entries = le16(&b, 17);
    let media = u8_at(&b, 21);
    if !(media == 0xf0 || media >= 0xf8) {
        return Err(format!("its media byte ({media:#04x}) isn't FAT's"));
    }
    let max = v.clusters as usize + 1;
    match v.kind {
        Kind::Fat32 => {
            if root_entries != 0 {
                return Err("a FAT32 boot sector with FAT12/16's root entries".into());
            }
            // FSInfo and the backup boot sector are reserved sectors.
            for (what, s) in [("FSInfo", le16(&b, 48)), ("backup boot", le16(&b, 50))] {
                if s != 0 && s != 0xffff && u64::from(s) >= reserved {
                    return Err(format!(
                        "its {what} sector ({s}) is past its {reserved} reserved sectors"
                    ));
                }
            }
            if v.root_cluster < 2 || v.root_cluster as usize > max {
                return Err(format!(
                    "its root directory's cluster ({}) isn't one of its clusters",
                    v.root_cluster
                ));
            }
        }
        Kind::Fat12 | Kind::Fat16 => {
            if root_entries == 0 {
                return Err("a FAT12/16 boot sector with no root directory".into());
            }
            if v.clusters >= 65525 {
                return Err(format!(
                    "{} clusters, too many for a FAT16 (a 16-bit FAT size)",
                    v.clusters
                ));
            }
        }
    }
    // FAT32 with mirroring off (BPB_ExtFlags bit 7) reads one FAT only.
    let ext = le16(&b, 40);
    let active = if v.kind == Kind::Fat32 && ext & 0x80 != 0 {
        u64::from(ext & 0x0f)
    } else {
        0
    };
    if active >= fats {
        return Err(format!("its active FAT ({active}) isn't one of its {fats}"));
    }
    let need = match v.kind {
        Kind::Fat12 => (u64::from(v.clusters) + 2) * 3 / 2 + 1,
        Kind::Fat16 => (u64::from(v.clusters) + 2) * 2,
        Kind::Fat32 => (u64::from(v.clusters) + 2) * 4,
    }
    .min(v.fat_bytes);
    if need > FAT_READ_MAX {
        return Err(format!(
            "its FAT is {need} bytes, more than this reads ({FAT_READ_MAX})"
        ));
    }
    let (bad_mark, eoc) = marks(v.kind);
    let fat = read_fat(&v, active, need)?;
    let at = |c: usize| entry(v.kind, &fat, c).ok_or("its FAT is cut short");
    // The active FAT: every chain stays in the volume, has one way in,
    // runs only through clusters in use, and ends.
    let mut alloc = Bits::new(max + 1);
    let mut pred = Bits::new(max + 1);
    let (mut in_use, mut bad) = (0u64, 0u32);
    for c in 2..=max {
        let e = at(c)?;
        if e == 0 {
            continue;
        }
        if e == bad_mark {
            bad += 1;
            continue;
        }
        alloc.set(c);
        in_use += 1;
        if e >= eoc {
            continue;
        }
        if e < 2 || e as usize > max {
            return Err(format!(
                "cluster {c}'s FAT entry ({e:#x}) is past the volume's end"
            ));
        }
        if pred.get(e as usize) {
            return Err(format!("cluster {e} is in two chains (cross-linked)"));
        }
        pred.set(e as usize);
    }
    for c in 2..=max {
        if !alloc.get(c) {
            continue;
        }
        let e = at(c)?;
        if e < eoc && !alloc.get(e as usize) {
            return Err(format!(
                "cluster {c}'s chain runs into cluster {e}, which is free or bad"
            ));
        }
    }
    // Each chain from its head (a cluster in use that nothing points to):
    // with one way into each cluster none of them loops, so a cluster in
    // use none of them reaches is on a loop.
    let mut reached = 0u64;
    for head in 2..=max {
        if !alloc.get(head) || pred.get(head) {
            continue;
        }
        let mut c = head;
        loop {
            reached += 1;
            if reached > in_use {
                return Err("a cluster chain loops".into());
            }
            let e = at(c)?;
            if e >= eoc {
                break;
            }
            c = e as usize;
        }
    }
    if reached != in_use {
        return Err("a cluster chain loops".into());
    }
    if v.kind == Kind::Fat32 && !alloc.get(v.root_cluster as usize) {
        return Err(format!(
            "its root directory's cluster ({}) is free",
            v.root_cluster
        ));
    }
    drop(fat);
    // The other copies: what any of them has in use is kept too.
    for k in (0..fats).filter(|&k| k != active) {
        let f = read_fat(&v, k, need)?;
        for c in 2..=max {
            let e = entry(v.kind, &f, c).ok_or("a FAT copy is cut short")?;
            if e != 0 && e != bad_mark {
                alloc.set(c);
            }
        }
    }
    let cb = v.cluster_bytes;
    let data_end = v.data_start + u64::from(v.clusters) * cb;
    let mut spans: Vec<(u64, u64)> = Vec::new();
    let mut add = |off: u64, len: u64| {
        if len == 0 {
            return;
        }
        match spans.last_mut() {
            Some((o, l)) if *o + *l == off => *l += len,
            _ => spans.push((off, len)),
        }
    };
    add(0, v.data_start);
    let mut allocated = 0u32;
    for c in 2..=max {
        if alloc.get(c) {
            allocated += 1;
            add(v.data_start + (c as u64 - 2) * cb, cb);
        }
    }
    // Past the last whole cluster (and the volume's end): no cluster's,
    // so kept as it is.
    add(data_end, src.size().saturating_sub(data_end));
    Ok(Used {
        kind: v.kind,
        cluster_bytes: cb,
        clusters: v.clusters,
        allocated,
        bad,
        spans,
    })
}

#[cfg(test)]
mod tests {
    use super::super::testimg::{self, dir, file};
    use super::*;
    use crate::bytes::MemSource;

    fn tree() -> Vec<testimg::Node> {
        let big: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        vec![
            dir("EFI", vec![dir("BOOT", vec![file("BOOTX64.EFI", &big)])]),
            file("README.txt", b"hello"),
        ]
    }

    fn fat16() -> Vec<u8> {
        testimg::fat16(32768, 0x1234_5678, "ESP", &tree())
    }

    /// The FAT16 testimg's layout: 4 reserved, 2 FATs of 64, 512 root
    /// entries (32 sectors), 2 KiB clusters.
    const DATA: u64 = (4 + 128 + 32) * 512;

    fn set16(img: &mut [u8], c: usize, v: u16) {
        for f in 0..2 {
            let o = (4 + f * 64) * 512 + 2 * c;
            img[o..o + 2].copy_from_slice(&v.to_le_bytes());
        }
    }

    #[test]
    fn metadata_and_allocated_clusters_only() {
        let img = fat16();
        let u = used(&MemSource(img.clone())).unwrap();
        assert_eq!(u.kind, Kind::Fat16);
        assert_eq!(u.cluster_bytes, 2048);
        // EFI, BOOT, BOOTX64.EFI (5 clusters), README.txt.
        assert_eq!(u.allocated, 8);
        assert_eq!(u.spans, vec![(0, DATA + 8 * 2048)]);
    }

    #[test]
    fn a_partition_past_the_volume_keeps_its_tail() {
        let mut img = fat16();
        img.extend(vec![7u8; 4096]);
        let u = used(&MemSource(img)).unwrap();
        assert_eq!(u.spans, vec![(0, DATA + 8 * 2048), (32768 * 512, 4096)]);
    }

    #[test]
    fn corrupt_chains_are_errors() {
        let base = fat16();
        // README.txt's cluster is the last stored: 9.
        for (c, v, words) in [
            (9usize, 9u16, "loops"),
            (9, 0xfff0, "past the volume's end"),
            (9, 1, "past the volume's end"),
            (9, 100, "free or bad"),
            (9, 3, "cross-linked"),
        ] {
            let mut b = base.clone();
            set16(&mut b, c, v);
            let e = used(&MemSource(b)).unwrap_err();
            assert!(e.contains(words), "{c} -> {v:#x}: {e}");
        }
        // A two-cluster loop with no way in.
        let mut b = base.clone();
        set16(&mut b, 200, 201);
        set16(&mut b, 201, 200);
        assert!(used(&MemSource(b)).unwrap_err().contains("loops"));
    }

    #[test]
    fn not_fat() {
        assert!(used(&MemSource(vec![0u8; 1 << 20])).is_err());
        let mut b = fat16();
        b[3..11].copy_from_slice(b"EXFAT   ");
        assert!(used(&MemSource(b)).unwrap_err().contains("exFAT"));
        let mut b = fat16();
        b[3..11].copy_from_slice(b"NTFS    ");
        assert!(used(&MemSource(b)).unwrap_err().contains("NTFS"));
        let mut b = fat16();
        b[21] = 0x12;
        assert!(used(&MemSource(b)).unwrap_err().contains("media"));
        let mut b = fat16();
        b[17] = 0;
        b[18] = 0;
        assert!(used(&MemSource(b)).is_err());
    }
}
