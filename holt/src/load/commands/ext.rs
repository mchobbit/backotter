//! ext2, ext3 and ext4: `mke2fs`'s arguments, and what it can't make.

use super::names::{num, s};
use crate::json::Value;
use crate::probe::ext::{ORPHAN_BLOCKS_MOST, ORPHAN_FULL_FROM, orphan_file_too_big, orphan_most};

/// e2fsprogs feature names mke2fs can set; anything else in a superblock
/// (`needs_recovery`, `orphan_present`, ...) is state, not a choice.
/// `uninit_bg` (`gdt_csum`; e2fsprogs 1.42's default, RHEL 7 and Ubuntu
/// 16.04) is one, though not beside `metadata_csum`, which supersedes it
/// (`ext_superseded`).
pub(crate) const EXT_SETTABLE: [&str; 31] = [
    "has_journal",
    "ext_attr",
    "resize_inode",
    "dir_index",
    "sparse_super2",
    "fast_commit",
    "stable_inodes",
    "orphan_file",
    "filetype",
    "meta_bg",
    "extent",
    "64bit",
    "mmp",
    "flex_bg",
    "ea_inode",
    "metadata_csum_seed",
    "large_dir",
    "inline_data",
    "encrypt",
    "casefold",
    "sparse_super",
    "large_file",
    "huge_file",
    "dir_nlink",
    "extra_isize",
    "quota",
    "bigalloc",
    "metadata_csum",
    "project",
    "verity",
    "uninit_bg",
];

/// Whether the ext content C has FEATURE.
fn has(c: &Value, feature: &str) -> bool {
    features(c).any(|f| f == feature)
}

fn features(c: &Value) -> impl Iterator<Item = &str> {
    c.arr_at(&["features"]).iter().filter_map(Value::as_str)
}

/// The -E resize=BLOCKS that has mke2fs reserve exactly the content's
/// reserved GDT blocks, worked out as mke2fs works them out from it
/// (e2fsprogs misc/mke2fs.c `parse_extended_opts)`: ceil(ceil(BLOCKS / bpg) /
/// per block) descriptor blocks, less the ceil(ceil(blocks / bpg) / per
/// block) the filesystem itself has, both counting groups from block 0, not
/// from the first data block (1 with 1 KiB blocks).  None without
/// `resize_inode`, for 0 reserved (mke2fs takes a resize= that reserves
/// none as no request, and refuses one that isn't past the size), and for
/// figures whose BLOCKS would be past 2^64 (a crafted dump's).
pub(crate) fn resize_for(c: &Value) -> Option<u64> {
    // autorewritten
    if !has(c, "resize_inode") {
        return None;
    }
    let reserved = num(c, "reserved_gdt_blocks")?;
    let block = num(c, "block_size")?;
    let blocks = num(c, "blocks")?;
    // mke2fs works it out from its -g, which with bigalloc counts clusters.
    let per_group = num(c, "blocks_per_group")? / ext_cluster_ratio(c);
    let descriptor = num(c, "descriptor_size").filter(|&d| d >= 32).unwrap_or(32);
    let per_block = block / descriptor;
    if reserved == 0 || per_block == 0 || per_group == 0 {
        return None;
    }
    let own = blocks.div_ceil(per_group).div_ceil(per_block);
    own.checked_add(reserved)?
        .checked_mul(per_block)?
        .checked_mul(per_group)
}

/// Blocks a cluster of the ext content C: its cluster size over its block
/// size with bigalloc (each a power of two, the cluster no smaller), else 1.
/// A bigalloc dump without both is refused by the plan (`ext_bigalloc_problem`).
pub(crate) fn ext_cluster_ratio(c: &Value) -> u64 {
    cluster_ratio(c).filter(|_| has(c, "bigalloc")).unwrap_or(1)
}

/// The cluster size of the ext content C over its block size, where the dump
/// has both and that is a whole number.
fn cluster_ratio(c: &Value) -> Option<u64> {
    let (cluster, block) = (num(c, "cluster_size")?, num(c, "block_size")?);
    (block > 0 && cluster >= block && cluster % block == 0).then(|| cluster / block)
}

/// Why load can't make the bigalloc ext content C again: mke2fs needs its
/// cluster size (-C), and -g in clusters, which the dump gives only as its
/// cluster and block sizes.  None for one it can make, and for no bigalloc.
pub(crate) fn ext_bigalloc_problem(c: &Value) -> Option<String> {
    // autorewritten
    if !has(c, "bigalloc") {
        return None;
    }
    let size = |k: &str| num(c, k).map_or_else(|| "nothing".to_string(), |n| n.to_string());
    let Some(ratio) = cluster_ratio(c) else {
        return Some(format!(
            "its ext has bigalloc, but the dump gives its cluster size as {} and its block size as {}: mke2fs needs both (-C, and -g in clusters)",
            size("cluster_size"),
            size("block_size")
        ));
    };
    let group = num(c, "blocks_per_group").filter(|g| g % ratio != 0)?;
    Some(format!(
        "its bigalloc ext's {group} blocks a group aren't a whole number of its {}-byte clusters",
        size("cluster_size")
    ))
}

/// Why load can't make the ext content C again, and what the user can do:
/// mke2fs doesn't make one of its size with its features (`fit::ext_made`),
/// where resize2fs, which goes further, grew it, or with its inodes
/// (`fit::ext_least`), where --fit made a bigalloc smaller.  None for one it
/// makes.
pub(super) fn ext_size_problem(c: &Value) -> Option<String> {
    // autorewritten
    use crate::load::fit::{ext_least, ext_made};
    let (block, blocks) = (num(c, "block_size")?, num(c, "blocks")?);
    let ty = c.get_str("type").unwrap_or_default();
    let size = crate::report::human(blocks.saturating_mul(block));
    let least = ext_least(c);
    if blocks < least {
        let mib = least.saturating_mul(block).div_ceil(1 << 20);
        let least = match mib.div_ceil(1 << 10) {
            gib if gib >= 10 => format!("{gib} GiB"),
            _ => format!("{mib} MiB"),
        };
        return Some(format!(
            "its {ty} of {size} is too small for its {} inodes (a bigalloc keeps them all), so bko-holt load can't make it again: restore to a disk that leaves it {least} or more",
            num(c, "inodes").unwrap_or_default()
        ));
    }
    let (_, why) = ext_made(c, blocks);
    if why.is_empty() {
        return None;
    }
    let fix = ext_size_fix(c, block, blocks);
    let or = if crate::load::reformat::TYPES.contains(&ty) {
        "; or restore it as another type (--reformat MOUNT=xfs)"
    } else {
        ""
    };
    Some(format!(
        "its {ty} of {size} is more than mke2fs makes with its features ({why}), though resize2fs can grow one to that, so bko-holt load can't make it again: on the source, unmounted, {fix}, then dump and back up again{or}"
    ))
}

/// What to do on the source with the ext content C, of BLOCKS of BLOCK bytes,
/// more than mke2fs makes: turn `resize_inode` off, shrink it, or both.
fn ext_size_fix(c: &Value, block: u64, blocks: u64) -> String {
    // autorewritten
    use crate::load::fit::{ext_made, ext_shrunk};
    let turn = "turn resize_inode off (tune2fs -O ^resize_inode, then e2fsck -f)";
    let mut without = c.clone();
    let others: Vec<&str> = features(c).filter(|f| *f != "resize_inode").collect();
    without.put("features", others);
    if ext_made(&without, blocks).1.is_empty() {
        return turn.to_string();
    }
    let most_mib = |c: &Value| ext_shrunk(c, blocks).saturating_mul(block) >> 20;
    let shrink = |mib: u64| {
        let most = match mib >> 10 {
            gib if gib >= 100 => format!("{gib} GiB"),
            _ => format!("{mib} MiB"),
        };
        format!("shrink it to {most} or less (resize2fs)")
    };
    match most_mib(c) {
        // Block groups too small for the reserved blocks, at any size.
        0 => format!("{turn}, and {}", shrink(most_mib(&without))),
        most => shrink(most),
    }
}

/// Whether the ext feature F is one the content C's other features
/// supersede: `uninit_bg` beside `metadata_csum`.  mke2fs and tune2fs clear
/// it then, and e2fsck takes the pair for damage and clears it too
/// (e2fsprogs `PR_0_META_AND_GDT_CSUM_SET`), so no e2fsprogs makes it again:
/// the group descriptors' checksums are `metadata_csum`'s either way.
pub(crate) fn ext_superseded(c: &Value, f: &str) -> bool {
    f == "uninit_bg" && has(c, "metadata_csum")
}

/// The errors behaviour (`tune2fs -e`, the superblock's `s_errors`) of the
/// ext content C, as mke2fs's -e takes it: one the probe named.
fn ext_errors(c: &Value) -> Option<String> {
    s(c, "errors_behavior").filter(|e| matches!(e.as_str(), "continue" | "remount-ro" | "panic"))
}

/// The blocks load has mke2fs make the ext content C's `orphan_file` of (-E
/// `orphan_file_size=`): the source's own, however few, but no more than every
/// kernel mounts (`ORPHAN_BLOCKS_MOST`, `ORPHAN_BYTES_MOST`).  Like
/// resize2fs, --fit leaves it at that: it goes by neither the blocks nor the
/// block size of C.
///
/// Where the dump doesn't say (an older one, or Mondo's layout), that most,
/// but only where mke2fs's own may be one that the kernel here refuses to
/// mount (`orphan_file_too_big`), or is 2 blocks by a mistake of 1.47.4's,
/// where every other version makes 512 (`ORPHAN_FULL_FROM`).  None anywhere
/// else, and that command is as it always was.  Every mke2fs that has the
/// feature has the option (e2fsprogs 1.47.0 brought both).
pub(crate) fn ext_orphan_blocks(c: &Value) -> Option<u64> {
    // autorewritten
    // No block size: --reformat's, which mke2fs gives its own.
    let block = num(c, "block_size").unwrap_or(MKE2FS_BLOCK);
    if block == 0 || !has(c, "orphan_file") {
        return None;
    }
    let most = orphan_most(block);
    if let Some(own) = num(c, "orphan_file_blocks").filter(|&n| n > 0) {
        return Some(own.min(most));
    }
    // No size: --reformat's again, or kernelfs.rs's trial image, of fewer
    // blocks than any limit.
    let blocks = num(c, "blocks").unwrap_or(0);
    let unsafe_own =
        blocks >= ORPHAN_FULL_FROM || orphan_file_too_big(blocks, block, ext_cluster_ratio(c));
    unsafe_own.then_some(most)
}

/// The blocks mke2fs makes by itself on a device of 512 MiB and more
/// (mke2fs.conf's blocksize, in every distribution's).
const MKE2FS_BLOCK: u64 = 4096;

/// The `orphan_file_blocks` of the ext4 that --reformat makes on a device of
/// BYTES, whose size and block size are mke2fs's to choose: what every mke2fs
/// but 1.47.4 makes from `ORPHAN_FULL_FROM` blocks on.  None for a smaller
/// one, where they agree.
pub(crate) fn new_ext_orphan_blocks(bytes: u64) -> Option<u64> {
    (bytes / MKE2FS_BLOCK >= ORPHAN_FULL_FROM).then(|| orphan_most(MKE2FS_BLOCK))
}

/// The plan's note where `ext_orphan_blocks` is less than the source's ext
/// content C had, or the dump doesn't say what that was and the source's may
/// well have been bigger: mke2fs's own might not mount, or is the 512 blocks
/// of `ORPHAN_FULL_FROM` and more, which with blocks over 16 KiB are past
/// 8 MiB, so fewer are made.  None where it doesn't say and those 512 are
/// made: they are what every mke2fs but 1.47.4 makes of that size, most likely
/// the source's own number, and nothing for the user to look into.
pub(super) fn ext_orphan_note(c: &Value) -> Option<String> {
    // autorewritten
    let made = ext_orphan_blocks(c)?;
    let block = num(c, "block_size").unwrap_or(MKE2FS_BLOCK);
    let size = |n: u64| {
        let bytes = crate::report::human(n.saturating_mul(block));
        format!("{n} blocks ({bytes})")
    };
    let ty = c.get_str("type").unwrap_or_default();
    let Some(own) = num(c, "orphan_file_blocks").filter(|&n| n > 0) else {
        let blocks = num(c, "blocks").unwrap_or(0);
        let usual =
            made == ORPHAN_BLOCKS_MOST && !orphan_file_too_big(blocks, block, ext_cluster_ratio(c));
        return (!usual).then(|| format!(
            "the layout doesn't say how big its {ty}'s orphan file (the feature orphan_file) is: it is made {}, the most that every kernel mounts (none of your files are in it)",
            size(made)
        ));
    };
    (own != made).then(|| format!(
        "its {ty}'s orphan file (the feature orphan_file) is {}, more than many kernels mount: it is made {}, the most that every kernel mounts (none of your files are in it)",
        size(own),
        size(made)
    ))
}

pub fn mke2fs(dev: &str, c: &Value) -> Vec<String> {
    // autorewritten
    let set: Vec<&str> = features(c)
        .filter(|f| EXT_SETTABLE.contains(f) && !ext_superseded(c, f))
        .collect();
    let number = |k: &str| num(c, k).map(|n| n.to_string());
    let bigalloc = set.contains(&"bigalloc");
    let options = [
        ("-t", Some(s(c, "type").unwrap_or("ext4".into()))),
        ("-O", Some(format!("none,{}", set.join(",")))),
        ("-U", s(c, "uuid")),
        ("-L", s(c, "label")),
        ("-b", number("block_size")),
        ("-I", number("inode_size")),
        ("-N", number("inodes")),
        // bigalloc: the cluster size, and -g in clusters a group, not blocks
        // (layload.md, "Feature sets"); mke2fs refuses the blocks' count.
        ("-C", number("cluster_size").filter(|_| bigalloc)),
        (
            "-g",
            num(c, "blocks_per_group").map(|g| (g / ext_cluster_ratio(c)).to_string()),
        ),
        ("-G", number("flex_bg_size")),
        // The errors behaviour the source's superblock holds (tune2fs -e; not
        // fstab's errors=, which the restored fstab keeps).  continue is
        // mke2fs's own (ext2fs_initialize's EXT2_ERRORS_DEFAULT), so it goes
        // unsaid; the read-back holds every one to the source's.
        ("-e", ext_errors(c).filter(|e| e != "continue")),
        ("-E", extended_options(c)),
    ];
    let mut a = vec!["mke2fs".to_string(), "-F".into(), "-q".into()];
    for (flag, value) in options {
        if let Some(value) = value {
            a.extend([flag.to_string(), value]);
        }
    }
    a.push(dev.to_string());
    if let (Some(b), Some(n)) = (num(c, "block_size"), num(c, "blocks")) {
        // In u128: a crafted dump's blocks times block size can't wrap.
        a.push(format!("{}k", u128::from(b) * u128::from(n) / 1024));
    }
    a
}

/// mke2fs's -E for the ext content C, if it needs any.
fn extended_options(c: &Value) -> Option<String> {
    // autorewritten
    let number = |k: &str| num(c, k).map(|n| n.to_string());
    let descriptor = num(c, "descriptor_size").filter(|&d| d > 32);
    let options: Vec<String> = [
        ("hash_seed", s(c, "hash_seed")),
        ("stride", number("raid_stride")),
        ("stripe_width", number("raid_stripe_width")),
        ("desc_size", descriptor.map(|n| n.to_string())),
        // The reserved GDT blocks (for online growing) as the source's: a
        // filesystem grown since it was made has fewer than mke2fs gives a
        // new one of its size.  mke2fs reserves enough for -E resize=BLOCKS.
        ("resize", resize_for(c).map(|n| n.to_string())),
        (
            "orphan_file_size",
            ext_orphan_blocks(c).map(|n| n.to_string()),
        ),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some(format!("{name}={}", value?)))
    .collect();
    (!options.is_empty()).then(|| options.join(","))
}
