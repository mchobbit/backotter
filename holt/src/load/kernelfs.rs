//! plan's check that the kernel load runs on can mount what format makes
//! (layload.md, "Feature sets"): a filesystem is made with the source's own
//! features, and a rescue system's kernel older than one of them, or built
//! without it, would fail in the mount stage, with the target already
//! overwritten.
//!
//! What is asked is the kernel itself, not a table of versions: the features
//! a kernel of this version needn't know (`FEATURES`) are only the reason to
//! try, and what's tried is the filesystem, made by load's own mkfs command
//! on an image in memory and mounted.  A vendor's kernel with the feature
//! backported passes, and one built without it doesn't.  It is refused only
//! when that mount fails twice and the same filesystem without those
//! features mounts in between, which says that the image, the loop device,
//! mkfs and the filesystem's driver all work here; anything less is a note
//! (`kernel_mount_unchecked`).  A kernel that has every feature by its
//! version tries nothing.

use super::codes::{Note, NoteCode, Notes, Problem, ProblemCode};
use super::commands::{self, Built, Cmd};
use super::layout::Layout;
use super::{Options, Stage, plan, shell_quote};
use crate::json::Value;
use crate::other::Family;
use crate::sys::Sys;

/// A feature that stops an older kernel's read-write mount (an incompatible
/// one, or a read-only compatible one: not ext4's `orphan_file` or
/// `fast_commit`, which a kernel that doesn't know them ignores).
#[derive(Debug)]
struct Feature {
    /// As the probe names it, in the content's features.
    name: &'static str,
    /// The first Linux release with it; (0, 0): each has it, unless built
    /// without.
    since: (u32, u32),
    /// The kernel option it needs whatever the release: it's always tried.
    config: Option<&'static str>,
    /// The feature whose lack it is (an older format that a kernel can be
    /// built without).
    lacks: Option<&'static str>,
}

impl Feature {
    /// Whether a filesystem of the features HAVE has it.
    fn is_in(&self, have: &[String]) -> bool {
        let has = |name: &str| have.iter().any(|h| h == name);
        match self.lacks {
            Some(lacked) => !has(lacked),
            None => has(self.name),
        }
    }
}

const fn feature(name: &'static str, major: u32, minor: u32) -> Feature {
    Feature {
        name,
        since: (major, minor),
        config: None,
        lacks: None,
    }
}

/// Its release is each type's own.
const fn casefold(major: u32, minor: u32) -> Feature {
    Feature {
        config: Some("CONFIG_UNICODE"),
        ..feature("casefold", major, minor)
    }
}

/// An XFS without crc, as Enterprise Linux 6 and early 7 made them.  The
/// option came with Linux 5.10 (every older one mounts it), and Enterprise
/// Linux 10's kernel is built without it.
const XFS_V4: Feature = Feature {
    name: "the V4 format",
    since: (0, 0),
    config: Some("CONFIG_XFS_SUPPORT_V4"),
    lacks: Some("crc"),
};

/// An XFS with ASCII case-insensitive names (mkfs.xfs -n version=ci; its
/// `version_flags`' asciici).  The option came with Linux 6.2 (every older
/// one mounts it), and it's off in Debian's 6.19.
const XFS_ASCII_CI: Feature = Feature {
    name: "asciici",
    since: (0, 0),
    config: Some("CONFIG_XFS_SUPPORT_ASCII_CI"),
    lacks: None,
};

/// By type, those load asks mkfs for.
const FEATURES: [(&str, &[Feature]); 4] = [
    (
        "xfs",
        &[
            XFS_ASCII_CI,
            XFS_V4,
            feature("metadir", 6, 13),
            feature("parent", 6, 10),
            feature("exchange", 6, 10),
            feature("nrext64", 5, 19),
            feature("bigtime", 5, 10),
            feature("inobtcount", 5, 10),
            feature("reflink", 4, 9),
            feature("rmapbt", 4, 8),
            feature("sparse", 4, 2),
        ],
    ),
    (
        "ext4",
        &[
            casefold(5, 2),
            feature("verity", 5, 4),
            feature("large_dir", 4, 13),
            feature("ea_inode", 4, 13),
            feature("project", 4, 5),
            feature("metadata_csum_seed", 4, 4),
        ],
    ),
    (
        "btrfs",
        &[
            feature("simple_quota", 6, 7),
            feature("block_group_tree", 6, 1),
            feature("free_space_tree", 4, 5),
        ],
    ),
    ("f2fs", &[casefold(5, 4)]),
];

/// The features of C (a TY) that a Linux KERNEL needn't have, by its
/// release (all of them when it can't be read): the newest first, those that
/// depend on how it was built before them.
fn doubtful(ty: &str, c: &Value, kernel: &str) -> Vec<&'static Feature> {
    // autorewritten
    let mut have = super::readback::features(c);
    // XFS's asciici is a version bit, not a feature.
    if ty == "xfs" && commands::xfs_ascii_ci(c) {
        have.push(XFS_ASCII_CI.name.to_string());
    }
    let release = super::reformat::kernel_version(kernel);
    let in_doubt = |f: &Feature| f.config.is_some() || release.is_none_or(|r| r < f.since);
    let mut doubts: Vec<&Feature> = FEATURES
        .iter()
        .filter(|(of, _)| *of == ty)
        .flat_map(|(_, features)| *features)
        .filter(|f| f.is_in(&have) && in_doubt(f))
        .collect();
    // Stable: those of one release stay in the table's order.
    doubts.sort_by_key(|f| std::cmp::Reverse((f.config.is_some(), f.since)));
    doubts
}

/// "metadir, parent".
fn names(f: &[&Feature]) -> String {
    f.iter().map(|f| f.name).collect::<Vec<_>>().join(", ")
}

/// What a kernel needs to have the features F.
fn needs(f: &[&Feature]) -> String {
    let options: Vec<&str> = f.iter().filter_map(|f| f.config).collect();
    let built = format!("built with {}", options.join(" and "));
    match f.iter().map(|f| f.since).max().unwrap_or_default() {
        (0, 0) => format!("a kernel {built}"),
        (major, minor) if options.is_empty() => format!("Linux {major}.{minor} or newer"),
        (major, minor) => format!("Linux {major}.{minor} or newer, {built}"),
    }
}

/// What an XFS with crc always has besides: mkfs.xfs refuses one without.
const XFS_V5: [&str; 3] = ["crc", "ftype", "lazysbcount"];

/// What the image's filesystem is made without: what names the source's, and
/// its size and what follows from it.  (A second XFS or btrfs of a UUID
/// that's mounted wouldn't mount.)  Nor an ext's errors behaviour: the trial
/// mount of one that says panic would panic the rescue system at an error.
const LEFT_OUT: [&str; 24] = [
    "uuid",
    "label",
    "blocks",
    "inodes",
    "blocks_per_group",
    "flex_bg_size",
    "hash_seed",
    "raid_stride",
    "raid_stripe_width",
    "descriptor_size",
    "reserved_gdt_blocks",
    "orphan_file_blocks",
    "ag_blocks",
    "ag_count",
    "stripe_unit",
    "stripe_width",
    "log_blocks",
    "log_stripe_unit",
    "device",
    "segments_per_section",
    "sections_per_zone",
    "grub_env_block",
    "reserved_blocks",
    "errors_behavior",
];

/// The image's path for mkfs, in the tmpfs.
const IMAGE: &str = "./i";

/// C for the image: without its names and its size (`LEFT_OUT`), nor the
/// features OFF.
fn scratch(c: &Value, off: &[&Feature]) -> Value {
    // autorewritten
    let is_off = |name: &str| off.iter().any(|f| f.name == name);
    let mut c = c.clone();
    let Value::Obj(fields) = &mut c else {
        return c;
    };
    fields.retain(|(key, _)| !LEFT_OUT.contains(&key.as_str()));
    // mkfs.f2fs -C turns casefold on by itself.
    if is_off("casefold") {
        fields.retain(|(key, _)| key != "encoding");
    }
    for (key, value) in fields {
        if let ("features" | "compat_ro_features" | "version_flags", Value::Arr(list)) =
            (key.as_str(), value)
        {
            list.retain(|f| !f.as_str().is_some_and(is_off));
        }
    }
    if is_off(XFS_V4.name) { xfs_v5(c) } else { c }
}

/// The XFS C with crc, and what mkfs.xfs then takes: inodes of 512 bytes or
/// more, blocks (and a directory's) of 1024, and a log of version 2.
fn xfs_v5(mut c: Value) -> Value {
    // autorewritten
    let mut features = super::readback::features(&c);
    features.extend(XFS_V5.map(String::from));
    c.put("features", features);
    for (key, least) in [
        ("inode_size", 512),
        ("block_size", 1024),
        ("dir_block_size", 1024),
        ("log_version", 2),
    ] {
        // One C doesn't give stays mkfs's own choice.
        if let Some(n) = c.get_u64(key) {
            c.put(key, n.max(least));
        }
    }
    c
}

/// load's own mkfs command for C on the image, and the image's size in MiB
/// (mkfs.xfs makes none under 300, and zeroes a log of 64).
fn mkfs(ty: &str, c: &Value) -> Option<(Vec<String>, u32)> {
    // autorewritten
    Some(match ty {
        "xfs" => (commands::mkfs_xfs(IMAGE, c, None), 512),
        "btrfs" => {
            let devices = [IMAGE.to_string()];
            (commands::mkfs_btrfs(&devices, c, &Value::Null), 256)
        }
        "ext4" => (commands::mke2fs(IMAGE, c), 64),
        "f2fs" => (commands::mkfs_f2fs(IMAGE, c), 128),
        _ => return None,
    })
}

/// The memory the image and its tmpfs can take, and what must be free for it.
const TMPFS_MIB: u32 = 256;
const FREE_MIB: u64 = 384;

/// How long a trial may take, all its tries together: it ends itself, well
/// before `sys::TIME_LIMIT`, which would kill `unshare` and nothing of it.
const TRIAL_SECS: u64 = 20;

/// What `unshare` runs, with the type, the tmpfs's size and the image's in
/// MiB, and the seconds it has.  `tries` is what `probe` adds before it: a
/// line for each try, "NAME ok", or what failed: "NAME image", "NAME mkfs",
/// "NAME mount".
///
/// - It has a mount namespace of its own, where the tmpfs, the image and its
///   mount are: no other process sees them, and they're gone with the
///   namespace.  The image's loop device goes with its mount (mount -o loop
///   makes it so).
/// - It's process 1 of a PID namespace of its own: when it ends, the kernel
///   kills whatever it started, a mkfs or a mount that hangs too, and so
///   nothing keeps the mount namespace, which has a copy of every mount
///   bko-holt sees.
/// - "time out": it had its $4 seconds, and was killed.  The time is kept
///   here, so it's kept when bko-holt is killed as well: nothing is printed
///   before the kill, since a closed pipe would end what prints.
const PROBE: &str = r#"p=/mnt; [ -d "$p" ] || p=/tmp
t=$1; mb=$3; secs=$4
try() {
n=$1; shift; rm -f i
dd if=/dev/zero of=i bs=1048576 count=0 seek="$mb" || { echo "$n image"; return 1; }
"$@" >&2 || { echo "$n mkfs"; return 1; }
mount -t "$t" -o loop "$p/i" "$p/m" || { echo "$n mount"; return 1; }
echo "$n ok"; umount "$p/m"
}
trial() {
mount --make-rprivate / && mount -t tmpfs -o size="$1"m,mode=0700 bko-holt "$p" && cd "$p" && mkdir m || exit 3
tries
}
trial "$2" & w=$!
{ sleep "$secs" >/dev/null 2>&1; kill -9 $w; } & k=$!
wait $w
[ $? -ne 137 ] || echo time out
kill -9 $k
exit 0
"#;

/// unshare's arguments to try C (a TY) as load would make it; where it
/// doesn't mount, without the first 1, 2, ... of DOUBTS until one mounts,
/// and as load would make it once more.  None: nothing to try.
fn probe(sys: &Sys, ty: &str, c: &Value, doubts: &[&Feature]) -> Option<Vec<String>> {
    // autorewritten
    if doubts.is_empty() {
        return None;
    }
    // The mkfs of C without the features OFF, as a shell's words, and the
    // image's size.
    let mkfs_without = |off: &[&Feature]| -> Option<(String, u32)> {
        let (mut argv, mib) = mkfs(ty, &scratch(c, off))?;
        // Not installed here is missing_tools' to say.
        argv[0] = plan::find(sys, &argv[0])?;
        let words: Vec<String> = argv.iter().map(|a| shell_quote(a)).collect();
        Some((words.join(" "), mib))
    };
    let (full, mib) = mkfs_without(&[])?;
    let fewer = (1..=doubts.len())
        .map(|n| {
            let (mkfs, _) = mkfs_without(&doubts[..n])?;
            Some(format!("try {n} {mkfs}"))
        })
        .collect::<Option<Vec<_>>>()?
        .join(" ||\n");
    let script = format!(
        "tries() {{
try full {full} && return
{fewer} || return
try again {full}
}}
{PROBE}"
    );
    let [tmpfs, image, secs] = [
        TMPFS_MIB.to_string(),
        mib.to_string(),
        TRIAL_SECS.to_string(),
    ];
    let argv = [
        "-m", "-p", "-f", "sh", "-c", &script, "bko-holt", ty, &tmpfs, &image, &secs,
    ];
    Some(argv.map(String::from).into())
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Mounts,
    /// It doesn't, and does without the first N doubtful features.
    Cannot(usize),
    /// Why it can't be told.
    Unknown(String),
}

/// What the probe's output says (None: it couldn't be run, or didn't even
/// end when its time was over).
fn verdict(out: Option<&str>) -> Verdict {
    // autorewritten
    let Some(out) = out else {
        return Verdict::Unknown("the trial couldn't be run (unshare), or didn't end".into());
    };
    let tries: Vec<(&str, &str)> = out
        .lines()
        .filter_map(|l| l.trim().split_once(' '))
        .collect();
    let said = |name: &str| tries.iter().find(|(n, _)| *n == name).map(|(_, r)| *r);
    // How many features the one that mounted was made without.
    let without = tries
        .iter()
        .filter(|(_, r)| *r == "ok")
        .find_map(|(n, _)| n.parse::<usize>().ok());
    let why = match (said("full"), without, said("again")) {
        (Some("ok"), _, _) => return Verdict::Mounts,
        // Before "time out": what was said before its time was over counts.
        (Some("mount"), Some(n), Some("mount")) => return Verdict::Cannot(n),
        _ if said("time").is_some() => {
            &format!("the trial's mkfs and mounts weren't done in {TRIAL_SECS} seconds")
        }
        (Some("mount"), Some(_), _) => "the trial's mount failed, and then didn't fail again",
        (Some("mount"), None, _) => {
            "the trial's mount failed, with and without them, so for another reason (no loop device?)"
        }
        (Some("mkfs"), _, _) => {
            "this system's mkfs couldn't make it on the trial's image, so format may fail too"
        }
        _ => "the trial couldn't be set up (its namespaces, tmpfs or image)",
    };
    Verdict::Unknown(why.into())
}

/// The types whose driver the kernel must have at all (ext2's and ext3's
/// can be ext4's).
const DRIVERS: [&str; 8] = [
    "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "nilfs2", "jfs", "vfat",
];

/// Whether the kernel here has filesystem TY: Some(false) only when it isn't
/// there once its module has been asked for, and the kernel's module list
/// was read and hasn't it.  None: that can't be said.
fn has_driver(sys: &Sys, ty: &str, kernel: &str) -> Option<bool> {
    // autorewritten
    let is_listed = || -> Option<bool> {
        let list = sys.read("/proc/filesystems")?;
        // "nodev\tTY" or "\tTY".
        let mut types = list
            .lines()
            .filter_map(|l| l.split_whitespace().next_back());
        Some(types.any(|t| t == ty))
    };
    if is_listed()? {
        return Some(true);
    }
    let modules = [
        "/lib/modules",
        "/usr/lib/modules",
        "/run/booted-system/kernel-modules/lib/modules",
    ]
    .iter()
    .find_map(|dir| sys.read_trim(&format!("{dir}/{kernel}/modules.dep")));
    let module = format!("/{ty}.ko");
    if modules.as_ref().is_some_and(|m| m.contains(&module)) {
        return Some(true);
    }
    // Asked for as the kernel's own mount would.
    let _ = sys.run("modprobe", &["-q", &format!("fs-{ty}")]);
    if is_listed()? {
        return Some(true);
    }
    (modules.is_some() && sys.installed("modprobe")).then_some(false)
}

/// Whether one of DIRS is a TY mounted here already (a later stage's run).
fn mounted(sys: &Sys, ty: &str, dirs: &[&str]) -> bool {
    let mountinfo = sys.read("/proc/self/mountinfo").unwrap_or_default();
    crate::mounts::parse_mountinfo(&mountinfo)
        .iter()
        .any(|m| m.fstype == ty && dirs.contains(&m.target.as_str()))
}

/// /proc/meminfo's `MemAvailable`, in KiB.
pub(crate) fn available_kib(sys: &Sys) -> Option<u64> {
    let meminfo = sys.read("/proc/meminfo")?;
    let available = meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemAvailable:"))?;
    let kib = available.trim().trim_end_matches("kB").trim();
    kib.parse().ok()
}

/// Whether a trial has the memory it needs, or that can't be told.
fn enough_memory(sys: &Sys) -> bool {
    available_kib(sys).is_none_or(|kib| kib >= FREE_MIB * 1024)
}

/// A filesystem format makes and a stage mounts.
struct Made<'a> {
    dev: &'a str,
    ty: &'a str,
    content: &'a Value,
    /// Where load mounts it: one or more.
    dirs: Vec<&'a str>,
}

impl<'a> Made<'a> {
    /// Its mount point in the restored system, whose root is TARGET here.
    fn mount_point(&self, target: &str) -> &'a str {
        let in_target = self.dirs.iter().filter_map(|d| d.strip_prefix(target));
        // Of a btrfs mounted more than once, the mount nearest the root.
        match in_target.min_by_key(|d| d.len()) {
            Some("") => "/",
            Some(d) => d,
            None => self.dirs.last().copied().unwrap_or_default(),
        }
    }
}

/// The filesystems in BUILT that format makes (each has its read-back) and
/// that a mount command names: one load never mounts can't fail to.
fn made(built: &Built) -> Vec<Made<'_>> {
    // autorewritten
    let mounts: Vec<&[String]> = built
        .stages
        .iter()
        .flat_map(|(_, cmds)| cmds)
        .filter_map(Cmd::mount_argv)
        .collect();
    let mut out = Vec::new();
    let mut last_mkfs: &[String] = &[];
    for c in built.stage(Stage::Format) {
        let Some((dev, content)) = &c.check else {
            if is_mkfs(&c.argv) {
                last_mkfs = &c.argv;
            }
            continue;
        };
        // A btrfs of several devices can be mounted by any of them.
        let mut devs = vec![dev];
        if last_mkfs.contains(dev) {
            devs.extend(last_mkfs.iter().filter(|a| a.starts_with("/dev/")));
        }
        let dirs: Vec<&str> = mounts
            .iter()
            .filter(|m| m.iter().any(|a| devs.contains(&a)))
            .filter_map(|m| m.last().map(String::as_str))
            .collect();
        if dirs.is_empty() {
            continue;
        }
        if let Some(ty) = content.get_str("type") {
            out.push(Made {
                dev,
                ty,
                content,
                dirs,
            });
        }
    }
    out
}

fn is_mkfs(argv: &[String]) -> bool {
    argv.first()
        .is_some_and(|p| p.starts_with("mkfs.") || p == "mke2fs" || p == "bcachefs")
}

/// The trials made so far, by unshare's arguments: one for all the
/// filesystems it's the same for.
type Trials = std::collections::HashMap<Vec<String>, Verdict>;

/// What is said of M on KERNEL.
struct Finding<'a> {
    m: &'a Made<'a>,
    /// Its mount point in the restored system.
    dir: &'a str,
    kernel: &'a str,
}

impl Finding<'_> {
    fn what(&self) -> String {
        format!("{} ({}, mounted at {})", self.m.dev, self.m.ty, self.dir)
    }

    fn problem(&self, features: &[&Feature], needs: &str, why: &str) -> Problem {
        // autorewritten
        let text = format!(
            "{}: this system's kernel ({}) {why}: start a rescue system with {needs}",
            self.what(),
            self.kernel
        );
        let features: Vec<&str> = features.iter().map(|f| f.name).collect();
        Problem::new(ProblemCode::KernelCannotMount, text)
            .with("dev", self.m.dev)
            .with("type", self.m.ty)
            .with("mount", self.dir)
            .with("features", features)
            .with("kernel", self.kernel)
            .with("needs", needs)
    }

    /// Nothing is refused for it, but what wasn't checked is said: CODE in
    /// a word, WHY in some.
    fn unchecked(&self, features: &[&Feature], code: &str, why: &str) -> Note {
        // autorewritten
        let ty = self.m.ty;
        let of = if features.is_empty() {
            ty.to_string()
        } else {
            format!("{ty} with {}", names(features))
        };
        let text = format!(
            "{}: whether this system's kernel ({}) can mount {of} wasn't checked: {why}; \
             if it can't, the mount stage fails, after the format",
            self.what(),
            self.kernel
        );
        let features: Vec<&str> = features.iter().map(|f| f.name).collect();
        Note::new(NoteCode::KernelMountUnchecked, text)
            .with("dev", self.m.dev)
            .with("type", ty)
            .with("features", features)
            .with("kernel", self.kernel)
            .with("why", code)
    }

    /// Whether the kernel has M's driver at all; NOTES, where that can't be
    /// told.
    fn driver(&self, sys: &Sys, notes: &mut Notes) -> Option<Problem> {
        // autorewritten
        let ty = self.m.ty;
        if !DRIVERS.contains(&ty) {
            return None;
        }
        match has_driver(sys, ty, self.kernel) {
            Some(true) => None,
            Some(false) => {
                let why = format!(
                    "has no {ty} (not in /proc/filesystems, no such module, and modprobe fs-{ty} \
                     brought none), so it couldn't mount what load would make"
                );
                Some(self.problem(&[], &format!("a kernel that has {ty}"), &why))
            }
            None => {
                // Without the list itself there's nothing to go by, or to say.
                if sys.exists("/proc/filesystems") {
                    let why = format!(
                        "{ty} isn't in /proc/filesystems, and the kernel's module list couldn't \
                         be read"
                    );
                    notes.push(self.unchecked(&[], "driver", &why));
                }
                None
            }
        }
    }

    /// Whether the kernel mounts it with its features; NOTES, where that
    /// can't be told.
    fn features(&self, sys: &Sys, trials: &mut Trials, notes: &mut Notes) -> Option<Problem> {
        // autorewritten
        let doubts = doubtful(self.m.ty, self.m.content, self.kernel);
        let argv = probe(sys, self.m.ty, self.m.content, &doubts)?;
        if !enough_memory(sys) {
            let why = format!("under {FREE_MIB} MiB of memory is available for the trial");
            notes.push(self.unchecked(&doubts, "memory", &why));
            return None;
        }
        let verdict = trials.entry(argv).or_insert_with_key(|argv| {
            let args: Vec<&str> = argv.iter().map(String::as_str).collect();
            verdict(sys.run_any("unshare", &args).as_deref())
        });
        match verdict {
            Verdict::Mounts => None,
            Verdict::Cannot(n) => Some(self.cannot(doubts.get(..*n).unwrap_or(&doubts))),
            Verdict::Unknown(why) => {
                notes.push(self.unchecked(&doubts, "trial", why));
                None
            }
        }
    }

    /// The trial's mount failed with FEATURES, and only with them.
    fn cannot(&self, features: &[&Feature]) -> Problem {
        // autorewritten
        let whose = if self.m.content.get("reformatted_from").is_some() {
            "--reformat makes it with"
        } else {
            "the source's has"
        };
        let them = if features.len() == 1 { "it" } else { "them" };
        let why = format!(
            "can't mount {} with {}, which {whose} (tried on an image in memory: \
             with {them} the mount fails, without {them} it doesn't)",
            self.m.ty,
            names(features)
        );
        self.problem(features, &needs(features), &why)
    }
}

/// The problems of what BUILT makes and mounts on the kernel load runs on,
/// and into NOTES what couldn't be checked.  Only for the running Linux
/// system, as root, and not for a run of `restore`, `boot` or `close`
/// alone (what a run can't mount any more it must still be able to close).
/// For a filesystem with a doubtful feature it makes and mounts an image in
/// memory, whether or not the run commits: the plan is what a run is decided
/// on.  No disk is written.
pub fn problems(
    sys: &Sys,
    opts: &Options,
    layout: &Layout,
    built: &Built,
    notes: &mut Notes,
) -> Vec<Problem> {
    // autorewritten
    let mut out = Vec::new();
    if opts.sysroot.is_some()
        || !sys.privileged
        || matches!(
            opts.only,
            Some(Stage::Restore | Stage::Boot | Stage::Snapshots | Stage::Close)
        )
        || Family::of_layout(&layout.v).is_some_and(|f| !f.on_linux())
    {
        return out;
    }
    // Every Linux has it.
    let Some(kernel) = sys.read_trim("/proc/sys/kernel/osrelease") else {
        return out;
    };
    let mut trials = Trials::new();
    for m in made(built) {
        if mounted(sys, m.ty, &m.dirs) {
            continue;
        }
        let finding = Finding {
            m: &m,
            dir: m.mount_point(&opts.target),
            kernel: &kernel,
        };
        let problem = finding
            .driver(sys, notes)
            .or_else(|| finding.features(sys, &mut trials, notes));
        out.extend(problem);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Obj;
    use crate::load::{Parsed, parse_args};
    use crate::sys::FakeRunner;
    use crate::testutil::{TempDir, Tree, executable};
    use std::path::Path;
    use std::time::Duration;

    /// Debian 13's, which hasn't XFS's metadir, and one that has it all.
    const DEB13: &str = "6.12.118+deb13-amd64";
    const NEW: &str = "7.2.12+deb13-amd64";
    const FILESYSTEMS: &str = "nodev\tsysfs\nnodev\ttmpfs\n\text3\n\text4\n\txfs\n";

    /// What the trial prints on a kernel without the newest doubtful feature.
    const REFUSED: &str = "full mount\n1 ok\nagain mount\n";

    // What's asked about: contents, and the commands that make and mount them.

    fn fs(ty: &str, features: &[&str]) -> Value {
        Obj::new()
            .set("type", ty)
            .set("features", features.to_vec())
            .build()
    }

    fn with(mut c: Value, key: &str, v: impl Into<Value>) -> Value {
        c.put(key, v);
        c
    }

    fn xfs(features: &[&str]) -> Value {
        // autorewritten
        Obj::new()
            .set("type", "xfs")
            .set("uuid", "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf")
            .set("label", "root")
            .set("block_size", 4096u64)
            .set("sector_size", 512u64)
            .set("inode_size", 512u64)
            .set("blocks", 7_864_064u64)
            .set("ag_count", 4u64)
            .set("ag_blocks", 1_966_016u64)
            .set("log_blocks", 16384u64)
            .set("log_version", 2u64)
            .set("log_stripe_unit", 4096u64)
            .set("stripe_unit", 8u64)
            .set("stripe_width", 16u64)
            .set("imax_pct", 25u64)
            .set("dir_block_size", 4096u64)
            .set("features", features.to_vec())
            .build()
    }

    /// pclinuxos-bios's XFS root, but for metadir.
    const PCLOS: [&str; 13] = [
        "lazysbcount",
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
        "exchange",
        "parent",
    ];

    fn pclos() -> Value {
        let mut f = PCLOS.to_vec();
        f.push("metadir");
        xfs(&f)
    }

    /// A `CentOS` 7.2's root: no crc, inodes of 256 bytes.
    fn v4() -> Value {
        let mut c = xfs(&["lazysbcount", "attr2", "projid32bit"]);
        c.put("inode_size", 256u64);
        c.put("block_size", 512u64);
        c.put("dir_block_size", 4096u64);
        c.put("log_version", 1u64);
        c
    }

    const DEV: &str = "/dev/vdb3";
    const TARGET: &str = "/mnt/bko-target";

    fn opts(a: &[&str]) -> Options {
        // autorewritten
        let words: Vec<String> = [&["l.json"], a]
            .concat()
            .iter()
            .map(ToString::to_string)
            .collect();
        match parse_args(&words).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => unreachable!(),
        }
    }

    fn layout() -> Layout {
        Layout::from_json(crate::json::parse(&crate::load::layout::sample::bios_mbr()).unwrap())
            .unwrap()
    }

    fn stages(format: Vec<Cmd>, mount: Vec<Cmd>) -> Built {
        let mapping = crate::load::target::Mapping::default();
        let mut b = commands::build(&layout(), &opts(&[]), &mapping);
        b.stages = vec![(Stage::Format, format), (Stage::Mount, mount)];
        b
    }

    fn mount(dev: &str, dir: &str) -> Cmd {
        Cmd::new(&["mount", "-t", "xfs", "-o", "rw", dev, dir])
    }

    /// C made on DEV, and mounted at DIRS.
    fn built(c: &Value, dirs: &[&str]) -> Built {
        // autorewritten
        let mkfs = match c.get_str("type") {
            Some("xfs") => commands::mkfs_xfs(DEV, c, None),
            Some("ext4") => commands::mke2fs(DEV, c),
            Some("bcachefs") => commands::mkfs_bcachefs(DEV, c),
            ty => unreachable!("{ty:?}"),
        };
        let mut mounts = vec![Cmd::new(&["mkdir", "-p", TARGET])];
        mounts.extend(dirs.iter().map(|d| mount(DEV, d)));
        stages(vec![Cmd::new(&mkfs), Cmd::read_back(DEV, c)], mounts)
    }

    // Where it's asked: a rescue system, and what its commands answer.

    /// A rescue system of KERNEL, with every mkfs.
    fn rescue(kernel: &str) -> Tree {
        let tree = Tree::new("kernelfs");
        tree.file("/proc/sys/kernel/osrelease", format!("{kernel}\n"))
            .file("/proc/self/mountinfo", "")
            .file("/proc/filesystems", FILESYSTEMS);
        for mkfs in ["mkfs.xfs", "mkfs.btrfs", "mke2fs", "mkfs.f2fs"] {
            tree.file(&format!("/usr/sbin/{mkfs}"), "");
        }
        tree
    }

    fn sys(tree: &Tree, runner: FakeRunner) -> Sys {
        Sys::new(tree.root(), Box::new(runner), true)
    }

    /// The arguments of C's trial on KERNEL.
    fn trial(kernel: &str, c: &Value) -> Vec<String> {
        let tree = rescue(kernel);
        let s = sys(&tree, FakeRunner::default());
        let ty = c.get_str("type").unwrap();
        probe(&s, ty, c, &doubtful(ty, c, kernel)).unwrap()
    }

    /// A runner whose `unshare` prints OUT for C's trial on KERNEL (None:
    /// it can't be run).
    fn says(kernel: &str, c: &Value, out: Option<&str>) -> FakeRunner {
        let key = format!("unshare {}", trial(kernel, c).join(" "));
        out.map_or_else(FakeRunner::default, |o| FakeRunner::default().with(&key, o))
    }

    /// `problems` of B in TREE: them, the notes, the commands run.
    fn ask(tree: &Tree, runner: FakeRunner, b: &Built) -> (Vec<Problem>, Vec<Note>, Vec<String>) {
        let calls = runner.calls.clone();
        let mut notes = Notes::new();
        let p = problems(&sys(tree, runner), &opts(&[]), &layout(), b, &mut notes);
        let calls = calls.borrow().clone();
        (p, notes.0, calls)
    }

    /// `ask` for C at the target, the trial printing OUT.
    fn check(kernel: &str, c: &Value, out: Option<&str>) -> (Vec<Problem>, Vec<Note>) {
        let (p, n, _) = ask(&rescue(kernel), says(kernel, c, out), &built(c, &[TARGET]));
        (p, n)
    }

    /// The one problem of C on KERNEL when the trial prints OUT.
    fn problem(kernel: &str, c: &Value, out: &str) -> Problem {
        let (mut p, n) = check(kernel, c, Some(out));
        assert!(p.len() == 1 && n.is_empty(), "{p:?} {n:?}");
        assert_eq!(p[0].code, ProblemCode::KernelCannotMount);
        p.remove(0)
    }

    fn doubts(kernel: &str, c: &Value) -> Vec<&'static str> {
        doubtful(c.get_str("type").unwrap(), c, kernel)
            .iter()
            .map(|f| f.name)
            .collect()
    }

    /// The mkfs of C's image without the features OFF.
    fn line(c: &Value, off: &[&Feature]) -> String {
        let (argv, _) = mkfs(c.get_str("type").unwrap(), &scratch(c, off)).unwrap();
        argv.join(" ")
    }

    // features

    #[test]
    fn what_a_kernel_need_not_have() {
        // autorewritten
        assert_eq!(doubts(DEB13, &pclos()), ["metadir"]);
        assert_eq!(doubts("6.13.0", &pclos()), [""; 0]);
        assert_eq!(doubts(NEW, &pclos()), [""; 0]);
        // Enterprise Linux 9's, whatever it has been given since.
        assert_eq!(
            doubts("5.14.0-611.el9.x86_64", &pclos()),
            ["metadir", "parent", "exchange", "nrext64"]
        );
        assert_eq!(doubts(DEB13, &xfs(&PCLOS)), [""; 0]);
        // casefold depends on how the kernel was built: always.
        let ext4 = fs(
            "ext4",
            &["has_journal", "orphan_file", "casefold", "verity"],
        );
        assert_eq!(doubts(NEW, &ext4), ["casefold"]);
        assert_eq!(doubts("4.19.0", &ext4), ["casefold", "verity"]);
        // btrfs's compat_ro features count.
        let btrfs = with(
            fs("btrfs", &["no_holes", "simple_quota"]),
            "compat_ro_features",
            vec!["free_space_tree", "block_group_tree"],
        );
        assert_eq!(
            doubts("5.14.0", &btrfs),
            ["simple_quota", "block_group_tree"]
        );
        // An XFS with crc isn't of the V4 format, whatever else it lacks.
        assert_eq!(doubts("custom", &fs("xfs", &["crc"])), [""; 0]);
        // Another type's features are none of its own.
        assert_eq!(
            doubts("custom", &fs("btrfs", &["casefold", "metadir"])),
            [""; 0]
        );
        assert_eq!(doubts("custom", &fs("jfs", &["casefold"])), [""; 0]);
    }

    /// A release that says nothing: every one the source has, the newest
    /// first, and what each needs.
    #[test]
    fn every_feature() {
        // autorewritten
        let all = |ty: &str| -> Vec<String> {
            let table = FEATURES.iter().find(|(t, _)| *t == ty).unwrap().1;
            // The table's backwards, so the order isn't the content's.
            let have: Vec<&str> = table.iter().rev().map(|f| f.name).collect();
            let c = with(fs(ty, &have), "version_flags", vec!["asciici"]);
            doubtful(ty, &c, "custom")
                .iter()
                .map(|f| format!("{}: {}", f.name, needs(&[f])))
                .collect()
        };
        assert_eq!(
            all("xfs"),
            [
                "asciici: a kernel built with CONFIG_XFS_SUPPORT_ASCII_CI",
                "the V4 format: a kernel built with CONFIG_XFS_SUPPORT_V4",
                "metadir: Linux 6.13 or newer",
                "parent: Linux 6.10 or newer",
                "exchange: Linux 6.10 or newer",
                "nrext64: Linux 5.19 or newer",
                "bigtime: Linux 5.10 or newer",
                "inobtcount: Linux 5.10 or newer",
                "reflink: Linux 4.9 or newer",
                "rmapbt: Linux 4.8 or newer",
                "sparse: Linux 4.2 or newer",
            ]
        );
        assert_eq!(
            all("ext4"),
            [
                "casefold: Linux 5.2 or newer, built with CONFIG_UNICODE",
                "verity: Linux 5.4 or newer",
                "large_dir: Linux 4.13 or newer",
                "ea_inode: Linux 4.13 or newer",
                "project: Linux 4.5 or newer",
                "metadata_csum_seed: Linux 4.4 or newer",
            ]
        );
        assert_eq!(
            all("btrfs"),
            [
                "simple_quota: Linux 6.7 or newer",
                "block_group_tree: Linux 6.1 or newer",
                "free_space_tree: Linux 4.5 or newer",
            ]
        );
        // casefold's release is each type's own.
        assert_eq!(
            all("f2fs"),
            ["casefold: Linux 5.4 or newer, built with CONFIG_UNICODE"]
        );
    }

    /// Of several, the newest release and every option.
    #[test]
    fn what_several_need() {
        // autorewritten
        let of = |ty: &str, f: &[&str]| needs(&doubtful(ty, &fs(ty, f), "custom"));
        assert_eq!(
            of("ext4", &["casefold", "verity"]),
            "Linux 5.4 or newer, built with CONFIG_UNICODE"
        );
        assert_eq!(
            of("btrfs", &["free_space_tree", "simple_quota"]),
            "Linux 6.7 or newer"
        );
        assert_eq!(
            of("xfs", &["sparse"]),
            "Linux 4.2 or newer, built with CONFIG_XFS_SUPPORT_V4"
        );
    }

    /// Every name in the table is one load asks mkfs for.
    #[test]
    fn mkfs_knows_every_feature() {
        // autorewritten
        let xfs_line = |c: &Value| commands::mkfs_xfs("d", c, None).join(" ");
        let asked = |ty: &str, f: &Feature| match ty {
            "ext4" => commands::EXT_SETTABLE.contains(&f.name),
            "f2fs" => commands::F2FS_SETTABLE.contains(&f.name),
            "btrfs" => commands::BTRFS_FEATURES.iter().any(|(sb, _)| *sb == f.name),
            // A version bit: -n version=ci.
            _ if f.name == XFS_ASCII_CI.name => {
                let on = xfs_line(&with(xfs(&[]), "version_flags", vec!["asciici"]));
                let off = xfs_line(&xfs(&[]));
                on == off.replace("parent=0", "parent=0,version=ci")
            }
            _ => {
                let n = f.lacks.unwrap_or(f.name);
                // With projid32bit, which a V4 XFS without it would also
                // name (projid32bit=0).
                let on = xfs_line(&xfs(&[n, "projid32bit"]));
                let off = xfs_line(&xfs(&["projid32bit"]));
                on == off.replace(&format!("{n}=0"), &format!("{n}=1")) && on != off
            }
        };
        for (ty, features) in &FEATURES {
            for f in *features {
                assert!(asked(ty, f), "{ty} {}", f.name);
            }
        }
    }

    // image

    /// What's left of C's fields for the image.
    fn kept(c: &Value) -> Vec<String> {
        let image = scratch(c, &[]);
        let fields = image.as_object().unwrap();
        fields.iter().map(|(key, _)| key.clone()).collect()
    }

    /// load's own mkfs, without the source's names and size.
    #[test]
    fn the_image() {
        // autorewritten
        assert_eq!(
            kept(&pclos()),
            [
                "type",
                "block_size",
                "sector_size",
                "inode_size",
                "log_version",
                "imax_pct",
                "dir_block_size",
                "features"
            ]
        );
        let ext4 = Obj::new()
            .set("type", "ext4")
            .set("uuid", "u-u")
            .set("label", "root")
            .set("block_size", 4096u64)
            .set("inode_size", 256u64)
            .set("blocks", 262_144u64)
            .set("inodes", 65536u64)
            .set("blocks_per_group", 32768u64)
            .set("flex_bg_size", 16u64)
            .set("hash_seed", "h-h")
            .set("raid_stride", 16u64)
            .set("raid_stripe_width", 32u64)
            .set("descriptor_size", 64u64)
            .set("reserved_gdt_blocks", 127u64)
            .set("orphan_file_blocks", 512u64)
            .set("reserved_blocks", 13107u64)
            // The trial's mount mustn't panic the rescue system.
            .set("errors_behavior", "panic")
            .set(
                "features",
                vec!["orphan_file", "resize_inode", "extent", "casefold"],
            )
            .build();
        assert_eq!(
            kept(&ext4),
            ["type", "block_size", "inode_size", "features"]
        );
        assert_eq!(
            line(&ext4, &[&casefold(5, 2)]),
            "mke2fs -F -q -t ext4 -O none,orphan_file,resize_inode,extent -b 4096 -I 256 ./i"
        );
        let btrfs = Obj::new()
            .set("type", "btrfs")
            .set("uuid", "u-u")
            .set("label", "root")
            .set("checksum", "crc32c")
            .set("node_size", 16384u64)
            .set("sector_size", 4096u64)
            .set("features", vec!["extended_iref", "simple_quota"])
            .set("compat_ro_features", vec!["block_group_tree"])
            .set("device", Obj::new().set("uuid", "d-d").build())
            .set("grub_env_block", Obj::new().set("a", "b").build())
            .build();
        assert_eq!(
            kept(&btrfs),
            [
                "type",
                "checksum",
                "node_size",
                "sector_size",
                "features",
                "compat_ro_features"
            ]
        );
        let newest = doubtful("btrfs", &btrfs, "5.14.0");
        let without_quota = "mkfs.btrfs -f -O extref,^skinny-metadata,^no-holes,^raid56,^raid1c34,^zoned,^squota,^free-space-tree,block-group-tree --csum crc32c -n 16384 -s 4096 ./i";
        assert_eq!(line(&btrfs, &newest[..1]), without_quota);
        // A compat_ro feature goes as well.
        assert_eq!(
            line(&btrfs, &newest),
            without_quota.replace(",block-group-tree", ",^block-group-tree")
        );
        let f2fs = Obj::new()
            .set("type", "f2fs")
            .set("uuid", "u-u")
            .set("encoding", "utf8")
            .set("segments_per_section", 4u64)
            .set("sections_per_zone", 2u64)
            .set("features", vec!["extra_attr", "casefold"])
            .build();
        assert_eq!(kept(&f2fs), ["type", "encoding", "features"]);
        assert_eq!(
            line(&f2fs, &[]),
            "mkfs.f2fs -f -q -O extra_attr,casefold -C utf8 ./i"
        );
        assert_eq!(
            line(&f2fs, &[&casefold(5, 4)]),
            "mkfs.f2fs -f -q -O extra_attr ./i"
        );
        // The images' sizes; load makes no other type on one.
        let mib = |ty: &str| mkfs(ty, &fs(ty, &[])).map(|(_, mib)| mib);
        assert_eq!(
            ["xfs", "btrfs", "ext4", "f2fs", "bcachefs", "ext3"].map(mib),
            [Some(512), Some(256), Some(64), Some(128), None, None]
        );
    }

    /// What isn't left out stays as it was, in its place.
    #[test]
    fn what_the_image_keeps() {
        // autorewritten
        let of = |text: &str, off: &[&Feature]| {
            scratch(&crate::json::parse(text).unwrap(), off).compact()
        };
        assert_eq!(
            of(
                r#"{"uuid":"u-u","type":"xfs","features":["crc",7,"asciici"],"version_flags":["asciici","attr"],"other":["asciici"],"compat_ro_features":"asciici"}"#,
                &[&XFS_ASCII_CI]
            ),
            r#"{"type":"xfs","features":["crc",7],"version_flags":["attr"],"other":["asciici"],"compat_ro_features":"asciici"}"#
        );
        assert_eq!(of(r#"["uuid"]"#, &[&XFS_V4]), r#"["uuid"]"#);
    }

    /// An XFS without the V4 format is one with what V5 has in its place.
    #[test]
    fn the_v4_image() {
        // autorewritten
        let c = v4();
        let full = "mkfs.xfs -f -m crc=0,finobt=0,rmapbt=0,reflink=0,inobtcount=0,bigtime=0,metadir=0 -i sparse=0,nrext64=0,size=256,exchange=0,maxpct=25 -n ftype=0,size=4096,parent=0 -b size=512 -s size=512 -l lazy-count=1,version=1 ./i";
        assert_eq!(line(&c, &[]), full);
        assert_eq!(
            line(&c, &[&XFS_V4]),
            full.replace("crc=0", "crc=1")
                .replace("size=256", "size=512")
                .replace("ftype=0", "ftype=1")
                .replace("-b size=512", "-b size=1024")
                .replace("version=1", "version=2")
        );
        assert!(
            line(&with(c, "dir_block_size", 512u64), &[&XFS_V4]).contains("ftype=1,size=1024,")
        );
        // Larger ones, and none, stay.
        let big = line(&with(xfs(&[]), "inode_size", 2048u64), &[&XFS_V4]);
        assert!(
            big.contains(" -m crc=1,")
                && big.contains("size=2048,")
                && big.contains(" -b size=4096 ")
                && big.ends_with(" lazy-count=1,version=2 ./i"),
            "{big}"
        );
        assert_eq!(
            line(&Obj::new().set("type", "xfs").build(), &[&XFS_V4]),
            "mkfs.xfs -f -m crc=1,finobt=0,rmapbt=0,reflink=0,inobtcount=0,bigtime=0,metadir=0 -i sparse=0,nrext64=0,exchange=0 -n ftype=1,parent=0 -l lazy-count=1 ./i"
        );
    }

    // trial

    /// What `unshare` is given.
    #[test]
    fn the_trial() {
        // autorewritten
        let c = pclos();
        let argv = trial(DEB13, &c);
        assert_eq!(argv[..5], ["-m", "-p", "-f", "sh", "-c"]);
        assert_eq!(argv[6..], ["bko-holt", "xfs", "256", "512", "20"]);
        // It ends itself before its time limit would end only unshare.
        assert!(Duration::from_secs(TRIAL_SECS + 5) < crate::sys::TIME_LIMIT);
        let made = |metadir: u8, parent: u8, exchange: u8| {
            format!(
                "/usr/sbin/mkfs.xfs -f -m crc=1,finobt=1,rmapbt=1,reflink=1,inobtcount=1,bigtime=1,metadir={metadir} -i sparse=1,nrext64=1,size=512,exchange={exchange},maxpct=25 -n ftype=1,size=4096,parent={parent} -b size=4096 -s size=512 -l lazy-count=1,version=2 ./i"
            )
        };
        let tries = |argv: &[String]| argv[5].strip_suffix(PROBE).unwrap().to_string();
        let full = made(1, 1, 1);
        assert_eq!(
            tries(&argv),
            format!(
                "tries() {{\ntry full {full} && return\ntry 1 {} || return\ntry again {full}\n}}\n",
                made(0, 1, 1)
            )
        );
        // Several: one fewer at a time, the newest first.
        assert_eq!(
            tries(&trial("6.6.0", &c)),
            format!(
                "tries() {{\ntry full {full} && return\ntry 1 {} ||\ntry 2 {} ||\ntry 3 {} || return\ntry again {full}\n}}\n",
                made(0, 1, 1),
                made(0, 0, 1),
                made(0, 0, 0)
            )
        );
        // The V4 format's, which is no feature to turn off.
        let c = v4();
        let full = format!("/usr/sbin/{}", line(&c, &[]));
        assert_eq!(
            tries(&trial(NEW, &c)),
            format!(
                "tries() {{\ntry full {full} && return\ntry 1 /usr/sbin/{} || return\ntry again {full}\n}}\n",
                line(&c, &[&XFS_V4])
            )
        );
        // Another type's name and size, and a word the shell must not split.
        let c = with(fs("btrfs", &["simple_quota"]), "checksum", "a b");
        let argv = trial("5.14.0", &c);
        assert_eq!(argv[6..], ["bko-holt", "btrfs", "256", "256", "20"]);
        assert!(
            argv[5].contains(" --csum 'a b' ./i && return\n"),
            "{}",
            argv[5]
        );
    }

    #[test]
    fn nothing_to_try() {
        // autorewritten
        let tree = rescue(DEB13);
        let c = pclos();
        let of = |ty: &str, doubts: &[&Feature]| {
            probe(&sys(&tree, FakeRunner::default()), ty, &c, doubts)
        };
        assert!(of("xfs", &[&XFS_V4]).is_some());
        assert_eq!(of("xfs", &[]), None);
        assert_eq!(of("bcachefs", &[&XFS_V4]), None);
        std::fs::remove_file(tree.p("/usr/sbin/mkfs.xfs")).unwrap();
        assert_eq!(of("xfs", &[&XFS_V4]), None);
    }

    /// What the trial printed on real systems (2026-12-02), and what it
    /// can't be told from.
    #[test]
    fn verdicts() {
        // autorewritten
        let v = |o: &str| verdict(Some(o));
        // Alpine 3.24's 6.18; Debian 13's 6.12.
        assert_eq!(v("full ok\n"), Verdict::Mounts);
        assert_eq!(v(REFUSED), Verdict::Cannot(1));
        assert_eq!(
            v("full mount\n1 mount\n2 mkfs\n3 ok\nagain mount\n"),
            Verdict::Cannot(3)
        );
        // What it has said before its time was over counts.
        assert_eq!(v(&format!("{REFUSED}time out\n")), Verdict::Cannot(1));
        assert_eq!(v("full ok\ntime out\n"), Verdict::Mounts);
        assert_eq!(v("full ok\n1 ok\nagain mount\n"), Verdict::Mounts);
        // White space around a line is nothing; a name's first line counts.
        assert_eq!(v(" full ok\r\n"), Verdict::Mounts);
        assert_eq!(
            v("full mount\nfull ok\n1 ok\nagain mount\n"),
            Verdict::Cannot(1)
        );
        assert_eq!(
            v("full mount\n2 ok\n1 ok\nagain mount\n"),
            Verdict::Cannot(2)
        );

        // Anything less is no reason to refuse.
        let not_run = "the trial couldn't be run (unshare), or didn't end";
        assert_eq!(verdict(None), Verdict::Unknown(not_run.into()));
        let no_setup = "the trial couldn't be set up (its namespaces, tmpfs or image)";
        let no_mkfs =
            "this system's mkfs couldn't make it on the trial's image, so format may fail too";
        let no_mount = "the trial's mount failed, with and without them, so for another reason (no loop device?)";
        let mounts_again = "the trial's mount failed, and then didn't fail again";
        let no_time = "the trial's mkfs and mounts weren't done in 20 seconds";
        for (out, why) in [
            ("", no_setup),
            ("full image\n", no_setup),
            ("full\n", no_setup),
            ("full  ok\n", no_setup),
            ("full ok then\n", no_setup),
            ("sh: 1: something else\n", no_setup),
            ("1 ok\nagain mount\n", no_setup),
            ("full mkfs\n1 mkfs\n", no_mkfs),
            ("full mkfs\n1 ok\nagain mkfs\n", no_mkfs),
            ("full mount\n", no_mount),
            ("full mount\n1 mount\n", no_mount),
            ("full mount\n1 mount\nagain mount\n", no_mount),
            ("full mount\nx ok\nagain mount\n", no_mount),
            ("full mount\n1 ok\n", mounts_again),
            ("full mount\n1 ok\nagain ok\n", mounts_again),
            ("full mount\n1 ok\nagain mkfs\n", mounts_again),
            ("full mount\n1 ok\nagain image\n", mounts_again),
            ("time out\n", no_time),
            ("time is over\n", no_time),
            ("full mkfs\ntime out\n", no_time),
            ("full mount\n1 mount\ntime out\n", no_time),
            ("full mount\n1 ok\ntime out\n", no_time),
        ] {
            assert_eq!(v(out), Verdict::Unknown(why.into()), "{out:?}");
        }
    }

    /// A trial's arguments with its mkfs.xfs at MKFS, and its tmpfs in DIR.
    fn moved(mut argv: Vec<String>, mkfs: &str, dir: &Path) -> Vec<String> {
        let place = "p=/mnt; [ -d \"$p\" ] || p=/tmp";
        assert!(argv[5].contains(place) && argv[5].contains("/usr/sbin/mkfs.xfs"));
        let dir = shell_quote(&dir.display().to_string());
        argv[5] =
            argv[5]
                .replace("/usr/sbin/mkfs.xfs", mkfs)
                .replacen(place, &format!("p={dir}"), 1);
        argv
    }

    /// The trial's script runs as `sh` runs it, with mkfs, mount and the rest
    /// standing in: what each failure prints, and in which order.
    #[test]
    fn the_script() {
        // autorewritten
        let dir = TempDir::new("kernelfs-sh");
        let (d, w) = (dir.path().display().to_string(), dir.path().join("w"));
        let fake = |name: &str, body: &str| {
            let p = dir.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            executable(&p);
        };
        // -o loop: refused where the image's mkfs had metadir=1 and the
        // kernel stands for one without it.
        fake(
            "mount",
            "echo \"mount $*\" >> \"$LOG\"
case \"$*\" in
*loop*) [ -z \"$KERNEL_OLD\" ] || ! grep -q metadir=1 args;;
*tmpfs*) [ -z \"$NO_TMPFS\" ];;
esac",
        );
        fake("umount", "echo \"umount $*\" >> \"$LOG\"");
        // It leaves its mark on the image, which the next try mustn't see.
        fake(
            "mkfs.xfs",
            "[ \"$(dd if=i bs=1 count=1)\" != x ] || echo used >> \"$LOG\"
printf x 1<> i
echo \"$*\" > args; echo chatter; [ -z \"$MKFS_OLD\" ]",
        );
        let argv = moved(trial(DEB13, &pclos()), "mkfs.xfs", &w);
        let log = dir.path().join("log");
        let run = |env: &[&str]| {
            let _ = std::fs::remove_dir_all(&w);
            let _ = std::fs::remove_file(&log);
            std::fs::create_dir(&w).unwrap();
            let o = std::process::Command::new("sh")
                .args(&argv[4..])
                .env("PATH", format!("{d}:/usr/bin:/bin:/usr/sbin:/sbin"))
                .env("LOG", &log)
                .envs(env.iter().map(|name| (name, "1")))
                .output()
                .unwrap();
            assert!(o.status.success(), "{o:?}");
            String::from_utf8(o.stdout).unwrap()
        };
        assert_eq!(run(&[]), "full ok\n");
        // No mount of it is seen outside, and the image has its size.
        let w = w.display();
        assert_eq!(
            std::fs::read_to_string(&log).unwrap(),
            format!(
                "mount --make-rprivate /\nmount -t tmpfs -o size=256m,mode=0700 bko-holt {w}\nmount -t xfs -o loop {w}/i {w}/m\numount {w}/m\n"
            )
        );
        assert_eq!(
            std::fs::metadata(format!("{w}/i")).unwrap().len(),
            512 << 20
        );
        let old = run(&["KERNEL_OLD"]);
        assert_eq!(old, REFUSED);
        assert_eq!(verdict(Some(&old)), Verdict::Cannot(1));
        assert!(!std::fs::read_to_string(&log).unwrap().contains("used"));
        assert_eq!(run(&["MKFS_OLD"]), "full mkfs\n1 mkfs\n");
        assert_eq!(run(&["KERNEL_OLD", "MKFS_OLD"]), "full mkfs\n1 mkfs\n");
        assert_eq!(run(&["NO_TMPFS"]), "");
        fake("dd", "exit 1");
        assert_eq!(run(&[]), "full image\n1 image\n");
    }

    /// A mkfs that never returns, and what it started: the trial says so when
    /// its time is over, and leaves no process (so no namespace either).
    #[cfg(target_os = "linux")]
    #[test]
    fn a_trial_that_hangs_leaves_nothing() {
        // autorewritten
        use std::process::{Command, Stdio};
        // As a user, in a user namespace: some systems have it off.
        let user = ["-U", "-r"];
        let able = Command::new("unshare")
            .args(user)
            .args(["-m", "-p", "-f", "true"])
            .stderr(Stdio::null())
            .status();
        if !able.is_ok_and(|s| s.success()) {
            crate::skip::skip("no user namespaces here");
            return;
        }
        let dir = TempDir::new("kernelfs-hang");
        let d = dir.path().display().to_string();
        let (mkfs, w) = (dir.path().join("mkfs.xfs"), dir.path().join("w"));
        std::fs::create_dir(&w).unwrap();
        // Its own path is in its command line, and its child's.
        std::fs::write(
            &mkfs,
            "#!/bin/sh\ntrap '' TERM HUP\nsh -c 'while :; do sleep 1; done' \"$0\" &\nwhile :; do sleep 1; done\n",
        )
        .unwrap();
        executable(&mkfs);
        let mkfs = shell_quote(&mkfs.display().to_string());
        let mut argv = moved(trial(DEB13, &pclos()), &mkfs, &w);
        *argv.last_mut().unwrap() = "2".to_string();
        let left = || -> Vec<String> {
            std::fs::read_dir("/proc")
                .unwrap()
                .flatten()
                .filter_map(|e| std::fs::read(e.path().join("cmdline")).ok())
                .map(|c| String::from_utf8_lossy(&c).replace('\0', " "))
                .filter(|c| c.contains(&d))
                .collect()
        };
        let start = || {
            let child = Command::new("unshare")
                .args(user)
                .args(&argv)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            std::thread::sleep(Duration::from_secs(1));
            child
        };
        let child = start();
        // The mkfs and its child are at it.
        let running = left();
        assert!(
            running.iter().filter(|c| c.contains("/mkfs.xfs")).count() >= 3,
            "{running:?}"
        );
        let out = child.wait_with_output().unwrap();
        let out = String::from_utf8(out.stdout).unwrap();
        assert_eq!(out, "time out\n");
        assert!(matches!(verdict(Some(&out)), Verdict::Unknown(_)));
        assert_eq!(left(), [""; 0]);
        // Nobody reads it any more (bko-holt was killed); nor is unshare
        // there (the time limit ended it).
        for unshare_too in [false, true] {
            let mut child = start();
            drop(child.stdout.take());
            if unshare_too {
                child.kill().unwrap();
            }
            assert!(!left().is_empty());
            let gone = (0..100).any(|_| {
                std::thread::sleep(Duration::from_millis(100));
                left().is_empty()
            });
            let _ = child.wait();
            assert!(gone, "{:?}", left());
        }
        // And its tmpfs was never seen here.
        let here = std::fs::read_to_string("/proc/self/mountinfo").unwrap();
        assert!(!here.contains(&d), "{here}");
    }

    // system

    /// Whether the kernel has the type at all, asked of a bcachefs, which
    /// has no feature to try.
    #[test]
    fn a_kernel_without_the_type() {
        // autorewritten
        let c = fs("bcachefs", &[]);
        let b = built(&c, &[TARGET]);
        let modprobe = ["modprobe -q fs-bcachefs"];
        let dep = |dir: &str| format!("{dir}/{NEW}/modules.dep");
        let (lib, usr, nixos) = (
            dep("/lib/modules"),
            dep("/usr/lib/modules"),
            dep("/run/booted-system/kernel-modules/lib/modules"),
        );
        // Its module list was read, hasn't it, and modprobe brought none.
        for list in [&lib, &usr, &nixos] {
            let tree = rescue(NEW);
            // (Others' names that hold its own aren't it.)
            tree.file(list, "fs/xfs.ko.xz: fs/bcachefs/x.ko fs/xbcachefs.ko\n");
            let (p, n, calls) = ask(&tree, FakeRunner::default(), &b);
            assert!(n.is_empty() && calls == modprobe, "{n:?} {calls:?}");
            assert_eq!(p.len(), 1, "{list}");
            assert_eq!(p[0].code, ProblemCode::KernelCannotMount);
            assert_eq!(
                p[0].to_json().compact(),
                r#"{"code":"kernel_cannot_mount","text":"/dev/vdb3 (bcachefs, mounted at /): this system's kernel (7.2.12+deb13-amd64) has no bcachefs (not in /proc/filesystems, no such module, and modprobe fs-bcachefs brought none), so it couldn't mount what load would make: start a rescue system with a kernel that has bcachefs","dev":"/dev/vdb3","type":"bcachefs","mount":"/","features":[],"kernel":"7.2.12+deb13-amd64","needs":"a kernel that has bcachefs"}"#
            );
        }
        // The module is there (DKMS's, not loaded yet), or named by one that
        // needs it; an empty list is none.
        for (list, text) in [
            (&lib, "updates/dkms/bcachefs.ko.xz: kernel/lib/xor.ko\n"),
            (&usr, "kernel/a.ko: kernel/fs/bcachefs/bcachefs.ko\n"),
        ] {
            let tree = rescue(NEW);
            tree.file(&lib, "\n").file(list, text);
            let (p, n, calls) = ask(&tree, FakeRunner::default(), &b);
            assert!(p.is_empty() && n.is_empty() && calls.is_empty(), "{text}");
        }
        // The kernel has it, or has it once modprobe was run: the last word
        // of a line, whole.
        for (before, after, calls) in [
            ("nodev\tsysfs\n\tbcachefs\n", "", &[][..]),
            ("\tbcachefs2\nbcachefs x\n", "\tbcachefs\n", &modprobe),
        ] {
            let tree = rescue(NEW);
            tree.file("/proc/filesystems", before).file(&lib, "a.ko:\n");
            let list = tree.p("/proc/filesystems");
            let runner = FakeRunner {
                act: Some(std::rc::Rc::new(move |_, _| {
                    std::fs::write(&list, after).unwrap();
                })),
                ..FakeRunner::default()
            };
            let (p, n, ran) = ask(&tree, runner, &b);
            assert!(p.is_empty() && n.is_empty(), "{p:?} {n:?}");
            assert_eq!(ran, calls);
        }
    }

    /// The types it's asked of: a kernel with none of them lacks these.
    #[test]
    fn whose_driver_is_asked_for() {
        // autorewritten
        let tree = rescue(NEW);
        tree.file("/proc/filesystems", "nodev\tsysfs\n")
            .file(&format!("/lib/modules/{NEW}/modules.dep"), "a.ko:\n");
        let lacks = |ty: &&str| {
            let format = vec![Cmd::read_back(DEV, &fs(ty, &["crc"]))];
            let b = stages(format, vec![mount(DEV, TARGET)]);
            let (p, n, calls) = ask(&tree, FakeRunner::default(), &b);
            assert!(n.is_empty() && calls.len() == p.len(), "{n:?} {calls:?}");
            !p.is_empty()
        };
        let asked = [
            "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "nilfs2", "jfs", "vfat",
        ];
        assert!(asked.iter().all(lacks));
        // An ext2's or ext3's can be ext4's.
        assert!(!["ext2", "ext3", "swap"].iter().any(lacks));
    }

    /// Where the driver can't be told, that's said, and the features are
    /// tried all the same.
    #[test]
    fn a_driver_that_cannot_be_told() {
        // autorewritten
        let bcachefs = built(&fs("bcachefs", &[]), &[TARGET]);
        let why = |n: &[Note]| -> Vec<String> {
            n.iter()
                .filter_map(|n| n.str_field("why").map(String::from))
                .collect()
        };
        // No module list (a monolithic kernel, or one updated underneath).
        let tree = rescue(NEW);
        let (p, n, _) = ask(&tree, FakeRunner::default(), &bcachefs);
        assert!(p.is_empty() && n.len() == 1, "{p:?} {n:?}");
        assert_eq!(
            n[0].to_json().compact(),
            r#"{"code":"kernel_mount_unchecked","text":"/dev/vdb3 (bcachefs, mounted at /): whether this system's kernel (7.2.12+deb13-amd64) can mount bcachefs wasn't checked: bcachefs isn't in /proc/filesystems, and the kernel's module list couldn't be read; if it can't, the mount stage fails, after the format","dev":"/dev/vdb3","type":"bcachefs","features":[],"kernel":"7.2.12+deb13-amd64","why":"driver"}"#
        );
        // No modprobe to ask with.
        tree.file(&format!("/lib/modules/{NEW}/modules.dep"), "a.ko:\n");
        let (p, n, _) = ask(&tree, FakeRunner::default().without("modprobe"), &bcachefs);
        assert!(p.is_empty() && why(&n) == ["driver"], "{p:?} {n:?}");
        // Not even /proc/filesystems: nothing to say.
        std::fs::remove_file(tree.p("/proc/filesystems")).unwrap();
        let (p, n, calls) = ask(&tree, FakeRunner::default(), &bcachefs);
        assert!(p.is_empty() && n.is_empty() && calls.is_empty());
        let c = pclos();
        let tree = rescue(DEB13);
        tree.file("/proc/filesystems", "\text4\n");
        let b = built(&c, &[TARGET]);
        let (p, n, calls) = ask(&tree, FakeRunner::default(), &b);
        assert!(p.is_empty() && calls.len() == 2, "{p:?} {calls:?}");
        assert_eq!(why(&n), ["driver", "trial"]);
        let (p, n, _) = ask(&tree, says(DEB13, &c, Some(REFUSED)), &b);
        assert!(p.len() == 1 && why(&n) == ["driver"], "{p:?} {n:?}");
        // A kernel known to lack the type isn't tried.
        tree.file(&format!("/lib/modules/{DEB13}/modules.dep"), "a.ko:\n");
        let (p, n, calls) = ask(&tree, FakeRunner::default(), &b);
        assert!(p.len() == 1 && n.is_empty(), "{p:?} {n:?}");
        assert_eq!(calls, ["modprobe -q fs-xfs"]);
    }

    #[test]
    fn available_memory() {
        // autorewritten
        let tree = rescue(DEB13);
        let of = || available_kib(&sys(&tree, FakeRunner::default()));
        assert_eq!(of(), None);
        for (text, kib) in [
            (
                "MemTotal:         497412 kB\nMemAvailable:     201000 kB\n",
                Some(201_000),
            ),
            ("MemAvailable:7", Some(7)),
            ("MemTotal: 5 kB\n", None),
            (" MemAvailable: 5 kB\n", None),
            ("MemAvailable: 5 MB\n", None),
            ("MemAvailable: kB\n", None),
            // The first line decides.
            ("MemAvailable: x\nMemAvailable: 5 kB\n", None),
        ] {
            tree.file("/proc/meminfo", text);
            assert_eq!(of(), kib, "{text:?}");
        }
    }

    /// Too little memory for it: not tried, and said for each filesystem.
    #[test]
    fn too_little_memory() {
        // autorewritten
        let c = pclos();
        let tree = rescue(DEB13);
        let mut b = built(&c, &[TARGET]);
        let format = b.stages[0].1.clone();
        b.stages[0].1.extend(format);
        let with_kib = |kib: u64| {
            tree.file("/proc/meminfo", format!("MemAvailable: {kib} kB\n"));
            ask(&tree, says(DEB13, &c, Some(REFUSED)), &b)
        };
        let (p, n, calls) = with_kib(384 * 1024 - 1);
        assert!(p.is_empty() && calls.is_empty(), "{p:?} {calls:?}");
        assert_eq!(n.len(), 2);
        for n in n {
            assert_eq!(
                n.to_json().compact(),
                r#"{"code":"kernel_mount_unchecked","text":"/dev/vdb3 (xfs, mounted at /): whether this system's kernel (6.12.118+deb13-amd64) can mount xfs with metadir wasn't checked: under 384 MiB of memory is available for the trial; if it can't, the mount stage fails, after the format","dev":"/dev/vdb3","type":"xfs","features":["metadir"],"kernel":"6.12.118+deb13-amd64","why":"memory"}"#
            );
        }
        let (p, n, calls) = with_kib(384 * 1024);
        assert_eq!((p.len(), n.len(), calls.len()), (2, 0, 1));
    }

    // findings

    /// A mount run by `sh -c '...; exec "$@"' sh mount ...` (openKylin's
    /// mount points the physical root lacks, load/ostree.rs
    /// `ostree_absent_mount_cmds`) is a mount of what format made.
    #[test]
    fn a_guarded_mount_counts() {
        let mut b = built(&pclos(), &[TARGET]);
        let guarded = &mut b.stages[1].1[1].argv;
        let sh = ["sh", "-c", "[ ! -e /x ] || exit 0; exec \"$@\"", "sh"];
        guarded.splice(..0, sh.map(String::from));
        assert_eq!(dirs(&b), [[TARGET]]);
        // Another script is no mount.
        b.stages[1].1[1].argv[2] = "exec \"$@\"; true".into();
        assert!(made(&b).is_empty());
    }

    fn dirs(b: &Built) -> Vec<Vec<&str>> {
        made(b).into_iter().map(|m| m.dirs).collect()
    }

    /// What format makes and something mounts, by whichever of its devices.
    #[test]
    fn what_is_made_and_mounted() {
        // autorewritten
        let c = fs("btrfs", &[]);
        let mkfs = |words: &[&str]| Cmd::new(words);
        let back = |dev: &str| Cmd::read_back(dev, &c);
        // Of two devices, mounted by the second; the next mkfs is another's.
        let b = stages(
            vec![
                mkfs(&["mkfs.btrfs", "-f", "/dev/vda1", "/dev/vdb1"]),
                mkfs(&["wipefs", "/dev/vda1", "/dev/vdc1"]),
                back("/dev/vda1"),
                mkfs(&["mke2fs", "-F", "/dev/vdc1"]),
                back("/dev/vda1"),
                back("/dev/vdc1"),
            ],
            vec![mount("/dev/vdb1", "/t/b"), mount("/dev/vdc1", "/t/c")],
        );
        assert_eq!(dirs(&b), [["/t/b"], ["/t/c"]]);
        // Its other words are no devices.
        let b = stages(
            vec![
                mkfs(&["bcachefs", "format", "rw", "/dev/vda1", "/dev/vdb1"]),
                back("/dev/vda1"),
            ],
            vec![mount("/dev/vdb1", "/t/b"), mount("/dev/vdc1", "/t/c")],
        );
        assert_eq!(dirs(&b), [["/t/b"]]);
        // Every stage's mounts, each time; a filesystem of no type is none.
        let mut b = stages(
            vec![back(DEV), Cmd::read_back(DEV, &Obj::new().build())],
            vec![mount(DEV, "/t"), mount(DEV, "/t"), Cmd::new(&["ls", DEV])],
        );
        b.stages.push((Stage::Boot, vec![mount(DEV, "/t/x")]));
        assert_eq!(dirs(&b), [["/t", "/t", "/t/x"]]);
    }

    /// The mount point that's named: in the restored system, and the nearest
    /// its root.
    #[test]
    fn the_mount_point() {
        // autorewritten
        let c = fs("bcachefs", &[]);
        let tree = rescue(NEW);
        tree.file(&format!("/lib/modules/{NEW}/modules.dep"), "a.ko:\n");
        for (dirs, named) in [
            (&["/mnt/bko-target"][..], "/"),
            (&["/mnt/bko-target/srv"], "/srv"),
            (&["/mnt/bko-target/home", "/mnt/bko-target/srv"], "/srv"),
            (&["/mnt/bko-target/opt", "/mnt/bko-target/srv"], "/opt"),
            (&["/mnt/bko-target/var/x", "/a", "/mnt/bko-target"], "/"),
            // Nowhere in it: the last, whole.
            (&["/mnt/a", "/mnt/pool"], "/mnt/pool"),
        ] {
            let (p, _, _) = ask(&tree, FakeRunner::default(), &built(&c, dirs));
            assert_eq!(p[0].str_field("mount"), Some(named), "{dirs:?}");
            let what = format!("/dev/vdb3 (bcachefs, mounted at {named}): ");
            assert!(p[0].text.starts_with(&what), "{}", p[0].text);
        }
    }

    #[test]
    fn a_kernel_that_cannot_mount_it_is_refused() {
        // autorewritten
        let c = pclos();
        assert_eq!(
            problem(DEB13, &c, REFUSED).to_json().compact(),
            r#"{"code":"kernel_cannot_mount","text":"/dev/vdb3 (xfs, mounted at /): this system's kernel (6.12.118+deb13-amd64) can't mount xfs with metadir, which the source's has (tried on an image in memory: with it the mount fails, without it it doesn't): start a rescue system with Linux 6.13 or newer","dev":"/dev/vdb3","type":"xfs","mount":"/","features":["metadir"],"kernel":"6.12.118+deb13-amd64","needs":"Linux 6.13 or newer"}"#
        );
        // --reformat's new filesystem, held to what it chose.
        for from in [Value::from("ext4"), Value::Null] {
            let p = problem(DEB13, &with(c.clone(), "reformatted_from", from), REFUSED);
            assert!(
                p.text.contains("metadir, which --reformat makes it with ("),
                "{}",
                p.text
            );
        }
        // Only those it had to be made without are named.
        let of = |n: usize| {
            let out = format!("full mount\n{n} ok\nagain mount\n");
            problem("5.14.0", &c, &out)
        };
        let features = |p: &Problem| p.field("features").unwrap().compact();
        assert_eq!(features(&of(2)), r#"["metadir","parent"]"#);
        let all = r#"["metadir","parent","exchange","nrext64"]"#;
        assert_eq!(features(&of(4)), all);
        assert_eq!(features(&of(5)), all);
        assert_eq!(features(&of(0)), "[]");
        for (n, them) in [(0, "without them"), (1, "without it"), (2, "without them")] {
            assert!(of(n).text.contains(them), "{n}");
        }
    }

    #[test]
    fn a_kernel_that_mounts_it_is_not() {
        // autorewritten
        let c = pclos();
        // A vendor's 6.12 with metadir: it mounted.
        let (p, n) = check(DEB13, &c, Some("full ok\n"));
        assert!(p.is_empty() && n.is_empty(), "{p:?} {n:?}");
        let nothing_run = |tree: &Tree, b: &Built| {
            let (p, n, calls) = ask(tree, FakeRunner::default(), b);
            p.is_empty() && n.is_empty() && calls.is_empty()
        };
        let b = built(&c, &[TARGET]);
        // By its version it has them all.
        assert!(nothing_run(&rescue(NEW), &b));
        // Nor for an XFS with nothing newer than the kernel, nor one nothing
        // mounts, nor on one mounted already (restore's run of the checks).
        let tree = rescue(DEB13);
        assert!(nothing_run(&tree, &built(&xfs(&PCLOS), &[TARGET])));
        assert!(nothing_run(&tree, &built(&c, &[])));
        let mounted = |ty: &str, dir: &str| {
            tree.file(
                "/proc/self/mountinfo",
                format!("60 26 252:19 / {dir} rw,relatime shared:9 - {ty} {DEV} rw\n"),
            );
        };
        mounted("xfs", TARGET);
        assert!(nothing_run(&tree, &b));
        // Another type there, or this one elsewhere, isn't it.
        mounted("ext4", TARGET);
        assert!(!nothing_run(&tree, &b));
        mounted("xfs", "/mnt");
        assert!(!nothing_run(&tree, &b));
        // No mkfs here: missing_tools' problem, nothing to try.
        std::fs::remove_file(tree.p("/usr/sbin/mkfs.xfs")).unwrap();
        assert!(nothing_run(&tree, &b));
    }

    #[test]
    fn what_cannot_be_told_is_a_note() {
        // autorewritten
        let c = pclos();
        for (out, why) in [
            (None, "couldn't be run"),
            (Some(""), "couldn't be set up"),
            (Some("full mount\n1 ok\ntime out\n"), "in 20 seconds"),
            (Some("time out\n"), "in 20 seconds"),
            (Some("full mkfs\n"), "mkfs couldn't make it"),
            (Some("full mount\n1 mount\n"), "no loop device?"),
            (
                Some("full mount\n1 ok\nagain ok\n"),
                "didn't fail again; if it can't, the mount stage fails, after the format",
            ),
        ] {
            let (p, n) = check(DEB13, &c, out);
            assert!(p.is_empty() && n.len() == 1, "{out:?}: {p:?} {n:?}");
            assert_eq!(n[0].code, NoteCode::KernelMountUnchecked);
            assert!(n[0].text.contains(why), "{}", n[0].text);
            assert_eq!(n[0].str_field("why"), Some("trial"));
            assert_eq!(n[0].field("features").unwrap().compact(), r#"["metadir"]"#);
        }
        let (_, n) = check("6.6.0", &c, None);
        let of = " can mount xfs with metadir, parent, exchange wasn't checked: ";
        assert!(n[0].text.contains(of), "{}", n[0].text);
    }

    /// Only the running Linux, as root.
    #[test]
    fn not_for_another_system() {
        // autorewritten
        let c = pclos();
        let tree = rescue(DEB13);
        let refused = |s: &Sys, o: &[&str], l: &Layout| {
            let mut n = Notes::new();
            let p = problems(s, &opts(o), l, &built(&c, &[TARGET]), &mut n);
            assert!(n.0.is_empty(), "{:?}", n.0);
            !p.is_empty()
        };
        let runner = || says(DEB13, &c, Some(REFUSED));
        let s = sys(&tree, runner());
        assert!(refused(&s, &[], &layout()));
        assert!(!refused(&s, &["--sysroot", "/tmp"], &layout()));
        // Nothing of it is left to make or mount; what's there may still
        // have to be closed.
        for (stage, checked) in [
            ("partition", true),
            ("format", true),
            ("mount", true),
            ("restore", false),
            ("boot", false),
            ("close", false),
        ] {
            let only = ["--repo", "/srv/r", "--only", stage];
            assert_eq!(refused(&s, &only, &layout()), checked, "{stage}");
        }
        // Redox's and Genode's are made on Linux, by its tools.
        for (family, checked) in [("freebsd", false), ("redox", true), ("genode", true)] {
            let mut l = layout();
            l.v.at_mut(&["os"]).unwrap().put("family", family);
            assert_eq!(refused(&s, &[], &l), checked, "{family}");
        }
        let user = Sys::new(tree.root(), Box::new(runner()), false);
        assert!(!refused(&user, &[], &layout()));
        tree.file("/proc/sys/kernel/osrelease", "\n");
        assert!(!refused(&s, &[], &layout()));
        std::fs::remove_file(tree.p("/proc/sys/kernel/osrelease")).unwrap();
        assert!(!refused(&s, &[], &layout()));
    }

    /// Two filesystems of one kind are one trial, and two problems.
    #[test]
    fn one_trial_for_the_same() {
        // autorewritten
        let c = pclos();
        let other = with(c.clone(), "uuid", "b0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf");
        let two = |other: &Value| {
            let dev = "/dev/vdc1";
            let b = stages(
                vec![Cmd::read_back(DEV, &c), Cmd::read_back(dev, other)],
                vec![mount(dev, "/mnt/bko-target/srv"), mount(DEV, TARGET)],
            );
            let (p, n, calls) = ask(&rescue(DEB13), says(DEB13, &c, Some(REFUSED)), &b);
            let refused: Vec<String> = p
                .iter()
                .filter_map(|p| p.str_field("dev").map(String::from))
                .collect();
            (refused, n.len(), calls.len())
        };
        // In the order format makes them.
        assert_eq!(two(&other), (vec![DEV.into(), "/dev/vdc1".into()], 0, 1));
        // One made otherwise has its own (which can't be run here).
        let other = with(other, "inode_size", 1024u64);
        assert_eq!(two(&other), (vec![DEV.into()], 1, 2));
    }

    /// XFS's V4 format is in doubt whatever the release.
    #[test]
    fn a_kernel_without_the_v4_format() {
        // autorewritten
        let c = v4();
        for kernel in ["3.10.0", DEB13, NEW, "custom"] {
            assert_eq!(doubts(kernel, &c), ["the V4 format"], "{kernel}");
        }
        assert!(!doubts(DEB13, &pclos()).contains(&"the V4 format"));
        // Rocky 10's.
        assert_eq!(
            problem(NEW, &c, REFUSED).to_json().compact(),
            r#"{"code":"kernel_cannot_mount","text":"/dev/vdb3 (xfs, mounted at /): this system's kernel (7.2.12+deb13-amd64) can't mount xfs with the V4 format, which the source's has (tried on an image in memory: with it the mount fails, without it it doesn't): start a rescue system with a kernel built with CONFIG_XFS_SUPPORT_V4","dev":"/dev/vdb3","type":"xfs","mount":"/","features":["the V4 format"],"kernel":"7.2.12+deb13-amd64","needs":"a kernel built with CONFIG_XFS_SUPPORT_V4"}"#
        );
        // Debian's.
        let (p, n) = check(NEW, &c, Some("full ok\n"));
        assert!(p.is_empty() && n.is_empty(), "{p:?} {n:?}");
        // An mkfs.xfs that makes no V4 any more, a V5 that doesn't mount
        // either, no answer.
        for out in [
            Some("full mkfs\n1 ok\nagain mkfs\n"),
            Some("full mount\n1 mkfs\n"),
            Some("full mount\n1 mount\n"),
            Some("time out\n"),
            None,
        ] {
            let (p, n) = check(NEW, &c, out);
            assert!(p.is_empty() && n.len() == 1, "{out:?}: {p:?} {n:?}");
            assert_eq!(n[0].code, NoteCode::KernelMountUnchecked);
            assert!(
                n[0].text.contains("can mount xfs with the V4 format "),
                "{}",
                n[0].text
            );
        }
    }

    /// XFS's ASCII case-insensitive names (a version bit) are in doubt
    /// whatever the release, ahead of the V4 format, and a kernel built
    /// without `CONFIG_XFS_SUPPORT_ASCII_CI` (Debian's 6.19) is refused.
    #[test]
    fn ascii_ci_names() {
        // autorewritten
        // RHEL 6's: V4, 16-bit project IDs, case-insensitive.
        let mut c = v4();
        c.put("features", vec!["lazysbcount", "attr2"]);
        c.put(
            "version_flags",
            vec!["attr", "nlink", "asciici", "morebits"],
        );
        for kernel in ["3.10.0", DEB13, NEW, "custom"] {
            assert_eq!(doubts(kernel, &c), ["asciici", "the V4 format"], "{kernel}");
        }
        let v5 = with(pclos(), "version_flags", vec!["asciici"]);
        assert_eq!(doubts(NEW, &v5), ["asciici"]);
        assert_eq!(doubts(DEB13, &v5), ["asciici", "metadir"]);
        let full = "mkfs.xfs -f -m crc=0,finobt=0,rmapbt=0,reflink=0,inobtcount=0,bigtime=0,metadir=0 -i sparse=0,nrext64=0,size=256,exchange=0,projid32bit=0,maxpct=25 -n ftype=0,size=4096,parent=0,version=ci -b size=512 -s size=512 -l lazy-count=1,version=1 ./i";
        assert_eq!(line(&c, &[]), full);
        assert_eq!(line(&c, &[&XFS_ASCII_CI]), full.replace(",version=ci", ""));
        assert_eq!(
            problem(NEW, &c, REFUSED).text,
            "/dev/vdb3 (xfs, mounted at /): this system's kernel (7.2.12+deb13-amd64) can't mount xfs with asciici, which the source's has (tried on an image in memory: with it the mount fails, without it it doesn't): start a rescue system with a kernel built with CONFIG_XFS_SUPPORT_ASCII_CI"
        );
        // Without the V4 format as well.
        let p = problem(NEW, &c, "full mount\n1 mount\n2 ok\nagain mount\n");
        assert!(
            p.text.ends_with("can't mount xfs with asciici, the V4 format, which the source's has (tried on an image in memory: with them the mount fails, without them it doesn't): start a rescue system with a kernel built with CONFIG_XFS_SUPPORT_ASCII_CI and CONFIG_XFS_SUPPORT_V4"),
            "{}",
            p.text
        );
        let (p, n) = check(NEW, &c, Some("full ok\n"));
        assert!(p.is_empty() && n.is_empty(), "{p:?} {n:?}");
    }
}
