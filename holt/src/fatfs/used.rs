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
    // autoreviewed: original kept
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
    use std::cell::RefCell;

    const KINDS: [Kind; 3] = [Kind::Fat12, Kind::Fat16, Kind::Fat32];

    /// A volume made by hand: 512-byte sectors, 4 of them reserved, FATs
    /// just big enough, 16 root entries (FAT12/16), clusters of 1 KiB, all
    /// free, on a partition that ends with the last one.  Its data is zeros,
    /// and isn't kept.  It notes each read, and can't read byte BROKEN.
    struct Disk {
        kind: Kind,
        clusters: u32,
        fats: u32,
        fat_bytes: u32,
        /// Everything before the first cluster.
        metadata: Vec<u8>,
        size: u64,
        broken: Option<u64>,
        /// Each read's offset and length.
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl Disk {
        fn new(kind: Kind, clusters: u32, fats: u8) -> Self {
            // autorewritten
            let entries = clusters + 2;
            let (fat_bytes, root_sectors) = match kind {
                Kind::Fat12 => ((entries * 3).div_ceil(2), 1),
                Kind::Fat16 => (entries * 2, 1),
                Kind::Fat32 => (entries * 4, 0),
            };
            let fat_sectors = fat_bytes.div_ceil(512);
            let sectors = 4 + u32::from(fats) * fat_sectors + root_sectors;
            let mut disk = Self {
                kind,
                clusters,
                fats: fats.into(),
                fat_bytes: fat_sectors * 512,
                metadata: vec![0; sectors as usize * 512],
                size: u64::from(sectors) * 512 + u64::from(clusters) * 1024,
                broken: None,
                reads: RefCell::default(),
            };
            disk.put(0, &[0xeb, 0x3c, 0x90]);
            disk.put(11, &[0, 2, 2, 4, 0, fats]);
            disk.put(21, &[0xf8]);
            disk.put(32, &(sectors + 2 * clusters).to_le_bytes());
            if kind == Kind::Fat32 {
                disk.put(36, &fat_sectors.to_le_bytes());
                disk.put(44, &[2]);
            } else {
                disk.put(17, &[16, 0]);
                disk.put(22, &fat_sectors.to_le_bytes()[..2]);
            }
            disk.put(510, &[0x55, 0xaa]);
            disk
        }

        /// A small one of KIND with two FATs, cluster 2 in use (FAT32's root
        /// directory).
        fn small(kind: Kind) -> Self {
            // FAT16 has no fewer than 4085 clusters.
            let clusters = if kind == Kind::Fat16 { 4085 } else { 500 };
            let mut disk = Self::new(kind, clusters, 2);
            disk.set(2, END);
            disk
        }

        fn put(&mut self, at: usize, bytes: &[u8]) {
            self.metadata[at..at + bytes.len()].copy_from_slice(bytes);
        }

        /// Makes cluster C's entry V in every FAT.
        fn set(&mut self, c: u32, v: u32) {
            for copy in 0..self.fats {
                self.set_in(copy, c, v);
            }
        }

        /// Makes cluster C's entry V in one FAT.  V is as FAT32 has it: the
        /// others take its low bits.
        fn set_in(&mut self, copy: u32, c: u32, v: u32) {
            // autorewritten
            let fat = self.fat_at(copy) as usize;
            let c = c as usize;
            match self.kind {
                Kind::Fat12 => {
                    // Two entries share three bytes: keep the other's bits.
                    let at = fat + c + c / 2;
                    let old = u32::from(le16(&self.metadata, at));
                    let new = if c % 2 == 0 {
                        (old & 0xf000) | (v & 0x0fff)
                    } else {
                        (old & 0x000f) | (v << 4)
                    };
                    self.put(at, &new.to_le_bytes()[..2]);
                }
                Kind::Fat16 => self.put(fat + 2 * c, &v.to_le_bytes()[..2]),
                Kind::Fat32 => self.put(fat + 4 * c, &v.to_le_bytes()),
            }
        }

        /// Where a FAT starts.
        fn fat_at(&self, copy: u32) -> u32 {
            4 * 512 + copy * self.fat_bytes
        }

        /// Where cluster C starts, or for the one after the last, the end.
        fn cluster_at(&self, c: u32) -> u64 {
            self.metadata.len() as u64 + u64::from(c - 2) * 1024
        }

        /// V as the entries of this kind have it.
        fn cut(&self, v: u32) -> u32 {
            match self.kind {
                Kind::Fat12 => v & 0xfff,
                Kind::Fat16 => v & 0xffff,
                Kind::Fat32 => v & 0x0fff_ffff,
            }
        }

        /// The spans must hold the metadata, CLUSTERS and nothing else.
        #[track_caller]
        fn assert_keeps(&self, what: &str, clusters: &[u32]) {
            // autorewritten
            let u = used(self).unwrap_or_else(|e| panic!("{:?}: {what}: {e}", self.kind));
            let kept: Vec<u32> = (2..self.clusters + 2)
                .filter(|&c| {
                    let at = self.cluster_at(c);
                    u.spans.iter().any(|&(o, l)| o <= at && at + 1024 <= o + l)
                })
                .collect();
            assert_eq!(kept, clusters, "{:?}: {what}", self.kind);
            assert_eq!(u.allocated as usize, clusters.len(), "{what}");
            let bytes: u64 = u.spans.iter().map(|&(_, len)| len).sum();
            let expected = self.metadata.len() + clusters.len() * 1024;
            assert_eq!(bytes, expected as u64, "{:?}: {what}", self.kind);
        }

        #[track_caller]
        fn assert_fails(&self, what: &str, why: &str) {
            assert_eq!(used(self), Err(why.into()), "{:?}: {what}", self.kind);
        }
    }

    impl ByteSource for Disk {
        fn size(&self) -> u64 {
            self.size
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.borrow_mut().push((offset, len));
            let end = offset + len as u64;
            if end > self.size || self.broken.is_some_and(|b| (offset..end).contains(&b)) {
                return Vec::new();
            }
            let mut bytes = sub(&self.metadata, usize::try_from(offset).unwrap(), len).to_vec();
            bytes.resize(len, 0);
            bytes
        }
    }

    /// Entries, for `Disk::set`: a chain's end (the greatest and the least
    /// mark), a bad cluster, and the greatest value below those.
    const END: u32 = 0x0fff_ffff;
    const LEAST_END: u32 = 0x0fff_fff8;
    const BAD: u32 = 0x0fff_fff7;
    const BELOW_BAD: u32 = 0x0fff_fff6;

    // What is kept.

    /// An ESP as `mkfs.fat` makes it: 4 reserved sectors, 2 FATs of 64, 512
    /// root entries (32 sectors), 2 KiB clusters.
    fn esp() -> Vec<u8> {
        let big: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let tree = [
            dir("EFI", vec![dir("BOOT", vec![file("BOOTX64.EFI", &big)])]),
            file("README.txt", b"hello"),
        ];
        testimg::fat16(32768, 0x1234_5678, "ESP", &tree)
    }

    #[test]
    fn an_esps_metadata_files_and_tail_are_kept() {
        // autorewritten
        let mut img = esp();
        // EFI, BOOT, BOOTX64.EFI (5 clusters), README.txt.
        let files = (0, (4 + 128 + 32) * 512 + 8 * 2048);
        let mut expected = Used {
            kind: Kind::Fat16,
            cluster_bytes: 2048,
            clusters: 8151,
            allocated: 8,
            bad: 0,
            spans: vec![files],
        };
        assert_eq!(used(&MemSource(img.clone())), Ok(expected.clone()));

        // A partition bigger than its volume.
        img.extend([7; 4096]);
        expected.spans.push((32768 * 512, 4096));
        assert_eq!(used(&MemSource(img)), Ok(expected));
    }

    #[test]
    fn clusters_in_use_are_kept_and_free_and_bad_ones_are_not() {
        // autorewritten
        for kind in KINDS {
            let mut disk = Disk::small(kind);
            let last = disk.clusters + 1;
            // Chains forwards and backwards, through odd and even clusters,
            // and to the last one; no directory names them.
            for (c, v) in [
                (4, 7),
                (7, 6),
                (6, LEAST_END),
                (10, last),
                (last, END),
                (12, BAD),
                (13, BAD),
            ] {
                disk.set(c, v);
            }
            let expected = Used {
                kind,
                cluster_bytes: 1024,
                clusters: disk.clusters,
                allocated: 6,
                bad: 2,
                spans: vec![
                    // Cluster 2 touches the metadata.
                    (0, disk.cluster_at(3)),
                    (disk.cluster_at(4), 1024),
                    (disk.cluster_at(6), 2048),
                    (disk.cluster_at(10), 1024),
                    (disk.cluster_at(last), 1024),
                ],
            };
            assert_eq!(used(&disk), Ok(expected));
        }
    }

    #[test]
    fn fat32_entries_have_28_bits() {
        let mut disk = Disk::small(Kind::Fat32);
        for (c, v) in [(4, 0xf000_0005), (5, 0xffff_ffff), (6, 0xf000_0000)] {
            disk.set(c, v);
        }
        disk.assert_keeps("4 bits more", &[2, 4, 5]);
        // The root directory's cluster too.
        disk.put(44, &0xf000_0002u32.to_le_bytes());
        disk.assert_keeps("4 bits more in the root's cluster", &[2, 4, 5]);
    }

    #[test]
    fn what_lies_past_the_last_whole_cluster_is_kept() {
        // autorewritten
        for kind in KINDS {
            let mut disk = Disk::small(kind);
            let last = disk.clusters + 1;
            let end = disk.size;
            // Half a cluster more in the volume, then a byte after it.
            let sectors = end / 512 + 1;
            disk.put(32, &sectors.to_le_bytes()[..4]);
            for tail in [512, 513] {
                disk.size = end + tail;
                let spans = used(&disk).unwrap().spans;
                assert_eq!(spans, [(0, disk.cluster_at(3)), (end, tail)], "{kind:?}");
            }
            // One span with the last cluster.
            disk.set(last, END);
            let spans = used(&disk).unwrap().spans;
            let tail = (disk.cluster_at(last), 1024 + 513);
            assert_eq!(spans, [(0, disk.cluster_at(3)), tail], "{kind:?}");
        }
    }

    // Boot sectors.

    #[test]
    fn not_fat() {
        // autorewritten
        let why = |img: Vec<u8>| used(&MemSource(img)).unwrap_err();
        assert_eq!(why(vec![0; 511]), "its first sector can't be read");
        assert_eq!(why(vec![0; 1 << 20]), "no FAT boot sector");
        // Told by their names alone.
        for name in [b"NTFS    ", b"EXFAT   "] {
            for mut img in [esp(), vec![0; 512]] {
                img[3..11].copy_from_slice(name);
                assert_eq!(why(img), "it is NTFS or exFAT, not FAT");
            }
        }
    }

    #[test]
    fn boot_sectors_that_are_not_sane() {
        // autorewritten
        use Kind::{Fat12, Fat16, Fat32};
        let no_root = "a FAT12/16 boot sector with no root directory";
        // The reserved sectors are 4, and the clusters 2 to 501.
        for (kind, at, bytes, why) in [
            (Fat12, 21, &[0x12][..], "its media byte (0x12) isn't FAT's"),
            (Fat16, 21, &[0x05], "its media byte (0x05) isn't FAT's"),
            (Fat32, 21, &[0xef], "its media byte (0xef) isn't FAT's"),
            (Fat32, 21, &[0xf1], "its media byte (0xf1) isn't FAT's"),
            (Fat32, 21, &[0xf7], "its media byte (0xf7) isn't FAT's"),
            (Fat12, 17, &[0, 0], no_root),
            (Fat16, 17, &[0, 0], no_root),
            (
                Fat32,
                17,
                &[16, 0],
                "a FAT32 boot sector with FAT12/16's root entries",
            ),
            (
                Fat32,
                48,
                &[4, 0],
                "its FSInfo sector (4) is past its 4 reserved sectors",
            ),
            (
                Fat32,
                50,
                &[0xfe, 0xff],
                "its backup boot sector (65534) is past its 4 reserved sectors",
            ),
            (
                Fat32,
                44,
                &[1, 0],
                "its root directory's cluster (1) isn't one of its clusters",
            ),
            (
                Fat32,
                44,
                &502u16.to_le_bytes(),
                "its root directory's cluster (502) isn't one of its clusters",
            ),
            (Fat32, 40, &[0x82], "its active FAT (2) isn't one of its 2"),
        ] {
            let mut disk = Disk::small(kind);
            disk.put(at, bytes);
            disk.assert_fails("", why);
            // Known from the boot sector, before any FAT is read.
            assert_eq!(*disk.reads.borrow(), [(0, 512); 2], "{why}");
        }
    }

    #[test]
    fn of_several_wrong_fields_the_first_asked_is_named() {
        // autorewritten
        let mut disk = Disk::small(Kind::Fat32);
        // From the last asked to the first, each beside those before it.
        for (at, bytes, words) in [
            (40, &[0x82][..], "active FAT"),
            (44, &[1], "root directory's cluster"),
            (50, &[4], "backup boot sector"),
            (48, &[4], "FSInfo sector"),
            (17, &[16], "root entries"),
            (21, &[0], "media byte"),
            (3, b"NTFS    ", "NTFS"),
        ] {
            disk.put(at, bytes);
            let why = used(&disk).unwrap_err();
            assert!(why.contains(words), "{words}: {why}");
        }
    }

    #[test]
    fn odd_but_sane_boot_sectors() {
        // autorewritten
        for kind in KINDS {
            for (what, at, bytes) in [
                ("media", 21, &[0xf0][..]),
                ("media", 21, &[0xf9]),
                ("media", 21, &[0xff]),
                ("just a name", 3, b"exfat   "),
            ] {
                let mut disk = Disk::small(kind);
                disk.put(at, bytes);
                disk.assert_keeps(what, &[2]);
            }
        }
        // The last reserved sector, and none.
        for (fsinfo, backup) in [(3u16, 3u16), (0, 0xffff), (0xffff, 0)] {
            let mut disk = Disk::small(Kind::Fat32);
            disk.put(48, &fsinfo.to_le_bytes());
            disk.put(50, &backup.to_le_bytes());
            disk.assert_keeps(&format!("FSInfo {fsinfo}, backup {backup}"), &[2]);
        }
        // FAT12/16 have other things where FAT32 has its own fields.
        for kind in [Kind::Fat12, Kind::Fat16] {
            let mut disk = Disk::small(kind);
            disk.put(40, &[0xff; 12]);
            disk.assert_keeps("no FAT32 fields", &[2]);
        }
        // The root directory in the last cluster.
        let mut disk = Disk::small(Kind::Fat32);
        disk.put(44, &501u16.to_le_bytes());
        disk.set(501, END);
        disk.assert_keeps("root at 501", &[2, 501]);
    }

    #[test]
    fn a_fat16_has_at_most_65524_clusters() {
        Disk::new(Kind::Fat16, 65524, 1).assert_keeps("the most", &[]);
        Disk::new(Kind::Fat16, 65525, 1).assert_fails(
            "one more",
            "65525 clusters, too many for a FAT16 (a 16-bit FAT size)",
        );
    }

    // The active FAT's chains.

    #[test]
    fn corrupt_chains_are_errors() {
        // autorewritten
        for kind in KINDS {
            let last = Disk::small(kind).clusters + 1;
            let past = |c: u32, v: u32| {
                let v = Disk::small(kind).cut(v);
                format!("cluster {c}'s FAT entry ({v:#x}) is past the volume's end")
            };
            let crossed = |c: u32| format!("cluster {c} is in two chains (cross-linked)");
            let into = |c: u32, next: u32| {
                format!("cluster {c}'s chain runs into cluster {next}, which is free or bad")
            };
            let loops = || "a cluster chain loops".to_string();
            // Beside a sound chain, 3 to 5.
            for (entries, why) in [
                (&[(9, 1)][..], past(9, 1)),
                (&[(9, last + 1)], past(9, last + 1)),
                (&[(9, BELOW_BAD)], past(9, BELOW_BAD)),
                (&[(last, 1)], past(last, 1)),
                (&[(9, 3), (10, 3)], crossed(3)),
                (&[(9, 4)], crossed(4)),
                (&[(5, 3), (9, 3)], crossed(3)),
                (&[(9, 100)], into(9, 100)),
                (&[(9, 10), (10, BAD)], into(9, 10)),
                (&[(last, 9)], into(last, 9)),
                (&[(9, 9)], loops()),
                (&[(200, 201), (201, 200)], loops()),
                (&[(5, 3)], loops()),
                // Of several, the first cluster's; but a wrong way in
                // before a wrong way out, and a loop last.
                (&[(9, 1), (10, 4)], past(9, 1)),
                (&[(9, 4), (10, 1)], crossed(4)),
                (&[(9, 100), (10, 101)], into(9, 100)),
                (&[(9, 100), (300, 1)], past(300, 1)),
                (&[(9, 100), (300, 4)], crossed(4)),
                (&[(9, 9), (300, 100)], into(300, 100)),
            ] {
                let mut disk = Disk::small(kind);
                for (c, v) in [(3, 4), (4, 5), (5, END)].iter().chain(entries) {
                    disk.set(*c, *v);
                }
                disk.assert_fails(&format!("{entries:?}"), &why);
                // The other copy isn't asked.
                assert_eq!(disk.reads.borrow().len(), 3, "{kind:?}: {entries:?}");
            }
        }
    }

    #[test]
    fn a_fat32s_root_directory_is_in_use() {
        let why = "its root directory's cluster (2) is free";
        for v in [0, BAD] {
            let mut disk = Disk::small(Kind::Fat32);
            disk.set_in(0, 2, v);
            disk.assert_fails(&format!("{v:#x}"), why);
            disk.set(9, 9);
            disk.assert_fails("and a loop", "a cluster chain loops");
        }
    }

    // The FATs' copies, and how they are read.

    #[test]
    fn what_any_fat_has_in_use_is_kept() {
        // autorewritten
        for kind in KINDS {
            let mut disk = Disk::new(kind, Disk::small(kind).clusters, 4);
            disk.set(2, END);
            disk.set_in(0, 20, BAD);
            for (copy, c, v) in [
                (1, 4, END),
                // No chain is checked: 1 and a free cluster are no matter.
                (2, 6, 1),
                (2, 8, 100),
                (3, 10, BELOW_BAD),
                // Bad, and in use here.
                (3, 20, LEAST_END),
                // Bad only here.
                (1, 22, BAD),
                (3, 22, BAD),
            ] {
                disk.set_in(copy, c, v);
            }
            disk.assert_keeps("4 FATs", &[2, 4, 6, 8, 10, 20]);
            assert_eq!(used(&disk).unwrap().bad, 1, "{kind:?}: the first FAT's");
        }
    }

    #[test]
    fn a_fat32_can_name_its_active_fat() {
        // autorewritten
        // FAT 0 is broken, FAT 2 sound.
        let mut disk = Disk::new(Kind::Fat32, 100, 4);
        disk.set(2, END);
        disk.set_in(0, 9, 1);
        disk.set_in(2, 12, BAD);
        let broken = "cluster 9's FAT entry (0x1) is past the volume's end";
        // Without bit 7 the number doesn't count.
        for flags in [0u16, 0x02, 0xff72, 0x80] {
            disk.put(40, &flags.to_le_bytes());
            disk.assert_fails(&format!("{flags:#x}"), broken);
        }
        for flags in [0x82u16, 0xfff2] {
            disk.put(40, &flags.to_le_bytes());
            disk.reads.borrow_mut().clear();
            let u = used(&disk).unwrap();
            assert_eq!((u.allocated, u.bad), (2, 1), "{flags:#x}");
            // The active one first, then the others in order.
            let fats = [2, 0, 1, 3].map(|copy| (disk.fat_at(copy).into(), 102 * 4));
            assert_eq!(disk.reads.borrow()[2..], fats, "{flags:#x}");
        }
    }

    #[test]
    fn a_fat_is_read_as_far_as_it_has_entries() {
        // autorewritten
        for (kind, clusters, len) in [
            (Kind::Fat12, 100, 154),
            (Kind::Fat12, 101, 155),
            // 1537, a byte more than the FAT has.
            (Kind::Fat12, 1022, 1536),
            (Kind::Fat16, 4085, 8174),
            (Kind::Fat32, 100, 408),
        ] {
            let mut disk = Disk::new(kind, clusters, 2);
            disk.set(2, END);
            disk.set(clusters + 1, END);
            disk.assert_keeps("", &[2, clusters + 1]);
            let fats = [0, 1].map(|copy| (disk.fat_at(copy).into(), len));
            assert_eq!(disk.reads.borrow()[2..], fats, "{kind:?}, {clusters}");
        }
    }

    #[test]
    fn a_fat_is_read_a_mib_at_a_time_until_a_read_fails() {
        // autorewritten
        // One entry more than a MiB has.
        let mut disk = Disk::new(Kind::Fat32, (1 << 18) - 1, 2);
        disk.set(2, 1 << 18);
        disk.set(1 << 18, END);
        assert_eq!(used(&disk).unwrap().allocated, 2);
        let reads = disk.reads.take();
        let pieces = [0, 1].map(|copy| {
            let at = u64::from(disk.fat_at(copy));
            [(at, 1 << 20), (at + (1 << 20), 4)]
        });
        assert_eq!(reads, [[(0, 512); 2], pieces[0], pieces[1]].concat());

        for (i, why) in [
            (0, "its first sector can't be read"),
            (2, "FAT 0 can't be read"),
            (3, "FAT 0 can't be read"),
            (4, "FAT 1 can't be read"),
            (5, "FAT 1 can't be read"),
        ] {
            disk.broken = Some(reads[i].0);
            disk.assert_fails(&format!("read {i}"), why);
            // Nothing is read after it.
            assert_eq!(disk.reads.take(), reads[..=i], "read {i}");
        }
    }

    #[test]
    fn a_fat_over_32_mib_is_not_read() {
        // autorewritten
        assert_eq!(FAT_READ_MAX, 33_554_432);
        // The most clusters whose entries fit.  Its FAT can't be read: that
        // it tries is enough (going over it takes seconds).
        let most = 8_388_606;
        let mut disk = Disk::new(Kind::Fat32, most, 1);
        disk.broken = Some(disk.fat_at(0).into());
        disk.assert_fails("the most", "FAT 0 can't be read");
        Disk::new(Kind::Fat32, most + 1, 1).assert_fails(
            "one more",
            "its FAT is 33554436 bytes, more than this reads (33554432)",
        );
    }
}
