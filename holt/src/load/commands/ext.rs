//! ext2, ext3 and ext4: `mke2fs`'s arguments, and what it can't make.

use super::names::{num, s};
use crate::json::Value;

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
    let has = |f: &str| {
        c.get("features")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(f)))
    };
    if !has("resize_inode") {
        return None;
    }
    let (r, bs, n, bpg) = (
        num(c, "reserved_gdt_blocks")?,
        num(c, "block_size")?,
        num(c, "blocks")?,
        num(c, "blocks_per_group")?,
    );
    // mke2fs works it out from its -g, which with bigalloc counts clusters.
    let bpg = bpg / ext_cluster_ratio(c);
    let desc = num(c, "descriptor_size").filter(|&d| d >= 32).unwrap_or(32);
    let gdpb = bs / desc;
    if r == 0 || gdpb == 0 || bpg == 0 {
        return None;
    }
    let d = n.div_ceil(bpg).div_ceil(gdpb);
    d.checked_add(r)?.checked_mul(gdpb)?.checked_mul(bpg)
}

/// Blocks a cluster of the ext content C: its cluster size over its block
/// size with bigalloc (each a power of two, the cluster no smaller), else 1.
/// A bigalloc dump without both is refused by the plan (`ext_bigalloc_problem`).
pub(crate) fn ext_cluster_ratio(c: &Value) -> u64 {
    let bigalloc = c
        .get("features")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("bigalloc")));
    match (num(c, "cluster_size"), num(c, "block_size")) {
        (Some(cs), Some(bs)) if bigalloc && bs > 0 && cs >= bs && cs % bs == 0 => cs / bs,
        _ => 1,
    }
}

/// Why load can't make the bigalloc ext content C again: mke2fs needs its
/// cluster size (-C), and -g in clusters, which the dump gives only as its
/// cluster and block sizes.  None for one it can make, and for no bigalloc.
pub(crate) fn ext_bigalloc_problem(c: &Value) -> Option<String> {
    let bigalloc = c
        .get("features")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("bigalloc")));
    if !bigalloc {
        return None;
    }
    match (num(c, "cluster_size"), num(c, "block_size")) {
        (Some(cs), Some(bs)) if bs > 0 && cs >= bs && cs % bs == 0 => {
            let ratio = cs / bs;
            match num(c, "blocks_per_group") {
                Some(g) if g % ratio != 0 => Some(format!(
                    "its bigalloc ext's {g} blocks a group aren't a whole number of its {cs}-byte clusters"
                )),
                _ => None,
            }
        }
        (cs, bs) => Some(format!(
            "its ext has bigalloc, but the dump gives its cluster size as {} and its block size as {}: mke2fs needs both (-C, and -g in clusters)",
            cs.map_or_else(|| "nothing".to_string(), |x| x.to_string()),
            bs.map_or_else(|| "nothing".to_string(), |x| x.to_string())
        )),
    }
}

/// Why load can't make the ext content C again, and what the user can do:
/// mke2fs doesn't make one of its size with its features (`fit::ext_made`),
/// where resize2fs, which goes further, grew it, or with its inodes
/// (`fit::ext_least`), where --fit made a bigalloc smaller.  None for one it
/// makes.
pub(super) fn ext_size_problem(c: &Value) -> Option<String> {
    use crate::load::fit::{ext_least, ext_made, ext_shrunk};
    let (bs, blocks) = (num(c, "block_size")?, num(c, "blocks")?);
    let least = ext_least(c);
    if blocks < least {
        let mib = least.saturating_mul(bs).div_ceil(1 << 20);
        let least = match mib.div_ceil(1 << 10) {
            gib if gib >= 10 => format!("{gib} GiB"),
            _ => format!("{mib} MiB"),
        };
        return Some(format!(
            "its {} of {} is too small for its {} inodes (a bigalloc keeps them all), so bko-holt load can't make it again: restore to a disk that leaves it {least} or more",
            s(c, "type").unwrap_or_default(),
            crate::report::human(blocks.saturating_mul(bs)),
            num(c, "inodes").unwrap_or_default()
        ));
    }
    let (_, why) = ext_made(c, blocks);
    if why.is_empty() {
        return None;
    }
    let feats: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|f| *f != "resize_inode")
        .collect();
    let mut without = c.clone();
    without.put("features", feats);
    let turn = "turn resize_inode off (tune2fs -O ^resize_inode, then e2fsck -f)";
    let mib = |c: &Value| ext_shrunk(c, blocks).saturating_mul(bs) >> 20;
    let shrink = |mib: u64| {
        let most = match mib >> 10 {
            gib if gib >= 100 => format!("{gib} GiB"),
            _ => format!("{mib} MiB"),
        };
        format!("shrink it to {most} or less (resize2fs)")
    };
    let fix = if ext_made(&without, blocks).1.is_empty() {
        turn.to_string()
    } else {
        match mib(c) {
            // Block groups too small for the reserved blocks, at any size.
            0 => format!("{turn}, and {}", shrink(mib(&without))),
            most => shrink(most),
        }
    };
    let ty = s(c, "type").unwrap_or_default();
    let or = if crate::load::reformat::TYPES.contains(&ty.as_str()) {
        "; or restore it as another type (--reformat MOUNT=xfs)"
    } else {
        ""
    };
    Some(format!(
        "its {ty} of {} is more than mke2fs makes with its features ({why}), though resize2fs can grow one to that, so bko-holt load can't make it again: on the source, unmounted, {fix}, then dump and back up again{or}",
        crate::report::human(blocks.saturating_mul(bs))
    ))
}

/// Whether the ext feature F is one the content C's other features
/// supersede: `uninit_bg` beside `metadata_csum`.  mke2fs and tune2fs clear
/// it then, and e2fsck takes the pair for damage and clears it too
/// (e2fsprogs `PR_0_META_AND_GDT_CSUM_SET`), so no e2fsprogs makes it again:
/// the group descriptors' checksums are `metadata_csum`'s either way.
pub(crate) fn ext_superseded(c: &Value, f: &str) -> bool {
    f == "uninit_bg"
        && c.get("features")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("metadata_csum")))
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
    use crate::probe::ext::{ORPHAN_FULL_FROM, orphan_file_too_big, orphan_most};
    let has = c
        .get("features")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("orphan_file")));
    // No block size: --reformat's, which mke2fs gives its own.
    let bs = num(c, "block_size").unwrap_or(MKE2FS_BLOCK);
    if !has || bs == 0 {
        return None;
    }
    // No size: --reformat's again, or kernelfs.rs's trial image, of fewer
    // blocks than any limit.
    let n = num(c, "blocks").unwrap_or(0);
    let most = orphan_most(bs);
    match num(c, "orphan_file_blocks").filter(|&n| n > 0) {
        Some(own) => Some(own.min(most)),
        None => (n >= ORPHAN_FULL_FROM || orphan_file_too_big(n, bs, ext_cluster_ratio(c)))
            .then_some(most),
    }
}

/// The blocks mke2fs makes by itself on a device of 512 MiB and more
/// (mke2fs.conf's blocksize, in every distribution's).
const MKE2FS_BLOCK: u64 = 4096;

/// The `orphan_file_blocks` of the ext4 that --reformat makes on a device of
/// BYTES, whose size and block size are mke2fs's to choose: what every mke2fs
/// but 1.47.4 makes from `ORPHAN_FULL_FROM` blocks on.  None for a smaller
/// one, where they agree.
pub(crate) fn new_ext_orphan_blocks(bytes: u64) -> Option<u64> {
    use crate::probe::ext::{ORPHAN_FULL_FROM, orphan_most};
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
    use crate::probe::ext::{ORPHAN_BLOCKS_MOST, orphan_file_too_big};
    let made = ext_orphan_blocks(c)?;
    let bs = num(c, "block_size").unwrap_or(MKE2FS_BLOCK);
    let blocks = |n: u64| {
        let size = crate::report::human(n.saturating_mul(bs));
        format!("{n} blocks ({size})")
    };
    let ty = s(c, "type").unwrap_or_default();
    match num(c, "orphan_file_blocks").filter(|&n| n > 0) {
        Some(n) if n == made => None,
        Some(n) => Some(format!(
            "its {ty}'s orphan file (the feature orphan_file) is {}, more than many kernels mount: it is made {}, the most that every kernel mounts (none of your files are in it)",
            blocks(n),
            blocks(made)
        )),
        None if made == ORPHAN_BLOCKS_MOST
            && !orphan_file_too_big(num(c, "blocks").unwrap_or(0), bs, ext_cluster_ratio(c)) =>
        {
            None
        }
        None => Some(format!(
            "the layout doesn't say how big its {ty}'s orphan file (the feature orphan_file) is: it is made {}, the most that every kernel mounts (none of your files are in it)",
            blocks(made)
        )),
    }
}

pub fn mke2fs(dev: &str, c: &Value) -> Vec<String> {
    let ty = s(c, "type").unwrap_or("ext4".into());
    let feats: Vec<String> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str())
        .filter(|f| EXT_SETTABLE.contains(f) && !ext_superseded(c, f))
        .map(str::to_string)
        .collect();
    let mut a = vec![
        "mke2fs".to_string(),
        "-F".into(),
        "-q".into(),
        "-t".into(),
        ty,
        "-O".into(),
        format!("none,{}", feats.join(",")),
    ];
    if let Some(u) = s(c, "uuid") {
        a.extend(["-U".into(), u]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    if let Some(b) = num(c, "block_size") {
        a.extend(["-b".into(), b.to_string()]);
    }
    if let Some(i) = num(c, "inode_size") {
        a.extend(["-I".into(), i.to_string()]);
    }
    if let Some(n) = num(c, "inodes") {
        a.extend(["-N".into(), n.to_string()]);
    }
    // bigalloc: the cluster size, and -g in clusters a group, not blocks
    // (layload.md, "Feature sets"); mke2fs refuses the blocks' count.
    let ratio = ext_cluster_ratio(c);
    if feats.iter().any(|f| f == "bigalloc") {
        if let Some(cs) = num(c, "cluster_size") {
            a.extend(["-C".into(), cs.to_string()]);
        }
    }
    if let Some(g) = num(c, "blocks_per_group") {
        a.extend(["-g".into(), (g / ratio).to_string()]);
    }
    if let Some(g) = num(c, "flex_bg_size") {
        a.extend(["-G".into(), g.to_string()]);
    }
    // The errors behaviour the source's superblock holds (tune2fs -e; not
    // fstab's errors=, which the restored fstab keeps).  continue is
    // mke2fs's own (ext2fs_initialize's EXT2_ERRORS_DEFAULT), so it goes
    // unsaid; the read-back holds every one to the source's.
    if let Some(e) = ext_errors(c).filter(|e| e != "continue") {
        a.extend(["-e".into(), e]);
    }
    let mut ext = vec![];
    if let Some(h) = s(c, "hash_seed") {
        ext.push(format!("hash_seed={h}"));
    }
    if let Some(x) = num(c, "raid_stride") {
        ext.push(format!("stride={x}"));
    }
    if let Some(x) = num(c, "raid_stripe_width") {
        ext.push(format!("stripe_width={x}"));
    }
    if let Some(x) = num(c, "descriptor_size").filter(|&d| d > 32) {
        ext.push(format!("desc_size={x}"));
    }
    // The reserved GDT blocks (for online growing) as the source's: a
    // filesystem grown since it was made has fewer than mke2fs gives a new
    // one of its size.  mke2fs reserves enough for -E resize=BLOCKS.
    if let Some(r) = resize_for(c) {
        ext.push(format!("resize={r}"));
    }
    if let Some(n) = ext_orphan_blocks(c) {
        ext.push(format!("orphan_file_size={n}"));
    }
    if !ext.is_empty() {
        a.extend(["-E".into(), ext.join(",")]);
    }
    if let (Some(b), Some(n)) = (num(c, "block_size"), num(c, "blocks")) {
        a.push(dev.to_string());
        // In u128: a crafted dump's blocks times block size can't wrap.
        a.push(format!("{}k", u128::from(b) * u128::from(n) / 1024));
    } else {
        a.push(dev.to_string());
    }
    a
}
