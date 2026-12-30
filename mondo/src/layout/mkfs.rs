//! How a btrfs, an F2FS and a NILFS2 are made: Mondo records nothing of it, so each
//! gets what its own mkfs would give it, and all of that is said.
//! docs/design/mondo-layout.md, "btrfs", "F2FS and NILFS2".

use super::btrfs::{self, KIND};
use super::fs::{self, bytes, df, most, sector};
use super::make::{NO_RECORD, Words, Work};
use super::refuse::command_lines;
use super::tables::Mounted;
use super::{Level, Whence};
use crate::report::Refusal;
use std::collections::{BTreeMap, BTreeSet};

/// Whether the system is one of Ubuntu's family: that gives a release newer kernels
/// than its programs.
fn is_ubuntus(work: &Work<'_>) -> bool {
    let os = work.facts.os_release.here();
    let codename = os.and_then(|os| os.get("UBUNTU_CODENAME"));
    work.system.0 == "ubuntu" || codename.is_some_and(|name| !name.is_empty())
}

/// Whether a btrfs mounted with OPTIONS has the free space tree, where they say it.  The
/// last word on it counts.
fn tree_by(options: &str) -> Option<bool> {
    options.rsplit(',').find_map(|option| match option {
        "space_cache=v2" => Some(true),
        "space_cache" | "space_cache=v1" | "nospace_cache" => Some(false),
        _ => None,
    })
}

/// How the free space of the btrfs NAME was kept, `true` for the tree, and what says so:
/// `mount`, which shows what was, else the options of the restored system.
fn space_tree(work: &Work<'_>, name: &str) -> Option<(bool, &'static str)> {
    // autorewritten
    let own = |m: &&Mounted| m.fstype == KIND && work.device(&m.source).as_deref() == Some(name);
    let mounts = work.facts.mounts.here().into_iter().flatten();
    if let Some(tree) = mounts.filter(own).find_map(|m| tree_by(&m.options)) {
        return Some((tree, "the options that `mount` shows"));
    }
    let content = &work.contents[name];
    let lines = work.facts.fstab.here().into_iter().flatten();
    let lines = lines.filter(|l| content.is_at(&l.file));
    let mut asked: Vec<bool> = lines.filter_map(|l| tree_by(&l.options)).collect();
    if content.is_at("/") {
        for (_, line) in command_lines(work.facts) {
            let flags = line.iter().filter(|(key, _)| key == "rootflags");
            asked.extend(flags.filter_map(|(_, options)| tree_by(options.as_ref()?)));
        }
    }
    // With an option for the old way the kernel doesn't mount a btrfs that has the tree;
    // with one for the tree it makes it.  So a single one for the old way decides.
    let tree = asked.iter().all(|tree| *tree);
    (!asked.is_empty()).then_some((tree, "the options that the system mounts it with"))
}

/// What `df` counts on the btrfs NAME, in bytes: all it has, by how often it writes the
/// data.
fn df_total(work: &Work<'_>, name: &str) -> Option<u64> {
    let mut rows = work.facts.df.here()?.iter();
    let own = rows.find(|r| work.device(&r.device).as_deref() == Some(name))?;
    own.total.checked_mul(1024)
}

/// The bytes that the device NAME had, whatever the user says it shall have.
fn device_had(work: &Work<'_>, name: &str) -> Option<u64> {
    // autorewritten
    if !fs::resized(work, name) {
        return Some(bytes(work, name)).filter(|size| *size > 0);
    }
    let device = format!("/dev/{name}");
    let disks = work.facts.fdisk.here()?.iter();
    let mut parts = disks.flat_map(|disk| disk.parts.iter().map(move |part| (disk, part)));
    let (disk, part) = parts.find(|(_, part)| part.device == device)?;
    let sector = u64::from(disk.sector_size.unwrap_or(512));
    part.sectors.checked_mul(sector)
}

/// What `df`'s number says of the btrfs on a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Counted {
    /// Nothing, or that it fills its device.
    Whole,
    /// Its data is there twice.
    Half,
    /// It had less room, the first number of bytes on a device of the second: it was
    /// smaller than its device, or on two of different sizes with everything on both.
    Less(u64, u64),
}

/// What `df` says of the btrfs on NAME.
///
/// # Errors
///
/// It counts more than the device has.
fn counted(work: &Work<'_>, name: &str) -> Result<Counted, Refusal> {
    // autorewritten
    let (Some(total), Some(had)) = (df_total(work, name), device_had(work, name)) else {
        return Ok(Counted::Whole);
    };
    if total > had {
        return Err(btrfs::several(&format!(
            "`df` in Mondo's log counts {} KiB on the one on {}, which has only {} KiB",
            total / 1024,
            work.called(name),
            had / 1024
        )));
    }
    // Less than 1 MiB.
    let rounding = |left: u64| left < 1 << 20;
    Ok(if rounding(had - total) {
        Counted::Whole
    } else if had.checked_sub(total * 2).is_some_and(rounding) {
        Counted::Half
    } else {
        Counted::Less(total, had)
    })
}

/// mkfs.btrfs makes none on less with its data twice too (7.3, run).
const BTRFS_DUP_LEAST: u64 = 229 << 20;
/// What is there twice; `df` counts it once.
const DUP: &str = "dup";
// The usual sizes.  mkfs takes nodes as large as a page at least, and sectors as large as
// one.
const NODE_SIZE: u64 = 16384;
const SECTOR_SIZE: u64 = 4096;
const CHECKSUM: &str = "crc32c";

/// How one btrfs is made, where that isn't the same for all.
struct BtrfsWay {
    features: Vec<&'static str>,
    /// Those that an older kernel can read the file system without.
    compat_ro: Vec<&'static str>,
    data: &'static str,
}

impl BtrfsWay {
    /// What mkfs.btrfs of RELEASE turns on by itself: each release is made for the kernel
    /// of its number, and no record has another one.  But the free space is kept as it was,
    /// in a TREE or not, if something says so, and data that `df` has COUNTED as half are
    /// there twice.
    fn new(release: (u32, u32), ubuntus: bool, tree: Option<bool>, counted: Counted) -> Self {
        // autorewritten
        let space_tree = tree.unwrap_or(release >= (5, 15));
        // It needs the other, and Ubuntu's programs are older than its kernels.
        let group_tree = space_tree && release >= (6, 19) && !ubuntus;
        let on = |all: &[(&'static str, bool)]| {
            let those = all.iter().filter(|(_, on)| *on);
            those.map(|(feature, _)| *feature).collect()
        };
        Self {
            features: on(&[
                ("extended_iref", true),
                ("skinny_metadata", true),
                ("no_holes", release >= (5, 15)),
            ]),
            compat_ro: on(&[
                ("free_space_tree", space_tree),
                ("block_group_tree", group_tree),
            ]),
            data: if counted == Counted::Half {
                DUP
            } else {
                "single"
            },
        }
    }

    /// In words, for the open point: this, and what is the same for all.
    fn text(&self) -> String {
        let features = [&self.features[..], &self.compat_ro].concat().join(" ");
        format!(
            "features {features}, nodes of {NODE_SIZE} bytes, sectors of {SECTOR_SIZE}, checksum \
             {CHECKSUM}, data {}, metadata {DUP}",
            self.data
        )
    }
}

/// What MADE has, the devices and in words how each is made: each way once, after all the
/// devices that are made so.
fn by_way(made: &[(String, String)]) -> String {
    // autorewritten
    let mut ways: Vec<(&str, Vec<&str>)> = Vec::new();
    for (device, way) in made {
        match ways.iter_mut().find(|(known, _)| known == way) {
            Some((_, on)) => on.push(device),
            None => ways.push((way, vec![device])),
        }
    }
    let ways = ways.iter();
    let ways = ways.map(|(way, on)| format!("on {}: {way}", on.join(", ")));
    ways.collect::<Vec<_>>().join("; ")
}

/// Why each btrfs is made as mkfs.btrfs of RELEASE does it.  `TREE_SHOWN_BY` is all that says
/// how free space was kept.
fn why_so(release: (u32, u32), ubuntus: bool, tree_shown_by: BTreeSet<&str>) -> String {
    // autorewritten
    let (major, minor) = release;
    let tree = if tree_shown_by.is_empty() {
        String::new()
    } else {
        let by = Vec::from_iter(tree_shown_by).join(" or ");
        format!(".  How free space is kept is by {by}")
    };
    let older = if ubuntus {
        ".  Ubuntu's btrfs-progs are older than its newer kernels, so what only the newest turn \
         on isn't"
    } else {
        ""
    };
    format!(
        "Mondo doesn't record how a btrfs was made.  These are what mkfs.btrfs gives it by itself \
         in release {major}.{minor}, the number of the oldest installed kernel.  The system's own \
         can be another one, as beside a kernel from backports{tree}{older}"
    )
}

/// How the btrfs on each of NAMES is made.  Returns what `df` counts there.
///
/// # Errors
///
/// `df` shows one that is on several devices, or one is too small for its data twice.
pub(super) fn btrfs(
    work: &mut Work<'_>,
    names: &[String],
) -> Result<BTreeMap<String, Counted>, Refusal> {
    // autorewritten
    let release = fs::oldest(work.facts).unwrap_or((0, 0));
    let ubuntus = is_ubuntus(work);
    let (mut paths, mut made) = (Vec::new(), Vec::new());
    let (mut all_counted, mut tree_shown_by) = (BTreeMap::new(), BTreeSet::new());
    for (i, name) in names.iter().enumerate() {
        let counted = counted(work, name)?;
        let tree = space_tree(work, name);
        let way = BtrfsWay::new(release, ubuntus, tree.map(|(tree, _)| tree), counted);
        let size = btrfs::whole(work, name);
        if way.data == DUP && size < BTRFS_DUP_LEAST {
            let what = format!("{KIND} with its data twice");
            return Err(fs::small(&work.called(name), &what, size, BTRFS_DUP_LEAST));
        }
        let at = format!("{}/content", work.path(name));
        let guessed = [
            "features",
            "compat_ro_features",
            "node_size",
            "sector_size",
            "checksum",
        ];
        paths.extend(guessed.map(|key| format!("{at}/{key}")));
        paths.push(format!("/storage/btrfs/{i}/allocation_profiles"));
        let at = format!("{at}/total_bytes");
        work.marks.value(at, Whence::Derived, "the device's size");
        made.push((work.called(name), way.text()));
        tree_shown_by.extend(tree.map(|(_, by)| by));
        all_counted.insert(name.clone(), counted);
        if let Some(content) = work.contents.get_mut(name) {
            content.features = way.features;
            content.compat_ro = way.compat_ro;
            content.node_size = Some(NODE_SIZE);
            content.sector_size = Some(SECTOR_SIZE);
            content.checksum = Some(CHECKSUM);
            content.data = way.data;
            content.bytes = Some(size);
        }
    }
    let words = Words {
        what: format!("btrfs {}", by_way(&made)),
        why: why_so(release, ubuntus, tree_shown_by),
        risk: "the system doesn't start if its GRUB or its kernel can't read one of them".into(),
        ..Words::default()
    };
    let from = (Whence::Derived, "the oldest installed kernel");
    work.marks.guess("btrfs_features", paths, from, words);
    Ok(all_counted)
}

/// mkfs.f2fs makes none on less (1.16.0, run).
pub(super) const F2FS_LEAST: u64 = 44 << 20;

/// Where the values of an F2FS and a NILFS2 are from.
const DEFAULT: &str = "mkfs's own values";

/// Those of NAMES that are a KIND.
fn mine(work: &Work<'_>, names: &[String], kind: &str) -> Vec<String> {
    let all = names.iter().filter(|n| work.contents[*n].kind == kind);
    all.cloned().collect()
}

/// How an option begins, as `mount` lists and fstab has them, and the features of an F2FS
/// that it needs or shows: from the kernel's source (fs/f2fs/super.c).
const F2FS_OPTIONS: [(&str, &[&str]); 6] = [
    ("compress_", &["compression", "extra_attr"]),
    // With `compression` the kernel lists `compress_algorithm` always, which adds the other.
    ("nocompress_extension", &["compression"]),
    ("prjquota", &["project_quota"]),
    ("prjjquota", &["project_quota"]),
    // Both need this one too.
    ("prj", &["extra_attr"]),
    // Without the two it isn't mounted.
    (
        "inline_xattr_size=",
        &["extra_attr", "flexible_inline_xattr"],
    ),
];

/// The features that the options of the F2FS on NAME ask for, each once and in the order of
/// the alphabet.
fn asked(work: &Work<'_>, name: &str) -> Vec<&'static str> {
    // autorewritten
    let facts = work.facts;
    let mounts = facts.mounts.here().into_iter().flatten();
    let mounts = mounts.filter(|m| work.device(&m.source).as_deref() == Some(name));
    let lines = facts.fstab.here().into_iter().flatten();
    let lines = lines.filter(|l| work.contents[name].is_at(&l.file));
    let all = mounts.map(|m| &m.options).chain(lines.map(|l| &l.options));
    let options: Vec<&str> = all.flat_map(|o| o.split(',')).collect();
    let is_there = |start: &str| options.iter().any(|o| o.starts_with(start));
    let rows = F2FS_OPTIONS.iter().filter(|(start, _)| is_there(start));
    let features: BTreeSet<&str> = rows.flat_map(|(_, needs)| *needs).copied().collect();
    features.into_iter().collect()
}

/// What `df` counts on NAME, in words, where that is more than SOME bytes less than its
/// device has: then the file system was smaller than that, and its size isn't known.
fn smaller(work: &Work<'_>, name: &str, some: u64) -> Option<String> {
    // autorewritten
    let (total, ..) = df(work, name).filter(|_| !fs::resized(work, name))?;
    let device = bytes(work, name);
    device.checked_sub(total).filter(|less| *less > some)?;
    Some(format!(
        ".  `df` in Mondo's log counts {} KiB on {}, which has {} KiB: it was smaller than that, \
         and is made as large",
        total / 1024,
        work.called(name),
        device / 1024
    ))
}

/// How the F2FS on each of NAMES is made.
pub(super) fn f2fs(work: &mut Work<'_>, names: &[String]) {
    // autorewritten
    /// A page of the kernel's, whatever the disk has.
    const BLOCK: u64 = 4096;
    /// Its first segments are no room for `df`: 2 MiB, and up to that before them.
    const NOT_COUNTED: u64 = 8 << 20;
    let mine = mine(work, names, "f2fs");
    if mine.is_empty() {
        return;
    }
    let (mut paths, mut made, mut why) = (Vec::new(), Vec::new(), String::new());
    for name in &mine {
        let at = format!("{}/content", work.path(name));
        let blocks = bytes(work, name) / BLOCK;
        // The number of them is a guess only where it wasn't that of the whole device.
        let blocks_at = format!("{at}/blocks");
        let of_them = if let Some(less) = smaller(work, name, NOT_COUNTED) {
            why += &less;
            paths.push(blocks_at);
            format!(", {blocks} of them")
        } else {
            work.marks
                .value(blocks_at, Whence::Derived, "the device's size");
            String::new()
        };
        paths.extend(["features", "block_size"].map(|key| format!("{at}/{key}")));
        let features = asked(work, name);
        let with = if features.is_empty() {
            "none of its extra features".into()
        } else {
            format!("features {}, as its options need", features.join(" "))
        };
        made.push(format!(
            "on {}: blocks of {BLOCK} bytes{of_them}, {with}",
            work.called(name)
        ));
        if let Some(content) = work.contents.get_mut(name) {
            content.block_size = Some(BLOCK);
            content.blocks = Some(blocks);
            content.features = features;
        }
    }
    let words = Words {
        what: format!("F2FS {}", made.join("; ")),
        why: format!(
            "Mondo doesn't record how an F2FS was made; these are what mkfs.f2fs gives it by \
             itself{why}"
        ),
        risk: "with others, such as `encrypt` or `casefold`, what used them is gone.  If / \
               mounts it with an option for one, it isn't mounted, and the system doesn't start"
            .into(),
        ..Words::default()
    };
    let from = (Whence::Default, DEFAULT);
    work.marks.guess("f2fs_features", paths, from, words);
}

/// What a NILFS2 has before its first segment: from the log of a real one.
const HEAD: u64 = 4096;

/// mkfs.nilfs2 makes none on less, with PER blocks of BLOCK bytes in a segment: 8 segments
/// for files and 8 that it keeps free, and a block (2.2.11, run).
pub(super) const fn nilfs2_least(block: u64, per: u64) -> u64 {
    16 * block * per + HEAD
}

/// The usual number of blocks in a segment.
const USUAL_SEGMENT: u64 = 2048;

/// The blocks in a segment of the NILFS2 on NAME, with blocks of BLOCK bytes, if `df`
/// shows it: it counts whole segments.  That is the usual number if that one goes with
/// it, else the only one that does.
fn shown_segment(work: &Work<'_>, name: &str, block: u64) -> Option<u64> {
    // autorewritten
    let (total, ..) = df(work, name).filter(|_| !fs::resized(work, name))?;
    let device = bytes(work, name);
    let fits = |per: &u64| {
        let segment = per * block;
        let all = device / segment * segment;
        all > 0 && total <= all && all - total <= HEAD
    };
    // Powers of two, from 16 to 32768.
    let others = (4..16).map(|n| 1 << n).filter(|n| *n != USUAL_SEGMENT);
    let mut others = others.filter(fits);
    match (fits(&USUAL_SEGMENT), others.next(), others.next()) {
        (true, ..) => Some(USUAL_SEGMENT),
        // None, or the only one.
        (false, only, None) => only,
        (false, ..) => None,
    }
}

/// How the NILFS2 on each of NAMES is made, and what of it is gone.
///
/// # Errors
///
/// One is too small for its segments.
pub(super) fn nilfs2(work: &mut Work<'_>, names: &[String]) -> Result<(), Refusal> {
    // autorewritten
    /// In percent of the segments.
    const RESERVED: u64 = 5;
    let mine = mine(work, names, "nilfs2");
    if mine.is_empty() {
        return Ok(());
    }
    let (mut paths, mut made, mut why) = (Vec::new(), Vec::new(), String::new());
    for name in &mine {
        let block = most(work, name).min(4096).max(sector(work, name)).max(1024);
        let shown = shown_segment(work, name, block);
        let per = shown.unwrap_or(USUAL_SEGMENT);
        let (size, least) = (bytes(work, name), nilfs2_least(block, per));
        if size < least {
            return Err(fs::small(&work.called(name), "nilfs2", size, least));
        }
        let at = format!("{}/content", work.path(name));
        // The size is a guess only where it wasn't that of the whole device.  `df` leaves out
        // what is no whole segment, and what is before the first.
        let size_at = format!("{at}/size_bytes");
        let in_all = if let Some(less) = smaller(work, name, per * block + HEAD) {
            why += &less;
            paths.push(size_at);
            format!(", {size} bytes in all")
        } else {
            work.marks
                .value(size_at, Whence::Derived, "the device's size");
            String::new()
        };
        let guessed = [
            "features",
            "block_size",
            "blocks_per_segment",
            "reserved_segments_percentage",
        ];
        paths.extend(guessed.map(|key| format!("{at}/{key}")));
        let by_df = shown.map_or("", |_| ", as `df` has them");
        made.push(format!(
            "on {}: blocks of {block} bytes, {per} in a segment{by_df}, {RESERVED} % of the \
             segments kept free, no features{in_all}",
            work.called(name)
        ));
        if let Some(content) = work.contents.get_mut(name) {
            content.block_size = Some(block);
            content.blocks_per_segment = Some(per);
            content.reserved = Some(RESERVED);
            content.bytes = Some(size);
        }
    }
    let words = Words {
        what: format!("NILFS2 {}", made.join("; ")),
        why: format!(
            "Mondo doesn't record how a NILFS2 was made; these are what mkfs.nilfs2 gives it by \
             itself{why}"
        ),
        risk: "the system doesn't start if its GRUB or its kernel can't read it so".into(),
        ..Words::default()
    };
    let from = (Whence::Default, DEFAULT);
    work.marks.guess("nilfs2_features", paths, from, words);
    without_checkpoints(work, &mine);
    Ok(())
}

/// That the checkpoints and snapshots of the NILFS2 on each of NAMES are gone.
fn without_checkpoints(work: &mut Work<'_>, names: &[String]) {
    // autorewritten
    let on: Vec<String> = names.iter().map(|n| work.called(n)).collect();
    let words = Words {
        what: format!(
            "the checkpoints and snapshots of the NILFS2 on {}",
            on.join(", ")
        ),
        why: "the backup has the files as they were when it was made, and nothing of before".into(),
        risk: "what was only in a checkpoint or a snapshot is gone".into(),
        level: Some(Level::Loss),
        ..Words::default()
    };
    let from = (Whence::Record, NO_RECORD);
    work.marks
        .left_out("nilfs2_checkpoints", Vec::new(), from, words);
}

#[cfg(test)]
mod tests {
    use super::super::Facts;
    use super::super::fdisk::TableKind;
    use super::super::mountlist::RowSize;
    use super::super::testing::*;
    use super::*;
    use crate::json::Value;

    const ROOTFS: (&str, &str, &str) = (
        "/",
        "defaults,subvol=@rootfs",
        "subvolid=256,subvol=/@rootfs",
    );
    const HOME: (&str, &str, &str) = ("/home", "subvol=@home", "subvolid=257,subvol=/@home");
    /// The size of the partition for `/`, in KiB.
    const ROOM: u64 = 13_775_872;
    /// The same of each on the second disk.
    const ROOM_B: u64 = 4_193_280;
    /// A UUID but for its last digit.
    const OTHER: &str = "7e57ab1e-0000-4000-8000-00000000000";

    const VDA3: &str = "/storage/disks/0/partitions/2/content";
    const VDB1: &str = "/storage/disks/1/partitions/0/content";
    const VDB2: &str = "/storage/disks/1/partitions/1/content";
    const LV: &str = "/storage/dm_devices/0/content";

    /// The features of a btrfs from before 5.15, and from then on.
    const OLD: &str = "extended_iref skinny_metadata";
    const NEW: &str = "extended_iref skinny_metadata no_holes";
    /// Those that an older kernel can do without, from 5.15 and from 6.19.
    const TREE: &str = "free_space_tree";
    const BOTH: &str = "free_space_tree block_group_tree";
    const BY_MOUNT: &str = ".  How free space is kept is by the options that `mount` shows";
    const BY_SYSTEM: &str =
        ".  How free space is kept is by the options that the system mounts it with";

    /// Where a size and the values of an F2FS and a NILFS2 are from.
    const BY_DEVICE: &str = "derived: the device's size";
    const BY_MKFS: &str = "default: mkfs's own values";

    /// The options that `mount` shows for the place AT are SHOWN.
    fn shows(f: &mut Facts, at: &str, shown: &str) {
        let own = here(&mut f.mounts).iter_mut().filter(|m| m.target == at);
        own.for_each(|m| m.options = shown.into());
    }

    /// The options that fstab lists for `/` are LISTED.
    fn lists(f: &mut Facts, listed: &str) {
        let own = here(&mut f.fstab).iter_mut().filter(|l| l.file == "/");
        own.for_each(|l| l.options = listed.into());
    }

    /// The command lines in GRUB's files have FLAGS too.
    fn flags(f: &mut Facts, flags: &str) {
        for grub in f.grub_cfg.values_mut() {
            here(grub).cmdline.extend(cmdline(flags));
        }
    }

    /// `df` counts TOTAL and USED KiB on `/`.
    fn counts(f: &mut Facts, total: u64, used: u64) {
        let own = here(&mut f.df).iter_mut().filter(|d| d.target == "/");
        own.for_each(|d| (d.total, d.used, d.available) = (total, used, 1024));
    }

    /// The partition for `/` has KIB, by every record.
    fn resize(f: &mut Facts, kib: u64) {
        vda(f).parts[2].sectors = kib * 2;
        let all = here(&mut f.partitions).iter_mut();
        all.filter(|p| p.0 == "vda3").for_each(|p| p.1 = kib);
        here(&mut f.mountlist)[0].size = RowSize::Kib(kib);
    }

    /// The first disk has sectors of 4096 bytes, and as many bytes as before.
    fn large_sectors(f: &mut Facts) {
        let disk = vda(f);
        disk.sector_size = Some(4096);
        for part in &mut disk.parts {
            (part.start, part.sectors) = (part.start / 8, part.sectors / 8);
        }
    }

    /// F with a KIND on a partition of the second disk for each of OPTIONS, which fstab has
    /// for it: vdb1 at `/srv1`, and so on.
    fn more(f: &mut Facts, kind: &str, options: &[&str]) {
        // autorewritten
        let mut parts = Vec::new();
        for (i, options) in (0..).zip(options) {
            let n = i + 1;
            let id = format!("{OTHER}{n}");
            row(f, &format!("/dev/vdb{n} /srv{n} {kind} {ROOM_B} {id}"));
            line(f, &format!("UUID={id} /srv{n} {kind} {options}"));
            below(f, &format!("srv{n}"), 3);
            let sectors = ROOM_B * 2;
            parts.push(format!("{n} {} {sectors} 83", 2048 + i * sectors));
        }
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        let bytes = 12_884_901_888;
        here(&mut f.fdisk)[1] = disk("/dev/vdb", bytes, TableKind::Dos, "11223344", &parts);
    }

    /// `rlvm` with a KIND for `/` on a volume of so many EXTENTS of 4 MiB, of which `df`
    /// counts TOTAL KiB.
    fn on_a_volume(kind: &str, extents: u64, total: u64) -> Facts {
        // autorewritten
        let mut f = rlvm();
        root_is(&mut f, kind, "rw");
        counts(&mut f, total, 1024);
        let bytes = extents << 22;
        set(group(&mut f), "/logical_volumes/1/size_bytes", bytes);
        set(
            group(&mut f),
            "/logical_volumes/1/segments/0/extent_count",
            extents,
        );
        let disks = here(&mut f.fdisk).iter_mut();
        let own = disks.filter(|d| d.device == LV_ROOT);
        own.for_each(|d| d.bytes = bytes);
        let all = here(&mut f.partitions).iter_mut();
        all.filter(|p| p.0 == "dm-0")
            .for_each(|p| p.1 = bytes / 1024);
        // Nothing says what was on the other disk, which could be a btrfs's second one: so
        // the records don't have it.
        here(&mut f.fdisk).retain(|d| d.device != "/dev/vdb");
        here(&mut f.partitions).retain(|p| p.0 != "vdb");
        f
    }

    /// The oldest kernel of F is VERSION, and there is no other.
    fn kernel(f: &mut Facts, version: &str) {
        let is = |n: &str| n.starts_with("boot/vmlinuz-") || n.starts_with("usr/lib/modules/");
        f.names.kept.retain(|n, _| !is(n));
        and_kernel(f, version);
        let words = here(&mut f.cmdline).iter_mut();
        let image = words.filter(|w| w.0 == "BOOT_IMAGE");
        image.for_each(|w| w.1 = Some(format!("/vmlinuz-{version}")));
    }

    fn and_kernel(f: &mut Facts, version: &str) {
        let names = format!("boot/vmlinuz-{version} usr/lib/modules/{version}");
        keep(f, &names);
    }

    /// The words in V's list KEY, with a space between them.
    fn list(v: &Value, key: &str) -> String {
        let all = v.arr_at(&[key]).iter();
        let all: Vec<&str> = all.map(|one| one.as_str().unwrap()).collect();
        all.join(" ")
    }

    /// The features in the content at AT, and those that an older kernel can do without.
    fn features(v: &Value, at_: &str) -> [String; 2] {
        ["features", "compat_ro_features"].map(|key| list(at(v, at_), key))
    }

    /// The numbers KEYS of the content at AT.
    fn numbers<const N: usize>(v: &Value, at_: &str, keys: [&str; N]) -> [Option<u64>; N] {
        keys.map(|key| at(v, at_).get_u64(key))
    }

    /// Of the btrfs for `/` in F the features that an older kernel can do without, and the
    /// end of why: what differs from one system to another.
    fn kept(f: &Facts) -> [String; 2] {
        let v = made(f, &[]);
        let [_, compat] = features(&v, VDA3);
        let why = told(&v, "btrfs_features", "why");
        let (_, end) = why.split_once(" from backports").unwrap();
        [compat, end.into()]
    }

    /// How often F's btrfs for `/` has its data, and what is said of a smaller one, if it
    /// is one.
    fn counted_as(f: &Facts, set: &[&str]) -> [String; 2] {
        // autorewritten
        let v = made(f, set);
        let data = list(at(&v, "/storage/btrfs/0/allocation_profiles"), "data");
        let what = told(&v, "btrfs_features", "what");
        let said = format!(", data {data}, metadata dup");
        assert!(what.ends_with(&said), "{what}");
        if !open(&v).contains(&"btrfs_devices") {
            return [data, String::new()];
        }
        let why = told(&v, "btrfs_devices", "why");
        let (_, less) = why.split_once("`df` in Mondo's log counts ").unwrap();
        let (less, _) = less.split_once(": ").unwrap();
        [data, less.into()]
    }

    /// KEYS of the content at each of ALL.
    fn paths(all: &[&str], keys: &[&str]) -> Vec<String> {
        let one = |at: &&str| {
            let at = (*at).to_string();
            keys.iter().map(move |key| format!("{at}/{key}"))
        };
        all.iter().flat_map(one).collect()
    }

    /// V's open point CODE is IS, `LEVEL KIND FROM: SOURCE`, and has these texts and PATHS.
    fn has_point(v: &Value, code: &str, is: &str, said: [&str; 3], paths: &[String]) {
        // autorewritten
        let mut open = v.arr_at(&["mondo", "open"]).iter();
        let point = open.find(|o| o.get_str("code") == Some(code)).unwrap();
        let [level, kind, from, source, what, why, risk] =
            ["level", "kind", "from", "source", "what", "why", "risk"]
                .map(|key| point.get_str(key).unwrap());
        assert_eq!(format!("{level} {kind} {from}: {source}"), is, "{code}");
        assert_eq!([what, why, risk], said, "{code}");
        assert_eq!(list(point, "paths"), paths.join(" "), "{code}");
        assert!(point.arr_at(&["change"]).is_empty(), "{code}");
    }

    /// Of the contents at ALL just SURE are from the size of their device, and then just
    /// GUESSED are BY another source, in this order.  Types and UUIDs aren't looked at.
    fn has_origins(v: &Value, all: &[&str], sure: &[String], guessed: &[String], by: &str) {
        // autorewritten
        let values = v.arr_at(&["mondo", "values"]).iter();
        let values = values.map(|o| ["path", "from", "source"].map(|k| o.get_str(k).unwrap()));
        let own = values.filter(|[path, ..]| {
            let named = path.ends_with("/type") || path.ends_with("/uuid");
            let content = all.iter().any(|at| path.starts_with(at));
            (content && !named) || path.ends_with("/allocation_profiles")
        });
        let own: Vec<String> = own
            .map(|[path, from, source]| format!("{path} {from}: {source}"))
            .collect();
        let sure = sure.iter().map(|path| format!("{path} {BY_DEVICE}"));
        let guessed = guessed.iter().map(|path| format!("{path} {by}"));
        assert_eq!(own, sure.chain(guessed).collect::<Vec<_>>());
    }

    /// Why F has no layout with the answers SET: the code, and the text up to what can be
    /// done.
    fn why_not(f: &Facts, set: &[&str]) -> [String; 2] {
        let why = stopped(f, set).why;
        let text = why.text.split(".  ").next().unwrap();
        [why.code.into(), text.into()]
    }

    #[test]
    fn a_btrfs_has_what_its_own_programs_turn_on() {
        // autorewritten
        for (version, plain, compat) in [
            ("3.2.0-4-amd64", OLD, ""),
            ("5.10.0-9-amd64", OLD, ""),
            ("5.14.0-9-amd64", OLD, ""),
            ("5.15.0-9-amd64", NEW, TREE),
            ("6.1.0-58-amd64", NEW, TREE),
            ("6.18.0-1-amd64", NEW, TREE),
            ("6.19.0-1-amd64", NEW, BOTH),
            ("7.2.0-1-amd64", NEW, BOTH),
        ] {
            let mut f = on_btrfs(&[ROOTFS]);
            // Without `space_cache`, which would say it better.
            shows(&mut f, "/", ROOTFS.2);
            kernel(&mut f, version);
            let v = made(&f, &[]);
            assert_eq!(features(&v, VDA3), [plain, compat], "{version}");
            let (release, _) = version.split_once(".0-").unwrap();
            let why = told(&v, "btrfs_features", "why");
            assert!(why.contains(&format!(" in release {release}, ")), "{why}");
            // Of two kernels the older one has to read it.
            and_kernel(&mut f, "5.10.0-1-amd64");
            assert_eq!(features(&made(&f, &[]), VDA3), [OLD, ""], "{version}");
        }
    }

    /// Ubuntu's own btrfs-progs are older than the kernels it gives later: 26.04 with 7.0
    /// has no block group tree.
    #[test]
    fn ubuntus_programs_are_older_than_its_kernels() {
        // autorewritten
        const OLDER: &str = ".  Ubuntu's btrfs-progs are older than its newer kernels, so what \
                             only the newest turn on isn't";
        let by_mount = format!("{BY_MOUNT}{OLDER}");
        let mut f = on_btrfs(&[ROOTFS]);
        kernel(&mut f, "7.0.0-22-amd64");
        assert_eq!(kept(&f), [BOTH, BY_MOUNT]);
        here(&mut f.os_release).insert("UBUNTU_CODENAME".into(), String::new());
        assert_eq!(kept(&f), [BOTH, BY_MOUNT]);
        here(&mut f.os_release).insert("UBUNTU_CODENAME".into(), "resolute".into());
        assert_eq!(kept(&f), [TREE, &by_mount]);
        // Ubuntu itself, also without that.
        f.os_release = shell(&[("ID", "ubuntu"), ("VERSION_ID", "24.04")]);
        assert_eq!(kept(&f), [TREE, &by_mount]);
        // They turn on the free space tree by themselves.
        shows(&mut f, "/", ROOTFS.2);
        assert_eq!(kept(&f), [TREE, OLDER]);
    }

    #[test]
    fn how_free_space_was_kept_goes_by_the_log() {
        // autorewritten
        let mut f = on_btrfs(&[ROOTFS]);
        for (shown, new) in [
            ("space_cache=v2", true),
            ("space_cache", false),
            ("space_cache=v1", false),
            ("nospace_cache", false),
            // The last of two counts.
            ("space_cache=v1,space_cache=v2", true),
            ("space_cache=v2,space_cache", false),
        ] {
            shows(&mut f, "/", &format!("rw,{shown},{}", ROOTFS.2));
            // Whatever the release does, and whatever the system asks for.
            let listed = if new {
                "nospace_cache"
            } else {
                "space_cache=v2"
            };
            lists(&mut f, &format!("subvol=@rootfs,{listed}"));
            // The block group tree needs the other.
            let (old_kernel, new_kernel) = if new { (TREE, BOTH) } else { ("", "") };
            kernel(&mut f, "5.10.0-9-amd64");
            assert_eq!(kept(&f), [old_kernel, BY_MOUNT], "{shown}");
            kernel(&mut f, "6.19.0-1-amd64");
            assert_eq!(kept(&f), [new_kernel, BY_MOUNT], "{shown}");
        }
        // Of two mounts the first that says it.
        let mut f = on_btrfs(&[ROOTFS, HOME]);
        for (root, home, compat) in [
            ("space_cache=v2", "space_cache=v1", TREE),
            ("space_cache=v1", "space_cache=v2", ""),
            ("noatime", "space_cache=v1", ""),
        ] {
            shows(&mut f, "/", &format!("{root},{}", ROOTFS.2));
            shows(&mut f, "/home", &format!("{home},{}", HOME.2));
            assert_eq!(kept(&f), [compat, BY_MOUNT], "{root} {home}");
        }
        // That of another file system says nothing of this one, nor that of another device.
        let mut f = on_btrfs(&[ROOTFS]);
        shows(&mut f, "/", ROOTFS.2);
        mount(&mut f, "/dev/vda3 /mnt/old ext4 rw,nospace_cache");
        more(&mut f, KIND, &["defaults"]);
        mount(
            &mut f,
            "/dev/vdb1 /srv1 btrfs rw,nospace_cache,subvolid=5,subvol=/",
        );
        let v = made(&f, &[]);
        assert_eq!(features(&v, VDA3), [NEW, TREE]);
        assert_eq!(features(&v, VDB1), [NEW, ""]);
    }

    /// The system couldn't mount a btrfs with the tree if it asks for the old way.
    #[test]
    fn without_a_log_free_space_is_kept_as_the_system_asks_for() {
        // autorewritten
        const V2: &str = "rootflags=subvol=@rootfs,space_cache=v2";
        let of = |listed: &str, given: &str| {
            let mut f = no_log(on_btrfs(&[ROOTFS, HOME]));
            lists(&mut f, &format!("subvol=@rootfs,{listed}"));
            flags(&mut f, given);
            f
        };
        assert_eq!(kept(&of("noatime", "")), [TREE, ""]);
        // Another word of the kernel's says nothing, nor does this one alone.
        assert_eq!(
            kept(&of("noatime", "flags=space_cache=v1 rootflags")),
            [TREE, ""]
        );
        assert_eq!(kept(&of("space_cache=v2", "")), [TREE, BY_SYSTEM]);
        assert_eq!(kept(&of("noatime", V2)), [TREE, BY_SYSTEM]);
        // The last of two counts.
        assert_eq!(
            kept(&of("space_cache=v1,space_cache=v2", "")),
            [TREE, BY_SYSTEM]
        );
        for old in ["space_cache", "space_cache=v1", "nospace_cache"] {
            let v1 = format!("rootflags=subvol=@rootfs,{old}");
            for (listed, given) in [
                (old, ""),
                ("noatime", &v1[..]),
                // The kernel makes the tree where one line has that, but never undoes it.
                ("space_cache=v2", &v1),
                (old, V2),
            ] {
                assert_eq!(
                    kept(&of(listed, given)),
                    ["", BY_SYSTEM],
                    "{listed} {given}"
                );
            }
        }
        // A line for another place of the same btrfs, and one for another file system.
        for (place, want) in [("/home", ["", BY_SYSTEM]), ("/boot", [TREE, ""])] {
            let mut f = of("noatime", "");
            let own = here(&mut f.fstab).iter_mut().filter(|l| l.file == place);
            own.for_each(|l| l.options += ",nospace_cache");
            assert_eq!(kept(&f), want, "{place}");
        }
        // The kernel's command lines are for `/` alone.  Here the second of them has it.
        let mut f = on_btrfs(&[ROOTFS]);
        shows(&mut f, "/", ROOTFS.2);
        more(&mut f, KIND, &["defaults"]);
        flags(&mut f, "rootflags=subvol=@rootfs,nospace_cache");
        let v = made(&f, &[]);
        assert_eq!(features(&v, VDA3), [NEW, ""]);
        assert_eq!(features(&v, VDB1), [NEW, TREE]);
    }

    #[test]
    fn all_that_is_guessed_of_a_btrfs_is_in_its_point() {
        // autorewritten
        const KEYS: [&str; 5] = [
            "features",
            "compat_ro_features",
            "node_size",
            "sector_size",
            "checksum",
        ];
        const SAME: &str = "nodes of 16384 bytes, sectors of 4096, checksum crc32c, data single, \
                            metadata dup";
        let check = |f: &Facts, what: &str, by: &str, contents: &[&str]| {
            let v = made(f, &[]);
            let mut guessed = Vec::new();
            for (i, at_) in contents.iter().enumerate() {
                let sizes = numbers(&v, at_, ["node_size", "sector_size"]);
                assert_eq!(sizes, [Some(16384), Some(4096)]);
                assert_eq!(at(&v, at_).get_str("checksum"), Some("crc32c"));
                guessed.extend(paths(&[at_], &KEYS));
                guessed.push(format!("/storage/btrfs/{i}/allocation_profiles"));
            }
            let why = format!(
                "Mondo doesn't record how a btrfs was made.  These are what mkfs.btrfs gives it \
                 by itself in release 6.1, the number of the oldest installed kernel.  The \
                 system's own can be another one, as beside a kernel from backports{by}"
            );
            let risk = "the system doesn't start if its GRUB or its kernel can't read one of them";
            let is = "start guess derived: the oldest installed kernel";
            has_point(&v, "btrfs_features", is, [what, &why, risk], &guessed);
            let by = "derived: the oldest installed kernel";
            let sure = paths(contents, &["total_bytes"]);
            has_origins(&v, contents, &sure, &guessed, by);
        };
        let mut f = on_btrfs(&[ROOTFS]);
        shows(&mut f, "/", ROOTFS.2);
        let what = format!("btrfs on vda3: features {NEW} {TREE}, {SAME}");
        check(&f, &what, "", &[VDA3]);

        // Those that are alike are said together, also with another between them.
        more(&mut f, KIND, &["nospace_cache", "defaults"]);
        shows(&mut f, "/", &format!("space_cache=v2,{}", ROOTFS.2));
        let what = format!(
            "btrfs on vda3, vdb2: features {NEW} {TREE}, {SAME}; on vdb1: features {NEW}, {SAME}"
        );
        let by = format!("{BY_MOUNT} or the options that the system mounts it with");
        check(&f, &what, &by, &[VDA3, VDB1, VDB2]);
    }

    #[test]
    fn df_shows_how_often_a_btrfs_has_its_data() {
        // autorewritten
        const HALF: u64 = ROOM / 2;
        let mut f = on_btrfs(&[ROOTFS]);
        for (total, data, less) in [
            (ROOM, "single", false),
            // Less than 1 MiB is rounding.
            (ROOM - 1023, "single", false),
            (ROOM - 1024, "single", true),
            (HALF + 1, "single", true),
            (HALF, "dup", false),
            (HALF - 511, "dup", false),
            (HALF - 512, "single", true),
            // More than can be counted in bytes.
            (1 << 54, "single", false),
        ] {
            counts(&mut f, total, 1024);
            let said = format!("{total} KiB on vda3, which had {ROOM} KiB");
            let said = if less { &said } else { "" };
            assert_eq!(counted_as(&f, &[]), [data, said], "{total}");
        }
        counts(&mut f, ROOM + 1, 1024);
        let text = "a btrfs is on more than one device, which `bko-mondo layout` can't make yet: \
                    `df` in Mondo's log counts 13775873 KiB on the one on vda3, which has only \
                    13775872 KiB";
        assert_eq!(why_not(&f, &[]), [KIND, text]);

        // Of its own two rows the first counts, wherever that of another is.
        let mut f = on_btrfs(&[ROOTFS, HOME]);
        counts(&mut f, HALF, 1024);
        here(&mut f.df).swap(0, 1);
        assert_eq!(counted_as(&f, &[]), ["dup", ""]);
        here(&mut f.df).swap(1, 2);
        assert_eq!(counted_as(&f, &[]), ["single", ""]);
    }

    /// The user can give the device another size: `df` says nothing of that.
    #[test]
    fn df_is_held_against_the_size_that_the_device_had() {
        // autorewritten
        for (large, set) in [
            (false, "vda3.sectors=13775872"),
            (true, "vda3.sectors=1721984"),
        ] {
            let mut f = on_btrfs(&[ROOTFS]);
            if large {
                large_sectors(&mut f);
            }
            for (total, want) in [
                (ROOM, ["single", ""]),
                (ROOM / 2, ["dup", ""]),
                (
                    9_000_000,
                    ["single", "9000000 KiB on vda3, which had 13775872 KiB"],
                ),
            ] {
                counts(&mut f, total, 1024);
                assert_eq!(counted_as(&f, &[set]), want, "{set} {total}");
            }
            let bytes = numbers(&made(&f, &[set]), VDA3, ["total_bytes"]);
            assert_eq!(bytes, [Some(ROOM / 2 * 1024)]);
            counts(&mut f, ROOM + 1, 1024);
            let [code, text] = why_not(&f, &[set]);
            assert_eq!(code, KIND);
            let end = " 13775873 KiB on the one on vda3, which has only 13775872 KiB";
            assert!(text.ends_with(end), "{text}");
        }
        // The size that a volume had isn't looked up.
        let mut f = on_a_volume(KIND, 3000, 9_000_000);
        f.lvm_backups.clear();
        let set = "rl_rocky10-lvm/root.extents=3001";
        assert_eq!(counted_as(&f, &[set]), ["single", ""]);
    }

    #[test]
    fn a_btrfs_ends_with_a_whole_sector_of_its_own() {
        let mut f = on_btrfs(&[ROOTFS]);
        resize(&mut f, ROOM - 1);
        counts(&mut f, ROOM - 4, 1024);
        let bytes = numbers(&made(&f, &[]), VDA3, ["total_bytes"]);
        assert_eq!(bytes, [Some((ROOM - 4) * 1024)]);
    }

    #[test]
    fn data_that_is_there_twice_needs_more_room() {
        // autorewritten
        const LEAST: u64 = 229 << 10;
        let small = "vda3 is btrfs with its data twice on 234492 KiB; it can't be made on less \
                     than 234496 KiB";
        let mut f = on_btrfs(&[ROOTFS]);
        resize(&mut f, LEAST);
        counts(&mut f, LEAST / 2, 1024);
        assert_eq!(counted_as(&f, &[]), ["dup", ""]);
        resize(&mut f, LEAST - 4);
        // With its data once it needs no more than any.
        counts(&mut f, LEAST - 4, 1024);
        assert_eq!(counted_as(&f, &[]), ["single", ""]);
        counts(&mut f, LEAST / 2 - 2, 1024);
        assert_eq!(why_not(&f, &[]), ["fs_small", small]);

        // Of two that can't be made the first is told.
        more(&mut f, KIND, &["defaults"]);
        free(&mut f, "/dev/vdb1", "/srv1", ROOM_B + 1, 1024, 1024);
        assert_eq!(why_not(&f, &[]), ["fs_small", small]);
        resize(&mut f, LEAST);
        let [code, text] = why_not(&f, &[]);
        assert_eq!(code, KIND);
        assert!(text.contains(" 4193281 KiB on the one on vdb1, "), "{text}");
    }

    #[test]
    fn an_f2fs_is_made_with_what_its_options_need() {
        // autorewritten
        for (options, want) in [
            ("lazytime,background_gc=on", ""),
            (
                "compress_algorithm=zstd:6,compress_log_size=2",
                "compression extra_attr",
            ),
            ("compress_extension=txt", "compression extra_attr"),
            // `mount` always lists one of the others with it.
            ("nocompress_extension=txt", "compression"),
            ("prjquota", "extra_attr project_quota"),
            ("prjjquota=aquota.project", "extra_attr project_quota"),
            ("prj", "extra_attr"),
            ("inline_xattr_size=60", "extra_attr flexible_inline_xattr"),
            // These need nothing.
            ("inline_xattr,inline_data,noinline_xattr_size=1", ""),
            ("usrquota,grpquota,offprjjquota", ""),
            (
                "prjquota,inline_xattr_size=60,compress_mode=fs",
                "compression extra_attr flexible_inline_xattr project_quota",
            ),
        ] {
            let how = if want.is_empty() {
                "none of its extra features".into()
            } else {
                format!("features {want}, as its options need")
            };
            // The other one has no such options.
            let what = format!(
                "F2FS on vda3: blocks of 4096 bytes, {how}; on vdb1: blocks of 4096 bytes, none \
                 of its extra features"
            );
            for (shown, listed) in [(options, "defaults"), ("rw", options)] {
                let mut f = deb();
                root_is(&mut f, "f2fs", shown);
                lists(&mut f, &format!("noatime,{listed}"));
                more(&mut f, "f2fs", &["defaults"]);
                let v = made(&f, &[]);
                assert_eq!(features(&v, VDA3), [want, ""], "{options}");
                assert_eq!(features(&v, VDB1), ["", ""], "{options}");
                assert_eq!(told(&v, "f2fs_features", "what"), what);
            }
        }
        // Both count.
        let mut f = deb();
        root_is(&mut f, "f2fs", "rw,prjquota");
        lists(&mut f, "compress_algorithm=lz4");
        let [all, _] = features(&made(&f, &[]), VDA3);
        assert_eq!(all, "compression extra_attr project_quota");
    }

    #[test]
    fn all_that_is_guessed_of_an_f2fs_is_in_its_point() {
        // autorewritten
        const WHY: &str = "Mondo doesn't record how an F2FS was made; these are what mkfs.f2fs \
                           gives it by itself";
        const RISK: &str = "with others, such as `encrypt` or `casefold`, what used them is gone.  \
                            If / mounts it with an option for one, it isn't mounted, and the \
                            system doesn't start";
        const IS: &str = "start guess default: mkfs's own values";
        const KEYS: [&str; 3] = ["blocks", "features", "block_size"];
        const ALL: [&str; 2] = [VDA3, VDB1];
        let mut f = deb();
        root_is(&mut f, "f2fs", "rw");
        more(&mut f, "f2fs", &["defaults"]);
        // Up to 8 MiB less is no sign of a smaller one.
        counts(&mut f, ROOM - 8192, 1024);
        let v = made(&f, &[]);
        let what = "F2FS on vda3: blocks of 4096 bytes, none of its extra features; on vdb1: \
                    blocks of 4096 bytes, none of its extra features";
        let guessed = paths(&ALL, &KEYS[1..]);
        has_point(&v, "f2fs_features", IS, [what, WHY, RISK], &guessed);
        has_origins(&v, &ALL, &paths(&ALL, &KEYS[..1]), &guessed, BY_MKFS);
        for (at_, kib) in [(VDA3, ROOM), (VDB1, ROOM_B)] {
            let want = [Some(kib / 4), Some(4096)];
            assert_eq!(numbers(&v, at_, ["blocks", "block_size"]), want);
        }

        // Both were smaller.
        counts(&mut f, ROOM - 8196, 1024);
        free(&mut f, "/dev/vdb1", "/srv1", 4_000_000, 1024, 1024);
        let v = made(&f, &[]);
        let what = "F2FS on vda3: blocks of 4096 bytes, 3443968 of them, none of its extra \
                    features; on vdb1: blocks of 4096 bytes, 1048320 of them, none of its extra \
                    features";
        let why = format!(
            "{WHY}.  `df` in Mondo's log counts 13767676 KiB on vda3, which has 13775872 KiB: it \
             was smaller than that, and is made as large.  `df` in Mondo's log counts 4000000 KiB \
             on vdb1, which has 4193280 KiB: it was smaller than that, and is made as large"
        );
        let guessed = paths(&ALL, &KEYS);
        has_point(&v, "f2fs_features", IS, [what, &why, RISK], &guessed);
        has_origins(&v, &ALL, &[], &guessed, BY_MKFS);

        // `df` says nothing of a size that the user gives, here with a part of a block at its
        // end, which isn't used.
        here(&mut f.df).pop();
        counts(&mut f, 4_000_000, 1024);
        let v = made(&f, &["vda3.sectors=13775878"]);
        assert_eq!(told(&v, "f2fs_features", "why"), WHY);
        assert_eq!(numbers(&v, VDA3, ["blocks"]), [Some(ROOM / 8)]);
    }

    #[test]
    fn a_nilfs2_has_segments_that_go_with_df() {
        // autorewritten
        for (kib, total, per, shown) in [
            // `df` counts whole segments but for a block.  Of 8 MiB there are 1681.
            (ROOM, 1681 * 8192, 2048, true),
            (ROOM, 1681 * 8192 - 4, 2048, true),
            (ROOM, 1681 * 8192 - 8, 2048, false),
            (ROOM, 1681 * 8192 + 4, 2048, false),
            // Segments of 16, 32, 64 and 128 MiB go with it: that shows nothing.
            (ROOM, 105 * 131_072 - 4, 2048, false),
            // The device ends 6 MiB into one of 8 MiB: only those of 4 MiB go with it.
            (13_768_704, 3361 * 4096 - 4, 1024, true),
            (13_768_704, 3361 * 4096, 1024, true),
            (13_768_704, 3361 * 4096 - 8, 2048, false),
            // The smallest, and the largest.
            (13_774_912, 13_774_912, 16, true),
            (13_697_124, 104 * 131_072 - 4, 32768, true),
            // The usual ones, where those of 4 MiB go with it as well.
            (1681 * 8192 + 2048, 1681 * 8192, 2048, true),
            // With the usual ones this device would be too small.
            (104_448, 25 * 4096, 1024, true),
        ] {
            let mut f = deb();
            root_is(&mut f, "nilfs2", "rw");
            resize(&mut f, kib);
            counts(&mut f, total, 1024);
            let v = made(&f, &[]);
            let keys = ["block_size", "blocks_per_segment"];
            let want = [Some(4096), Some(per)];
            assert_eq!(numbers(&v, VDA3, keys), want, "{kib} {total}");
            let by_df = if shown { ", as `df` has them" } else { "" };
            let said = format!(
                "NILFS2 on vda3: blocks of 4096 bytes, {per} in a segment{by_df}, 5 % of the \
                 segments kept free, no features"
            );
            let what = told(&v, "nilfs2_features", "what");
            assert!(what.starts_with(&said), "{kib} {total}: {what}");
            // Where `df` goes with the device, nothing is said of its size.
            assert!(!shown || what == said, "{kib} {total}: {what}");
        }
    }

    #[test]
    fn a_nilfs2_has_blocks_that_go_with_df() {
        // autorewritten
        for (used, large, block) in [
            (1024, false, 4096),
            (1028, false, 4096),
            (1026, false, 2048),
            (1025, false, 1024),
            // None is smaller than a sector.
            (1025, true, 4096),
        ] {
            let mut f = deb();
            root_is(&mut f, "nilfs2", "rw");
            if large {
                large_sectors(&mut f);
            }
            // Whole segments of 2048 such blocks.
            let segment = 2 * block;
            counts(&mut f, ROOM / segment * segment, used);
            let v = made(&f, &[]);
            assert_eq!(numbers(&v, VDA3, ["block_size"]), [Some(block)], "{used}");
            let what = told(&v, "nilfs2_features", "what");
            let start = format!("NILFS2 on vda3: blocks of {block} bytes, 2048 in a segment, as");
            assert!(what.starts_with(&start), "{used}: {what}");
        }
    }

    #[test]
    fn all_that_is_guessed_of_a_nilfs2_is_in_its_point() {
        // autorewritten
        const WHY: &str = "Mondo doesn't record how a NILFS2 was made; these are what mkfs.nilfs2 \
                           gives it by itself";
        const RISK: &str = "the system doesn't start if its GRUB or its kernel can't read it so";
        const IS: &str = "start guess default: mkfs's own values";
        const PLAIN: &str = "blocks of 4096 bytes, 2048 in a segment, 5 % of the segments kept \
                             free, no features";
        const KEYS: [&str; 5] = [
            "size_bytes",
            "features",
            "block_size",
            "blocks_per_segment",
            "reserved_segments_percentage",
        ];
        const ALL: [&str; 2] = [VDA3, VDB1];
        let mut f = deb();
        root_is(&mut f, "nilfs2", "rw");
        more(&mut f, "nilfs2", &["defaults"]);
        // Less by a segment and what is before the first is no sign of a smaller one.
        counts(&mut f, ROOM - 8196, 1024);
        let v = made(&f, &[]);
        let plain = format!("NILFS2 on vda3: {PLAIN}; on vdb1: {PLAIN}");
        let guessed = paths(&ALL, &KEYS[1..]);
        has_point(&v, "nilfs2_features", IS, [&plain, WHY, RISK], &guessed);
        has_origins(&v, &ALL, &paths(&ALL, &KEYS[..1]), &guessed, BY_MKFS);
        for (at_, kib) in [(VDA3, ROOM), (VDB1, ROOM_B)] {
            assert_eq!(features(&v, at_), ["", ""]);
            let keys = [KEYS[0], KEYS[2], KEYS[3], KEYS[4]];
            let want = [kib * 1024, 4096, 2048, 5].map(Some);
            assert_eq!(numbers(&v, at_, keys), want);
        }
        let said = [
            "the checkpoints and snapshots of the NILFS2 on vda3, vdb1",
            "the backup has the files as they were when it was made, and nothing of before",
            "what was only in a checkpoint or a snapshot is gone",
        ];
        let is = "loss left_out record: no record";
        has_point(&v, "nilfs2_checkpoints", is, said, &[]);

        // Both were smaller.
        counts(&mut f, ROOM - 8200, 1024);
        free(&mut f, "/dev/vdb1", "/srv1", 4_000_000, 1024, 1024);
        let v = made(&f, &[]);
        let what = format!(
            "NILFS2 on vda3: {PLAIN}, 14106492928 bytes in all; on vdb1: {PLAIN}, 4293918720 \
             bytes in all"
        );
        let why = format!(
            "{WHY}.  `df` in Mondo's log counts 13767672 KiB on vda3, which has 13775872 KiB: it \
             was smaller than that, and is made as large.  `df` in Mondo's log counts 4000000 KiB \
             on vdb1, which has 4193280 KiB: it was smaller than that, and is made as large"
        );
        let guessed = paths(&ALL, &KEYS);
        has_point(&v, "nilfs2_features", IS, [&what, &why, RISK], &guessed);
        has_origins(&v, &ALL, &[], &guessed, BY_MKFS);

        // `df` says nothing of a size that the user gives, though these are whole segments of
        // that too.
        here(&mut f.df).pop();
        counts(&mut f, 840 * 8192, 1024);
        let v = made(&f, &["vda3.sectors=13762560"]);
        assert_eq!(told(&v, "nilfs2_features", "why"), WHY);
        assert_eq!(told(&v, "nilfs2_features", "what"), plain);
    }

    /// As they were run, not by the names: a wrong constant shall fail here.
    #[test]
    fn none_is_made_where_its_mkfs_would_not() {
        // autorewritten
        for (kind, least) in [
            (KIND, 109 << 20),
            ("f2fs", 44 << 20),
            // With the usual blocks and segments: 128 MiB, and one block.
            ("nilfs2", (128 << 20) + 4096),
        ] {
            let of = |bytes: u64| {
                let mut f = no_log(deb());
                let (id, kib) = (format!("{OTHER}1"), bytes / 1024);
                row(&mut f, &format!("/dev/vda4 /srv {kind} {kib} {id}"));
                line(&mut f, &format!("UUID={id} /srv {kind} defaults"));
                below(&mut f, "srv", 3);
                f
            };
            made(&of(least), &[]);
            for less in [4096, 1 << 20] {
                let text = format!(
                    "vda4 is {kind} on {} KiB; it can't be made on less than {} KiB",
                    (least - less) / 1024,
                    least / 1024
                );
                assert_eq!(why_not(&of(least - less), &[]), ["fs_small", &text]);
            }
        }
        assert_eq!(F2FS_LEAST, 44 << 20);
        // Smaller blocks and segments ask for less.
        assert_eq!(nilfs2_least(4096, 1024), (64 << 20) + 4096);
        assert_eq!(nilfs2_least(1024, 16), (256 << 10) + 4096);
        // Segments that are larger than the device don't go with a `df` of nothing.
        let mut f = deb();
        root_is(&mut f, "nilfs2", "rw");
        resize(&mut f, 100 << 10);
        counts(&mut f, 0, 0);
        let text = "vda3 is nilfs2 on 102400 KiB; it can't be made on less than 131076 KiB";
        assert_eq!(why_not(&f, &[]), ["fs_small", text]);
    }

    /// Not by the kernel's, which is `dm-0`.
    #[test]
    fn a_volume_is_called_by_its_own_name() {
        // autorewritten
        const ON: &str = "rl_rocky10-lvm/root";
        for (kind, what, code, key) in [
            (KIND, "btrfs", "btrfs_devices", "checksum"),
            ("f2fs", "F2FS", "f2fs_features", "blocks"),
            ("nilfs2", "NILFS2", "nilfs2_features", "size_bytes"),
        ] {
            let v = made(&on_a_volume(kind, 3000, 9_000_000), &[]);
            let said = told(&v, &format!("{kind}_features"), "what");
            assert!(said.starts_with(&format!("{what} on {ON}: ")), "{said}");
            let why = told(&v, code, "why");
            assert!(why.contains(&format!(" 9000000 KiB on {ON}, ")), "{why}");
            assert_ne!(from(&v, &format!("{LV}/{key}")), "nothing");
            if kind == "nilfs2" {
                let said = told(&v, "nilfs2_checkpoints", "what");
                assert!(said.ends_with(&format!(" on {ON}")), "{said}");
            }
        }
        for (kind, total, said) in [
            (
                KIND,
                122_881,
                "122881 KiB on the one on rl_rocky10-lvm/root, ",
            ),
            (
                KIND,
                61_440,
                "rl_rocky10-lvm/root is btrfs with its data twice on ",
            ),
            ("nilfs2", 122_880, "rl_rocky10-lvm/root is nilfs2 on "),
        ] {
            let [_, text] = why_not(&on_a_volume(kind, 30, total), &[]);
            assert!(text.contains(said), "{text}");
        }
    }

    #[test]
    fn nothing_is_said_of_a_kind_that_is_not_there() {
        // autorewritten
        let mut f2fs = deb();
        root_is(&mut f2fs, "f2fs", "rw");
        for (f, want) in [
            (deb(), vec![]),
            (ubuefi(), vec![]),
            (rlvm(), vec![]),
            (f2fs, vec!["f2fs_features"]),
        ] {
            let v = made(&f, &[]);
            let mut all = all_open(&v);
            all.retain(|code| [KIND, "f2fs", "nilfs2"].iter().any(|k| code.starts_with(k)));
            assert_eq!(all, want);
        }
    }
}
