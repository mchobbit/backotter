//! The features a new filesystem gets so that an older kernel can still
//! mount it: `load --reformat` takes them from here, and so does `bko-mondo
//! layout` (mondo/, which reads this file by path).  It uses nothing else of
//! the crate.

/// mkfs.xfs's kernel profiles (/`usr/share/xfsprogs/mkfs/lts_X.Y.conf)`: the
/// oldest kernel each is for, and the features it turns on, by the names
/// bko-holt's XFS probe gives them (format reads the new filesystem back
/// and holds it to these: load/readback.rs).  A v5 (crc) superblock always
/// has ftype, lazysbcount, attr2 and projid32bit.  exchange, parent and
/// metadir are in none of them: `commands::mkfs_xfs` names them off.
pub const XFS_PROFILES: [((u32, u32), &[&str]); 7] = [
    (
        (4, 19),
        &[
            "lazysbcount",
            "attr2",
            "projid32bit",
            "crc",
            "finobt",
            "ftype",
            "sparse",
        ],
    ),
    (
        (5, 4),
        &[
            "lazysbcount",
            "attr2",
            "projid32bit",
            "crc",
            "finobt",
            "reflink",
            "ftype",
            "sparse",
        ],
    ),
    (
        (5, 10),
        &[
            "lazysbcount",
            "attr2",
            "projid32bit",
            "crc",
            "finobt",
            "reflink",
            "ftype",
            "sparse",
        ],
    ),
    (
        (5, 15),
        &[
            "lazysbcount",
            "attr2",
            "projid32bit",
            "crc",
            "finobt",
            "reflink",
            "inobtcount",
            "ftype",
            "sparse",
            "bigtime",
        ],
    ),
    (
        (6, 1),
        &[
            "lazysbcount",
            "attr2",
            "projid32bit",
            "crc",
            "finobt",
            "reflink",
            "inobtcount",
            "ftype",
            "sparse",
            "bigtime",
        ],
    ),
    (
        (6, 6),
        &[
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
            "nrext64",
        ],
    ),
    (
        (6, 12),
        &[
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
            "nrext64",
        ],
    ),
];

/// ext4's features as e2fsprogs 1.43 to 1.46 make them by default.
pub const EXT4_BASE: [&str; 14] = [
    "has_journal",
    "ext_attr",
    "resize_inode",
    "dir_index",
    "filetype",
    "extent",
    "64bit",
    "flex_bg",
    "sparse_super",
    "large_file",
    "huge_file",
    "dir_nlink",
    "extra_isize",
    "metadata_csum",
];

/// "6.18.60-1-lts" -> (6, 18).
pub fn kernel_version(v: &str) -> Option<(u32, u32)> {
    let mut it = v.split(|c: char| !c.is_ascii_digit());
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}
