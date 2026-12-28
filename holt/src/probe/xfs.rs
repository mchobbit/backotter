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
    use super::sample::{image, log_record, made};
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::{Value, parse};
    use crate::probe::{content_json, probe_all};

    const MADE: u64 = 1_765_000_000;
    /// Where `made` has the root inode.
    const ROOT: usize = 16 * 4096;

    /// IMG with BYTES written at AT.
    fn with(mut img: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
        img[at..][..bytes.len()].copy_from_slice(bytes);
        img
    }

    /// What `probe` reports of IMG, which is an XFS.
    fn xfs(img: Vec<u8>) -> Value {
        probe(&MemSource(img)).expect("an XFS").to_json()
    }

    /// What `external_log` reports of IMG, if anything.
    fn log(img: Vec<u8>) -> Option<Value> {
        external_log(&MemSource(img)).map(|c| c.to_json())
    }

    fn log_offset(img: Vec<u8>) -> Option<u64> {
        log(img)?.get_u64("record_offset")
    }

    fn kinds(found: &[Content]) -> Vec<&str> {
        found.iter().map(|c| c.kind.as_str()).collect()
    }

    #[test]
    fn as_mkfs_makes_it() {
        // autorewritten
        let want = r#"{
            "type": "xfs", "usage": "filesystem",
            "uuid": "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf",
            "label": "data", "version": "5",
            "format_version": 5,
            "block_size": 4096, "blocks": 262144, "size_bytes": 1073741824,
            "sector_size": 512, "inode_size": 512,
            "ag_count": 4, "ag_blocks": 65536,
            "log_internal": true, "log_blocks": 16384,
            "log_sector_size": 512, "log_stripe_unit": 0,
            "stripe_unit": 0, "stripe_width": 0,
            "dir_block_size": 4096, "imax_pct": 25,
            "realtime_blocks": 0, "realtime_extent_size": 0,
            "inodes": 0, "free_inodes": 0, "free_blocks": 0,
            "version_flags": ["nlink", "align", "logv2", "extflg", "dirv2", "morebits"],
            "features": ["lazysbcount", "attr2", "projid32bit", "crc", "finobt", "rmapbt",
                "reflink", "inobtcount", "ftype", "sparse", "bigtime", "nrext64"],
            "log_incompat_features": []
        }"#;
        assert_eq!(xfs(image("data")), parse(want).unwrap());
    }

    /// No two fields alike, so that none can be read in another's place.
    #[test]
    fn every_field_from_its_own_place() {
        // autorewritten
        let mut img = made("twelve bytes", MADE, 9);
        for (at, value) in [
            (8, 1001),
            (16, 1002),
            (48, 0),
            (128, 1003),
            (136, 1004),
            (144, 1005),
        ] {
            img = with(img, at, &u64::to_be_bytes(value));
        }
        for (at, value) in [
            (80, 2001),
            (84, 2002),
            (88, 2003),
            (96, 2004),
            (184, 2005),
            (188, 2006),
            (196, 2007),
            (200, 0x8),
            (212, 0x1),
            (216, 0x4),
            (220, 0x1),
        ] {
            img = with(img, at, &u32::to_be_bytes(value));
        }
        for (at, value) in [
            (100, 0x0015),
            (102, 1024),
            (104, 256),
            (176, 0xabcd),
            (194, 2048),
        ] {
            img = with(img, at, &u16::to_be_bytes(value));
        }
        // What comes right after the label isn't its thirteenth byte.
        for (at, value) in [(120, b'!'), (127, 33), (192, 2), (193, 5)] {
            img = with(img, at, &[value]);
        }
        img = with(img, 248, &[0x77; 16]);
        let want = r#"{
            "type": "xfs", "usage": "filesystem",
            "uuid": "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf",
            "label": "twelve bytes", "version": "5",
            "format_version": 5,
            "block_size": 4096, "blocks": 1001, "size_bytes": 4100096,
            "sector_size": 1024, "inode_size": 256,
            "ag_count": 2003, "ag_blocks": 2002,
            "log_internal": false, "log_blocks": 2004,
            "log_sector_size": 2048, "log_stripe_unit": 2007,
            "stripe_unit": 2005, "stripe_width": 2006,
            "dir_block_size": 16384, "imax_pct": 33,
            "realtime_blocks": 1002, "realtime_extent_size": 2001,
            "inodes": 1003, "free_inodes": 1004, "free_blocks": 1005,
            "version_flags": ["attr"],
            "features": ["attr2", "finobt", "meta_uuid"],
            "log_incompat_features": ["xattrs"],
            "mkfs_time": 1765000000,
            "meta_uuid": "77777777-7777-7777-7777-777777777777",
            "quota_flags": "0xabcd"
        }"#;
        assert_eq!(xfs(img), parse(want).unwrap());
    }

    /// Every bit that has a name, and one of each word that has none.
    #[test]
    fn feature_names() {
        // autorewritten
        let mut img = with(image(""), 100, &0xfff5_u16.to_be_bytes());
        for (at, word) in [
            (200, 0x8000_039a),
            (212, 0x8000_000f),
            (216, 0x8000_81ff),
            (220, 0x8000_0001),
        ] {
            img = with(img, at, &u32::to_be_bytes(word));
        }
        let v = xfs(img);
        let version_flags = [
            "attr", "nlink", "quota", "align", "dalign", "shared", "logv2", "sector", "extflg",
            "dirv2", "asciici", "morebits",
        ];
        // incompat's own ftype and parent aren't named again.
        let features = [
            "lazysbcount",
            "attr2",
            "parent",
            "projid32bit",
            "crc",
            "ftype",
            "features2_bit31",
            "finobt",
            "rmapbt",
            "reflink",
            "inobtcount",
            "ro_compat_bit31",
            "sparse",
            "meta_uuid",
            "bigtime",
            "needsrepair",
            "nrext64",
            "exchange",
            "metadir",
            "incompat_bit15",
            "incompat_bit31",
        ];
        let log_features = ["xattrs", "log_incompat_bit31"];
        assert_eq!(v.get("version_flags"), Some(&version_flags.to_vec().into()));
        assert_eq!(v.get("features"), Some(&features.to_vec().into()));
        assert_eq!(
            v.get("log_incompat_features"),
            Some(&log_features.to_vec().into())
        );

        // incompat's ftype and parent, when features2 doesn't have them.
        let img = with(image(""), 200, &[0; 4]);
        let img = with(img, 212, &[0; 4]);
        let v = xfs(with(img, 216, &0x81_u32.to_be_bytes()));
        assert_eq!(v.get("features"), Some(&vec!["ftype", "parent"].into()));
    }

    /// Only v5 has the feature words after features2, a `meta_uuid`, and
    /// inodes that know when they were created.
    #[test]
    fn other_versions_have_no_v5_fields() {
        // autorewritten
        for format in [0, 4, 6, 13, 15] {
            let mut img = with(made("", MADE, 9), 100, &[0xb4, 0xa0 | format]);
            for (at, word) in [(200, 0x8), (212, 0xf), (216, 0x7), (220, 0x1)] {
                img = with(img, at, &u32::to_be_bytes(word));
            }
            let v = xfs(img);
            assert_eq!(v.get_str("version"), Some(&*format.to_string()));
            assert_eq!(v.get_u64("format_version"), Some(format.into()));
            assert_eq!(v.get("label"), Some(&Value::Null));
            assert_eq!(v.get("features"), Some(&vec!["attr2"].into()), "{format}");
            assert_eq!(v.get("log_incompat_features"), Some(&Value::Arr(vec![])));
            assert!(v.get("meta_uuid").is_none(), "{format}");
            assert!(v.get("mkfs_time").is_none(), "{format}");
        }
    }

    #[test]
    fn quota_flags_only_when_set() {
        for (flags, want) in [(0, None), (1, Some("0x0001")), (5, Some("0x0005"))] {
            let v = xfs(with(image(""), 176, &u16::to_be_bytes(flags)));
            assert_eq!(v.get_str("quota_flags"), want);
        }
    }

    /// A damaged shift can't take the size out of its 64 bits.
    #[test]
    fn directory_block_size() {
        // autorewritten
        for (shift, want) in [
            (0, 4096),
            (4, 65536),
            (16, 4096 << 16),
            (17, 4096 << 16),
            (255, 4096 << 16),
        ] {
            let v = xfs(with(image(""), 192, &[shift]));
            assert_eq!(v.get_u64("dir_block_size"), Some(want), "{shift}");
        }
    }

    #[test]
    fn what_is_an_xfs() {
        // autorewritten
        let is_xfs = |img: Vec<u8>| probe(&MemSource(img)).is_some();
        for (size, want) in [
            (0, false),
            (256, false),
            (512, true),
            (3000, false),
            (65536, true),
            (131_072, false),
        ] {
            let img = with(image(""), 4, &u32::to_be_bytes(size));
            assert_eq!(is_xfs(img), want, "blocks of {size}");
        }
        for (size, want) in [
            (100, false),
            (511, false),
            (512, true),
            (32768, true),
            (32769, false),
        ] {
            let img = with(image(""), 102, &u16::to_be_bytes(size));
            assert_eq!(is_xfs(img), want, "sectors of {size}");
        }
        for (len, want) in [(4, false), (511, false), (512, true)] {
            assert_eq!(is_xfs(image("")[..len].to_vec()), want, "{len} bytes");
        }
        assert!(!is_xfs(with(image(""), 3, b"X")));
        assert!(!is_xfs(vec![0; 4096]));
    }

    fn mkfs_time(img: Vec<u8>) -> Option<u64> {
        xfs(img).get_u64("mkfs_time")
    }

    /// The root inode's creation time, with bigtime and without it.
    #[test]
    fn made_when_its_root_inode_was() {
        // autorewritten
        const BIGTIME: u64 = 8;
        let time = |flags: u64, time: u64| {
            let img = with(made("data", MADE, 9), ROOT + 120, &flags.to_be_bytes());
            mkfs_time(with(img, ROOT + 144, &time.to_be_bytes()))
        };
        assert_eq!(mkfs_time(made("data", MADE, 9)), Some(MADE));

        // Nanoseconds since 2^31 seconds before 1970, cut to the second.
        let second = 1_000_000_000;
        let year_1970 = (1 << 31) * second;
        let nanos = year_1970 + MADE * second;
        assert_eq!(time(BIGTIME, nanos + 999_999_999), Some(MADE));
        assert_eq!(time(BIGTIME | 0x11, nanos), Some(MADE));
        assert_eq!(time(BIGTIME, year_1970 + second), Some(1));
        assert_eq!(time(BIGTIME, year_1970), None);
        assert_eq!(time(BIGTIME, year_1970 - 1), None);

        // Seconds, then nanoseconds; a time before 1970 isn't told apart.
        assert_eq!(time(0, (MADE << 32) | 7), Some(MADE));
        assert_eq!(time(0x17, (MADE << 32) | 7), Some(MADE));
        assert_eq!(time(0, 999_999_999), None);
        assert_eq!(time(0, u64::from(u32::MAX) << 32), Some(u32::MAX.into()));
    }

    /// In a later group, and further on in its block, up to the block's end.
    #[test]
    fn root_inode_elsewhere() {
        // autorewritten
        // Inode 2^19 + 130: the third of block 16 of group 1.
        let number = ((1_u64 << 19) + 130).to_be_bytes();
        let far = |inode_size: u16, at: usize| {
            let mut img = made("data", MADE, 9);
            img.resize(38 * 4096, 0);
            img.copy_within(ROOT..ROOT + 176, 36 * 4096 + at);
            let img = with(img, 36 * 4096 + at + 152, &number);
            let img = with(img, 56, &number);
            let img = with(img, 84, &20_u32.to_be_bytes());
            mkfs_time(with(img, 104, &inode_size.to_be_bytes()))
        };
        assert_eq!(far(512, 1024), Some(MADE));
        assert_eq!(far(1960, 4096 - 176), Some(MADE));
        assert_eq!(far(1961, 4096 - 174), None);
        assert_eq!(far(512, 512), None);
    }

    #[test]
    fn no_time_without_the_root_inode() {
        // autorewritten
        let img = made("data", MADE, 9);
        for (what, at, byte) in [
            ("no inode's magic", ROOT, 0),
            ("an inode of version 2", ROOT + 4, 2),
            ("an inode of version 4", ROOT + 4, 4),
            ("another inode's number", ROOT + 159, 129),
            ("a root inode past the end", 56, 0xff),
            ("2^255 inodes in a block", 123, 0xff),
            ("2^64 inodes in a block", 123, 64),
            ("2^255 blocks in a group", 124, 0xff),
            ("2^64 blocks in a group", 124, 64),
        ] {
            assert_eq!(mkfs_time(with(img.clone(), at, &[byte])), None, "{what}");
        }
        // The block is missing, or cut short after the inode.
        assert_eq!(mkfs_time(img[..ROOT].to_vec()), None);
        assert_eq!(mkfs_time(img[..ROOT + 512].to_vec()), None);
    }

    #[test]
    fn external_log_device() {
        // autorewritten
        let img = with(log_record(0xa0), 1024 + 4, &77_u32.to_be_bytes());
        let want = r#"{
            "type": "xfs_external_log", "usage": "other",
            "uuid": null, "label": null, "version": null,
            "filesystem_uuid": "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf",
            "record_offset": 1024, "log_version": 2, "cycle": 77
        }"#;
        assert_eq!(log(img), Some(parse(want).unwrap()));
        assert_eq!(log(image("x")), None);
        assert_eq!(log(vec![0; 4096]), None);
    }

    #[test]
    fn what_is_a_log_record() {
        // autorewritten
        for (what, at, value, want) in [
            ("magic", 0, 0xfeed_babf, false),
            ("version", 8, 0, false),
            ("version", 8, 1, true),
            ("version", 8, 3, false),
            ("version", 8, 7, false),
            ("length", 12, 0, true),
            ("length", 12, 256 << 10, true),
            ("length", 12, (256 << 10) + 1, false),
            ("format", 300, 0, false),
            ("format", 300, 3, true),
            ("format", 300, 4, false),
        ] {
            let img = with(log_record(1), 1024 + at, &u32::to_be_bytes(value));
            assert_eq!(log(img).is_some(), want, "{what} {value}");
        }
        let no_uuid = with(log_record(1), 1024 + 304, &[0; 16]);
        assert_eq!(log(no_uuid.clone()), None);
        // What comes right after the UUID isn't part of it.
        assert_eq!(log(with(no_uuid.clone(), 1024 + 320, &[1])), None);
        // One byte of a UUID is enough, be it the first or the last.
        for at in [304, 319] {
            assert!(log(with(no_uuid.clone(), 1024 + at, &[1])).is_some());
        }
    }

    /// The first record in the first 256 KiB counts, if it's there whole.
    #[test]
    fn where_a_log_record_is_looked_for() {
        // autorewritten
        let header = &log_record(1)[1024..1536];
        let blank = vec![0; 512 << 10];
        let end = 256 << 10;
        for (at, want) in [
            (0, Some(0)),
            (512, Some(512)),
            (end - 512, Some(end as u64 - 512)),
            (end, None),
            (256, None),
        ] {
            assert_eq!(log_offset(with(blank.clone(), at, header)), want, "{at}");
        }

        let two = with(log_record(1), 4096, header);
        assert_eq!(log_offset(two.clone()), Some(1024));
        // A bad one is passed over.
        assert_eq!(log_offset(with(two, 1024 + 8, &[0xff])), Some(4096));

        assert_eq!(log_offset(log_record(1)[..1536].to_vec()), Some(1024));
        assert_eq!(log_offset(log_record(1)[..1535].to_vec()), None);
    }

    #[test]
    fn internal_log_is_no_external_log() {
        // autorewritten
        // A one-group XFS (B6-X's): its internal log starts at block 7, 28
        // KiB in, with a record header there that names the filesystem.
        const LOG: usize = 7 * 4096;
        let img = with(image("x"), 48, &7_u64.to_be_bytes());
        let img = with(img, 84, &262_144_u32.to_be_bytes());
        let img = with(img, 88, &1_u32.to_be_bytes());
        let img = with(img, LOG, &log_record(0xa0)[1024..1536]);
        assert_eq!(log(img.clone()), None);
        let found = probe_all(&MemSource(img.clone()));
        assert_eq!(kinds(&found), ["xfs"]);
        assert!(content_json(&found).get("other_signatures").is_none());

        // Nor with the superblock some sectors in (blkid: "maybe with some
        // sectors shift"), as on a disk whose partition starts there.
        let bare = with(img.clone(), 0, &[0; 512]);
        assert_eq!(log(with(bare.clone(), 4 * 512, &img[..512])), None);

        // The record with no superblock before it is an external log's.
        assert_eq!(log_offset(bare), Some(LOG as u64));

        // The scan stops at the superblock, as blkid's does: a record
        // before it is still found.
        let ahead = with(log_record(0xa0), 4096, &image("x")[..512]);
        assert_eq!(log_offset(ahead), Some(1024));
    }

    /// A device sample of holt/tests/fixtures/d9 (`BKOD9v1`: the device's
    /// size, then its non-zero pieces, as d9.rs writes them), as its first
    /// 256 KiB.
    fn d9_head(sample: &[u8]) -> Vec<u8> {
        // autorewritten
        /// Takes a little-endian number of N bytes off the front of REST.
        fn number<const N: usize>(rest: &mut &[u8]) -> usize {
            let (bytes, after) = rest.split_first_chunk::<N>().unwrap();
            *rest = after;
            bytes.iter().rfold(0, |n, &b| (n << 8) | usize::from(b))
        }
        let mut rest = sample.strip_prefix(b"BKOD9v1\n").expect("a D9 sample");
        let mut img = vec![0; 256 << 10];
        let _size = number::<8>(&mut rest);
        for _ in 0..number::<4>(&mut rest) {
            let at = number::<8>(&mut rest);
            let len = number::<4>(&mut rest);
            let (piece, after) = rest.split_at(len);
            for (to, &from) in img.iter_mut().skip(at).zip(piece) {
                *to = from;
            }
            rest = after;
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
        // autorewritten
        let fs = xfs(d9_head(REAL_DATA));
        assert_eq!(fs.get_bool("log_internal"), Some(false));
        assert_eq!(log(d9_head(REAL_DATA)), None);

        let found = probe_all(&MemSource(d9_head(REAL_LOG)));
        assert_eq!(kinds(&found), ["xfs_external_log"]);
        let log = found[0].to_json();
        assert_eq!(log.get_u64("record_offset"), Some(0));
        assert!(fs.get_str("uuid").is_some());
        assert_eq!(log.get_str("filesystem_uuid"), fs.get_str("uuid"));
    }
}
