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
    use super::super::mountlist::RowSize;
    use super::super::testing::*;
    use super::super::{Facts, Found};
    use super::*;
    use crate::json::Value;

    const ROOTFS: (&str, &str, &str) = (
        "/",
        "defaults,subvol=@rootfs",
        "subvolid=256,subvol=/@rootfs",
    );

    fn content(v: &Value) -> &Value {
        at(v, "/storage/disks/0/partitions/2/content")
    }

    /// The oldest kernel of F is VERSION, and there is no other.
    fn kernel(f: &mut Facts, version: &str) {
        let is = |n: &String| n.starts_with("boot/vmlinuz-") || n.starts_with("usr/lib/modules/");
        f.names.kept.retain(|n, _| !is(n));
        keep(
            f,
            &format!("boot/vmlinuz-{version} usr/lib/modules/{version}"),
        );
        for (_, v) in here(&mut f.cmdline)
            .iter_mut()
            .filter(|c| c.0 == "BOOT_IMAGE")
        {
            *v = Some(format!("/vmlinuz-{version}"));
        }
    }

    /// The two lists of features in F's layout.
    fn features(f: &Facts) -> [String; 2] {
        let v = made(f, &[]);
        ["features", "compat_ro_features"].map(|k| {
            let all = content(&v).arr_at(&[k]).iter();
            all.map(|f| f.as_str().unwrap())
                .collect::<Vec<_>>()
                .join(" ")
        })
    }

    #[test]
    fn a_btrfs_has_what_its_own_programs_turn_on() {
        const OLD: &str = "extended_iref skinny_metadata";
        const NEW: &str = "extended_iref skinny_metadata no_holes";
        const TREE: &str = "free_space_tree";
        const GROUPS: &str = "free_space_tree block_group_tree";
        for (version, plain, compat) in [
            ("5.10.0-9-amd64", OLD, ""),
            ("5.14.0-9-amd64", OLD, ""),
            ("5.15.0-9-amd64", NEW, TREE),
            ("6.1.0-58-amd64", NEW, TREE),
            ("6.18.0-1-amd64", NEW, TREE),
            ("6.19.0-1-amd64", NEW, GROUPS),
            ("7.2.0-1-amd64", NEW, GROUPS),
        ] {
            let mut f = on_btrfs(&[("/", ROOTFS.1, "subvolid=256,subvol=/@rootfs")]);
            // Without `space_cache`, which would say it better.
            for m in here(&mut f.mounts).iter_mut().filter(|m| m.target == "/") {
                m.options = format!("rw,{}", ROOTFS.2);
            }
            kernel(&mut f, version);
            assert_eq!(features(&f), [plain, compat], "{version}");
            // Of two kernels the older one has to read it.
            let old = "boot/vmlinuz-5.10.0-1-amd64 usr/lib/modules/5.10.0-1-amd64";
            keep(&mut f, old);
            assert_eq!(features(&f), [OLD, ""], "{version}");
        }
    }

    #[test]
    fn how_free_space_was_kept_goes_by_the_log() {
        let of = |shown: &str, version: &str| {
            let mut f = on_btrfs(&[ROOTFS]);
            for m in here(&mut f.mounts).iter_mut().filter(|m| m.target == "/") {
                m.options = format!("rw,{shown},{}", ROOTFS.2);
            }
            kernel(&mut f, version);
            let [_, compat] = features(&f);
            compat
        };
        assert_eq!(of("space_cache=v2", "5.10.0-9-amd64"), "free_space_tree");
        for old in ["space_cache", "space_cache=v1", "nospace_cache"] {
            // The other one needs it.
            assert_eq!(of(old, "6.19.0-1-amd64"), "", "{old}");
        }
        let v = made(&on_btrfs(&[ROOTFS]), &[]);
        let why = told(&v, "btrfs_features", "why");
        assert!(why.contains("by the options that `mount` shows"), "{why}");

        // Without the log by what the restored system asks for: it couldn't mount a btrfs
        // with the tree if that is the old way.
        let of = |listed: &str, flags: &str| {
            let mut f = no_log(on_btrfs(&[ROOTFS]));
            for l in here(&mut f.fstab).iter_mut().filter(|l| l.file == "/") {
                l.options = format!("{},{listed}", ROOTFS.1);
            }
            for g in f.grub_cfg.values_mut() {
                here(g).cmdline = cmdline(&format!("root=UUID={ROOT} {flags}"));
            }
            let v = made(&f, &[]);
            let why = told(&v, "btrfs_features", "why");
            let by = why.contains("by the options that the system mounts it with");
            let [_, compat] = features(&f);
            (compat, by)
        };
        let tree = "free_space_tree".to_string();
        assert_eq!(of("noatime", ""), (tree.clone(), false));
        assert_eq!(of("space_cache=v2", ""), (tree.clone(), true));
        for old in ["space_cache", "space_cache=v1", "nospace_cache"] {
            assert_eq!(of(old, ""), (String::new(), true), "{old}");
            let flags = format!("rootflags=subvol=@rootfs,{old}");
            assert_eq!(of("noatime", &flags), (String::new(), true), "{old}");
            // The kernel makes the tree where one line has that, but never undoes it.
            assert_eq!(of("space_cache=v2", &flags), (String::new(), true), "{old}");
        }
        // The last of two counts.
        assert_eq!(of("space_cache=v1,space_cache=v2", ""), (tree, true));
    }

    /// Ubuntu's own btrfs-progs are older than the kernels it gives later: 26.04 with 7.0
    /// has no block group tree.
    #[test]
    fn ubuntus_programs_are_older_than_its_kernels() {
        let mut f = on_btrfs(&[ROOTFS]);
        kernel(&mut f, "7.0.0-22-amd64");
        assert!(features(&f)[1].contains("block_group_tree"));
        here(&mut f.os_release).insert("UBUNTU_CODENAME".into(), "resolute".into());
        assert_eq!(features(&f)[1], "free_space_tree");
        let v = made(&f, &[]);
        assert!(told(&v, "btrfs_features", "why").contains("Ubuntu's btrfs-progs are older"));
    }

    #[test]
    fn every_value_of_a_btrfs_that_is_guessed_is_in_the_point() {
        let v = made(&on_btrfs(&[ROOTFS]), &[]);
        let c = content(&v);
        assert_eq!(c.get_u64("node_size"), Some(16384));
        assert_eq!(c.get_u64("sector_size"), Some(4096));
        assert_eq!(c.get_str("checksum"), Some("crc32c"));
        let what = told(&v, "btrfs_features", "what");
        for word in [
            "16384",
            "4096",
            "crc32c",
            "data single",
            "metadata dup",
            "no_holes",
        ] {
            assert!(what.contains(word), "{word}: {what}");
        }
    }

    #[test]
    fn an_f2fs_is_made_with_what_its_options_need() {
        let of = |listed: &str, shown: &str| {
            let mut f = deb();
            root_is(&mut f, "f2fs", shown);
            for l in here(&mut f.fstab).iter_mut().filter(|l| l.file == "/") {
                l.options = listed.into();
            }
            let [all, _] = features(&f);
            all
        };
        assert_eq!(of("defaults", "rw,lazytime,background_gc=on"), "");
        let zstd = "rw,compress_algorithm=zstd:6,compress_log_size=2";
        assert_eq!(of("defaults", zstd), "compression extra_attr");
        assert_eq!(of("compress_algorithm=lz4", "rw"), "compression extra_attr");
        assert_eq!(of("prjquota", "rw"), "extra_attr project_quota");
        let inline = "extra_attr flexible_inline_xattr";
        assert_eq!(of("inline_xattr_size=60", "rw"), inline);
        assert_eq!(of("defaults", "rw,inline_xattr_size=60"), inline);
        // That one alone needs nothing.
        assert_eq!(of("defaults", "rw,inline_xattr,inline_data"), "");
        let mut f = deb();
        root_is(&mut f, "f2fs", zstd);
        let v = made(&f, &[]);
        let what = told(&v, "f2fs_features", "what");
        assert_eq!(
            what,
            "F2FS on vda3: blocks of 4096 bytes, features compression extra_attr, as its options \
             need"
        );
        assert_eq!(content(&v).get_u64("blocks"), Some(27_551_744 / 8));
        assert!(!told(&v, "f2fs_features", "why").contains("`df`"));
        assert_eq!(content(&v).get_str("uuid"), Some(ROOT));
        for d in here(&mut f.df).iter_mut().filter(|d| d.target == "/") {
            d.total -= 1 << 20;
        }
        let v = made(&f, &[]);
        assert!(told(&v, "f2fs_features", "why").contains("it was smaller than that"));
        assert!(told(&v, "f2fs_features", "what").contains(", 3443968 of them,"));
    }

    /// `df` counts whole segments but for a block.
    #[test]
    fn a_nilfs2_has_segments_that_go_with_df() {
        let mut f = deb();
        root_is(&mut f, "nilfs2", "rw,relatime");
        let of = |f: &Facts| {
            let v = made(f, &[]);
            let c = content(&v);
            let what = told(&v, "nilfs2_features", "what").to_string();
            (
                c.get_u64("blocks_per_segment"),
                what.contains("as `df` has them"),
            )
        };
        let total = |f: &mut Facts, kib: u64| {
            for d in here(&mut f.df).iter_mut().filter(|d| d.target == "/") {
                d.total = kib;
            }
        };
        // 13775872 KiB in segments of 8 MiB, and of 16.
        total(&mut f, 13_775_872 / 8192 * 8192 - 4);
        assert_eq!(of(&f), (Some(2048), true));
        total(&mut f, 13_775_872 / 16384 * 16384 - 4);
        // Of 32 as well: that shows nothing.
        assert_eq!(of(&f), (Some(2048), false));
        // On a partition that ends 6 MiB into such a one only segments of 4 MiB do.
        let (kib, mut other) = (13_768_704, f.clone());
        vda(&mut other).parts[2].sectors = kib * 2;
        let all = here(&mut other.partitions);
        all.iter_mut().find(|p| p.0 == "vda3").unwrap().1 = kib;
        here(&mut other.mountlist)[0].size = RowSize::Kib(kib);
        total(&mut other, 13_766_656 - 4);
        assert_eq!(of(&other), (Some(1024), true));
        // Smaller than its partition.
        total(&mut f, 9_000_000);
        assert_eq!(of(&f), (Some(2048), false));
        let v = made(&f, &[]);
        let why = told(&v, "nilfs2_features", "why");
        assert!(
            why.contains("counts 9000000 KiB on vda3, which has 13775872 KiB"),
            "{why}"
        );
        assert!(told(&v, "nilfs2_features", "what").ends_with(", 14106492928 bytes in all"));
        let v = made(&no_log(f), &[]);
        let c = content(&v);
        assert_eq!(c.get_u64("size_bytes"), Some(27_551_744 * 512));
        assert_eq!(c.get_u64("reserved_segments_percentage"), Some(5));
        assert_eq!(c.get_u64("block_size"), Some(4096));
        assert!(told(&v, "nilfs2_checkpoints", "what").contains("checkpoints and snapshots"));
    }

    #[test]
    fn none_is_made_where_its_mkfs_would_not() {
        // As they were run, not by the names: a wrong constant shall fail here.
        for (kind, least) in [
            (KIND, 109 << 20),
            ("f2fs", 44 << 20),
            // With the usual blocks and segments: 128 MiB, and one block.
            ("nilfs2", (128 << 20) + 4096),
        ] {
            let mut f = no_log(deb());
            f.mounts = Found::Absent;
            let of = |bytes: u64| {
                let mut f = f.clone();
                row(
                    &mut f,
                    &format!(
                        "/dev/vda4 /srv {kind} {} 7e57ab1e-0000-4000-8000-000000000001",
                        bytes / 1024
                    ),
                );
                line(
                    &mut f,
                    &format!("UUID=7e57ab1e-0000-4000-8000-000000000001 /srv {kind} defaults"),
                );
                below(&mut f, "srv", 3);
                super::super::make::make(&f, &answers(&[]))
            };
            assert!(of(least).is_ok(), "{kind}: {:?}", of(least));
            for less in [4096, 1 << 20] {
                let why = of(least - less).unwrap_err().why;
                assert_eq!(why.code, "fs_small", "{}", why.text);
            }
        }
        // Smaller segments ask for less, and data written twice for more.
        assert_eq!(nilfs2_least(4096, 1024), (64 << 20) + 4096);
        let mut f = on_btrfs(&[ROOTFS]);
        let of = |f: &mut Facts, mib: u64| {
            vda(f).parts[2].sectors = mib << 11;
            let all = here(&mut f.partitions).iter_mut();
            all.filter(|p| p.0 == "vda3").for_each(|p| p.1 = mib << 10);
            here(&mut f.mountlist)[0].size = RowSize::Kib(mib << 10);
            let df = here(&mut f.df).iter_mut().filter(|d| d.target == "/");
            df.for_each(|d| (d.total, d.used, d.available) = (mib << 9, 1024, 1024));
            super::super::make::make(f, &answers(&[]))
        };
        assert!(of(&mut f, 230).is_ok(), "{:?}", of(&mut f, 230));
        let why = of(&mut f, 228).unwrap_err().why;
        assert!(why.text.contains("btrfs with its data twice on 233472 KiB"));
    }
}
