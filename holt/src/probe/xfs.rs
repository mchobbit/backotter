//! XFS superblocks: geometry and the features mkfs.xfs would need to make the
//! same filesystem again.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, be16, be32, be64, sub, u8_at, uuid};
use crate::json::Obj;

/// The version number's flags, above its low four bits.
const VERSION_BITS: &[(u16, &str)] = &[
    (0x0010, "attr"),
    (0x0020, "nlink"),
    (0x0040, "quota"),
    (0x0080, "align"),
    (0x0100, "dalign"),
    (0x0200, "shared"),
    (0x0400, "logv2"),
    (0x0800, "sector"),
    (0x1000, "extflg"),
    (0x2000, "dirv2"),
    (0x4000, "asciici"),
    (0x8000, "morebits"),
];
/// More of them, for which the version number had no room.
const FEATURES2: &[(u32, &str)] = &[
    (0x0002, "lazysbcount"),
    (0x0008, "attr2"),
    (0x0010, "parent"),
    (0x0080, "projid32bit"),
    (0x0100, "crc"),
    (0x0200, "ftype"),
];
// The rest are v5's, by what a kernel that doesn't know the feature mustn't
// do: write to the filesystem, mount it at all, or replay its log.
const RO_COMPAT: &[(u32, &str)] = &[
    (0x1, "finobt"),
    (0x2, "rmapbt"),
    (0x4, "reflink"),
    (0x8, "inobtcount"),
];
const INCOMPAT: &[(u32, &str)] = &[
    (0x001, "ftype"),
    (0x002, "sparse"),
    (0x004, "meta_uuid"),
    (0x008, "bigtime"),
    (0x010, "needsrepair"),
    (0x020, "nrext64"),
    (0x040, "exchange"),
    (0x080, "parent"),
    (0x100, "metadir"),
];
const LOG_INCOMPAT: &[(u32, &str)] = &[(0x1, "xattrs")];

/// Adds the names of MASK's bits to OUT, the lowest bit first: the name in
/// TABLE, or PREFIX and the bit's number for one that isn't there.
fn bits<T: Copy + Into<u64>>(mask: T, table: &[(T, &str)], prefix: &str, out: &mut Vec<String>) {
    // autorewritten
    let mask: u64 = mask.into();
    for bit in 0..32 {
        let value = 1u64 << bit;
        if mask & value == 0 {
            continue;
        }
        match table.iter().find(|&&(v, _)| v.into() == value) {
            Some(&(_, name)) => out.push(name.to_string()),
            None => out.push(format!("{prefix}_bit{bit}")),
        }
    }
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let b = src.read_exact_at(0, 512)?;
    if !b.starts_with(b"XFSB") {
        return None;
    }
    let block_size = u64::from(be32(&b, 4));
    let sector_size = be16(&b, 102);
    if !(512..=65536).contains(&block_size)
        || !block_size.is_power_of_two()
        || !(512..=32768).contains(&sector_size)
    {
        return None;
    }

    let versionnum = be16(&b, 100);
    let version = versionnum & 0xf;
    let v5 = version == 5;
    // Before v5 these fields weren't there: whatever the bytes hold is no mask.
    let v5_mask = |at| if v5 { be32(&b, at) } else { 0 };
    let incompat = v5_mask(216);

    let mut version_flags = Vec::new();
    bits(
        versionnum & 0xfff0,
        VERSION_BITS,
        "version",
        &mut version_flags,
    );
    let mut features = Vec::new();
    bits(be32(&b, 200), FEATURES2, "features2", &mut features);
    bits(v5_mask(212), RO_COMPAT, "ro_compat", &mut features);
    bits(incompat, INCOMPAT, "incompat", &mut features);
    // "ftype" and "parent" are features2's (v4) and incompat's (v5): once is enough.
    let mut seen = std::collections::HashSet::new();
    features.retain(|f| seen.insert(f.clone()));
    let mut log_features = Vec::new();
    bits(
        v5_mask(220),
        LOG_INCOMPAT,
        "log_incompat",
        &mut log_features,
    );

    let dblocks = be64(&b, 8);
    let quota_flags = be16(&b, 176);
    let details = Obj::new()
        .set("format_version", version)
        .set("block_size", block_size)
        .set("blocks", dblocks)
        .set("size_bytes", dblocks * block_size)
        .set("sector_size", sector_size)
        .set("inode_size", be16(&b, 104))
        .set("ag_count", be32(&b, 88))
        .set("ag_blocks", be32(&b, 84))
        // Where the log starts: 0 when it is on a device of its own.
        .set("log_internal", be64(&b, 48) != 0)
        .set("log_blocks", be32(&b, 96))
        .set("log_sector_size", be16(&b, 194))
        .set("log_stripe_unit", be32(&b, 196))
        .set("stripe_unit", be32(&b, 184))
        .set("stripe_width", be32(&b, 188))
        .set("dir_block_size", block_size << u8_at(&b, 192).min(16))
        .set("imax_pct", u8_at(&b, 127))
        .set("realtime_blocks", be64(&b, 16))
        .set("realtime_extent_size", be32(&b, 80))
        .set("inodes", be64(&b, 128))
        .set("free_inodes", be64(&b, 136))
        .set("free_blocks", be64(&b, 144))
        .set("version_flags", version_flags)
        .set("features", features)
        .set("log_incompat_features", log_features)
        .set_some("mkfs_time", v5.then(|| made_at(src, &b)).flatten())
        // The UUID its metadata still has after `xfs_admin -U` gave it another.
        .set_some(
            "meta_uuid",
            (incompat & 0x04 != 0).then(|| uuid(sub(&b, 248, 16))),
        )
        .set_some(
            "quota_flags",
            (quota_flags != 0).then(|| format!("0x{quota_flags:04x}")),
        );
    Some(Content {
        kind: "xfs".into(),
        usage: "filesystem",
        uuid: Some(uuid(sub(&b, 32, 16))),
        label: crate::bytes::label(sub(&b, 108, 12)),
        version: Some(version.to_string()),
        details,
        extra: None,
    })
}

/// When mkfs.xfs made the v5 filesystem of superblock B, in Unix seconds: its
/// root inode was created then, and the kernel never writes that time again
/// (`xfs_repair` does, where it has to make that inode anew).  None where the
/// root inode isn't what is read at its place.
fn made_at(src: &dyn ByteSource, b: &[u8]) -> Option<u64> {
    // autorewritten
    // An inode's number is its place: from the top, the group, the block in
    // the group and the inode in the block.  The superblock has the widths of
    // the last two in bits; a damaged one's can be any number.
    let split = |x: u64, width: u32| {
        let high = x.checked_shr(width)?;
        Some((high, x ^ (high << width)))
    };
    let root = be64(b, 56);
    let (above, nth_inode) = split(root, u8_at(b, 123).into())?;
    let (group, nth_block) = split(above, u8_at(b, 124).into())?;

    let (group_blocks, block_size) = (be32(b, 84), be32(b, 4));
    let offset = group
        .checked_mul(group_blocks.into())?
        .checked_add(nth_block)?
        .checked_mul(block_size.into())?;
    // The whole block: raw devices are read in sectors.
    let block = src.read_exact_at(offset, usize::try_from(block_size).ok()?)?;
    let inode_size = usize::from(be16(b, 104));
    let start = usize::try_from(nth_inode).ok()?.checked_mul(inode_size)?;
    let inode = sub(&block, start, 176);
    // Its magic, a v5 filesystem's inode version, and its own number.
    if sub(inode, 0, 2) != b"IN" || u8_at(inode, 4) != 3 || be64(inode, 152) != root {
        return None;
    }

    // With bigtime (the inode's flag, bit 3) nanoseconds since 1901 (2^31
    // seconds before 1970), else seconds and nanoseconds, 32 bits each.
    let bigtime = be64(inode, 120) & 8 != 0;
    let created = be64(inode, 144);
    let secs = if bigtime {
        (created / 1_000_000_000).checked_sub(1 << 31)?
    } else {
        created >> 32
    };
    (secs != 0).then_some(secs)
}

/// An XFS external log device: no superblock of its own, but log records
/// whose headers name the filesystem they belong to (blkid's
/// "`xfs_external_log`").  mkfs.xfs writes one at the log's start; we look at
/// each sector of the first 256 KiB, as blkid's `probe_xfs_log` does, and
/// give up as it does at a sector that starts with an XFS superblock's
/// magic: that is a filesystem (maybe some sectors in), and a record past
/// it is its internal log's (a one-group XFS's log starts at block 7, 28
/// KiB in).
pub fn external_log(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let head = src.read_at(0, 256 << 10);
    let (offset, header) = (0_u64..)
        .step_by(512)
        .zip(head.chunks_exact(512))
        .take_while(|(_, sector)| !sector.starts_with(b"XFSB"))
        .find(|(_, sector)| is_log_record(sector))?;
    Some(Content {
        kind: "xfs_external_log".into(),
        usage: "other",
        uuid: None,
        label: None,
        version: None,
        details: Obj::new()
            .set("filesystem_uuid", uuid(sub(header, 304, 16)))
            .set("record_offset", offset)
            .set("log_version", be32(header, 8))
            .set("cycle", be32(header, 4)),
        extra: None,
    })
}

/// Whether SECTOR is the header of a log record: its magic, version 1 or 2, a
/// record length within the log buffer size limit, a known format, and a
/// filesystem UUID.
fn is_log_record(sector: &[u8]) -> bool {
    const XLOG_MAGIC: u32 = 0xfeed_babe;
    const LOG_BUFFER_MAX: u32 = 256 << 10;
    be32(sector, 0) == XLOG_MAGIC
        && matches!(be32(sector, 8), 1 | 2)
        && be32(sector, 12) <= LOG_BUFFER_MAX
        && matches!(be32(sector, 300), 1..=3)
        && !crate::bytes::is_zero(sub(sector, 304, 16))
}

#[cfg(test)]
pub mod sample {
    /// A v5 XFS superblock as mkfs.xfs 6.x makes it (crc, finobt, sparse,
    /// rmapbt, reflink, bigtime, inobtcount, nrext64; internal log).
    pub fn image(label: &str) -> Vec<u8> {
        // autoreviewed: original kept
        let mut s = vec![0u8; 65536];
        s[0..4].copy_from_slice(b"XFSB");
        s[4..8].copy_from_slice(&4096u32.to_be_bytes());
        s[8..16].copy_from_slice(&262_144_u64.to_be_bytes());
        for (i, b) in s[32..48].iter_mut().enumerate() {
            *b = 0xa0 + i as u8;
        }
        s[48..56].copy_from_slice(&131_076_u64.to_be_bytes());
        s[84..88].copy_from_slice(&65536u32.to_be_bytes());
        s[88..92].copy_from_slice(&4u32.to_be_bytes());
        s[96..100].copy_from_slice(&16384u32.to_be_bytes());
        s[100..102].copy_from_slice(&0xb4a5u16.to_be_bytes());
        s[102..104].copy_from_slice(&512u16.to_be_bytes());
        s[104..106].copy_from_slice(&512u16.to_be_bytes());
        s[108..108 + label.len()].copy_from_slice(label.as_bytes());
        s[127] = 25;
        s[194..196].copy_from_slice(&512u16.to_be_bytes());
        s[200..204].copy_from_slice(&0x18au32.to_be_bytes());
        s[212..216].copy_from_slice(&0xfu32.to_be_bytes());
        s[216..220].copy_from_slice(&0x2bu32.to_be_bytes());
        s
    }

    /// `image`'s made at MADE (Unix seconds), with USED inodes and as many
    /// blocks in use: its root inode is 128, in the first group's block 16.
    pub fn made(label: &str, made: u64, used: u64) -> Vec<u8> {
        // autoreviewed: original kept
        let mut s = image(label);
        s.resize(17 * 4096, 0);
        s[56..64].copy_from_slice(&128u64.to_be_bytes());
        s[122..125].copy_from_slice(&[9, 3, 16]);
        s[128..136].copy_from_slice(&used.saturating_add(61).to_be_bytes());
        s[136..144].copy_from_slice(&61u64.to_be_bytes());
        s[144..152].copy_from_slice(&262_144u64.saturating_sub(used).to_be_bytes());
        let nanos = made.saturating_add(1 << 31).saturating_mul(1_000_000_000);
        let i = &mut s[16 * 4096..][..176];
        i[0..2].copy_from_slice(b"IN");
        i[4] = 3;
        i[120..128].copy_from_slice(&8u64.to_be_bytes());
        i[144..152].copy_from_slice(&nanos.saturating_add(7).to_be_bytes());
        i[152..160].copy_from_slice(&128u64.to_be_bytes());
        s
    }

    /// A log record header as mkfs.xfs leaves at an external log's start.
    pub fn log_record(fs_uuid: u8) -> Vec<u8> {
        // autoreviewed: original kept
        let mut s = vec![0u8; 65536];
        let r = &mut s[1024..1536];
        r[0..4].copy_from_slice(&0xfeed_babe_u32.to_be_bytes());
        r[4..8].copy_from_slice(&1u32.to_be_bytes());
        r[8..12].copy_from_slice(&2u32.to_be_bytes());
        r[12..16].copy_from_slice(&512u32.to_be_bytes());
        r[300..304].copy_from_slice(&1u32.to_be_bytes());
        for (i, b) in r[304..320].iter_mut().enumerate() {
            *b = fs_uuid + i as u8;
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::sample::image;
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::Value;

    #[test]
    fn v5_defaults() {
        // autoreviewed: original kept
        let c = probe(&MemSource(image("data"))).unwrap();
        assert_eq!(c.kind, "xfs");
        assert_eq!(c.label.as_deref(), Some("data"));
        assert_eq!(
            c.uuid.as_deref(),
            Some("a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf")
        );
        assert_eq!(c.version.as_deref(), Some("5"));
        let d = c.details.build();
        assert_eq!(
            d.get("features"),
            Some(&Value::from(vec![
                "lazysbcount",
                "attr2",
                "projid32bit",
                "crc",
                "finobt",
                "rmapbt",
                "reflink",
                "inobtcount",
                "ftype",
                "sparse",
                "bigtime",
                "nrext64"
            ]))
        );
        let f: Vec<&str> = d
            .get("features")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        for want in [
            "crc",
            "finobt",
            "sparse",
            "rmapbt",
            "reflink",
            "bigtime",
            "inobtcount",
            "nrext64",
            "ftype",
        ] {
            assert!(f.contains(&want), "{want} missing from {f:?}");
        }
        assert_eq!(d.get("ag_count").and_then(Value::as_u64), Some(4));
        assert_eq!(
            d.get("size_bytes").and_then(Value::as_u64),
            Some(262_144 * 4096)
        );
        assert_eq!(d.get("log_internal"), Some(&Value::Bool(true)));
        assert_eq!(d.get("imax_pct").and_then(Value::as_u64), Some(25));
        let vf: Vec<&str> = d
            .get("version_flags")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(
            vf,
            vec!["nlink", "align", "logv2", "extflg", "dirv2", "morebits"]
        );
        assert!(d.get("meta_uuid").is_none());
    }

    /// The root inode's creation time: with bigtime, without it, in a later
    /// group and further on in its block; none where that isn't the root
    /// inode, or in a v4 filesystem.
    #[test]
    fn made_when_its_root_inode_was() {
        // autoreviewed: original kept
        const MADE: u64 = 1_765_000_000;
        let time = |img: Vec<u8>| {
            let d = probe(&MemSource(img)).unwrap().details.build();
            d.get("mkfs_time").and_then(Value::as_u64)
        };
        let img = sample::made("data", MADE, 9);
        assert_eq!(time(img.clone()), Some(MADE));
        let root = 16 * 4096;
        let mut old = img.clone();
        old[root + 120..root + 128].fill(0);
        old[root + 144..root + 152].copy_from_slice(&(MADE << 32 | 7).to_be_bytes());
        assert_eq!(time(old), Some(MADE));
        // Inode 2^19 + 130: the third of block 16 of group 1.
        let mut far = img.clone();
        let ino = (1u64 << 19) + 130;
        far[84..88].copy_from_slice(&20u32.to_be_bytes());
        far[56..64].copy_from_slice(&ino.to_be_bytes());
        far.resize(37 * 4096, 0);
        far.copy_within(root..root + 176, 36 * 4096 + 2 * 512);
        far[36 * 4096 + 1024 + 152..][..8].copy_from_slice(&ino.to_be_bytes());
        assert_eq!(time(far), Some(MADE));
        for (at, byte) in [(root, 0), (root + 4, 2), (root + 159, 129), (100, 0xb4)] {
            let mut no = img.clone();
            no[at] = byte;
            if at == 100 {
                no[101] = 0xa4;
            }
            assert_eq!(time(no), None, "{at}");
        }
        assert_eq!(time(img[..65536].to_vec()), None);
        for odd in [56, 123, 124] {
            let mut no = img.clone();
            no[odd] = 0xff;
            assert_eq!(time(no), None, "{odd}");
        }
    }

    #[test]
    fn v4_ignores_v5_fields() {
        let mut img = image("");
        img[100..102].copy_from_slice(&0xb4a4u16.to_be_bytes());
        img[200..204].copy_from_slice(&0x8u32.to_be_bytes());
        let c = probe(&MemSource(img)).unwrap();
        assert_eq!(c.version.as_deref(), Some("4"));
        assert_eq!(c.label, None);
        let d = c.details.build();
        assert_eq!(d.get("features"), Some(&Value::from(vec!["attr2"])));
    }

    #[test]
    fn meta_uuid_unknown_bits_and_quota() {
        // autoreviewed: original kept
        let mut img = image("x");
        img[216..220].copy_from_slice(&(0x04u32 | 0x8000).to_be_bytes());
        img[248] = 0x77;
        img[176..178].copy_from_slice(&0x0005u16.to_be_bytes());
        let d = probe(&MemSource(img)).unwrap().details.build();
        assert!(
            d.get("meta_uuid")
                .unwrap()
                .as_str()
                .unwrap()
                .starts_with("77")
        );
        let f: Vec<&str> = d
            .get("features")
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(f.contains(&"incompat_bit15"));
        assert_eq!(d.get("quota_flags").and_then(Value::as_str), Some("0x0005"));
    }

    #[test]
    fn external_log_device() {
        // autoreviewed: original kept
        let c = external_log(&MemSource(sample::log_record(0xa0))).unwrap();
        assert_eq!(c.kind, "xfs_external_log");
        assert_eq!(c.usage, "other");
        assert_eq!(c.uuid, None);
        let d = c.details.build();
        assert_eq!(
            d.get("filesystem_uuid").and_then(Value::as_str),
            Some("a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf")
        );
        assert_eq!(d.get("record_offset").and_then(Value::as_u64), Some(1024));
        // Not on a filesystem, an empty device, or a header with no UUID.
        assert!(external_log(&MemSource(image("x"))).is_none());
        assert!(external_log(&MemSource(vec![0u8; 4096])).is_none());
        let mut bad = sample::log_record(0);
        bad[1024 + 304..1024 + 320].fill(0);
        assert!(external_log(&MemSource(bad)).is_none());
        let mut bad = sample::log_record(1);
        bad[1024 + 8..1024 + 12].copy_from_slice(&7u32.to_be_bytes());
        assert!(external_log(&MemSource(bad)).is_none());
    }

    #[test]
    fn internal_log_is_no_external_log() {
        // autoreviewed: original kept
        // A one-group XFS (B6-X's): its internal log starts at block 7, 28
        // KiB in, with a record header there that names the filesystem.
        let mut img = image("x");
        img[48..56].copy_from_slice(&7u64.to_be_bytes());
        img[84..88].copy_from_slice(&262_144_u32.to_be_bytes());
        img[88..92].copy_from_slice(&1u32.to_be_bytes());
        let log = 7 * 4096;
        img[log..log + 512].copy_from_slice(&sample::log_record(0xa0)[1024..1536]);
        assert!(external_log(&MemSource(img.clone())).is_none());
        let found = crate::probe::probe_all(&MemSource(img.clone()));
        let kinds: Vec<&str> = found.iter().map(|c| c.kind.as_str()).collect();
        assert_eq!(kinds, vec!["xfs"]);
        let j = crate::probe::content_json(&found);
        assert!(j.get("other_signatures").is_none());
        // Nor with the superblock some sectors in (blkid: "maybe with some
        // sectors shift"), as on a disk whose partition starts there.
        let mut shifted = img.clone();
        shifted.copy_within(0..512, 4 * 512);
        shifted[..512].fill(0);
        assert!(external_log(&MemSource(shifted)).is_none());
        // The record with no superblock before it is an external log's.
        let mut bare = img;
        bare[..512].fill(0);
        let d = external_log(&MemSource(bare)).unwrap().details.build();
        assert_eq!(
            d.get("record_offset").and_then(Value::as_u64),
            Some(7 * 4096)
        );
        // The scan stops at the superblock, as blkid's does: a record
        // before it is still found.
        let mut ahead = sample::log_record(0xa0);
        ahead[4096..4608].copy_from_slice(&image("x")[..512]);
        let d = external_log(&MemSource(ahead)).unwrap().details.build();
        assert_eq!(d.get("record_offset").and_then(Value::as_u64), Some(1024));
    }

    /// A device sample of holt/tests/fixtures/d9 (`BKOD9v1`: the device's
    /// size, then its non-zero pieces, as d9.rs writes them), as its first
    /// 256 KiB.
    fn d9_head(f: &[u8]) -> Vec<u8> {
        // autoreviewed: original kept
        let n = |b: &[u8]| {
            let mut le = [0u8; 8];
            le[..b.len()].copy_from_slice(b);
            usize::try_from(u64::from_le_bytes(le)).unwrap()
        };
        let rest = f.strip_prefix(b"BKOD9v1\n").expect("a D9 sample");
        let (count, mut rest) = rest[8..].split_at(4);
        let mut img = vec![0u8; 256 << 10];
        for _ in 0..n(count) {
            let (off, r) = rest.split_at(8);
            let (len, r) = r.split_at(4);
            let (piece, r) = r.split_at(n(len));
            for (x, &b) in img.iter_mut().skip(n(off)).zip(piece) {
                *x = b;
            }
            rest = r;
        }
        assert_eq!(rest, b"");
        img
    }

    /// mkfs.xfs's own: a filesystem made with `-l logdev=`, and that log
    /// device (testvm/audit/rust/d9-samples.sh).
    const REAL_DATA: &[u8] = include_bytes!("../../tests/fixtures/d9/xfs.d9");
    const REAL_LOG: &[u8] = include_bytes!("../../tests/fixtures/d9/xfs-log.d9");

    #[test]
    fn real_external_log_device() {
        // autoreviewed: original kept
        let fs = probe(&MemSource(d9_head(REAL_DATA))).unwrap();
        assert!(fs.uuid.is_some());
        assert_eq!(
            fs.details.build().get("log_internal"),
            Some(&Value::Bool(false))
        );
        assert!(external_log(&MemSource(d9_head(REAL_DATA))).is_none());
        let found = crate::probe::probe_all(&MemSource(d9_head(REAL_LOG)));
        let kinds: Vec<&str> = found.iter().map(|c| c.kind.as_str()).collect();
        assert_eq!(kinds, vec!["xfs_external_log"]);
        let d = found[0].to_json();
        assert_eq!(
            d.get("filesystem_uuid").and_then(Value::as_str),
            fs.uuid.as_deref()
        );
        assert_eq!(d.get("record_offset").and_then(Value::as_u64), Some(0));
    }

    #[test]
    fn rejects() {
        assert!(probe(&MemSource(vec![0u8; 4096])).is_none());
        let mut img = image("");
        img[4..8].copy_from_slice(&3000u32.to_be_bytes());
        assert!(probe(&MemSource(img)).is_none());
        let mut img = image("");
        img[102..104].copy_from_slice(&100u16.to_be_bytes());
        assert!(probe(&MemSource(img)).is_none());
        assert!(probe(&MemSource(b"XFSB".to_vec())).is_none());
    }
}
