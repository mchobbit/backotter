//! The features a new filesystem gets so that an older kernel can still
//! mount it.  `load --reformat` takes them from here, and so does
//! `bko-mondo layout` (mondo/, which reads this file by its path, so it
//! uses nothing else of the crate).

/// mkfs.xfs's kernel profiles (`/usr/share/xfsprogs/mkfs/lts_X.Y.conf`):
/// the oldest kernel each is for, and the features a filesystem made with it
/// has.  Oldest kernel first: who uses the table takes the last profile that
/// the system's oldest kernel is new enough for.
///
/// The features have the names bko-holt's XFS probe gives them, in the
/// superblock's order.  `load` reads the new filesystem back and holds it to
/// them (load/readback.rs), so four are here that the profiles don't name: a
/// v5 superblock (`crc=1`) always has lazysbcount, attr2, projid32bit and
/// ftype.  No profile turns on exchange, parent or metadir:
/// `commands::mkfs_xfs` names them off.
pub const XFS_PROFILES: [((u32, u32), &[&str]); 7] = [
    ((4, 19), XFS_4_19),
    ((5, 4), XFS_5_4),
    ((5, 10), XFS_5_4),
    ((5, 15), XFS_5_15),
    ((6, 1), XFS_5_15),
    ((6, 6), XFS_6_6),
    ((6, 12), XFS_6_6),
];

const XFS_4_19: &[&str] = &[
    "lazysbcount",
    "attr2",
    "projid32bit",
    "crc",
    "finobt",
    "ftype",
    "sparse",
];

/// 4.19's, and reflink.
const XFS_5_4: &[&str] = &[
    "lazysbcount",
    "attr2",
    "projid32bit",
    "crc",
    "finobt",
    "reflink",
    "ftype",
    "sparse",
];

/// 5.4's, and inobtcount and bigtime.
const XFS_5_15: &[&str] = &[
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
];

/// 5.15's, and rmapbt and nrext64.
const XFS_6_6: &[&str] = &[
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
];

/// ext4's features as e2fsprogs 1.43 to 1.46 make them by default, in the
/// superblock's order.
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

/// The two numbers a version starts with: "6.18.60-1-lts" -> (6, 18).  Any
/// one character that is no digit may stand between them ("5-10" is a version
/// too).  None if either is missing or doesn't fit.
pub fn kernel_version(v: &str) -> Option<(u32, u32)> {
    let mut it = v.split(|c: char| !c.is_ascii_digit());
    Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
}
