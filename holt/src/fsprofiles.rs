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

#[cfg(test)]
mod tests {
    use super::*;

    /// Those of ORDER's features that are ON.
    fn in_order(order: &'static str, on: &[&str]) -> Vec<&'static str> {
        let names = order.split_whitespace();
        names.filter(|f| on.contains(f)).collect()
    }

    /// Each profile has all that the one before has, and what its own file in
    /// xfsprogs sets to 1 and the one before's doesn't.
    #[test]
    fn xfs_profiles_only_add() {
        let superblock = "lazysbcount attr2 projid32bit crc finobt rmapbt reflink inobtcount \
                          ftype sparse bigtime nrext64";
        let added: [_; XFS_PROFILES.len()] = [
            ((4, 19), "crc finobt sparse"),
            ((5, 4), "reflink"),
            ((5, 10), ""),
            ((5, 15), "inobtcount bigtime"),
            ((6, 1), ""),
            ((6, 6), "rmapbt nrext64"),
            ((6, 12), ""),
        ];
        // What every v5 superblock has.
        let mut on = vec!["lazysbcount", "attr2", "projid32bit", "ftype"];
        for (profile, (kernel, added)) in XFS_PROFILES.into_iter().zip(added) {
            on.extend(added.split_whitespace());
            assert_eq!(profile, (kernel, &*in_order(superblock, &on)));
        }
    }

    /// `base_features` and ext4's own `features` in e2fsprogs 1.43 to 1.46's
    /// `mke2fs.conf`.
    #[test]
    fn ext4_base_is_mke2fs_confs() {
        let superblock = "has_journal ext_attr resize_inode dir_index orphan_file \
                          filetype extent 64bit flex_bg metadata_csum_seed sparse_super \
                          large_file huge_file dir_nlink extra_isize metadata_csum";
        let base = "sparse_super,large_file,filetype,resize_inode,dir_index,ext_attr";
        let ext4 = "has_journal,extent,huge_file,flex_bg,metadata_csum,64bit,dir_nlink,extra_isize";
        let on: Vec<&str> = base.split(',').chain(ext4.split(',')).collect();
        assert_eq!(EXT4_BASE, *in_order(superblock, &on));
    }

    #[test]
    fn a_version_starts_with_two_numbers() {
        for (text, want) in [
            ("6.18.0-rc1", Some((6, 18))),
            ("5-10", Some((5, 10))),
            ("1:6.1", Some((1, 6))),
            ("0.4294967295", Some((0, u32::MAX))),
            ("4294967295.0a", Some((u32::MAX, 0))),
            // 99 digits. A 0 before a number does not make it octal.
            (&format!("{:099}.010", 6), Some((6, 10))),
            // An Arabic 3 is no digit here.
            ("6.1٣", Some((6, 1))),
            // Its low byte is an ASCII 1.
            ("6.1\u{131}", Some((6, 1))),
            ("6\u{0}1", Some((6, 1))),
            ("6.1\n5.4", Some((6, 1))),
            ("4294967296.0", None),
            ("6.4294967296", None),
            ("6.+1", None),
            ("+6.1", None),
            ("v6.1", None),
            (" 6.1", None),
            ("6", None),
            ("", None),
        ] {
            assert_eq!(kernel_version(text), want, "{text:?}");
        }
    }
}
