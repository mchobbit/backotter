//! XFS: `mkfs.xfs`'s arguments, and the sizes it refuses or changes.

use super::names::{num, s};
use crate::json::Value;

/// mkfs.xfs's minimums for a new filesystem (xfsprogs 5.19 and newer):
/// its size, and its log's.
pub const XFS_FS_MIN: u64 = 300 << 20;

pub const XFS_LOG_MIN: u64 = 64 << 20;

/// What a mkfs.xfs under those runs behind: fstests' variables, which
/// mkfs.xfs reads as "a test filesystem" and so allows both, and one
/// allocation group too.
pub const XFS_TEST_ENV: [&str; 4] = ["env", "TEST_DIR=1", "TEST_DEV=1", "QA_CHECK_FS=xfs"];

/// The words before mkfs.xfs for the XFS C: fstests' variables
/// (`XFS_TEST_ENV`) when it is smaller than mkfs.xfs makes (300 MiB, without
/// a last group that mkfs.xfs leaves out before it looks: `xfs_made`), has a
/// log under 64 MiB, internal or on a device of its own, or is one
/// allocation group (`xfs_one_group`), which mkfs.xfs refuses ("Filesystem
/// must be larger than 300MB.", "Log size must be at least 64MB.",
/// "Filesystem must have at least 2 superblocks for redundancy!", wherever
/// its log is; 6.13.0) since xfsprogs 5.19: such a
/// one is made as xfsprogs' own tests and Tiny Hat's persist make theirs
/// (docs/design/tinyhat.md, "What TH1 found"), with fstests' variables set,
/// which lift those three refusals and nothing else.  Only then: every
/// other XFS's command is as before.  (mkfs.xfs takes the size of a log on
/// its own device from that device, which may be 64 MiB or more where the
/// source's log is less: the variables change nothing then.)
fn xfs_test_env(c: &Value) -> Vec<String> {
    // autorewritten
    let block_size = num(c, "block_size");
    let bytes = |k: &str| num(c, k).zip(block_size).map(|(n, b)| n * b);
    let is_log_small = bytes("log_blocks").is_some_and(|l| l < XFS_LOG_MIN);
    let made = xfs_made(c).zip(block_size).map(|(m, b)| m.blocks * b);
    let is_small = |size: Option<u64>| size.is_some_and(|d| d < XFS_FS_MIN);
    if is_log_small || is_small(made.or(bytes("blocks"))) || xfs_one_group(c) {
        XFS_TEST_ENV.map(str::to_string).to_vec()
    } else {
        vec![]
    }
}

/// Whether the XFS content C has ASCII case-insensitive names (its
/// `version_flags`' asciici).
pub(crate) fn xfs_ascii_ci(c: &Value) -> bool {
    let flags = c.arr_at(&["version_flags"]);
    flags.iter().any(|x| x.as_str() == Some("asciici"))
}

/// Whether `mkfs_xfs` gives mkfs.xfs one allocation group for the XFS C: a
/// data size no bigger than its group, or agcount=1.
fn xfs_one_group(c: &Value) -> bool {
    match (num(c, "blocks"), num(c, "ag_blocks"), num(c, "block_size")) {
        (Some(n), Some(ag), Some(_)) if n > 0 && ag > 0 => n <= ag,
        _ => num(c, "ag_count") == Some(1),
    }
}

/// xfsprogs' `XFS_AG_MAX_BYTES`, 1 TiB: the most an allocation group may
/// be.  The kernel's superblock check refuses a bigger one
/// (`xfs_validate_sb_common`, "SB sanity check failed"), and mkfs.xfs makes
/// none even that big: its largest agsize is (2^40 - 1) >> the block
/// size's log ("agsize (268435456 blocks) too big, maximum is 268435455
/// blocks" at 4 KiB; 6.13.0 and 6.18.0).
pub(crate) const XFS_AG_MAX_BYTES: u64 = 1 << 40;

/// The XFS C's one allocation group where the dump gives it as bigger than
/// the whole filesystem (`ag_count` 1, `ag_blocks` past `blocks`): that
/// group's blocks, the filesystem's, and the block size.  The kernel's
/// superblock check takes it (`xfs_validate_sb_common`: the last group may be
/// short, and the only one is the last), but no tool makes it: mkfs.xfs
/// refuses a group bigger than its filesystem ("agsize too big"), and
/// Linux's growfs won't shrink an XFS to fewer than two groups.  A
/// superblock whose dblocks was written smaller by hand (`xfs_db -x`, `sb
/// 0`, `write dblocks`) has it.  `mkfs_xfs` makes that group the
/// filesystem's size, which mkfs.xfs takes: the one way the restored XFS
/// differs from the source; the format stage says so in a note.  More
/// groups than one, or none named, and it's refused (sizes.rs
/// `xfs_counts`), as is one group that can't be made that size.  So is a
/// group past 1 TiB (`XFS_AG_MAX_BYTES`): that is a damaged superblock,
/// which no kernel mounts, not a shrunk XFS.  A group within it leaves the
/// filesystem, smaller still, an agsize mkfs.xfs takes.
pub(crate) fn xfs_group_past_fs(c: &Value) -> Option<(u64, u64, u64)> {
    let blocks = num(c, "blocks")?;
    let ag = num(c, "ag_blocks")?;
    let block_size = num(c, "block_size")?;
    let is_sane = u128::from(ag) * u128::from(block_size) <= u128::from(XFS_AG_MAX_BYTES);
    let is_past = num(c, "ag_count") == Some(1) && blocks > 0 && ag > blocks;
    (is_past && is_sane).then_some((ag, blocks, block_size))
}

/// The data section mkfs.xfs makes for an XFS from `mkfs_xfs`'s size= and
/// agsize= (`xfs_made`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct XfsMade {
    /// Its allocation groups: all of `ag` blocks but the last, which may
    /// be short.
    pub groups: u64,
    /// Its blocks: the dump's, less a last group mkfs.xfs leaves out.
    pub blocks: u64,
    /// Its group size, the superblock's agblocks.
    pub ag: u64,
}

/// What mkfs.xfs makes of the XFS C from `mkfs_xfs`'s size= and agsize=,
/// where the dump gives its blocks, group size and block size.  One group
/// bigger than the filesystem is made its size (`xfs_group_past_fs`).  A
/// last group under 16 MiB (fit.rs `XFS_AG_MIN_BYTES`) mkfs.xfs leaves out,
/// with its blocks (`xfs_mkfs.c`, `align_ag_geometry`: "If the last AG is too
/// small, reduce the filesystem size and drop the blocks"): 2058 MiB in
/// 1 GiB groups is two groups, 2048 MiB, and 1034 MiB in 1 GiB groups one,
/// 1024 MiB (6.13.0 and 6.18.0).  `xfs_growfs` leaves such a group (it keeps
/// a last one of 64 blocks or more), so an XFS grown or shrunk in place may
/// end in one; the format stage says it is left out, or refuses the XFS
/// (`xfs_one_group_left`).  None where the dump doesn't give those, or
/// gives a group bigger than the filesystem that isn't made its size, which
/// mkfs.xfs refuses and sizes.rs too.
pub(crate) fn xfs_made(c: &Value) -> Option<XfsMade> {
    // autoreviewed: original kept
    let (n, b) = (num(c, "blocks")?, num(c, "block_size")?);
    let ag = if xfs_group_past_fs(c).is_some() {
        n
    } else {
        num(c, "ag_blocks")?
    };
    if n == 0 || ag == 0 || b == 0 || ag > n {
        return None;
    }
    let rem = n % ag;
    let left_out = rem != 0 && rem < crate::load::fit::XFS_AG_MIN_BYTES / b;
    Some(XfsMade {
        groups: n.div_ceil(ag) - u64::from(left_out),
        blocks: if left_out { n - rem } else { n },
        ag,
    })
}

/// The XFS C as mkfs.xfs makes it (`xfs_made`), where that is the one
/// group left of a whole one and a last one it leaves out, and `mkfs_xfs`
/// sets no fstests' variables for its size or its log, internal or not
/// (`xfs_test_env`): mkfs.xfs then refuses the one group ("Filesystem must
/// have at least 2 superblocks for redundancy!"; 6.13.0 and 6.18.0) once
/// the disk is wiped, and the format stage refuses the XFS before
/// (`unsupported`, `xfs_short_last_group`), as the dump warns (report.rs
/// `warn_unbuildable`).  Making it one group behind the variables, or the
/// source's two (mkfs.xfs of the whole group, then `xfs_growfs` to the
/// source's size), would change what a restore writes; neither is done.
/// With the variables set for its size or log, mkfs.xfs makes the one
/// group: the format stage says so in a note.  --fit-largest makes its own
/// (fit.rs).
pub(crate) fn xfs_one_group_left(c: &Value) -> Option<XfsMade> {
    let m = xfs_made(c)?;
    (m.groups == 1 && m.blocks < num(c, "blocks")? && xfs_test_env(c).is_empty()).then_some(m)
}

/// The XFS C's features, as its superblock names them.
struct Features<'a>(Vec<&'a str>);

impl<'a> Features<'a> {
    fn of(c: &'a Value) -> Self {
        let all = c.arr_at(&["features"]).iter();
        Self(all.filter_map(Value::as_str).collect())
    }

    fn has(&self, name: &str) -> bool {
        self.0.contains(&name)
    }

    /// `NAME=1`, or 0, as mkfs.xfs takes it.
    fn option(&self, name: &str) -> String {
        format!("{name}={}", u8::from(self.has(name)))
    }
}

/// Where mkfs.xfs puts an XFS's internal log, and how big it may be there
/// (`xfs_log_room`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct XfsLogRoom {
    /// The data section the log is in (`xfs_made`).
    pub made: XfsMade,
    /// The group mkfs.xfs puts it in: agcount/2.
    pub group: u64,
    /// That group's blocks.
    pub group_blocks: u64,
    /// The most blocks the log may be: one more, and mkfs.xfs refuses it
    /// ("internal log size N too large, must be less than ROOM").
    pub room: u64,
    /// The most there are in the group past its headers: one more, and
    /// mkfs.xfs fails as it writes the group, after the wipe ("Metadata
    /// corruption detected ... `xfs_agf`").  Less than `room` only in the
    /// short last group of two.
    pub fits: u64,
}

/// Where mkfs.xfs puts the internal log of the XFS C as `mkfs_xfs` makes it
/// (`xfs_made`), and the most it may be there: group agcount/2
/// (`xfs_mkfs.c`, `calculate_log_size`), whose blocks, less
///
/// - its headers and reserves (`libxfs_alloc_ag_max_usable`: four sectors,
///   the four blocks of the free list's reserve, three btree roots, and a
///   root more for each of finobt, rmapbt and reflink) and a block more;
/// - in group 0 (an XFS of one group), room for the root directory's inode
///   chunk too, four times its 64 inodes or twice the stripe unit,
///   whichever is more (`adjust_ag0_internal_logblocks`, xfsprogs 5.19 and
///   newer): a log of 4053 blocks is the most a group of 4096 blocks of
///   4 KiB takes with crc, finobt, reflink and 512-byte inodes, 3573 with
///   a 1 MiB stripe unit;
///
/// and no more than that group holds past its own headers
/// (`libxfs_prealloc_blocks`: three sectors, then a block each for the
/// btree roots: free space by block and by size, inodes, and those of
/// finobt, rmapbt and reflink), which only the short last group of two
/// may make less.  Found exact on mkfs.xfs 6.13.0 and 6.18.0, by dry runs
/// (-N) and real ones: blocks of 1 to 64 KiB, sectors of 512 and 4096
/// bytes, inodes of 256 to 2048, v4 and v5, each of those btrees on and
/// off, one to four groups.  It leaves out that mkfs.xfs makes the log a
/// whole number of log stripe units, and starts it on one.  The sector
/// and inode sizes mkfs.xfs picks itself where the dump doesn't give them
/// are taken as 512 and its default (512 with crc, else 256), so the room
/// is never less than mkfs.xfs's.  None where `xfs_made` is, or mkfs.xfs
/// would round the group to a whole number of stripe units, so that the
/// group isn't the one it makes.
pub(crate) fn xfs_log_room(c: &Value) -> Option<XfsLogRoom> {
    // autorewritten
    let made = xfs_made(c)?;
    let block_size = num(c, "block_size")?;
    let features = Features::of(c);
    let stripe = data_stripe(c).map_or(0, |(unit, _)| unit);
    if stripe > 0 && made.ag % stripe != 0 {
        return None;
    }
    let sector = num(c, "sector_size").filter(|&n| n > 0).unwrap_or(512);
    let own_inode = if features.has("crc") { 512 } else { 256 };
    let inode = num(c, "inode_size").filter(|&n| n > 0).unwrap_or(own_inode);
    let roots: u64 = ["finobt", "rmapbt", "reflink"]
        .map(|f| u64::from(features.has(f)))
        .iter()
        .sum();
    let group = made.groups / 2;
    // Saturating: a crafted dump's sizes are up to 64 PiB each (layout.rs
    // `impossible_numbers`).
    let root_chunk = if group == 0 {
        (inode.saturating_mul(64) / block_size)
            .saturating_mul(4)
            .max(stripe.saturating_mul(2))
    } else {
        0
    };
    let kept = sector
        .saturating_mul(4)
        .div_ceil(block_size)
        .saturating_add(4 + 3 + roots + 1)
        .saturating_add(root_chunk);
    let is_last = group + 1 == made.groups;
    let group_blocks = if is_last {
        made.blocks - group * made.ag
    } else {
        made.ag
    };
    let headers = (sector.saturating_mul(3) / block_size).saturating_add(4 + roots);
    Some(XfsLogRoom {
        made,
        group,
        group_blocks,
        room: made.ag.saturating_sub(kept),
        fits: group_blocks.saturating_sub(headers),
    })
}

/// The data stripe unit and width that `mkfs_xfs` names for the XFS C (-d
/// sunit=, swidth=), in blocks; None where it names none.
fn data_stripe(c: &Value) -> Option<(u64, u64)> {
    num(c, "stripe_unit")
        .zip(num(c, "stripe_width"))
        .filter(|&(unit, _)| unit > 0)
}

/// mkfs.xfs of the XFS C on DEV, its log on LOGDEV or internal: the source's
/// features, sizes and names.
pub fn mkfs_xfs(dev: &str, c: &Value, logdev: Option<&str>) -> Vec<String> {
    // autorewritten
    let features = Features::of(c);
    let mut a = xfs_test_env(c);
    a.extend(["mkfs.xfs".into(), "-f".into()]);
    let size = |k: &str| num(c, k).map(|n| format!("size={n}"));
    let data = data_options(c);
    for (flag, value) in [
        ("-m", Some(metadata_options(c, &features))),
        ("-i", Some(inode_options(c, &features))),
        ("-n", Some(naming_options(c, &features))),
        ("-b", size("block_size")),
        ("-s", size("sector_size")),
        ("-d", Some(data).filter(|d| !d.is_empty())),
        ("-l", Some(log_options(c, &features, logdev))),
        ("-L", s(c, "label")),
    ] {
        a.extend(value.into_iter().flat_map(|v| [flag.to_string(), v]));
    }
    a.push(dev.to_string());
    a
}

/// mkfs.xfs's -m.  metadir is named off too, as exchange (-i) and parent
/// (-n): xfsprogs 6.18's defaults turn exchange and parent on (by the running
/// kernel), and an older distro's kernel or GRUB may not know them.  Every
/// rescuer's mkfs.xfs takes all three, off or on: the Debian 13 one's 6.13.0
/// and the Linux image's 6.18.0 (both tried, 2026-11-14).  An xfsprogs older
/// than 6.13 would refuse metadir, and one older than 6.10 the other two.
fn metadata_options(c: &Value, features: &Features<'_>) -> String {
    // autorewritten
    let on_disk = [
        "crc",
        "finobt",
        "rmapbt",
        "reflink",
        "inobtcount",
        "bigtime",
    ];
    let mut m = on_disk.map(|f| features.option(f)).to_vec();
    m.extend(s(c, "uuid").map(|u| format!("uuid={u}")));
    m.push(features.option("metadir"));
    m.join(",")
}

/// mkfs.xfs's -i.
fn inode_options(c: &Value, features: &Features<'_>) -> String {
    // autorewritten
    let mut i = vec![features.option("sparse"), features.option("nrext64")];
    i.extend(num(c, "inode_size").map(|n| format!("size={n}")));
    i.push(features.option("exchange"));
    // A V4 XFS (no crc) made before projid32bit was mkfs.xfs's default
    // (xfsprogs 3.2.0; RHEL 6's): mkfs.xfs turns it on unasked, and the
    // read-back would stop the format.  A V5 one always has it (mkfs.xfs
    // refuses projid32bit=0 with crc).
    if !features.has("crc") && !features.has("projid32bit") {
        i.push("projid32bit=0".into());
    }
    // The most of the space inodes may take: mkfs.xfs's default depends on
    // the size, which --fit-largest changes.  It's an inode option (-d
    // maxpct is refused).
    i.extend(num(c, "imax_pct").map(|p| format!("maxpct={p}")));
    i.join(",")
}

/// mkfs.xfs's -n.
fn naming_options(c: &Value, features: &Features<'_>) -> String {
    // autorewritten
    let mut n = vec![features.option("ftype")];
    n.extend(num(c, "dir_block_size").map(|size| format!("size={size}")));
    n.push(features.option("parent"));
    // ASCII case-insensitive names (version_flags' asciici, a superblock
    // version bit, not a feature).  Only then, so every other plan is as
    // before.  A kernel built without CONFIG_XFS_SUPPORT_ASCII_CI can't mount
    // it: kernelfs asks first.
    if xfs_ascii_ci(c) {
        n.push("version=ci".into());
    }
    n.join(",")
}

/// mkfs.xfs's -d.
fn data_options(c: &Value) -> String {
    // autorewritten
    let mut d = vec![];
    // The source's data size and AG size where the dump has them: with
    // agcount alone, another mkfs.xfs version picks its own AG size (it
    // rounds to the stripe unit differently) and fills the device, so a
    // filesystem the source's installer made smaller than its LV changes.
    match (num(c, "blocks"), num(c, "ag_blocks"), num(c, "block_size")) {
        (Some(n), Some(ag), Some(b)) if n > 0 && ag > 0 => {
            // One group bigger than the filesystem: the filesystem's size.
            let ag = if xfs_group_past_fs(c).is_some() {
                n
            } else {
                ag
            };
            d.push(format!("size={}", n * b));
            d.push(format!("agsize={}", ag * b));
        }
        _ => d.extend(num(c, "ag_count").map(|n| format!("agcount={n}"))),
    }
    if let Some((unit, width)) = data_stripe(c) {
        let sectors = |blocks: u64| blocks * num(c, "block_size").unwrap_or(4096) / 512;
        d.push(format!("sunit={}", sectors(unit)));
        d.push(format!("swidth={}", sectors(width)));
    }
    d.join(",")
}

/// mkfs.xfs's -l, for a log on LOGDEV, or internal.
fn log_options(c: &Value, features: &Features<'_>, logdev: Option<&str>) -> String {
    // autorewritten
    let is_lazy = u8::from(features.has("lazysbcount"));
    let mut l = vec![format!("lazy-count={is_lazy}")];
    if let Some(dev) = logdev {
        l.push(format!("logdev={dev}"));
    } else if let (Some(n), Some(b)) = (num(c, "log_blocks"), num(c, "block_size")) {
        l.push(format!("size={}", n * b));
    }
    l.extend(num(c, "log_version").map(|v| format!("version={v}")));
    let unit = num(c, "log_stripe_unit").filter(|&n| n > 1);
    l.extend(unit.map(|n| format!("su={n}")));
    l.join(",")
}
