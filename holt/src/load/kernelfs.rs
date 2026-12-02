//! plan's check that the kernel load runs on can mount what format makes
//! (layload.md, "Feature sets"): a filesystem is made with the source's own
//! features, and a rescue system's kernel older than one of them would fail
//! in the mount stage, with the target already overwritten.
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
use super::commands::{self, Built};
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
    /// The first Linux release with it.
    since: (u32, u32),
    /// The kernel option it needs whatever the release: it's always tried.
    config: Option<&'static str>,
}

const fn feature(name: &'static str, major: u32, minor: u32) -> Feature {
    Feature {
        name,
        since: (major, minor),
        config: None,
    }
}

const CASEFOLD: Feature = Feature {
    name: "casefold",
    since: (5, 2),
    config: Some("CONFIG_UNICODE"),
};

/// By type, those load asks mkfs for.
const FEATURES: [(&str, &[Feature]); 4] = [
    (
        "xfs",
        &[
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
            CASEFOLD,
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
    ("f2fs", &[CASEFOLD]),
];

/// The types whose driver the kernel must have at all (ext2's and ext3's
/// can be ext4's).
const DRIVERS: [&str; 8] = [
    "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "nilfs2", "jfs", "vfat",
];

/// What the image's filesystem is made without: what names the source's, and
/// its size and what follows from it.  (A second XFS or btrfs of a UUID
/// that's mounted wouldn't mount.)
const LEFT_OUT: [&str; 22] = [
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
];

/// The memory the image and its tmpfs can take, and what must be free for it.
const TMPFS_MIB: u32 = 256;
const FREE_MIB: u64 = 384;

/// The image's path for mkfs, in the tmpfs.
const IMAGE: &str = "./i";

/// A filesystem format makes and a stage mounts.
struct Made<'a> {
    dev: &'a str,
    ty: &'a str,
    content: &'a Value,
    /// Where load mounts it.
    dirs: Vec<&'a str>,
}

/// The filesystems in BUILT that format makes (each has its read-back) and
/// that a mount command names: one load never mounts can't fail to.
fn made(built: &Built) -> Vec<Made<'_>> {
    let mut out = Vec::new();
    let mut prev: &[String] = &[];
    for c in built.stage(Stage::Format) {
        let Some((dev, content)) = &c.check else {
            if c.argv
                .first()
                .is_some_and(|p| p.starts_with("mkfs.") || p == "mke2fs" || p == "bcachefs")
            {
                prev = &c.argv;
            }
            continue;
        };
        // A btrfs of several devices can be mounted by any of them.
        let mut devs = vec![dev.as_str()];
        if prev.contains(dev) {
            devs.extend(
                prev.iter()
                    .map(String::as_str)
                    .filter(|a| a.starts_with("/dev/")),
            );
        }
        let dirs: Vec<&str> = built
            .stages
            .iter()
            .flat_map(|(_, cmds)| cmds)
            .filter(|m| m.argv.first().is_some_and(|p| p == "mount"))
            .filter(|m| m.argv.iter().any(|a| devs.contains(&a.as_str())))
            .filter_map(|m| m.argv.last().map(String::as_str))
            .collect();
        if let (Some(ty), false) = (content.get("type").and_then(Value::as_str), dirs.is_empty()) {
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

/// The features of C (a TY) that a Linux KERNEL needn't have, by its
/// release (all of them when it can't be read): the newest first, those that
/// depend on how it was built before them.
fn doubtful(ty: &str, c: &Value, kernel: &str) -> Vec<&'static Feature> {
    let have = super::readback::features(c);
    let release = super::reformat::kernel_version(kernel);
    let mut out: Vec<&Feature> = FEATURES
        .iter()
        .filter(|(t, _)| *t == ty)
        .flat_map(|(_, f)| f.iter())
        .filter(|f| have.iter().any(|h| h == f.name))
        .filter(|f| f.config.is_some() || release.is_none_or(|r| r < f.since))
        .collect();
    out.sort_by_key(|f| std::cmp::Reverse((f.config.is_some(), f.since)));
    out
}

/// C for the image: without its names and its size (`LEFT_OUT`), nor the
/// features OFF.
fn scratch(c: &Value, off: &[&Feature]) -> Value {
    let Value::Obj(kv) = c else {
        return c.clone();
    };
    let is_off = |f: &str| off.iter().any(|o| o.name == f);
    Value::Obj(
        kv.iter()
            .filter(|(k, _)| !LEFT_OUT.contains(&k.as_str()))
            // mkfs.f2fs -C turns casefold on by itself.
            .filter(|(k, _)| !(k == "encoding" && is_off(CASEFOLD.name)))
            .map(|(k, v)| {
                let v = match v {
                    Value::Arr(a) if k == "features" || k == "compat_ro_features" => Value::Arr(
                        a.iter()
                            .filter(|f| !f.as_str().is_some_and(is_off))
                            .cloned()
                            .collect(),
                    ),
                    v => v.clone(),
                };
                (k.clone(), v)
            })
            .collect(),
    )
}

/// load's own mkfs command for C on the image, and the image's size in MiB
/// (mkfs.xfs makes none under 300, and zeroes a log of 64).
fn mkfs(ty: &str, c: &Value) -> Option<(Vec<String>, u32)> {
    Some(match ty {
        "xfs" => (commands::mkfs_xfs(IMAGE, c, None), 512),
        "btrfs" => (
            commands::mkfs_btrfs(&[IMAGE.to_string()], c, &Value::Null),
            256,
        ),
        "ext4" => (commands::mke2fs(IMAGE, c), 64),
        "f2fs" => (commands::mkfs_f2fs(IMAGE, c), 128),
        _ => return None,
    })
}

/// What `unshare` runs in a mount namespace of its own, where the tmpfs, the
/// image and its mount are: no other process sees them, and they're gone
/// with the namespace however the script ends.  (The image's loop device
/// goes with its mount: mount -o loop makes it so.)  It prints a line for
/// each try, "NAME ok", or "NAME mkfs", "NAME mount": which of them failed.
const PROBE: &str = r#"p=/mnt; [ -d "$p" ] || p=/tmp
mount --make-rprivate / && mount -t tmpfs -o size="$2"m,mode=0700 bko-holt "$p" && cd "$p" && mkdir m || exit 3
t=$1; mb=$3
try() {
n=$1; shift; rm -f i
dd if=/dev/zero of=i bs=1048576 count=0 seek="$mb" || { echo "$n image"; return 1; }
"$@" >&2 || { echo "$n mkfs"; return 1; }
mount -t "$t" -o loop "$p/i" "$p/m" || { echo "$n mount"; return 1; }
echo "$n ok"; umount "$p/m"
}
"#;

/// unshare's arguments to try C (a TY) as load would make it; where it
/// doesn't mount, without the first 1, 2, ... of DOUBTS until one mounts,
/// and as load would make it once more.  None: nothing to try.
fn probe(sys: &Sys, ty: &str, c: &Value, doubts: &[&Feature]) -> Option<Vec<String>> {
    if doubts.is_empty() {
        return None;
    }
    let line = |off: &[&Feature]| -> Option<(String, u32)> {
        let (mut argv, mib) = mkfs(ty, &scratch(c, off))?;
        // Not installed here is missing_tools' to say.
        argv[0] = plan::find(sys, &argv[0])?;
        let words: Vec<String> = argv.iter().map(|a| shell_quote(a)).collect();
        Some((words.join(" "), mib))
    };
    let (full, mib) = line(&[])?;
    let without = (1..=doubts.len())
        .map(|n| Some(format!("try {n} {}", line(doubts.get(..n)?)?.0)))
        .collect::<Option<Vec<_>>>()?
        .join(" ||\n");
    let script =
        format!("{PROBE}try full {full} && exit 0\n{without} || exit 0\ntry again {full}\n");
    Some(
        ["-m", "sh", "-c", &script, "bko-holt", ty]
            .iter()
            .map(ToString::to_string)
            .chain([TMPFS_MIB.to_string(), mib.to_string()])
            .collect(),
    )
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Mounts,
    /// It doesn't, and does without the first N doubtful features.
    Cannot(usize),
    Unknown(String),
}

/// What the probe's output says (None: it couldn't be run, or ran out of
/// time).
fn verdict(out: Option<&str>) -> Verdict {
    let Some(out) = out else {
        return Verdict::Unknown("the trial couldn't be run (unshare, or it took too long)".into());
    };
    let tries: Vec<(&str, &str)> = out
        .lines()
        .filter_map(|l| l.trim().split_once(' '))
        .collect();
    let said = |name: &str| tries.iter().find(|(n, _)| *n == name).map(|(_, r)| *r);
    let without = tries
        .iter()
        .find_map(|(n, r)| n.parse::<usize>().ok().filter(|_| *r == "ok"));
    match (said("full"), without, said("again")) {
        (Some("ok"), _, _) => Verdict::Mounts,
        (Some("mount"), Some(n), Some("mount")) => Verdict::Cannot(n),
        (Some("mount"), Some(_), _) => {
            Verdict::Unknown("the trial's mount failed, and then didn't fail again".into())
        }
        (Some("mount"), None, _) => Verdict::Unknown(
            "the trial's mount failed, with and without them, so for another reason (no loop device?)"
                .into(),
        ),
        (Some("mkfs"), _, _) => {
            Verdict::Unknown("this system's mkfs couldn't make it on the trial's image, so format may fail too".into())
        }
        _ => Verdict::Unknown("the trial had no image or tmpfs to work on".into()),
    }
}

/// Whether the kernel here has filesystem TY: Some(false) only when it isn't
/// there once its module has been asked for, and the kernel's module list
/// was read and hasn't it.  None: that can't be said.
fn has_driver(sys: &Sys, ty: &str, kernel: &str) -> Option<bool> {
    let listed = || -> Option<bool> {
        let text = sys.read("/proc/filesystems")?;
        Some(
            text.lines()
                .any(|l| l.split_whitespace().next_back() == Some(ty)),
        )
    };
    if listed()? {
        return Some(true);
    }
    let modules = [
        "/lib/modules",
        "/usr/lib/modules",
        "/run/booted-system/kernel-modules/lib/modules",
    ]
    .iter()
    .find_map(|d| sys.read_trim(&format!("{d}/{kernel}/modules.dep")));
    if modules
        .as_ref()
        .is_some_and(|m| m.contains(&format!("/{ty}.ko")))
    {
        return Some(true);
    }
    // Asked for as the kernel's own mount would.
    let _ = sys.run("modprobe", &["-q", &format!("fs-{ty}")]);
    if listed()? {
        return Some(true);
    }
    modules.filter(|_| sys.installed("modprobe")).map(|_| false)
}

/// Whether one of DIRS is a TY mounted here already (a later stage's run).
fn mounted(sys: &Sys, ty: &str, dirs: &[&str]) -> bool {
    crate::mounts::parse_mountinfo(&sys.read("/proc/self/mountinfo").unwrap_or_default())
        .iter()
        .any(|m| m.fstype == ty && dirs.contains(&m.target.as_str()))
}

fn enough_memory(sys: &Sys) -> bool {
    sys.read("/proc/meminfo").is_none_or(|t| {
        t.lines()
            .find_map(|l| l.strip_prefix("MemAvailable:"))
            .and_then(|v| v.trim().trim_end_matches("kB").trim().parse::<u64>().ok())
            .is_none_or(|kib| kib >= FREE_MIB * 1024)
    })
}

/// "metadir, parent".
fn names(f: &[&Feature]) -> String {
    f.iter().map(|f| f.name).collect::<Vec<_>>().join(", ")
}

/// What a kernel needs to have FEATURES.
fn needs(f: &[&Feature]) -> String {
    let (major, minor) = f.iter().map(|f| f.since).max().unwrap_or_default();
    let mut out = format!("Linux {major}.{minor} or newer");
    for c in f.iter().filter_map(|f| f.config) {
        out += &format!(", built with {c}");
    }
    out
}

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
        let features: Vec<&str> = features.iter().map(|f| f.name).collect();
        Problem::new(
            ProblemCode::KernelCannotMount,
            format!(
                "{}: this system's kernel ({}) {why}: start a rescue system with {needs}",
                self.what(),
                self.kernel
            ),
        )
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
        let ty = self.m.ty;
        let of = if features.is_empty() {
            ty.to_string()
        } else {
            format!("{ty} with {}", names(features))
        };
        let features: Vec<&str> = features.iter().map(|f| f.name).collect();
        Note::new(
            NoteCode::KernelMountUnchecked,
            format!(
                "{}: whether this system's kernel ({}) can mount {of} wasn't checked: {why}; if it can't, the mount stage fails, after the format",
                self.what(),
                self.kernel
            ),
        )
        .with("dev", self.m.dev)
        .with("type", ty)
        .with("features", features)
        .with("kernel", self.kernel)
        .with("why", code)
    }

    /// Whether the kernel has M's driver at all; NOTES, where that can't be
    /// told.
    fn driver(&self, sys: &Sys, notes: &mut Notes) -> Option<Problem> {
        let ty = self.m.ty;
        if !DRIVERS.contains(&ty) {
            return None;
        }
        match has_driver(sys, ty, self.kernel) {
            Some(false) => {
                return Some(self.problem(&[], &format!("a kernel that has {ty}"), &format!("has no {ty} (not in /proc/filesystems, no such module, and modprobe fs-{ty} brought none), so it couldn't mount what load would make")));
            }
            None if sys.exists("/proc/filesystems") => notes.push(self.unchecked(
                &[],
                "driver",
                &format!(
                    "{ty} isn't in /proc/filesystems, and the kernel's module list couldn't be read"
                ),
            )),
            _ => {}
        }
        None
    }

    /// Whether the kernel mounts it with its features, TRIED the trials
    /// made so far (one for all the filesystems it's the same for).
    fn features(
        &self,
        sys: &Sys,
        tried: &mut Vec<(Vec<String>, Verdict)>,
        notes: &mut Notes,
    ) -> Option<Problem> {
        let (ty, c) = (self.m.ty, self.m.content);
        let doubts = doubtful(ty, c, self.kernel);
        let argv = probe(sys, ty, c, &doubts)?;
        if !enough_memory(sys) {
            notes.push(self.unchecked(
                &doubts,
                "memory",
                &format!("under {FREE_MIB} MiB of memory is available for the trial"),
            ));
            return None;
        }
        if !tried.iter().any(|(a, _)| *a == argv) {
            let args: Vec<&str> = argv.iter().map(String::as_str).collect();
            let said = sys.run_any("unshare", &args);
            tried.push((argv.clone(), verdict(said.as_deref())));
        }
        match &tried.iter().find(|(a, _)| *a == argv)?.1 {
            Verdict::Mounts => None,
            Verdict::Unknown(why) => {
                notes.push(self.unchecked(&doubts, "trial", why));
                None
            }
            Verdict::Cannot(n) => {
                let f = doubts.get(..*n).unwrap_or(&doubts);
                let whose = if c.get("reformatted_from").is_some() {
                    "--reformat makes it with"
                } else {
                    "the source's has"
                };
                let them = if f.len() == 1 { "it" } else { "them" };
                Some(self.problem(f, &needs(f), &format!("can't mount {ty} with {}, which {whose} (tried on an image in memory: with {them} the mount fails, without {them} it doesn't)", names(f))))
            }
        }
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
    let mut out = Vec::new();
    if opts.sysroot.is_some()
        || !sys.privileged
        || matches!(opts.only, Some(Stage::Restore | Stage::Boot | Stage::Close))
        || Family::of_layout(&layout.v).is_some_and(|f| !f.on_linux())
    {
        return out;
    }
    // Every Linux has it.
    let Some(kernel) = sys.read_trim("/proc/sys/kernel/osrelease") else {
        return out;
    };
    let mut tried = Vec::new();
    for m in made(built) {
        if mounted(sys, m.ty, &m.dirs) {
            continue;
        }
        // Of a btrfs mounted more than once, the mount nearest the root.
        let in_tree = m.dirs.iter().filter(|d| d.starts_with(&opts.target));
        let dir = in_tree
            .min_by_key(|d| d.len())
            .or(m.dirs.last())
            .copied()
            .unwrap_or_default();
        let dir = match dir.strip_prefix(opts.target.as_str()) {
            Some("") => "/",
            Some(d) => d,
            None => dir,
        };
        let f = Finding {
            m: &m,
            dir,
            kernel: &kernel,
        };
        let found = f
            .driver(sys, notes)
            .or_else(|| f.features(sys, &mut tried, notes));
        out.extend(found);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::{Parsed, parse_args};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// Debian 13's, which hasn't XFS's metadir, and two that have it all.
    const DEB13: &str = "6.12.118+deb13-amd64";
    const NEW: &str = "7.2.12+deb13-amd64";
    const FILESYSTEMS: &str = "nodev\tsysfs\nnodev\ttmpfs\n\text3\n\text4\n\txfs\n";

    fn xfs(features: &[&str]) -> Value {
        crate::json::Obj::new()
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
            .set("stripe_unit", 8u64)
            .set("stripe_width", 16u64)
            .set("imax_pct", 25u64)
            .set("dir_block_size", 4096u64)
            .set("features", features.to_vec())
            .build()
    }

    /// pclinuxos-bios's XFS root.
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

    fn opts(a: &[&str]) -> Options {
        let mut v = vec!["l.json".to_string()];
        v.extend(a.iter().map(ToString::to_string));
        match parse_args(&v).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => unreachable!(),
        }
    }

    /// A rescue system of KERNEL, and the answers of RUNNER.
    fn sys(tree: &Tree, kernel: &str, runner: FakeRunner) -> Sys {
        tree.file("/proc/sys/kernel/osrelease", format!("{kernel}\n"))
            .file("/proc/self/mountinfo", "")
            .file("/proc/filesystems", FILESYSTEMS)
            .file("/usr/sbin/mkfs.xfs", "");
        Sys::new(tree.root(), Box::new(runner), true)
    }

    fn layout() -> Layout {
        Layout::from_json(crate::json::parse(&crate::load::layout::sample::bios_mbr()).unwrap())
            .unwrap()
    }

    /// C on /dev/vdb3, made and mounted at the target.
    fn built(c: &Value, mounts: bool) -> Built {
        use crate::load::commands::Cmd;
        let dev = "/dev/vdb3";
        let mkfs = match c.get("type").and_then(Value::as_str) {
            Some("xfs") => commands::mkfs_xfs(dev, c, None),
            Some("ext4") => commands::mke2fs(dev, c),
            Some("bcachefs") => commands::mkfs_bcachefs(dev, c),
            _ => unreachable!(),
        };
        let mut mount = vec![Cmd::new(&["mkdir", "-p", "/mnt/bko-target"])];
        if mounts {
            mount.push(Cmd::new(&[
                "mount",
                "-t",
                "xfs",
                "-o",
                "rw",
                dev,
                "/mnt/bko-target",
            ]));
        }
        let mut b = commands::build(
            &layout(),
            &opts(&[]),
            &crate::load::target::Mapping::default(),
        );
        b.stages = vec![
            (Stage::Format, vec![Cmd::new(&mkfs), Cmd::read_back(dev, c)]),
            (Stage::Mount, mount),
        ];
        b
    }

    fn check(s: &Sys, c: &Value) -> (Vec<Problem>, Notes) {
        let mut notes = Notes::new();
        let p = problems(s, &opts(&[]), &layout(), &built(c, true), &mut notes);
        (p, notes)
    }

    /// The trial's command on T (KERNEL's doubts), as `FakeRunner` keys it.
    fn key(tree: &Tree, kernel: &str, c: &Value) -> String {
        let s = sys(tree, kernel, FakeRunner::default());
        let ty = c.get("type").and_then(Value::as_str).unwrap();
        let argv = probe(&s, ty, c, &doubtful(ty, c, kernel)).unwrap();
        format!("unshare {}", argv.join(" "))
    }

    fn doubts(kernel: &str, c: &Value) -> Vec<&'static str> {
        doubtful(c.get("type").and_then(Value::as_str).unwrap(), c, kernel)
            .iter()
            .map(|f| f.name)
            .collect()
    }

    #[test]
    fn what_a_kernel_need_not_have() {
        assert_eq!(doubts(DEB13, &pclos()), ["metadir"]);
        assert_eq!(doubts("6.13.0", &pclos()), [""; 0]);
        assert_eq!(doubts(NEW, &pclos()), [""; 0]);
        // Enterprise Linux 9's, whatever it has been given since.
        assert_eq!(
            doubts("5.14.0-611.el9.x86_64", &pclos()),
            ["metadir", "parent", "exchange", "nrext64"]
        );
        assert_eq!(doubts(DEB13, &xfs(&PCLOS)), [""; 0]);
        // A release that says nothing: every one the source has.
        assert_eq!(doubts("custom", &pclos()).len(), 9);
        // casefold depends on how the kernel was built: always.
        let ext4 = |f: &[&str]| {
            crate::json::Obj::new()
                .set("type", "ext4")
                .set("features", f.to_vec())
                .build()
        };
        let all = ext4(&["has_journal", "orphan_file", "casefold", "verity"]);
        assert_eq!(doubts(NEW, &all), ["casefold"]);
        assert_eq!(doubts("4.19.0", &all), ["casefold", "verity"]);
        // btrfs's compat_ro features count.
        let btrfs = crate::json::Obj::new()
            .set("type", "btrfs")
            .set("features", vec!["no_holes", "simple_quota"])
            .set(
                "compat_ro_features",
                vec!["free_space_tree", "block_group_tree"],
            )
            .build();
        assert_eq!(
            doubts("5.14.0", &btrfs),
            ["simple_quota", "block_group_tree"]
        );
        // Every name is one load asks mkfs for.
        for (ty, f) in &FEATURES {
            let asked = |n: &str| match *ty {
                "ext4" => commands::EXT_SETTABLE.contains(&n),
                "f2fs" => commands::F2FS_SETTABLE.contains(&n),
                "btrfs" => commands::BTRFS_FEATURES.iter().any(|(sb, _)| *sb == n),
                _ => {
                    let on = commands::mkfs_xfs("d", &xfs(&[n]), None).join(" ");
                    let off = commands::mkfs_xfs("d", &xfs(&[]), None).join(" ");
                    on == off.replace(&format!("{n}=0"), &format!("{n}=1")) && on != off
                }
            };
            for x in *f {
                assert!(asked(x.name), "{ty} {}", x.name);
            }
        }
    }

    /// The trial is load's own mkfs, without the source's names and size.
    #[test]
    fn the_trial() {
        let tree = Tree::new("kernelfs");
        let s = sys(&tree, DEB13, FakeRunner::default());
        let c = pclos();
        let argv = probe(&s, "xfs", &c, &doubtful("xfs", &c, DEB13)).unwrap();
        assert_eq!(argv[..3], ["-m", "sh", "-c"]);
        assert_eq!(argv[4..], ["bko-holt", "xfs", "256", "512"]);
        let made = |metadir: u8| {
            format!(
                "/usr/sbin/mkfs.xfs -f -m crc=1,finobt=1,rmapbt=1,reflink=1,inobtcount=1,bigtime=1,metadir={metadir} -i sparse=1,nrext64=1,size=512,exchange=1,maxpct=25 -n ftype=1,size=4096,parent=1 -b size=4096 -s size=512 -l lazy-count=1,version=2 ./i"
            )
        };
        assert_eq!(
            argv[3].strip_prefix(PROBE).unwrap(),
            format!(
                "try full {} && exit 0\ntry 1 {} || exit 0\ntry again {}\n",
                made(1),
                made(0),
                made(1)
            )
        );
        // Several: one fewer at a time, the newest first.
        let argv = probe(&s, "xfs", &c, &doubtful("xfs", &c, "6.6.0")).unwrap();
        let off = |m: u8, p: u8, e: u8| {
            made(m)
                .replace("parent=1", &format!("parent={p}"))
                .replace("exchange=1", &format!("exchange={e}"))
        };
        assert!(
            argv[3].contains(&format!(
                "\ntry 1 {} ||\ntry 2 {} ||\ntry 3 {} || exit 0\n",
                off(0, 1, 1),
                off(0, 0, 1),
                off(0, 0, 0)
            )),
            "{}",
            argv[3]
        );
        // ext4, btrfs and f2fs the same way.
        let ext4 = crate::json::Obj::new()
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
            .set("descriptor_size", 64u64)
            .set("reserved_gdt_blocks", 127u64)
            .set("features", vec!["resize_inode", "extent", "casefold"])
            .build();
        let (argv, mib) = mkfs("ext4", &scratch(&ext4, &[&CASEFOLD])).unwrap();
        assert_eq!(
            argv.join(" "),
            "mke2fs -F -q -t ext4 -O none,resize_inode,extent -b 4096 -I 256 ./i"
        );
        assert_eq!(mib, 64);
        let btrfs = crate::json::Obj::new()
            .set("type", "btrfs")
            .set("uuid", "u-u")
            .set("label", "root")
            .set("checksum", "crc32c")
            .set("node_size", 16384u64)
            .set("sector_size", 4096u64)
            .set("features", vec!["extended_iref", "simple_quota"])
            .set("compat_ro_features", vec!["block_group_tree"])
            .set("device", crate::json::Obj::new().set("uuid", "d-d").build())
            .build();
        let d = doubtful("btrfs", &btrfs, "5.14.0");
        let (argv, _) = mkfs("btrfs", &scratch(&btrfs, &d[..1])).unwrap();
        assert_eq!(
            argv.join(" "),
            "mkfs.btrfs -f -O extref,^skinny-metadata,^no-holes,^raid56,^raid1c34,^zoned,^squota,^free-space-tree,block-group-tree --csum crc32c -n 16384 -s 4096 ./i"
        );
        let f2fs = crate::json::Obj::new()
            .set("type", "f2fs")
            .set("uuid", "u-u")
            .set("encoding", "utf8")
            .set("segments_per_section", 4u64)
            .set("features", vec!["extra_attr", "casefold"])
            .build();
        let line = |off: &[&Feature]| mkfs("f2fs", &scratch(&f2fs, off)).unwrap().0.join(" ");
        assert_eq!(
            line(&[]),
            "mkfs.f2fs -f -q -O extra_attr,casefold -C utf8 ./i"
        );
        assert_eq!(line(&[&CASEFOLD]), "mkfs.f2fs -f -q -O extra_attr ./i");
    }

    /// What the trial printed on real systems (2026-12-02), and what it
    /// can't be told from.
    #[test]
    fn verdicts() {
        let v = |o: &str| verdict(Some(o));
        // Alpine 3.24's 6.18; Debian 13's 6.12.
        assert_eq!(v("full ok\n"), Verdict::Mounts);
        assert_eq!(v("full mount\n1 ok\nagain mount\n"), Verdict::Cannot(1));
        assert_eq!(
            v("full mount\n1 mount\n2 mkfs\n3 ok\nagain mount\n"),
            Verdict::Cannot(3)
        );
        // Anything less is no reason to refuse.
        for o in [
            "",
            "full image\n",
            "full mkfs\n1 ok\nagain mkfs\n",
            "full mount\n",
            "full mount\n1 mount\n",
            "full mount\n1 ok\n",
            "full mount\n1 ok\nagain ok\n",
            "full mount\n1 ok\nagain mkfs\n",
            "full mount\n1 ok\nagain image\n",
            "full\n",
            "sh: 1: something else\n",
        ] {
            assert!(matches!(v(o), Verdict::Unknown(_)), "{o:?}");
        }
        assert!(matches!(verdict(None), Verdict::Unknown(_)));
    }

    #[test]
    fn a_kernel_that_cannot_mount_it_is_refused() {
        let tree = Tree::new("kernelfs");
        let c = pclos();
        let trial = key(&tree, DEB13, &c);
        let s = sys(
            &tree,
            DEB13,
            FakeRunner::default().with(&trial, "full mount\n1 ok\nagain mount\n"),
        );
        let (p, notes) = check(&s, &c);
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(notes.0.is_empty(), "{:?}", notes.0);
        assert_eq!(p[0].code, ProblemCode::KernelCannotMount);
        assert_eq!(
            p[0].text,
            "/dev/vdb3 (xfs, mounted at /): this system's kernel (6.12.118+deb13-amd64) can't mount xfs with metadir, which the source's has (tried on an image in memory: with it the mount fails, without it it doesn't): start a rescue system with Linux 6.13 or newer"
        );
        assert_eq!(
            p[0].to_json().compact().split_once(",\"dev\"").unwrap().1,
            r#":"/dev/vdb3","type":"xfs","mount":"/","features":["metadir"],"kernel":"6.12.118+deb13-amd64","needs":"Linux 6.13 or newer"}"#
        );
        // --reformat's new filesystem, held to what it chose.
        let mut made = c.clone();
        made.put("reformatted_from", "ext4");
        let (p, _) = check(&s, &made);
        assert!(
            p[0].text
                .contains("metadir, which --reformat makes it with")
        );
    }

    #[test]
    fn a_kernel_that_mounts_it_is_not() {
        let tree = Tree::new("kernelfs");
        let c = pclos();
        // A vendor's 6.12 with metadir: it mounted.
        let trial = key(&tree, DEB13, &c);
        let s = sys(
            &tree,
            DEB13,
            FakeRunner::default().with(&trial, "full ok\n"),
        );
        let (p, notes) = check(&s, &c);
        assert!(p.is_empty() && notes.0.is_empty(), "{p:?} {:?}", notes.0);
        // By its version it has them all: nothing is run.
        let r = FakeRunner::default();
        let calls = r.calls.clone();
        let (p, notes) = check(&sys(&tree, NEW, r), &c);
        assert!(p.is_empty() && notes.0.is_empty(), "{p:?} {:?}", notes.0);
        // Nor for an XFS with nothing newer than the kernel, nor one nothing
        // mounts, nor on one mounted already (restore's run of the checks).
        let r = FakeRunner::default();
        let calls2 = r.calls.clone();
        let s = sys(&tree, DEB13, r);
        assert!(check(&s, &xfs(&PCLOS)).0.is_empty());
        let mut notes = Notes::new();
        assert!(problems(&s, &opts(&[]), &layout(), &built(&c, false), &mut notes).is_empty());
        tree.file(
            "/proc/self/mountinfo",
            "60 26 252:19 / /mnt/bko-target rw,relatime shared:9 - xfs /dev/vdb3 rw\n",
        );
        assert!(check(&s, &c).0.is_empty());
        assert!(notes.0.is_empty());
        assert!(calls.borrow().is_empty() && calls2.borrow().is_empty());
    }

    #[test]
    fn what_cannot_be_told_is_a_note() {
        let tree = Tree::new("kernelfs");
        let c = pclos();
        let trial = key(&tree, DEB13, &c);
        for (out, why) in [
            (None, "couldn't be run"),
            (Some(""), "no image or tmpfs"),
            (Some("full mkfs\n"), "mkfs couldn't make it"),
            (Some("full mount\n1 mount\n"), "no loop device?"),
            (Some("full mount\n1 ok\nagain ok\n"), "didn't fail again"),
        ] {
            let r = match out {
                Some(o) => FakeRunner::default().with(&trial, o),
                None => FakeRunner::default(),
            };
            let (p, notes) = check(&sys(&tree, DEB13, r), &c);
            assert!(p.is_empty(), "{out:?}: {p:?}");
            assert_eq!(notes.0.len(), 1, "{out:?}");
            assert_eq!(notes.0[0].code, NoteCode::KernelMountUnchecked);
            assert!(notes.0[0].text.contains(why), "{}", notes.0[0].text);
            assert_eq!(notes.0[0].str_field("why"), Some("trial"));
            assert_eq!(
                notes.0[0].field("features").map(Value::compact).as_deref(),
                Some(r#"["metadir"]"#)
            );
        }
        // No mkfs here: missing_tools' problem, nothing to try.
        let s = sys(&tree, DEB13, FakeRunner::default());
        std::fs::remove_file(tree.p("/usr/sbin/mkfs.xfs")).unwrap();
        let (p, notes) = check(&s, &c);
        assert!(p.is_empty() && notes.0.is_empty(), "{:?}", notes.0);
        // Too little memory for it: not tried.
        tree.file(
            "/proc/meminfo",
            "MemTotal:         497412 kB\nMemAvailable:     201000 kB\n",
        );
        let r = FakeRunner::default().with(&trial, "full mount\n1 ok\nagain mount\n");
        let calls = r.calls.clone();
        let (p, notes) = check(&sys(&tree, DEB13, r), &c);
        assert!(p.is_empty() && calls.borrow().is_empty());
        assert_eq!(notes.0[0].str_field("why"), Some("memory"));
        tree.file("/proc/meminfo", "MemAvailable:     901000 kB\n");
        let r = FakeRunner::default().with(&trial, "full mount\n1 ok\nagain mount\n");
        assert_eq!(check(&sys(&tree, DEB13, r), &c).0.len(), 1);
    }

    /// Only the running Linux, as root.
    #[test]
    fn not_for_another_system() {
        let tree = Tree::new("kernelfs");
        let c = pclos();
        let trial = key(&tree, DEB13, &c);
        let refused = || FakeRunner::default().with(&trial, "full mount\n1 ok\nagain mount\n");
        let none = |s: &Sys, o: &Options, l: &Layout| {
            let mut n = Notes::new();
            problems(s, o, l, &built(&c, true), &mut n).is_empty() && n.0.is_empty()
        };
        let s = sys(&tree, DEB13, refused());
        assert!(!none(&s, &opts(&[]), &layout()));
        assert!(none(&s, &opts(&["--sysroot", "/tmp"]), &layout()));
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
            assert_eq!(
                !none(&s, &opts(&["--repo", "/srv/r", "--only", stage]), &layout()),
                checked,
                "{stage}"
            );
        }
        let mut bsd = layout();
        bsd.v.at_mut(&["os"]).unwrap().put("family", "freebsd");
        assert!(none(&s, &opts(&[]), &bsd));
        let user = Sys::new(tree.root(), Box::new(refused()), false);
        assert!(none(&user, &opts(&[]), &layout()));
        std::fs::remove_file(tree.p("/proc/sys/kernel/osrelease")).unwrap();
        let s = Sys::new(tree.root(), Box::new(refused()), true);
        assert!(none(&s, &opts(&[]), &layout()));
    }

    /// Two filesystems of one kind are one trial.
    #[test]
    fn one_trial_for_the_same() {
        let tree = Tree::new("kernelfs");
        let c = pclos();
        let trial = key(&tree, DEB13, &c);
        let runner = FakeRunner::default().with(&trial, "full mount\n1 ok\nagain mount\n");
        let calls = runner.calls.clone();
        let here = sys(&tree, DEB13, runner);
        let mut other = c.clone();
        other.put("uuid", "b0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf");
        let mut b = built(&c, true);
        let more = built(&other, true);
        for (a, x) in b.stages.iter_mut().zip(more.stages) {
            a.1.extend(x.1);
        }
        let p = problems(&here, &opts(&[]), &layout(), &b, &mut Notes::new());
        assert_eq!((p.len(), calls.borrow().len()), (2, 1));
    }

    #[test]
    fn a_kernel_without_the_type() {
        let c = crate::json::Obj::new().set("type", "bcachefs").build();
        let dep = format!("/lib/modules/{NEW}/modules.dep");
        let run = |tree: &Tree, r: FakeRunner| {
            let calls = r.calls.clone();
            let got = check(&sys(tree, NEW, r), &c);
            let calls = calls.borrow().join("\n");
            (got.0, got.1, calls)
        };
        // Its module list was read, hasn't it, and modprobe brought none.
        let tree = Tree::new("kernelfs");
        tree.file(&dep, "kernel/fs/xfs/xfs.ko.xz:\n");
        let (p, n, calls) = run(&tree, FakeRunner::default());
        assert!(n.0.is_empty());
        assert_eq!(calls, "modprobe -q fs-bcachefs");
        assert_eq!(p[0].code, ProblemCode::KernelCannotMount);
        assert!(
            p[0].text.starts_with("/dev/vdb3 (bcachefs, mounted at /): this system's kernel (7.2.12+deb13-amd64) has no bcachefs "),
            "{}",
            p[0].text
        );
        assert_eq!(
            p[0].field("features").map(Value::compact).as_deref(),
            Some("[]")
        );
        // No modprobe to ask with: it can't be told.
        let (p, n, _) = run(&tree, FakeRunner::default().without("modprobe"));
        assert!(p.is_empty());
        assert_eq!(n.0[0].str_field("why"), Some("driver"));
        // The module is there (DKMS's, not loaded yet).
        tree.file(&dep, "updates/dkms/bcachefs.ko.xz: kernel/lib/xor.ko\n");
        let (p, n, calls) = run(&tree, FakeRunner::default());
        assert!(p.is_empty() && n.0.is_empty() && calls.is_empty());
        // No module list (a monolithic kernel, or one updated underneath).
        let tree = Tree::new("kernelfs");
        let (p, n, _) = run(&tree, FakeRunner::default());
        assert!(p.is_empty());
        assert_eq!(n.0.len(), 1);
    }

    /// The trial's script runs as `sh` runs it, with mkfs, mount and the rest
    /// standing in: what each failure prints, and in which order.
    #[test]
    fn the_script() {
        let dir = crate::testutil::TempDir::new("kernelfs-sh");
        let fake = |name: &str, body: &str| {
            use std::os::unix::fs::PermissionsExt;
            let p = dir.path().join(name);
            std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let d = dir.path().display().to_string();
        std::fs::create_dir(dir.path().join("w")).unwrap();
        // -o loop: refused where the image's mkfs had metadir=1 and the
        // kernel stands for one without it.
        fake(
            "mount",
            "case \"$*\" in *loop*) [ ! -e \"$KERNEL_OLD\" ] || ! grep -q metadir=1 args;; esac",
        );
        fake("umount", "exit 0");
        fake(
            "mkfs.xfs",
            "echo \"$*\" > args; echo chatter; [ ! -e \"$MKFS_OLD\" ] || exit 1",
        );
        let tree = Tree::new("kernelfs");
        tree.file("/proc/sys/kernel/osrelease", DEB13)
            .file("/usr/sbin/mkfs.xfs", "");
        let s = Sys::new(tree.root(), Box::new(FakeRunner::default()), true);
        let c = pclos();
        let argv = probe(&s, "xfs", &c, &doubtful("xfs", &c, DEB13)).unwrap();
        let script = argv[3].replace("/usr/sbin/mkfs.xfs", "mkfs.xfs").replacen(
            "p=/mnt; [ -d \"$p\" ] || p=/tmp",
            &format!("p={}", shell_quote(&format!("{d}/w"))),
            1,
        );
        assert_ne!(script, argv[3]);
        let run = |kernel_old: bool, mkfs_old: bool| {
            std::fs::remove_dir_all(dir.path().join("w")).unwrap();
            std::fs::create_dir(dir.path().join("w")).unwrap();
            let on = |b: bool| if b { "/" } else { "/nonexistent" };
            let o = std::process::Command::new("sh")
                .args(["-c", &script])
                .args(&argv[4..])
                .env("PATH", format!("{d}:/usr/bin:/bin:/usr/sbin:/sbin"))
                .env("KERNEL_OLD", on(kernel_old))
                .env("MKFS_OLD", on(mkfs_old))
                .output()
                .unwrap();
            String::from_utf8(o.stdout).unwrap()
        };
        assert_eq!(run(false, false), "full ok\n");
        let old = run(true, false);
        assert_eq!(old, "full mount\n1 ok\nagain mount\n");
        assert_eq!(verdict(Some(&old)), Verdict::Cannot(1));
        assert_eq!(run(false, true), "full mkfs\n1 mkfs\n");
        assert_eq!(run(true, true), "full mkfs\n1 mkfs\n");
    }
}
