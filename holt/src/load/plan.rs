//! `bko-holt load` with no stage: every check, and every command the writing
//! stages would run, without writing anything.

use super::codes::{Note, NoteCode, Notes, Problem, ProblemCode, Problems};
use super::commands::{self, Built};
use super::layout::Layout;
use super::target::{self, Mapping};
use super::{EXIT_OK, EXIT_PLAN_PROBLEMS, Options, Stage};
use crate::redact::address;
use crate::sys::Sys;

/// Where `plan` looks for the programs the stages run.  Haiku's own come
/// first there: its rescue image installs rustic-bko and bko-holt in
/// /boot/system/non-packaged/bin (stick/haiku/build.sh), and /bin is
/// /boot/system/bin.
const PATH: &[&str] = if cfg!(target_os = "haiku") {
    &[
        "/boot/home/config/non-packaged/bin",
        "/boot/home/config/bin",
        "/boot/system/non-packaged/bin",
        "/boot/system/bin",
        "/bin",
    ]
} else {
    &[
        "/usr/local/sbin",
        "/usr/local/bin",
        "/usr/sbin",
        "/usr/bin",
        "/sbin",
        "/bin",
    ]
};

/// Where PROGRAM (a name or a path) is installed on the system load runs on.
pub fn find(sys: &Sys, prog: &str) -> Option<String> {
    if prog.starts_with('/') {
        return sys.is_file(prog).then(|| prog.to_string());
    }
    PATH.iter()
        .map(|d| format!("{d}/{prog}"))
        .find(|p| sys.is_file(p))
}

pub fn on_path(sys: &Sys, prog: &str) -> bool {
    find(sys, prog).is_some()
}

/// Where a script finds PROGRAM: there too where only the caller's PATH,
/// which a step's shell has, leads to it.
fn on_shells_path(sys: &Sys, prog: &str) -> bool {
    on_path(sys, prog)
        || std::env::var_os("PATH").is_some_and(|p| {
            std::env::split_paths(&p).any(|d| sys.is_file(&d.join(prog).to_string_lossy()))
        })
}

/// The programs each stage runs here (not inside the restored system's
/// chroot, whose own tools are restored with it): each step's own, and, of
/// the stages SCRIPTS, those its script can't do without (load/shtools.rs).
fn missing_tools(sys: &Sys, built: &Built, scripts: &[Stage]) -> Vec<Problem> {
    let mut out: Vec<Problem> = Vec::new();
    for (stage, cmds) in &built.stages {
        // The wipe after boot's key steps is bko-holt's own (exec.rs).
        for c in cmds.iter().filter(|c| !c.wipes_keys) {
            let mut missing: Vec<String> = Vec::new();
            if let Some(first) = c.argv.first() {
                // Behind `env VAR=VALUE...` (mkfs.xfs of a small XFS): the
                // program env runs.  Behind vgname.rs's script:
                // vgcfgrestore, as where it runs without one.
                let behind = (first == "env" || super::vgname::vgcfgrestore_of(c).is_some())
                    .then(|| super::jsonout::program_of(c))
                    .flatten();
                let prog = behind.as_ref().unwrap_or(first);
                if !on_path(sys, prog) {
                    missing.push(prog.clone());
                }
            }
            if scripts.contains(stage) {
                let needed = super::shtools::needed(c).into_iter();
                missing.extend(needed.filter(|p| !on_shells_path(sys, p)));
            }
            for prog in missing {
                if out.iter().any(|m| m.starts_with(&format!("{prog} "))) {
                    continue;
                }
                out.push(
                    Problem::new(
                        ProblemCode::ToolMissing,
                        format!(
                            "{prog} isn't installed here (the {} stage runs it)",
                            stage.name()
                        ),
                    )
                    .with("program", prog)
                    .with("stage", stage.name()),
                );
            }
        }
    }
    out
}

/// The tools that are installed here and don't work, for a run that wipes
/// the targets: `lvm version` fails and BUILT makes volume groups, `lvm
/// segtypes` fails and it makes thin pools, or `zpool upgrade -v` fails and
/// it makes pools (not those that come back with a raw volume's bytes).
/// None of the three touches a disk.  The assemble stage's commands of the
/// same tool would fail too, once the partition stage has erased
/// everything; so it is said before, as for a tool that isn't installed
/// (`missing_tools`), and no option goes on (the user's decision,
/// 2026-12-22).  On Linux, zpool answers only once the zfs module is loaded,
/// which nothing may have done yet: loaded first, as the filesystems' are
/// (kernelfs.rs `has_driver`).  Not for a run that wipes nothing: a later
/// stage must not be kept from disks that are erased already.
fn failing_tools(sys: &Sys, built: &Built) -> Vec<Problem> {
    let steps = |prog: &'static str| {
        let assemble = built.stage(Stage::Assemble).iter();
        assemble.filter(move |c| c.argv.first().is_some_and(|a| a == prog))
    };
    // (vgcfgrestore's last argument is the group.)
    let groups: Vec<&str> = built
        .stage(Stage::Assemble)
        .iter()
        .filter_map(|c| super::vgname::vgcfgrestore_of(c)?.last().map(String::as_str))
        .collect();
    let problem = |prog: &str, args: &[&str], text: String| {
        Problem::new(ProblemCode::ToolFailed, text)
            .with("program", prog)
            .with("command", format!("{prog} {}", args.join(" ")))
    };
    let mut out = Vec::new();
    // lvcreate makes the thin pools; the other LVs are vgcfgrestore's.
    let asked = [
        (!groups.is_empty()).then_some("version"),
        steps("lvcreate").next().map(|_| "segtypes"),
    ];
    // DECISION(failed-lvm-or-zfs-tool): an LVM or ZFS tool that fails here is refused before the
    // erase, and no option goes on. Alternative: go on with a warning. User, 2026-12-22.
    let failed = asked
        .into_iter()
        .flatten()
        .find(|a| sys.fails("lvm", &[*a]));
    if let Some(arg) = failed {
        let thin = if arg == "segtypes" {
            "thin pools of the "
        } else {
            ""
        };
        out.push(problem("lvm", &[arg], format!(
            "LVM doesn't work here: `lvm {arg}` fails, so the {thin}volume group(s) {} couldn't be made, and the restore would stop with the disks already erased; run it to see why, or start a current rescue stick, then plan again",
            groups.join(", ")
        )));
    }
    if built.pools.is_empty() || !sys.installed("zpool") {
        return out;
    }
    let linux = crate::other::Family::current().is_none();
    if linux && sys.runs_commands() && !sys.exists("/sys/module/zfs") {
        let _ = sys.run("modprobe", &["-q", "zfs"]);
    }
    let args = ["upgrade", "-v"];
    if sys.fails("zpool", &args) {
        let how = if linux { " (`modprobe zfs`)" } else { "" };
        out.push(problem("zpool", &args, format!(
            "ZFS doesn't work here: `zpool upgrade -v` fails, so the pool(s) {} couldn't be made, and the restore would stop with the disks already erased; run it to see why, load ZFS's kernel module{how} or start a current rescue stick, then plan again",
            built.pools.join(", ")
        )));
    }
    out
}

/// FreeBSD and MidnightBSD (FAM: the system load runs on) with `kern.securelevel` above 0:
/// the kernel loads no module then (`geli init` loads geom_eli, and stopped a restore whose
/// disks were erased already) and clears no schg, sappnd or sunlnk flag.  Refused for a run
/// that makes something anew on a target (WRITES, `WouldRun`'s), whatever the layout needs:
/// a new start costs nothing then.  A later stage goes on as far as it can.
fn securelevel_problem(fam: Option<crate::other::Family>, sys: &Sys, writes: impl FnOnce() -> Vec<(String, Vec<&'static str>)>) -> Option<Problem> {
    let level = (fam == Some(crate::other::Family::FreeBsd)).then(|| sys.run("sysctl", &["-n", "kern.securelevel"]))??;
    let level = level.trim().parse::<i32>().ok().filter(|l| *l > 0)?;
    writes().iter().any(|(_, w)| !w.is_empty()).then(|| {
        Problem::new(
            ProblemCode::Securelevel,
            format!("kern.securelevel is {level} in this rescue system. Above 0, its kernel loads no modules, and clears no schg, sappnd or sunlnk flag, so a restore could stop with the disks already erased. This run has changed nothing. The level can't be lowered while the system runs: start a rescue system that doesn't raise it (its /etc/rc.conf may have kern_securelevel_enable=\"YES\"), then run load again"),
        )
        .with("level", i64::from(level))
    })
}

/// load's LVM commands take --devices and --devicesfile, which lvm2 has had
/// since 2.03.12: an older one is a problem for a layout with volume groups.
/// (An lvm that won't say its version is left to `missing_tools` and
/// `failing_tools`.)
fn lvm_problem(sys: &Sys, layout: &Layout) -> Option<Problem> {
    if layout
        .v
        .at(&["storage", "lvm", "volume_groups"])
        .and_then(crate::json::Value::as_array)
        .is_none_or(Vec::is_empty)
    {
        return None;
    }
    let out = sys.run("lvm", &["version"])?;
    let v = lvm_version(&out)?;
    let version = format!("{}.{:02}.{:02}", v.0, v.1, v.2);
    (v < (2, 3, 12)).then(|| {
        Problem::new(
            ProblemCode::LvmTooOld,
            format!(
                "lvm2 {version} is older than 2.03.12, which load's LVM commands need (--devices)"
            ),
        )
        .with("version", version.as_str())
    })
}

/// A layout with a thin pool (commands.rs makes it with lvcreate) needs an
/// lvm2 with thin support (`lvm segtypes` lists thin-pool), `thin_check`
/// (thin-provisioning-tools: lvm2 runs it on a pool's metadata when it
/// activates the pool) and the kernel's dm-thin-pool.  What can't be asked
/// (no lvm, no kernel release) is left to `missing_tools`, an lvm that fails
/// to `failing_tools`.
fn thin_problems(sys: &Sys, layout: &Layout) -> Vec<Problem> {
    use crate::json::Value;
    let thin = layout
        .arr(&["storage", "lvm", "volume_groups"])
        .iter()
        .any(|vg| {
            vg.get("logical_volumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|lv| {
                    lv.get("segments")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .any(|g| g.get("type").and_then(Value::as_str) == Some("thin-pool"))
                })
        });
    let mut out = Vec::new();
    if !thin {
        return out;
    }
    if let Some(t) = sys.run("lvm", &["segtypes"]) {
        if !t.lines().any(|l| l.trim() == "thin-pool") {
            out.push(Problem::new(ProblemCode::ThinUnsupported, "this system's lvm2 has no thin-pool segment type (lvm segtypes), which the layout's thin pools need").with("why", "lvm_segtype"));
        }
    }
    if !on_path(sys, "thin_check") {
        out.push(Problem::new(ProblemCode::ThinUnsupported, "thin_check isn't installed here (thin-provisioning-tools): lvm2 checks a thin pool's metadata with it when it activates the pool").with("why", "thin_check"));
    }
    if let Some(k) = sys.read_trim("/proc/sys/kernel/osrelease") {
        let builtin = ["/lib", "/usr/lib"].iter().any(|d| {
            sys.read(&format!("{d}/modules/{k}/modules.builtin"))
                .is_some_and(|b| b.contains("/dm-thin-pool.ko"))
        });
        let module = ["/lib", "/usr/lib"].iter().any(|d| {
            ["", ".zst", ".xz", ".gz"].iter().any(|z| {
                sys.is_file(&format!(
                    "{d}/modules/{k}/kernel/drivers/md/dm-thin-pool.ko{z}"
                ))
            })
        });
        if !builtin && !module && !sys.exists("/sys/module/dm_thin_pool") {
            out.push(Problem::new(ProblemCode::ThinUnsupported, format!("the kernel here ({k}) has no dm-thin-pool module, which the layout's thin pools need")).with("why", "dm_thin_pool"));
        }
    }
    out
}

/// "  LVM version:     2.03.31(2) (2025-02-27)" -> (2, 3, 31).
fn lvm_version(out: &str) -> Option<(u32, u32, u32)> {
    let l = out
        .lines()
        .find(|l| l.trim_start().starts_with("LVM version:"))?;
    let v = l.split(':').nth(1)?.split_whitespace().next()?;
    let mut n = v
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<u32>().ok());
    Some((n.next()??, n.next()??, n.next()??))
}

/// Where a pool's `compatibility=` names its feature-set files: `OpenZFS`'s own
/// two, and the FreeBSD port's third.
const COMPAT_DIRS: [&str; 3] = [
    "/etc/zfs/compatibility.d",
    "/usr/share/zfs/compatibility.d",
    "/usr/local/share/zfs/compatibility.d",
];

/// The source disks source device DEV sits on: its own, its partition's
/// (a BSD label's too), else its slaves' (md members, device-mapper).
fn source_disks(layout: &Layout, dev: &str) -> Vec<String> {
    fn walk(l: &Layout, dev: &str, depth: usize, out: &mut Vec<String>) {
        if let Some(d) = l.disks.iter().find(|d| {
            d.name == dev
                || d.parts.iter().any(|p| p.name == dev)
                || crate::other::load::label_node(l, d, "", dev).is_some()
        }) {
            if !out.contains(&d.name) {
                out.push(d.name.clone());
            }
            return;
        }
        if depth < 8 {
            for s in l.slaves(dev) {
                walk(l, &s, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(layout, dev, 0, &mut out);
    out
}

/// "a", "a and b", "a, b and c".
pub(crate) fn and_list(items: &[String]) -> String {
    match items.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// A `duplicate_name` Note for each fstab and crypttab entry whose name
/// more than one filesystem, LUKS header, swap area or partition held on
/// the source (the dump's `ambiguous`, OG4 cnames-2): which devices, the
/// one the plan takes as it and why, and which of them the restore keeps
/// (RESTORED: the source disks mapped, none where the plan maps none), so
/// udev may give it to another at a later boot.  Never a Problem: the
/// source booted so, and the restore is as the source was.
fn duplicate_name_notes(layout: &Layout, restored: Option<&[String]>) -> Vec<Note> {
    use crate::json::Value;
    let mut out = Vec::new();
    for (sec, spec_key, at_key, field) in [
        ("fstab", "spec", "file", "mount"),
        ("crypttab", "device", "name", "name"),
    ] {
        for e in layout.arr(&["storage", sec]) {
            let Some(a) = e.get("ambiguous") else {
                continue;
            };
            let str_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
            let (Some(spec), Some(at), Some(picked)) = (
                str_of(e, spec_key),
                str_of(e, at_key),
                str_of(e, "resolves_to"),
            ) else {
                continue;
            };
            let devices: Vec<String> = a
                .get("devices")
                .and_then(Value::as_array)
                .map(|d| {
                    d.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            if devices.len() < 2 {
                continue;
            }
            let by = str_of(a, "picked_by").unwrap_or_else(|| "first".into());
            let link = str_of(a, "link");
            // The tag, or udev's link of one (/dev/disk/by-label/X).
            let key = match spec.trim_matches('"').strip_prefix("/dev/disk/by-") {
                Some(p) => match p.split_once('/').map(|(d, _)| d) {
                    Some("label") => "LABEL",
                    Some("partlabel") => "PARTLABEL",
                    Some("uuid") => "UUID",
                    Some("partuuid") => "PARTUUID",
                    _ => "",
                },
                None => spec.split_once('=').map_or("", |(k, _)| k),
            };
            let kind = layout
                .content(&picked)
                .and_then(|c| c.get("type"))
                .and_then(Value::as_str);
            let (what, relabel, reuuid) = match (kind, sec) {
                (Some("crypto_LUKS"), _) => (
                    "LUKS containers",
                    "relabel one of them (cryptsetup config --label)",
                    "give one of them a new UUID (cryptsetup luksUUID --uuid)",
                ),
                (Some("swap"), _) => (
                    "swap areas",
                    "relabel one of them (swaplabel -L)",
                    "give one of them a new UUID (swaplabel -U)",
                ),
                (_, "crypttab") => (
                    "devices",
                    "relabel one of them",
                    "give one of them a new UUID",
                ),
                _ => (
                    "filesystems",
                    "relabel one of them",
                    "give one of them a new UUID",
                ),
            };
            let (held, fix) = match key {
                "LABEL" => (format!("{what} have that label"), relabel.to_string()),
                "PARTLABEL" => (
                    "partitions have that GPT name".to_string(),
                    "rename one of the partitions".to_string(),
                ),
                "UUID" => (format!("{what} have that UUID"), reuuid.to_string()),
                "PARTUUID" => (
                    "partitions have that UUID".to_string(),
                    "give one of the partitions a new UUID".to_string(),
                ),
                _ => (
                    "devices have that name".to_string(),
                    "rename one of them".to_string(),
                ),
            };
            // Thin snapshots of an LV hold its filesystem as it is.
            let lv = |d: &String| {
                layout
                    .device(d)
                    .and_then(|x| x.get("target"))
                    .and_then(Value::as_str)
                    == Some("lvm")
            };
            let fix = if matches!(key, "LABEL" | "UUID") && devices.iter().all(lv) {
                format!("{fix}, or remove one that is a snapshot no longer needed")
            } else {
                fix
            };
            let why = match (by.as_str(), &link) {
                ("udev_link", Some(l)) => {
                    format!("the one udev's link {l} pointed to on the source")
                }
                ("mounted", _) => "the one the source had mounted".to_string(),
                ("in_use", _) => "the one the source had in use (opened or assembled)".to_string(),
                (_, Some(l)) => format!(
                    "the first found: nothing in the dump says which one udev's link {l} pointed to"
                ),
                _ => "the first found".to_string(),
            };
            let count = |k: usize| match k {
                2 => "two".to_string(),
                3 => "three".to_string(),
                k => k.to_string(),
            };
            let n = count(devices.len());
            let other = |k: usize| if k == 2 { "the other" } else { "another" };
            let kept: Option<Vec<String>> = restored.map(|r| {
                devices
                    .iter()
                    .filter(|d| {
                        let disks = source_disks(layout, d);
                        !disks.is_empty() && disks.iter().all(|x| r.contains(x))
                    })
                    .cloned()
                    .collect()
            });
            let after = match kept {
                None => format!(
                    "if {} restored with the name, udev may at a later boot give it to {}: {fix}",
                    if devices.len() == 2 {
                        "both are".to_string()
                    } else {
                        format!("all {n} are")
                    },
                    other(devices.len())
                ),
                Some(k) if k.len() == devices.len() => format!(
                    "the restored disks keep the name on {}, so at a later boot udev may give it to {}: {fix}",
                    if k.len() == 2 {
                        "both".to_string()
                    } else {
                        format!("all {n}")
                    },
                    other(k.len())
                ),
                Some(k) if k.len() >= 2 => format!(
                    "the restored disks keep the name on {} of them, {}, so at a later boot udev may give it to {}: {fix}",
                    count(k.len()),
                    and_list(&k),
                    other(k.len())
                ),
                Some(k) if k.len() == 1 && k[0] == picked => format!(
                    "only {picked} of them is restored, so the restored system has the name once"
                ),
                Some(k) if k.len() == 1 => format!(
                    "only {} of them is restored, so the restored system has the name once, on {}, not on {picked}",
                    k[0], k[0]
                ),
                Some(_) => "none of them is restored".to_string(),
            };
            out.push(
                Note::new(
                    NoteCode::DuplicateName,
                    format!(
                        "{sec}'s {at} ({spec}): {n} {held}, {}; {picked} is taken as the one it names, {why}; {after}",
                        and_list(&devices)
                    ),
                )
                .with("spec", spec.as_str())
                .with(field, at.as_str())
                .with("devices", devices)
                .with("picked", picked.as_str())
                .with("picked_by", by.as_str())
                .with("link", link.as_deref()),
            );
        }
    }
    out
}

/// load's `zpool create` passes every feature the source pool had enabled or
/// active as `-o feature@F=enabled`, and the pool's local properties
/// (`compatibility=` among them) as `-o` (commands.rs).  A rescue system whose
/// ZFS doesn't know one of those features, or which hasn't the file a
/// `compatibility=` names, fails the create partway through the run: said here
/// instead, before anything is written.  A feature table that can't be read
/// is no reason to refuse, but isn't passed over in silence either: NOTES
/// gets a `zfs_features_unchecked`.
fn zfs_problems(sys: &Sys, layout: &Layout, notes: &mut Notes) -> Vec<Problem> {
    let mut out: Vec<Problem> = Vec::new();
    // Every imported pool: commands.rs makes one `zpool create` for each
    // (its items(), Item::Pool).
    let pools = layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
    if pools.is_empty() {
        return out;
    }
    // No zpool here, or one that fails: nothing can be said about its
    // features, and that is missing_tools' or failing_tools' to report.
    // One that answers (exit 0) with no table we can read, or with nothing
    // at all, leaves them unchecked: a note says so, as no reason to refuse.
    let ran = sys.run("zpool", &["upgrade", "-v"]);
    let known = ran.as_deref().map(zpool_features);
    let mut unchecked: Vec<&str> = Vec::new();
    for p in pools {
        let name = p
            .get("name")
            .and_then(crate::json::Value::as_str)
            .unwrap_or("(unnamed)");
        // What zpool create would pass as -o feature@F=enabled.
        let wanted: Vec<&str> = p
            .get("features")
            .and_then(crate::json::Value::as_object)
            .into_iter()
            .flatten()
            .filter(|(_, state)| matches!(state.as_str(), Some("enabled" | "active")))
            .map(|(f, _)| f.as_str())
            .collect();
        if known.as_ref().is_some_and(Vec::is_empty) && !wanted.is_empty() {
            unchecked.push(name);
        }
        if let Some(known) = known.as_ref().filter(|k| !k.is_empty()) {
            let unknown: Vec<&str> = wanted
                .iter()
                .copied()
                .filter(|f| !known.iter().any(|k| k == f))
                .collect();
            if !unknown.is_empty() {
                let text = format!(
                    "ZFS pool {name}: this system's ZFS doesn't know the source's feature(s) {}, which zpool create would be asked to enable; the rescue image's ZFS is older than the source's, so a newer image is needed",
                    unknown.join(", ")
                );
                out.push(
                    Problem::new(ProblemCode::ZfsFeatureUnknown, text)
                        .with("pool", name)
                        .with("features", unknown.clone()),
                );
            }
        }
        // off and legacy name no file; anything else is a comma-separated
        // list of file names, or of absolute paths.
        let value = p
            .at(&["local_properties", "compatibility"])
            .and_then(crate::json::Value::as_str)
            .unwrap_or("off");
        if value == "off" || value == "legacy" {
            continue;
        }
        for f in value.split(',').map(str::trim).filter(|f| !f.is_empty()) {
            if f.starts_with('/') {
                if !sys.is_file(f) {
                    out.push(Problem::new(ProblemCode::ZfsCompatMissing, format!("ZFS pool {name}: its compatibility={value} names {f}, which isn't on this system; a rescue image that has it is needed")).with("pool", name).with("file", f));
                }
            } else if !COMPAT_DIRS.iter().any(|d| sys.is_file(&format!("{d}/{f}"))) {
                out.push(
                    Problem::new(ProblemCode::ZfsCompatMissing, format!("ZFS pool {name}: its compatibility={value} names {f}, which is in none of {}; a rescue image that has it is needed", COMPAT_DIRS.join(", ")))
                        .with("pool", name)
                        .with("file", f),
                );
            }
        }
    }
    if !unchecked.is_empty() {
        notes.push(
            Note::new(
                NoteCode::ZfsFeaturesUnchecked,
                format!(
                    "ZFS pool(s) {}: this system's zpool upgrade -v printed no feature table bko-holt can read, so the source's features weren't checked against this ZFS; if one is unknown here, zpool create fails partway through the run",
                    unchecked.join(", ")
                ),
            )
            .with("pools", unchecked),
        );
    }
    out
}

/// The feature short names `zpool upgrade -v` lists: its table, up to the
/// legacy versions printed after it (the parse stick/illumos/build.sh's
/// `info` uses; `OpenZFS` and illumos print the same kind of table, a dashed
/// rule then a line per feature whose first word is the name, its
/// description indented under it).
fn zpool_features(out: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut in_table = false;
    for l in out.lines() {
        if l.starts_with("The following legacy") {
            break;
        }
        if !l.is_empty() && l.chars().all(|c| c == '-') {
            in_table = true;
        } else if in_table && l.starts_with(|c: char| c.is_ascii_lowercase()) {
            if let Some(w) = l.split_whitespace().next() {
                names.push(w.to_string());
            }
        }
    }
    names
}

/// The archiver must be `BackOtter`'s, as the rescue stick's build checks.
fn archiver_problem(sys: &Sys, opts: &Options) -> Option<Problem> {
    opts.repo.as_ref()?;
    let Some(exe) = find(sys, &opts.archiver) else {
        return Some(
            Problem::new(
                ProblemCode::ArchiverMissing,
                format!(
                    "{} isn't installed here; restore can't run it",
                    opts.archiver
                ),
            )
            .with("program", &opts.archiver),
        );
    };
    match sys.run_file(&exe, &["--version"]) {
        Some(v) if v.contains("backotter") => None,
        Some(v) => Some(
            Problem::new(
                ProblemCode::ArchiverNotBko,
                format!(
                    "{} isn't BackOtter's rustic ({}); restore needs rustic-bko",
                    opts.archiver,
                    v.trim()
                ),
            )
            .with("program", &opts.archiver)
            .with("version", v.trim()),
        ),
        // It answers nothing: no version to show.
        None => Some(
            Problem::new(
                ProblemCode::ArchiverNotBko,
                format!("{exe} --version failed; restore can't run it"),
            )
            .with("program", &opts.archiver)
            .with("version", crate::json::Value::Null),
        ),
    }
}

/// Why --repo-file's file gives the archiver no address, for a run that
/// has the archiver read the repository yet (`rawlist::before_restore`:
/// bko-rescue's is wiped with its keys in the boot stage).  Under --json,
/// what `json_problems` says of the file itself isn't said again.
fn repo_file_problem(opts: &Options, sys: &Sys) -> Option<Problem> {
    let f = opts.repo_file.as_deref()?;
    if !super::rawlist::before_restore(opts) {
        return None;
    }
    if opts.json && key_file_unsafe(sys, f, false).is_some() {
        return None;
    }
    let why = crate::repofile::unusable(f, &sys.p(f))?;
    Some(
        Problem::new(
            ProblemCode::KeyFileUnsafe,
            format!("--repo-file {f}: it {why}"),
        )
        .with("name", crate::json::Value::Null)
        .with("path", f)
        .with("check", "address"),
    )
}

/// The archiver EXE must know every option the restore stage gives it
/// (`Built::restore_options`): an older rustic-bko stops at one it doesn't
/// know (--target-metadata, since 0.11.4+backotter.10), with the targets
/// erased already, and one without --strict-exit would pass over what it
/// couldn't restore.  Its `restore --help` lists what it knows, each option
/// at the start of a line; no answer to that is no problem of it.  Not for
/// a run of one stage that doesn't come before the restore's.
fn archiver_lacks(sys: &Sys, opts: &Options, exe: &str, built: &Built) -> Option<Problem> {
    if built.restore_options.is_empty()
        || matches!(
            opts.only,
            Some(Stage::Open | Stage::Boot | Stage::Close | Stage::Status)
        )
    {
        return None;
    }
    let help = sys.run_file(exe, &["restore", "--help"])?;
    let known: Vec<&str> = help
        .lines()
        .flat_map(|l| {
            l.split_whitespace()
                .take_while(|w| w.starts_with('-'))
                .map(|w| w.trim_end_matches(','))
        })
        .collect();
    let lacks: Vec<&str> = built
        .restore_options
        .iter()
        .map(String::as_str)
        .filter(|o| !known.contains(o))
        .collect();
    if lacks.is_empty() {
        return None;
    }
    let version = sys.run_file(exe, &["--version"]).unwrap_or_default();
    Some(
        Problem::new(
            ProblemCode::ArchiverNotBko,
            format!(
                "{} ({}) has no restore {}, which the restore stage gives it: use rustic-bko 0.11.4+backotter.11 or newer",
                opts.archiver,
                version.trim(),
                lacks.join(", ")
            ),
        )
        .with("program", &opts.archiver)
        .with("version", version.trim()),
    )
}

pub struct Planned {
    pub mapping: Mapping,
    pub built: Built,
    pub problems: Problems,
    pub notes: Notes,
    /// What --fit-largest changed, if anything (fit.rs).
    pub fit: super::fit::Fit,
    /// The disks here, as `target::prepare` read them.
    pub system: target::System,
    /// Under --json, what the plan document says of the run that only the
    /// layout the stages build from can say (`JsonFacts`).
    pub json: Option<JsonFacts>,
}

/// What a --json plan works out with the layout the stages build from
/// (--fit-largest's, --pools'), for the plan document.
#[derive(Debug, Default)]
pub struct JsonFacts {
    /// The run bound to what was reviewed (J20): `jsonout::plan_sha256`.
    pub plan_sha256: String,
    /// The targets this session's partition stage recorded
    /// (`target::load_wrote`).
    pub recorded: Vec<String>,
    /// Whether this run's partition stage runs, wiping every target
    /// (`target::partition_runs`).
    pub partition_runs: bool,
    /// Per target, the stages that would make something anew on it, as
    /// exec would run them (with --through close when the run names no
    /// stage).
    pub writes: Vec<(String, Vec<&'static str>)>,
    /// The enrolments to make again (`jsonout::tokens_json`).
    pub tokens: Vec<crate::json::Value>,
}

/// The --json run's checks of its own arguments (holt-json.md, "Secrets"):
/// no prompt, so a repository without --password-file is a problem; a
/// password in the repository's URL never reaches argv or the log; and
/// every key file and the password file are bko-rescue's own, private.
fn json_problems(layout: &Layout, opts: &Options, sys: &Sys, built: &Built) -> Vec<Problem> {
    let mut out = Vec::new();
    if let Some(repo) = &opts.repo {
        if repo_has_password(repo) {
            out.push(Problem::new(ProblemCode::RepoHasPassword, "--repo: the repository's URL holds a password; under --json a rest-server's login goes in --repo-file FILE, never on the command line"));
        }
        if opts.password_file.is_none() {
            out.push(Problem::new(ProblemCode::PasswordNeeded, "--repo: give the repository's password with --password-file FILE (under --json nothing asks for it)"));
        }
    }
    // The keys whose files hold a passphrase as typed: none may end in a
    // newline, which cryptsetup and geli would take as part of it.
    let mut passphrase: Vec<String> = built
        .keys
        .iter()
        .filter(|k| k.unlock == "passphrase")
        .flat_map(|k| k.names.iter().cloned())
        .collect();
    for ds in layout.arr(&["storage", "zfs", "tools", "datasets"]) {
        let name = ds
            .get("name")
            .and_then(crate::json::Value::as_str)
            .unwrap_or_default();
        if ds
            .get("encryptionroot")
            .and_then(crate::json::Value::as_str)
            == Some(name)
            && ds.get("keyformat").and_then(crate::json::Value::as_str) == Some("passphrase")
        {
            passphrase.push(name.to_string());
        }
    }
    // The key file's NAME, else the flag of a file of the repository's:
    // its password, its address with a login (crate::repofile), its sftp
    // key (crate::sftp).
    let files = opts
        .key_files
        .iter()
        .map(|(n, f)| (Some(n.as_str()), "--key-file", f.as_str()))
        .chain(opts.password_file.iter().map(|f| (None, "--password-file", f.as_str())))
        .chain(opts.repo_file.iter().map(|f| (None, "--repo-file", f.as_str())))
        .chain(opts.ssh_key.iter().map(|f| (None, "--ssh-key", f.as_str())));
    for (name, flag, path) in files {
        let typed = name.is_some_and(|n| passphrase.iter().any(|p| p == n));
        if let Some((check, why)) = key_file_unsafe(sys, path, typed) {
            let flag = match name {
                Some(n) => format!("{flag} {n}={path}"),
                None => format!("{flag} {path}"),
            };
            out.push(Problem::new(ProblemCode::KeyFileUnsafe, format!("{flag}: {why}; under --json a key file must be a private file of bko-holt's own user")).with("name", name).with("path", path).with("check", check));
        }
    }
    out
}

/// The first line of the file at PATH, as far as 64 KiB, without its end.
fn first_line(path: &std::path::Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut b = Vec::new();
    std::fs::File::open(path)?.take(1 << 16).read_to_end(&mut b)?;
    b.truncate(b.iter().position(|c| *c == b'\n').unwrap_or(b.len()));
    Ok(b)
}

/// Whether PATH leads to /dev/null.
fn is_null(path: &std::path::Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let dev = |p: &std::path::Path| std::fs::metadata(p).ok().map(|m| m.rdev());
    dev(path).is_some_and(|d| d != 0 && Some(d) == dev(std::path::Path::new("/dev/null")))
}

/// Text mode's own checks of the new keys, before the disks are erased:
/// a --key-file that can't be read, or is empty (geli takes an empty one,
/// and the disk is encrypted with no passphrase at all), and a passphrase
/// that GELI's prompt would ask for where there is no terminal, only in a run
/// that writes (a plan is often looked at without one, and names the
/// --key-file).  A pipe (`<(...)`) is only looked at, never read: it could be
/// read only once.
fn text_key_problems(
    opts: &Options,
    sys: &Sys,
    built: &Built,
    tty: &dyn Fn() -> bool,
) -> Vec<Problem> {
    // GELI's and softraid's passphrases, of which the tool reads one line.
    let typed = |name: &String| {
        built.keys.iter().any(|k| {
            ["geli", "softraid"].contains(&k.kind)
                && matches!(k.unlock, "passphrase" | "old_passphrase")
                && k.names.contains(name)
        })
    };
    let mut out = Vec::new();
    for (name, path) in &opts.key_files {
        let real = sys.p(path);
        let (check, why) = match std::fs::metadata(&real) {
            Err(e) => ("missing", format!("can't be read: {e}")),
            Ok(m) if m.is_dir() => ("regular", "is a directory".into()),
            Ok(m) if m.is_file() && m.len() == 0 => ("empty", "is empty".into()),
            Ok(m) if m.is_file() => match first_line(&real) {
                Err(e) => ("missing", format!("can't be read: {e}")),
                Ok(l) if l.is_empty() && typed(name) => {
                    ("empty", "has nothing on its first line, which is all that is taken as the passphrase".into())
                }
                Ok(_) => continue,
            },
            Ok(_) if typed(name) && is_null(&real) => ("empty", "is /dev/null, so the passphrase would be empty".into()),
            Ok(_) => continue,
        };
        out.push(
            Problem::new(
                ProblemCode::KeyFileUnsafe,
                format!("--key-file {name}={path}: the file {why}"),
            )
            .with("name", name.as_str())
            .with("path", path.as_str())
            .with("check", check),
        );
    }
    let asked = |k: &&super::commands::KeyAsk| {
        k.kind == "geli"
            && !k.given
            && matches!(k.unlock, "passphrase" | "old_passphrase")
            // (Key slot 1 is never asked for: it has a problem of its own.)
            && !k.names.first().is_some_and(|n| n.ends_with(":1"))
    };
    let mut asks = built.keys.iter().filter(asked).peekable();
    if opts.commit && asks.peek().is_some() && !tty() {
        out.extend(asks.map(|k| {
            let name = k.names.first().map_or("", String::as_str);
            Problem::new(
                ProblemCode::KeyNeeded,
                format!("{name}: there is no terminal to ask for its new passphrase on: give it with --key-file {name}=FILE"),
            )
            .with("name", name)
            .with("group", k.group.as_str())
            .with("kind", k.kind)
        }));
    }
    out
}

/// A --key-file whose NAME nothing in this restore asks for (a slip of the
/// pen): it isn't used, and the passphrase is asked for.
fn unused_key_files(layout: &Layout, opts: &Options, built: &Built) -> Vec<Note> {
    let mut names: Vec<&str> = built
        .keys
        .iter()
        .flat_map(|k| k.names.iter().map(String::as_str))
        .collect();
    names.extend(
        layout
            .arr(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .filter_map(|d| d.get_str("name")),
    );
    // Nothing known to ask: another part of load may still use the file.
    if built.keys.is_empty() {
        return Vec::new();
    }
    let known: Vec<&str> = built
        .keys
        .iter()
        .filter_map(|k| k.names.first().map(String::as_str))
        .collect();
    opts.key_files
        .iter()
        .filter(|(n, _)| !names.contains(&n.as_str()))
        .map(|(n, _)| {
            Note::new(
                NoteCode::Other,
                format!("--key-file {n}=...: nothing here is unlocked by that name, so the file isn't used (the names: {})", known.join(", ")),
            )
        })
        .collect()
}

/// A FreeBSD that starts by BIOS restored on a machine started with UEFI
/// (HERE), or the other way round, whose disks have nothing for that
/// firmware to start: the restore makes what the source had.
fn other_firmware(layout: &Layout, here: Option<&str>) -> Option<Note> {
    use crate::other::freebsd;
    let disks = || layout.disks.iter().filter(|d| !d.parts.is_empty());
    let has = |types: &[&str]| {
        let mut parts = disks().flat_map(|d| &d.parts);
        parts.any(|p| types.iter().any(|t| p.ptype.eq_ignore_ascii_case(t)))
    };
    let mbr = disks().any(|d| d.parts.iter().any(|p| p.ptype.starts_with("0x")));
    let text = match here {
        Some("uefi")
            if !layout.uefi() && !has(&["c12a7328-f81f-11d2-ba4b-00a0c93ec93b", "0xef"]) =>
        {
            "the source started by BIOS and has no EFI partition, and this machine was started with UEFI: the restored disk starts only where the firmware's BIOS mode (\"legacy\", \"CSM\") can be turned on"
        }
        Some("bios")
            if layout.uefi()
                && !mbr
                && !has(&[freebsd::FREEBSD_BOOT, freebsd::MIDNIGHTBSD_BOOT]) =>
        {
            "the source started with UEFI and has no BIOS boot partition, and this machine was started by BIOS: turn UEFI on in the firmware to start the restored disk"
        }
        _ => return None,
    };
    Some(Note::new(NoteCode::Other, text.to_string()))
}

/// The source's own disk (or an earlier restore of it) attached beside the
/// targets.  The restored one has its table's and its pool's identity: with
/// both there, `MidnightBSD` 4.1's boot code took one for the other and
/// found no loader ("can't read MOS of pool zroot").
fn same_system_beside(layout: &Layout, system: &target::System, mapping: &Mapping) -> Vec<Note> {
    let ours = target::layout_uuids(layout);
    let beside = system.disks.iter().filter(|t| {
        !mapping.pairs.iter().any(|(_, tgt)| *tgt == t.b.name)
            && layout.disks.iter().any(|d| t.is_ours(d, &ours))
    });
    beside
        .map(|t| {
            Note::new(
                NoteCode::Other,
                format!("WARNING: {} holds this system too (the source's own disk, or an earlier restore of it), and the restored one gets the same identity: take that disk out before the restored system's first start, which may fail or use the wrong disk with both there", t.describe()),
            )
        })
        .collect()
}

/// Whether a passphrase can be asked for: a terminal of this process's own.
fn tty_there() -> bool {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/tty")
        .is_ok()
}

/// Whether a repository's URL holds a password: `SCHEME://USER:PASS@...`,
/// rest:'s too (`rest:https://user:pass@host/`).
pub fn repo_has_password(repo: &str) -> bool {
    let Some((_, rest)) = repo.split_once("://") else {
        return false;
    };
    let authority = rest.split('/').next().unwrap_or(rest);
    authority
        .rsplit_once('@')
        .is_some_and(|(userinfo, _)| userinfo.contains(':'))
}

/// REPO with the password in its URL (`repo_has_password`) as `REDACTED`,
/// so it is still refused: what a --json run's document, its commands and
/// its record carry in its place (holt-json.md, Principle 4).  Any other
/// REPO as it is.
pub fn repo_redacted(repo: &str) -> String {
    if !repo_has_password(repo) {
        return repo.to_string();
    }
    let Some((scheme, rest)) = repo.split_once("://") else {
        return repo.to_string();
    };
    let end = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    let Some((userinfo, host)) = authority.rsplit_once('@') else {
        return repo.to_string();
    };
    let user = userinfo.split_once(':').map_or(userinfo, |(u, _)| u);
    format!("{scheme}://{user}:REDACTED@{host}{path}")
}

/// The password in this load run's own arguments (`load::main`), which
/// `text_repo_redacted` hides wherever its address is, quoted or not.
pub(crate) static KNOWN: std::sync::OnceLock<address::Known> = std::sync::OnceLock::new();

/// TEXT with the password of every repository URL in it as `REDACTED`:
/// `repo_redacted`'s rule for each `SCHEME://`, not only the first (a
/// load.log line, a command as `Cmd::shell` writes it, an archiver's
/// stderr: ext-audit 006), but to the last `@` in the URL's word, as a
/// password may have a `/` in it (QA 30).  It is for the text of others:
/// load hides the password of an address it knows before that goes into a
/// line (`address::shown`).  A URL's word ends, as `url_end` says, at its
/// closing quote when it opens with one (`{:?}`'s and Go's `%q`'s `"`, a
/// shell's `'`), else at white space or `"`: a password typed with a space
/// or a quote in it (rustic-bko takes one, percent-encoding it) is redacted
/// whole where it is quoted.  What Go says is wrong in a URL goes too
/// (`wrong_url_parts`), and the run's own password first (`KNOWN`).  TEXT with no such URL is given back as it is.
pub fn text_repo_redacted(text: &str) -> std::borrow::Cow<'_, str> {
    match KNOWN.get() {
        Some(known) => urls_redacted(&known.hide(text)).into_owned().into(),
        None => urls_redacted(text),
    }
}

fn urls_redacted(text: &str) -> std::borrow::Cow<'_, str> {
    let mut out = String::new();
    // TEXT's bytes before DONE are in OUT; the next `://` is looked for
    // from AT.
    let mut done = 0;
    let mut at = 0;
    while let Some(i) = text[at..].find("://") {
        let start = at + i + 3;
        let url = &text[start..url_end(text, at, at + i, start)];
        // (Up to another URL in the same quotes.)
        let url = url.split("://").next().unwrap_or(url);
        at = start;
        // (An image's tag, `docker://HOST/NAME:TAG@sha256:...`, is after a
        // `/`.)
        let colon = url.find([':', '/']).filter(|&k| url[k..].starts_with(':'));
        let sftp = text[..start].ends_with("sftp://");
        if sftp && address::is_plain_sftp(&format!("sftp://{url}")) {
            continue;
        }
        if let Some((colon, last)) = colon.zip(url.rfind('@')).filter(|(k, last)| k < last) {
            out.push_str(&text[done..=start + colon]);
            out.push_str("REDACTED");
            // A `pass=` there may have the `@`: nothing would say any more
            // that what is after it is a password's.
            let item = address::item(&url[colon..]).is_some_and(|(k, _)| colon + k < last);
            done = start + if item { url.len() } else { last };
            at = done;
        }
    }
    let out = if done == 0 {
        std::borrow::Cow::Borrowed(text)
    } else {
        std::borrow::Cow::Owned(out + &text[done..])
    };
    wrong_url_parts(&out).map_or(out, std::borrow::Cow::Owned)
}

/// TEXT without what Go's url.Parse says is wrong in a URL (`parse "URL":
/// invalid port ":s3c" after host`, `invalid URL escape "%cr"`), a part of
/// its password where that has a `/`, `#` or `?`, or a `%`; nor the port at
/// the end of the URL it quotes, which it cuts at a `#`.  None: it says
/// nothing.
fn wrong_url_parts(text: &str) -> Option<String> {
    let mut out: Option<String> = None;
    for said in ["invalid port ", "invalid URL escape "] {
        for (i, _) in text.match_indices(said) {
            let rest = &text[i + said.len()..];
            // Its quotes, escaped where the whole is in a JSON string.
            let slashes = rest.len() - rest.trim_start_matches('\\').len();
            if !rest[slashes..].starts_with('"') {
                continue;
            }
            let quote = &rest[..=slashes];
            let start = text.len() - rest.len() + quote.len();
            let end = url_end(text, start - 1, start, start);
            let part = text[start..end].trim_end_matches('\\');
            let (before, part) = part.strip_prefix(':').map_or((quote, part), |p| (":", p));
            if !part.is_empty() {
                let whole = format!("{before}{part}{quote}");
                let hidden = format!("{before}REDACTED{quote}");
                out = Some(out.as_deref().unwrap_or(text).replace(&whole, &hidden));
            }
        }
    }
    out
}

/// Where in TEXT the word of the URL whose `://` is at SEP (the rest of it
/// from START) ends, for `text_repo_redacted`.  Always at a line's end.
/// Else by the quote the URL's word opens with (the
/// nearest `"` or `'` before SEP, after FROM, the last URL's end, with no
/// white space between):
/// - `"`, after K backslashes (K is 1 in a JSON string's `\"`): at the
///   first `"` after no more than K backslashes; one after more is a quote
///   escaped inside the string (`{:?}`'s and `%q`'s `\"`, JSON's `\\\"`).
/// - `'` (`shell_quote`): at the first `'` that doesn't begin `'\''` (in
///   a JSON string `'\\''`), the shell's quote inside a quoted word.
/// - none: at white space or `"`.
fn url_end(text: &str, from: usize, sep: usize, start: usize) -> usize {
    let b = text.as_bytes();
    let backslashes = |k: usize| b[..k].iter().rev().take_while(|&&c| c == b'\\').count();
    let opener = text[from..sep]
        .char_indices()
        .map(|(i, c)| (from + i, c))
        .rev()
        .find(|&(_, c)| c.is_whitespace() || c == '"' || c == '\'')
        .filter(|&(_, c)| c == '"' || c == '\'');
    // The length of the shell's `'\''` at E (`'\\''` in a JSON string),
    // or 0.
    let inner_quote = |e: usize| {
        let n = b[e + 1..].iter().take_while(|&&c| c == b'\\').count();
        if b[e] == b'\'' && n > 0 && b[e + 1 + n..].starts_with(b"''") { n + 3 } else { 0 }
    };
    let mut e = start;
    while let Some(c) = text[e..].chars().next() {
        let end = c == '\n'
            || match opener {
                Some((q, '"')) => c == '"' && backslashes(e) <= backslashes(q),
                Some(_) => c == '\'' && inner_quote(e) == 0,
                None => c == '"' || c.is_whitespace(),
            };
        if end {
            break;
        }
        e += match opener {
            Some((_, '\'')) if c == '\'' => inner_quote(e),
            _ => c.len_utf8(),
        };
    }
    e
}

/// ARGS with each that holds a repository URL's password redacted
/// (`repo_redacted)`: a --json run's `args` and its last-load.json.
pub fn args_redacted(args: &[String]) -> Vec<String> {
    args.iter().map(|a| repo_redacted(a)).collect()
}

/// ARGS as the log's first line and a document's `args` have them: --repo's
/// value with its password hidden by itself (`address::shown`), whatever is
/// in it.
pub(crate) fn args_shown(args: &[String]) -> Vec<String> {
    let mut args = args.to_vec();
    for i in 1..args.len() {
        if args[i - 1] == "--repo" {
            args[i] = address::shown(&args[i]);
        }
    }
    args
}

/// The first of the key-file checks PATH fails (holt-json.md, "Secrets"
/// 4): its name and why, or None.  Never reads the key, but for the last
/// byte of one a passphrase is TYPED into (a newline there).
pub(crate) fn key_file_unsafe(
    sys: &Sys,
    path: &str,
    typed: bool,
) -> Option<(&'static str, String)> {
    use std::os::unix::fs::{FileExt, MetadataExt};
    if !path.starts_with('/') {
        return Some(("absolute", "not an absolute path".into()));
    }
    let real = sys.p(path);
    let Ok(m) = std::fs::symlink_metadata(&real) else {
        return Some(("missing", "isn't there".into()));
    };
    if !m.file_type().is_file() {
        return Some((
            "regular",
            "isn't a regular file (a symbolic link is refused)".into(),
        ));
    }
    let me = crate::sys::euid();
    if m.uid() != me {
        return Some((
            "owner",
            format!("is owned by uid {}, not bko-holt's {me}", m.uid()),
        ));
    }
    if m.mode() & 0o077 != 0 {
        return Some((
            "mode",
            format!(
                "has mode {:o}: group or others may read it",
                m.mode() & 0o7777
            ),
        ));
    }
    let dir = real.parent().map(std::fs::symlink_metadata);
    match dir {
        Some(Ok(d)) if d.uid() != me => {
            return Some((
                "dir_owner",
                format!(
                    "is in a directory owned by uid {}, not bko-holt's {me}",
                    d.uid()
                ),
            ));
        }
        Some(Ok(d)) if d.mode() & 0o077 != 0 => {
            return Some((
                "dir_mode",
                format!(
                    "is in a directory of mode {:o}: group or others may reach it",
                    d.mode() & 0o7777
                ),
            ));
        }
        Some(Ok(_)) => {}
        _ => return Some(("dir_owner", "its directory can't be read".into())),
    }
    if m.len() == 0 {
        return Some(("empty", "is empty".into()));
    }
    if m.len() > 8 << 20 {
        return Some(("too_big", format!("is {} bytes, more than 8 MiB", m.len())));
    }
    if typed {
        let mut last = [0u8];
        let read = std::fs::File::open(&real).and_then(|f| f.read_exact_at(&mut last, m.len() - 1));
        if read.is_err() {
            return Some(("missing", "can't be read".into()));
        }
        if last[0] == b'\n' {
            return Some((
                "newline",
                "ends in a newline, which would be part of the passphrase".into(),
            ));
        }
    }
    None
}

/// Every check `plan` makes; the writing stages make them again first.
pub fn check(layout: &Layout, opts: &Options, sys: &Sys) -> Planned {
    let listed = super::rawlist::Listed::new();
    let listed = super::rawlist::may_list(opts).then_some(&listed);
    check_listed(layout, opts, sys, listed)
}

/// `check`, with the snapshot's raw images listed at most once for LISTED
/// (load/rawlist.rs), for a caller that checks twice; not at all without it.
fn check_listed(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    listed: Option<&super::rawlist::Listed>,
) -> Planned {
    // A layout not yet edited for --reformat (a caller other than load::run).
    let edited = super::reformat::edited(layout, &opts.reformats);
    let layout = edited.as_ref().unwrap_or(layout);
    let given = layout;
    let target::Prepared {
        mapping,
        layout,
        fit,
        system,
    } = target::prepare(layout, opts, sys);
    let layout = &*layout;
    let no_archiver = archiver_problem(sys, opts);
    let exe = find(sys, &opts.archiver).filter(|_| no_archiver.is_none());
    let (mut raw_problems, mut raw_notes) = (Vec::new(), Notes::new());
    let with_images;
    let opts = match super::rawlist::check(
        sys,
        layout,
        opts,
        exe.as_deref(),
        listed,
        &mut raw_problems,
        &mut raw_notes,
    ) {
        Some(l) => {
            with_images = Options {
                raw_images: Some(l),
                ..opts.clone()
            };
            &with_images
        }
        None => opts,
    };
    let built = commands::build(layout, opts, &mapping);
    super::space::confirm(
        sys,
        opts,
        exe.as_deref(),
        &built,
        listed.is_some(),
        &mut raw_problems,
        &mut raw_notes,
    );
    let mut problems = mapping.problems.clone();
    problems.extend(target::bystander_problems(
        layout,
        opts,
        &system,
        sys,
        &mapping,
        &built.made,
        &built.pools,
    ));
    // ZimaOS: its fixed PARTUUIDs on a disk here that isn't a target.
    problems.extend(super::zimaos::host_problems(layout, &system, &mapping));
    problems.extend(built.coded_problems());
    problems.extend(no_archiver);
    problems.extend(
        exe.as_deref()
            .and_then(|exe| archiver_lacks(sys, opts, exe, &built)),
    );
    problems.extend(repo_file_problem(opts, sys));
    problems.extend(raw_problems);
    // What only a script runs, for a run that wipes the targets, in the
    // stages it runs (a plan: all of them): with the disks erased already, a
    // stage run on its own goes on as far as it can.
    let wipes = sys.privileged && target::partition_runs(layout, opts, &system, sys, &mapping);
    let scripts = match opts.stages() {
        _ if !wipes => Vec::new(),
        run if run.iter().any(|s| s.writes()) => run,
        _ => Stage::WRITING.to_vec(),
    };
    problems.extend(missing_tools(sys, &built, &scripts));
    if wipes && crate::other::Family::current() == Some(crate::other::Family::FreeBsd) {
        let of_target = |p: &Problem| p.str_field("target").map(str::to_string);
        // One word for each disk: load's own first, which close lets go of.
        for p in left_open(opts, &system, &mapping, &built)
            .into_iter()
            .chain(geom_held(sys, layout, &system, &mapping, &built))
        {
            let said = |x: &Problem| x.code == ProblemCode::OursBusy && of_target(x) == of_target(&p);
            if !problems.iter().any(said) {
                problems.push(p);
            }
        }
    }
    // The backup itself, while the disks still hold what they held.
    if wipes {
        super::inbackup::check(
            sys,
            layout,
            opts,
            exe.as_deref(),
            &mut problems,
            &mut raw_notes.0,
        );
        if !opts.json {
            problems.extend(text_key_problems(opts, sys, &built, &tty_there));
            raw_notes.0.extend(unused_key_files(layout, opts, &built));
        }
    }
    if crate::other::Family::current() == Some(crate::other::Family::FreeBsd) {
        raw_notes.0.extend(other_firmware(layout, super::jsonout::boot_mode_here(sys)));
        raw_notes.0.extend(same_system_beside(layout, &system, &mapping));
    }
    // A filesystem mounted nowhere at the dump, its only copy on a target
    // this run wipes (load/unbacked.rs, audit r2stacks-3).
    let only = super::unbacked::only_copy_problems(
        crate::other::Family::current(),
        layout,
        opts,
        sys,
        &system,
        &mapping,
        &built,
    );
    problems.retain(|p| !super::apart::said_by(p, &only));
    problems.extend(only);
    // What no backup has of a ZFS pool on such a target (load/zfslost.rs).
    problems.extend(super::zfslost::problems(
        crate::other::Family::current(),
        layout,
        opts,
        sys,
        &system,
        &mapping,
    ));
    // A same-named stale ZFS pool's label on a target this run wipes
    // (load/unbacked.rs, audit list A entry 6).
    problems.extend(super::unbacked::stale_pool_problems(
        crate::other::Family::current(),
        layout,
        opts,
        sys,
        &system,
        &mapping,
        &built,
    ));
    // Before zpool is asked for its features: this loads its module.
    if wipes {
        problems.extend(failing_tools(sys, &built));
    }
    // Where bko-backup left something out, each target that isn't blank and
    // that this run would erase something on (load/left_out.rs).
    let writes = || {
        let rows = || super::status::rows(given, opts, sys).0;
        would_run(layout, opts, sys, &system, &mapping, &built, rows).writes
    };
    problems.extend(securelevel_problem(crate::other::Family::current(), sys, writes));
    problems.extend(super::left_out::problems(layout, opts, sys, &system, &mapping, writes));
    problems.extend(lvm_problem(sys, layout));
    problems.extend(thin_problems(sys, layout));
    // `--only restore` and `--only boot` write into whatever is mounted at
    // the tree; no stage of theirs mounts the targets' over another disk's
    // (audit exec-2-only): at a place or above it, on a disk or a ZFS pool
    // on one (A25's gaps).  --through's mount row counts neither that one
    // nor one of the targets' it hides, so its mount stage runs.
    if let Some(stage @ (Stage::Restore | Stage::Boot)) = opts.only {
        let targets: Vec<String> = mapping.pairs.iter().map(|(_, t)| t.clone()).collect();
        let places: Vec<String> = std::iter::once(opts.target.clone())
            .chain(built.mount_points.iter().cloned())
            .collect();
        for (path, disk) in target::foreign_tree(sys, &system, &targets, &opts.target, &places) {
            problems.push(
                Problem::new(
                    ProblemCode::TreeNotTargets,
                    format!(
                        "{path} is {disk}'s, which is no target: --only {} would write into that disk's tree, not the targets'.  Unmount it (or close that restore), then run the mount stage (--only mount, or --through {})",
                        stage.name(),
                        stage.name()
                    ),
                )
                .with("path", path.as_str())
                .with("disk", disk.as_str()),
            );
        }
    }
    let mut notes = mapping.notes.clone();
    notes.extend(built.coded_notes());
    notes.extend(super::left_out::note(layout));
    notes.extend(raw_notes.0);
    let restored: Vec<String> = mapping.pairs.iter().map(|(s, _)| s.clone()).collect();
    notes.extend(duplicate_name_notes(
        layout,
        (!restored.is_empty()).then_some(restored.as_slice()),
    ));
    // Two keys in one file: refused where this run makes what they open.
    // What an earlier bko-holt made goes on, and is warned of.
    let clashes = key_clashes(layout, opts, &built, &problems);
    if !clashes.is_empty() {
        let rows = || super::status::rows(given, opts, sys).0;
        let would = would_run(layout, opts, sys, &system, &mapping, &built, rows);
        let makes = would.partition || !would.remaking.is_empty();
        for c in clashes {
            if makes {
                problems.push(c.refused());
            } else {
                notes.push(Note::new(NoteCode::Other, c.warning));
            }
        }
    }
    problems.extend(zfs_problems(sys, layout, &mut notes));
    problems.extend(super::kernelfs::problems(
        sys, opts, layout, &built, &mut notes,
    ));
    if super::has_omitted(&layout.v) {
        problems.push(Problem::new(
            ProblemCode::FromBugReport,
            "this layout comes from a bug report (`bko-holt report-bug`), which leaves boot-area and ESP images out: restore from the dump itself",
        ));
    }
    if !sys.privileged {
        problems.push(Problem::new(ProblemCode::NotRoot, "not running as root: the target disks' tables and signatures can't be read, so blank disks can't be told from used ones"));
    }
    // Under --json (holt-json.md, J20 and "Secrets"): the run's own
    // arguments and the plan's hash, below; text mode never comes there.
    // open (J14): a container whose only key was load's temporary one can't
    // be opened once that key is gone (a reboot), or once boot replaced it
    // with the restored key file, which is inside it.
    let only_open = opts.only == Some(Stage::Open);
    if only_open {
        problems.extend(super::status::lost_key_problems(layout, opts, &built, sys));
    }
    // boot's key steps ran and RUN_DIR/keys was wiped after them (keys.done,
    // holt-json.md's open question 25), for this layout on these targets,
    // and this run runs nothing before boot (boot again, close, a status,
    // or a plan of such a run): the run skips the key steps, so the keys
    // and key files they took aren't asked for again.
    if keys_done_late(layout, opts, sys, &system, &mapping) {
        problems.retain(|p| !KEY_STEP_CODES.contains(&p.code));
    }
    // The erase gate (J19).  Under --json, on every target of every run
    // but open's.  In text mode (since audit mut-1), only on a target this
    // run would make something anew on (`would_run`'s writes: partition,
    // or assemble's or format's creating commands): without it the
    // partition stage wiped the source's own disk as found with no --erase
    // (run for its changed table, or for another target's sake).  A text
    // run of later stages on disks that already hold the layout's table
    // and filesystems (a resume after a reboot, which forgets the records:
    // `--only mount`, restore, boot, close, an `--only boot` repair) wipes
    // nothing and goes on without --erase, as it always did.  open wipes
    // nothing: under --json its gate takes an earlier restore's disks
    // (J14) in place of --erase's.
    if !only_open {
        let gate = target::erase_gate(layout, opts, &system, sys, &mapping);
        if opts.json || gate.is_empty() {
            problems.extend(gate);
        } else {
            let would = would_run(layout, opts, sys, &system, &mapping, &built, || {
                super::status::rows(given, opts, sys).0
            });
            let wiped = |p: &Problem| {
                would
                    .writes
                    .iter()
                    .any(|(t, w)| !w.is_empty() && p.str_field("target") == Some(t.as_str()))
            };
            for p in gate {
                if wiped(&p) {
                    problems.push(p);
                    continue;
                }
                // A run that wipes nothing, but this session's records
                // (a partition record, restore.started) put the source
                // disk on another disk than this target: without --map the
                // mapping takes the source's own disk, and a resume would
                // go on over the old system in place (`--only restore`
                // writing the backup's older files over it).  Still
                // refused, saying which disk and what to pass.  With no
                // record (a reboot cleared them), as before.
                let (Some(src), Some(tgt)) = (p.str_field("disk"), p.str_field("target")) else {
                    continue;
                };
                let (Some(d), Some(t)) = (layout.disk(src), system.disk(tgt)) else {
                    continue;
                };
                let elsewhere = target::recorded_elsewhere(layout, d, tgt, sys);
                let by_map = opts.maps.iter().any(|(s, _)| s == src);
                if !elsewhere.is_empty() {
                    let src = src.to_string();
                    problems.push(target::elsewhere_problem(
                        p, &src, t, &elsewhere, &system, by_map,
                    ));
                    continue;
                }
                // The same across a reboot, which clears those records:
                // with no --map for it, the source disk went to its own
                // disk, and another attached disk carries its identifiers
                // (an earlier restore's from this dump).  A resume of that
                // restore would go on over the old system in place; still
                // refused, naming that disk, and --map to either disk goes
                // on (audit resume-no-map-in-place).  With no such disk (an
                // in-place resume on the own disks), as before.
                if !by_map {
                    let others = target::carried_elsewhere(layout, d, opts, &system, &mapping);
                    if !others.is_empty() {
                        let src = src.to_string();
                        problems.push(target::carried_problem(p, &src, t, &others, &system));
                    }
                }
            }
        }
    }
    let mut kept_wipe = None;
    let mut remade = Vec::new();
    let json = opts.json.then(|| {
        if only_open {
            problems.extend(target::open_gate(layout, &system, sys, &mapping));
        }
        problems.extend(json_problems(layout, opts, sys, &built));
        let plan_sha256 = super::jsonout::plan_sha256(&built, &mapping, &system, sys);
        if let Some(want) = opts.expect_plan.as_deref().filter(|w| **w != plan_sha256) {
            problems.push(
                Problem::new(ProblemCode::PlanChanged, format!("--expect-plan {want}: this run's plan is {plan_sha256}: a command or a disk's identity changed since the plan was reviewed"))
                    .with("expected", want)
                    .with("got", plan_sha256.as_str())
                    // Which disk moved can't be read from a hash alone.
                    .with("targets", crate::json::Value::Null),
            );
        }
        let recorded = mapping
            .pairs
            .iter()
            .filter(|(s, t)| matches!((layout.disk(s), system.disk(t)), (Some(d), Some(t)) if target::load_wrote(layout, d, t, sys)))
            .map(|(_, t)| t.clone())
            .collect();
        let would = would_run(layout, opts, sys, &system, &mapping, &built, || super::status::rows(given, opts, sys).0);
        // Nothing made anew over this session's restore (J19).
        problems.extend(super::status::remake_problems(&mapping, &system, &would, sys));
        problems.extend(super::status::snapshot_problems(&mapping, &system, &would, opts, sys));
        if would.copies {
            problems.extend(super::anew::copy_problems(opts, &system, sys, &mapping, &built));
        }
        notes.extend(super::status::snapshot_note(&mapping, &system, &would, opts, sys));
        remade = super::anew::problems(layout, opts, &system, sys, &mapping, &built, &would);
        kept_wipe = Some(super::keptwipe::problems(layout, opts, &system, sys, &mapping, &built, &would));
        let tokens = super::jsonout::tokens_json(layout);
        JsonFacts { plan_sha256, recorded, partition_runs: would.partition, writes: would.writes, tokens }
    });
    // Nothing copied over another snapshot's copy, nor over files copied by
    // hand, in text mode either, nor made anew that a restore may be in,
    // without --erase.
    let mut targets = mapping.pairs.iter().filter_map(|(_, t)| system.disk(t));
    let used = sys.privileged && targets.any(|t| !t.blank() && !target::is_erased(opts, t, sys));
    let marked = super::anew::here(&mapping, &system, sys);
    if !opts.json && (used || marked || super::status::copied_snapshot(&mapping, &system, sys).is_some()) {
        let would = would_run(layout, opts, sys, &system, &mapping, &built, || super::status::rows(given, opts, sys).0);
        problems.extend(super::status::snapshot_problems(&mapping, &system, &would, opts, sys));
        if would.copies {
            problems.extend(super::anew::copy_problems(opts, &system, sys, &mapping, &built));
        }
        notes.extend(super::status::snapshot_note(&mapping, &system, &would, opts, sys));
        remade = super::anew::problems(layout, opts, &system, sys, &mapping, &built, &would);
    }
    // Nothing cleared under a kept LUKS2 header but what this session has
    // just emptied (load/keptwipe.rs): in text mode too.
    if !opts.json && !built.kept.is_empty() {
        let would = would_run(layout, opts, sys, &system, &mapping, &built, || super::status::rows(given, opts, sys).0);
        kept_wipe = Some(super::keptwipe::problems(layout, opts, &system, sys, &mapping, &built, &would));
    }
    for p in kept_wipe.into_iter().flatten().chain(remade) {
        // (A target refused for the same already isn't twice.)
        let said = problems.iter().any(|q| {
            matches!(q.code, ProblemCode::EraseRequired | ProblemCode::RemakeAfterRestore)
                && q.str_field("target") == p.str_field("target")
        });
        if !said {
            problems.push(p);
        }
    }
    Planned {
        mapping,
        built,
        problems,
        notes,
        fit,
        system,
        json,
    }
}

/// Two keys that the plan puts in one file, the second over the first.
struct KeyClash {
    /// The ZFS encryption root that needs a --key-file.
    name: String,
    refusal: String,
    warning: String,
}

impl KeyClash {
    fn refused(self) -> Problem {
        Problem::new(ProblemCode::KeyNeeded, self.refusal)
            .with("name", self.name.as_str())
            .with("group", self.name.as_str())
            .with("kind", "zfs")
    }
}

/// What --key-file's FILE for encryption root ASK has to hold.
fn key_words(ask: &commands::KeyAsk) -> &'static str {
    match ask.min_bytes {
        32 => "32 random bytes",
        64 => "64 random hex digits",
        _ => "a passphrase",
    }
}

/// The keys that would be written over one another: in the keystore, or else
/// in their temporary file.  PROBLEMS: a root refused for its key already
/// isn't named again.
fn key_clashes(
    layout: &Layout,
    opts: &Options,
    built: &Built,
    problems: &Problems,
) -> Vec<KeyClash> {
    let asks = super::jsonout::zfs_key_asks(layout, opts, built, problems);
    let mut clashes = Vec::new();
    // Roots that the source opened with one key file, which format puts both
    // keys in: right only where --key-file gives both the same one.
    let mut one_place = Vec::new();
    for (i, b) in built.key_places.iter().enumerate() {
        let key = opts.key_file(&b.root);
        let Some(a) = built.key_places[..i].iter().find(|a| {
            let same_key = key.is_some() && opts.key_file(&a.root) == key;
            a.node == b.node && a.below == b.below && !same_key
        }) else {
            continue;
        };
        one_place.push(b.root.as_str());
        let only_a = key.is_some() && opts.key_file(&a.root).is_none();
        let name = if only_a { &a.root } else { &b.root };
        let what = asks.iter().find(|k| k.group == b.root).map_or("", key_words);
        let (a, b) = (&a.root, &b.root);
        let both = format!("--key-file {a}=FILE --key-file {b}=FILE");
        clashes.push(KeyClash {
            name: name.clone(),
            refusal: format!(
                "ZFS encryption roots {a} and {b}: the source opened both with one key file, but here each would get a key of its own: one would be written over the other, and the restored system couldn't unlock both. Give both the same key ({what}) with {both}"
            ),
            warning: format!(
                "WARNING: the source opened ZFS encryption roots {a} and {b} with one key file. If they weren't made with the same key here, that file holds the key of only one of them, and the restored system can't unlock the other: start the restore again, with the same key for both ({both})"
            ),
        });
    }
    // The files of the LUKS containers' keys, whether the key is the only one
    // or has a passphrase beside it: assemble makes them with dd.
    let steps = built.stage(Stage::Assemble).iter().flat_map(|c| &c.argv);
    let mut held: Vec<(String, String)> = steps
        .filter_map(|arg| arg.strip_prefix("of="))
        .filter_map(|path| Some((path, path.rsplit_once('/')?.1)))
        .map(|(path, name)| (path.to_string(), format!("LUKS container {name}")))
        .collect();
    // A root's file has its name with each / as _ (rpool/data/a and
    // rpool/data_a), a container's its own (rpool_x and rpool/x).
    for root in &asks {
        let name = &root.group;
        if root.given || root.unlock != "temporary" || one_place.contains(&name.as_str()) {
            continue;
        }
        let Some(path) = super::status::temporary_key(root) else {
            continue;
        };
        let Some((_, other)) = held.iter().find(|(p, _)| *p == path) else {
            held.push((path, format!("ZFS encryption root {name}")));
            continue;
        };
        let what = key_words(root);
        // --key-file goes by the name alone.
        let (own, too) = if *other == format!("LUKS container {name}") {
            ("a key", format!(" (it is then the key of {other} too)"))
        } else {
            ("a key of its own", String::new())
        };
        clashes.push(KeyClash {
            name: name.clone(),
            refusal: format!(
                "ZFS encryption root {name}: its new key and that of {other} would have the same temporary key file {path}: one would be written over the other, and the restored system couldn't unlock both. Give {name} {own} ({what}) with --key-file {name}=FILE{too}"
            ),
            warning: format!(
                "WARNING: ZFS encryption root {name} and {other} have the same temporary key file {path}. If they were made without --key-file, it holds the key of only one of them, and the restored system can't unlock the other: start the restore again, with {own} for {name} (--key-file {name}=FILE){too}"
            ),
        });
    }
    clashes
}

/// The problems a key not given makes, which `keys_done_late` takes back:
/// the boot stage's key steps are all that would use the key once the
/// containers are made.
pub(crate) const KEY_STEP_CODES: &[ProblemCode] = &[
    ProblemCode::KeyNeeded,
    ProblemCode::KeptHeaderKeyNeeded,
    ProblemCode::KeyFileUnrestorable,
    ProblemCode::KeyNameUnusable,
];

/// Whether boot's key steps ran in this `RUN_DIR` for this layout on these
/// targets (`status::keys_done_here`) and OPTS runs nothing before boot: the
/// boot stage again, close, a status; or a plan (`--through plan`) whose
/// run would skip every stage before boot, or a mount stage (Go on's
/// mount, boot, close once the tree was closed: audit review P-1), with
/// this restore's copy complete (restore.done) and the partition stage
/// not running again (no `--erase` that makes it run).  Then no key is needed: boot skips its key
/// steps (exec.rs).  A marker another restore in this session left, or a
/// plan of a restore begun again, needs the keys as ever.
pub(crate) fn keys_done_late(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &target::System,
    mapping: &Mapping,
) -> bool {
    if !super::status::keys_done_here(layout, mapping, sys) {
        return false;
    }
    let stages = opts.stages();
    if stages
        .iter()
        .all(|s| matches!(s, Stage::Status | Stage::Boot | Stage::Close))
    {
        return true;
    }
    stages.iter().all(|s| {
        matches!(
            s,
            Stage::Plan | Stage::Status | Stage::Mount | Stage::Boot | Stage::Close
        )
    }) && super::status::restore_complete(layout, mapping, system, opts, sys)
        && !target::partition_runs(layout, opts, system, sys, mapping)
}

/// What a writing run with OPTS would run, as exec runs it: --only its one
/// stage; else every writing stage up to --through's (the plan's: up to
/// close), each skipped as status's rows (ROWS, read only then) show it.
#[derive(Debug, Default)]
pub struct WouldRun {
    /// Whether its partition stage runs, wiping every target
    /// (`target::partition_runs`).
    pub partition: bool,
    /// Of assemble and format, the ones that run, with a command that
    /// makes something.
    pub remaking: Vec<Stage>,
    /// Whether it reaches the restore stage.
    pub restore: bool,
    /// Whether that copies onto what the disks hold: it isn't done, and no
    /// partition or format stage of the run makes them anew first.
    pub copies: bool,
    /// Per target, the stages that would make something anew on it.
    pub writes: Vec<(String, Vec<&'static str>)>,
}

/// Targets that GEOM keeps open (`freebsd::geom_holders`): the partition stage
/// can't write them, and said so only as "Operation not permitted".  A GELI
/// provider that an earlier stage attached is load's own.
fn geom_held(
    sys: &Sys,
    layout: &Layout,
    system: &target::System,
    mapping: &target::Mapping,
    built: &Built,
) -> Vec<Problem> {
    let uuids = target::layout_uuids(layout);
    let ours = |src: &str, tgt: &str, name: &str| {
        let node = format!("/dev/{name}");
        let closes = |c: &commands::Cmd| c.shell().contains(&node);
        matches!((layout.disk(src), system.disk(tgt)), (Some(d), Some(t)) if t.is_ours(d, &uuids))
            && built.stage(Stage::Close).iter().any(closes)
    };
    let Some(tree) = sys.ask("sysctl", &["-n", "kern.geom.conftxt"]) else {
        return Vec::new();
    };
    let one = |(src, tgt): &(String, String)| {
        let held = crate::other::freebsd::geom_holders(&tree, tgt);
        if held.is_empty() {
            return None;
        }
        let names: Vec<String> = held.iter().map(|h| format!("/dev/{}", h.0)).collect();
        if held.iter().all(|h| ours(src, tgt, &h.0)) {
            return Some(still_open(src, tgt, &names));
        }
        let stops: Vec<&str> = held.iter().map(|h| h.1.as_str()).collect();
        Some(
            Problem::new(
                ProblemCode::InUse,
                format!(
                    "{src} -> /dev/{tgt}: the target is in use ({} stands on it), so it can't be written: let go of it first (`{}`), then run this again",
                    names.join(", "),
                    stops.join("`, `")
                ),
            )
            .with("disk", src.as_str())
            .with("target", tgt.as_str())
            .with("uses", names),
        )
    };
    mapping.pairs.iter().filter_map(one).collect()
}

/// Load's own is on the target: `ours_busy`, for which bko-rescue's Start again
/// runs close first.
fn still_open(src: &str, tgt: &str, uses: &[String]) -> Problem {
    Problem::new(
        ProblemCode::OursBusy,
        format!(
            "{src} -> /dev/{tgt}: an earlier restore is still open there ({}), so it can't be written: run the same with --only close --commit first, then run this again",
            uses.join(", ")
        ),
    )
    .with("disk", src)
    .with("target", tgt)
}

/// Targets that an earlier load's own mounts or pool keep open: the partition
/// stage lets go of them on Linux (release.rs); here it can't write the disk.
fn left_open(
    opts: &Options,
    system: &target::System,
    mapping: &target::Mapping,
    built: &Built,
) -> Vec<Problem> {
    let on = |dev: &str, tgt: &str| {
        let rest = dev.strip_prefix("/dev/").unwrap_or(dev).strip_prefix(tgt);
        rest.is_some_and(|r| r.is_empty() || r.starts_with(['p', 's']))
    };
    let one = |(src, tgt): &(String, String)| {
        let mounts = system.mounts.iter().filter(|m| {
            on(&m.source, tgt) && std::path::Path::new(&m.target).starts_with(&opts.target)
        });
        let mut uses: Vec<String> = mounts
            .map(|m| format!("{} mounted at {}", m.source, m.target))
            .collect();
        let pools = system.pools.iter().filter(|p| {
            p.is_ours(&built.pools, &opts.target) && p.devices.iter().any(|d| on(d, tgt))
        });
        uses.extend(pools.map(|p| format!("pool {} imported", p.name)));
        if uses.is_empty() {
            return None;
        }
        Some(still_open(src, tgt, &uses))
    };
    mapping.pairs.iter().filter_map(one).collect()
}

pub(crate) fn would_run(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &target::System,
    mapping: &Mapping,
    built: &Built,
    rows: impl FnOnce() -> Vec<(Stage, super::status::State, String)>,
) -> WouldRun {
    // open makes nothing and wipes nothing (J14).
    if opts.only == Some(Stage::Open) {
        return WouldRun {
            writes: mapping.pairs.iter().map(|(_, t)| (t.clone(), Vec::new())).collect(),
            ..WouldRun::default()
        };
    }
    let only = opts.only.filter(|s| s.writes());
    let through = opts.through.filter(|s| s.writes());
    let runs_stage = |s: Stage| only.is_none_or(|o| o == s) && through.is_none_or(|t| s <= t);
    let partition = runs_stage(Stage::Partition)
        && (only.is_some() || target::partition_runs(layout, opts, system, sys, mapping));
    let wiped = partition && !opts.erase.is_empty();
    let rows = if only.is_none() { rows() } else { Vec::new() };
    let skipped = |s: Stage| {
        only.is_none()
            && rows.iter().find(|r| r.0 == s).is_some_and(|r| {
                r.1 == super::status::State::Nothing
                    || (r.1 == super::status::State::Done && !wiped)
            })
    };
    let makes = |c: &commands::Cmd| !c.is_note() && c.check.is_none();
    let remaking = [Stage::Assemble, Stage::Format]
        .into_iter()
        .filter(|&s| runs_stage(s) && !skipped(s) && built.stage(s).iter().any(makes))
        .collect::<Vec<_>>();
    // A stage is a target's where one of its steps makes something on a
    // device that sits on the target's source disk (Cmd::on, from the
    // builder's device graph); a step nothing marked counts for every
    // target.
    let writes = mapping
        .pairs
        .iter()
        .map(|(src, t)| {
            let mut w = Vec::new();
            if partition {
                w.push("partition");
            }
            for &s in &remaking {
                if built
                    .stage(s)
                    .iter()
                    .any(|c| makes(c) && (c.on.is_empty() || c.on.contains(src)))
                {
                    w.push(s.name());
                }
            }
            (t.clone(), w)
        })
        .collect();
    WouldRun {
        partition,
        copies: runs_stage(Stage::Restore)
            && !skipped(Stage::Restore)
            && !partition
            && !remaking.contains(&Stage::Format),
        remaking,
        restore: runs_stage(Stage::Restore),
        writes,
    }
}

pub fn run(layout: &Layout, opts: &Options, sys: &Sys) -> (u8, String, String) {
    let p = check(layout, opts, sys);
    render(layout, opts, &p, false)
}

/// `load LAYOUT --json` (holt-json.md, "bko-holt-plan"): the plan document,
/// made of the --json run's checks, with in its `text` what text mode
/// prints for the same arguments (J18), a private write's text left out.
/// Standard error is what text mode prints there for the same arguments.
/// A password in --repo's URL is refused (`repo_has_password`) and never
/// shown: the whole document is planned with it redacted (`repo_redacted`).
pub fn json_run(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    layout_text: &str,
) -> (u8, String, String) {
    let redacted;
    let opts = if opts.repo.as_deref().is_some_and(repo_has_password) {
        let mut o = opts.clone();
        o.repo = o.repo.as_deref().map(repo_redacted);
        o.argv = args_redacted(&o.argv);
        redacted = o;
        &redacted
    } else {
        opts
    };
    let listed = super::rawlist::Listed::new();
    let listed = super::rawlist::may_list(opts).then_some(&listed);
    let p = check_listed(layout, opts, sys, listed);
    let mut text_opts = opts.clone();
    text_opts.json = false;
    text_opts.expect_plan = None;
    let tp = check_listed(layout, &text_opts, sys, listed);
    let (_, text, err) = render(layout, &text_opts, &tp, true);
    let code = if p.problems.is_empty() {
        EXIT_OK
    } else {
        EXIT_PLAN_PROBLEMS
    };
    let doc = super::jsonout::plan_doc(layout, opts, sys, layout_text, &p, code, &text);
    (code, doc, err)
}

/// The text plan of P: what `bko-holt load LAYOUT` prints, with ELIDE a
/// private write's text left out (`Cmd::shell_elided`).
fn render(layout: &Layout, opts: &Options, p: &Planned, elide: bool) -> (u8, String, String) {
    let mut out = String::new();
    out += &format!("# bko-holt load plan for {}\n", opts.layout);
    out += &format!(
        "# Source: {}, {}, {} boot with {}, dumped {}\n",
        layout.hostname(),
        layout.os_name(),
        layout.boots(),
        layout
            .str_at(&["boot", "loader", "name"])
            .unwrap_or("an unknown loader"),
        layout
            .str_at(&["generated"])
            .unwrap_or("at an unknown time"),
    );
    out += "#\n# Disks:\n";
    for d in layout.disks.iter().filter(|d| d.used) {
        match p.mapping.target_of(&d.name) {
            Some(t) => out += &format!("#   {} -> /dev/{t}\n", d.describe()),
            None => out += &format!("#   {} -> (no target)\n", d.describe()),
        }
    }
    // What --fit-largest or --fit made of each disk: the plan says so
    // plainly, since the result isn't the source's own geometry.
    if opts.fitting() && !p.fit.disks.is_empty() {
        out += "#\n# Fit: this is not the source's geometry\n";
        for l in p.fit.report() {
            out += &format!("#   {l}\n");
        }
    }
    // How the archiver commands below, which don't say it, are given the
    // repository (crate::repofile).
    if let Some(f) = &opts.repo_file {
        let q = crate::load::shell_quote(f);
        let var = crate::repofile::given_to(&opts.archiver);
        out += &format!(
            "#\n# Repository: the rest-server address in {f}, which bko-holt gives the archiver in\n# its environment.  To run an archiver command below by hand, first:\n#   export {var}=\"$(cat {q})\"\n"
        );
    }
    if !p.problems.is_empty() {
        out += &format!(
            "#\n# Problems ({}): nothing can be written until they're fixed\n",
            p.problems.len()
        );
        for x in &p.problems {
            out += &format!("#   - {x}\n");
        }
    }
    if !p.notes.is_empty() {
        out += "#\n# Notes:\n";
        for x in &p.notes {
            out += &format!("#   - {x}\n");
        }
    }
    for (stage, cmds) in &p.built.stages {
        out += &format!("\n# ---- {} ----\n", stage.name());
        if cmds.is_empty() {
            out += "# (nothing to do)\n";
        }
        for c in cmds {
            out += &if elide { c.shell_elided() } else { c.shell() };
        }
    }
    out += "\n# Nothing was written.";
    if p.problems.is_empty() {
        let through = if opts.repo.is_some() {
            Stage::Close
        } else {
            Stage::Mount
        };
        out += &format!(
            "  To run it: bko-holt load {} ... --through {} --commit\n",
            opts.layout,
            through.name()
        );
    } else {
        out.push('\n');
    }
    // Never a recovery key nor a secret (crate::redact::scrub_passwords),
    // whatever the layout held.
    let out =
        crate::redact::scrub_passwords(&crate::redact::scrub_recovery_keys(&out)).into_owned();
    let code = if p.problems.is_empty() {
        EXIT_OK
    } else {
        EXIT_PLAN_PROBLEMS
    };
    let err = if p.problems.is_empty() {
        String::new()
    } else {
        format!(
            "bko-holt load: plan found {} problem(s); see above\n",
            p.problems.len()
        )
    };
    (code, out, err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::layout::sample;
    use crate::load::{Parsed, RUN_DIR, parse_args};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const TOOLS: [&str; 9] = [
        "wipefs",
        "dd",
        "sfdisk",
        "udevadm",
        "mke2fs",
        "tune2fs",
        "mkswap",
        "mkfs.btrfs",
        "btrfs",
    ];

    #[test]
    fn lvm_versions() {
        let out = "  LVM version:     2.03.31(2) (2025-02-27)\n  Library version: 1.02.205 (2025-02-27)\n";
        assert_eq!(lvm_version(out), Some((2, 3, 31)));
        assert_eq!(
            lvm_version("  LVM version:     2.03.11(2) (2021-01-08)\n"),
            Some((2, 3, 11))
        );
        assert!(lvm_version("  LVM version:     2.03.11(2) (2021-01-08)\n").unwrap() < (2, 3, 12));
        assert_eq!(lvm_version("nothing"), None);
    }

    /// What a restore of L onto vdb runs, on S.
    fn built_of(l: &Layout, s: &Sys) -> Built {
        let o = opts(&["--map", "vda=vdb"]);
        let p = target::prepare(l, &o, s);
        commands::build(&p.layout, &o, &p.mapping)
    }

    /// `check`'s `tool_failed` problems for L onto vdb with ARGS, on a
    /// system whose tools are RUNNER's.
    fn failed_tools(t: &Tree, runner: FakeRunner, l: &Layout, args: &[&str]) -> Vec<Problem> {
        let s = Sys::new(t.root(), Box::new(runner), true);
        let mut a = vec!["--map", "vda=vdb"];
        a.extend(args);
        let p = check(l, &opts(&a), &s).problems.0;
        p.into_iter()
            .filter(|x| x.code == ProblemCode::ToolFailed)
            .collect()
    }

    /// An lvm or a zpool that is installed and fails is refused before the
    /// wipe, for a layout that needs it: naming what it couldn't make.  Not
    /// for one that doesn't (never asked), a group or pool that assemble
    /// doesn't make, a tool that isn't installed (`missing_tools`), nor in a
    /// run that wipes nothing.
    #[test]
    fn a_tool_that_fails_is_refused_before_the_wipe() {
        let t = tree();
        // (Its PV on a device of the layout, as a dump finds it: a PV on
        // none is refused on its own account, `unmakeable::lost_pvs`.)
        let vg = crate::probe::lvm::sample::thin_vg().compact();
        let on = vg.replacen(r#""device_hint":"/dev/vda3""#, r#""device":"vda3","device_hint":"/dev/vda3""#, 1);
        assert_ne!(on, vg);
        let vgs = format!(r#""lvm": {{"volume_groups": [{on}]}}"#);
        let text = sample::bios_mbr().replace(r#""lvm": {"volume_groups": []}"#, &vgs);
        let vg = Layout::from_json(crate::json::parse(&text).unwrap()).unwrap();
        let zfs = zfs_made("{}");
        let broken = |cmd: &str| FakeRunner::default().exits(cmd, 1);
        for (cmd, l, prog, words) in [
            (
                "lvm version",
                &vg,
                "lvm",
                "LVM doesn't work here: `lvm version` fails, so the volume group(s) vos-root couldn't be made",
            ),
            (
                "lvm segtypes",
                &vg,
                "lvm",
                "LVM doesn't work here: `lvm segtypes` fails, so the thin pools of the volume group(s) vos-root couldn't be made",
            ),
            (
                "zpool upgrade -v",
                &zfs,
                "zpool",
                "ZFS doesn't work here: `zpool upgrade -v` fails, so the pool(s) rpool couldn't be made",
            ),
        ] {
            for args in [&[][..], &["--only", "partition"]] {
                let p = failed_tools(&t, broken(cmd), l, args);
                assert_eq!(p.len(), 1, "{cmd} {args:?}: {p:?}");
                assert!(p[0].text.starts_with(words), "{}", p[0].text);
                assert!(
                    p[0].text
                        .contains("the restore would stop with the disks already erased"),
                    "{}",
                    p[0].text
                );
                assert_eq!(p[0].str_field("program"), Some(prog));
                assert_eq!(p[0].str_field("command"), Some(cmd));
            }
            // A later stage, on disks that are erased already.
            for stage in ["assemble", "format", "mount", "restore", "boot", "close"] {
                let a = ["--only", stage, "--repo", "/srv/r"];
                let p = failed_tools(&t, broken(cmd), l, &a);
                assert!(p.is_empty(), "{cmd}, {stage}: {p:?}");
            }
            // Not installed; a layout that doesn't need it.
            let runner = broken(cmd).without(prog);
            assert!(failed_tools(&t, runner, l, &[]).is_empty(), "{cmd}");
            let runner = broken(cmd);
            let calls = runner.calls.clone();
            assert!(failed_tools(&t, runner, &layout(), &[]).is_empty(), "{cmd}");
            let calls = calls.borrow();
            assert!(
                !calls.iter().any(|c| c == cmd || c == "modprobe -q zfs"),
                "{calls:?}"
            );
        }
        // The layout has them, and assemble makes none.
        let s = Sys::new(
            t.root(),
            Box::new(broken("lvm version").exits("zpool upgrade -v", 1)),
            true,
        );
        for l in [&vg, &zfs] {
            let mut b = built_of(l, &s);
            assert_eq!(failing_tools(&s, &b).len(), 1);
            b.stages.retain(|(stage, _)| *stage != Stage::Assemble);
            b.pools.clear();
            assert!(failing_tools(&s, &b).is_empty());
        }
        // One that works.
        let ok = FakeRunner::default().with("lvm version", "  LVM version:     2.03.31(2)\n");
        assert!(failed_tools(&t, ok, &vg, &[]).is_empty());
        let ok = FakeRunner::default().with("zpool upgrade -v", UPGRADE_V);
        assert!(failed_tools(&t, ok, &zfs, &[]).is_empty());
        // Not root: `not_root` says it.
        let s = Sys::new(t.root(), Box::new(broken("zpool upgrade -v")), false);
        let p = check(&zfs, &opts(&["--map", "vda=vdb"]), &s).problems;
        assert!(
            !p.iter().any(|x| x.code == ProblemCode::ToolFailed),
            "{p:?}"
        );
    }

    /// From whole restores, 2026-12-29: at kern.securelevel 1 `geli init` couldn't load
    /// geom_eli, with the disks erased.  Refused before, for a plan and a run that makes
    /// something anew; not for a later stage, nor for another system or level.
    #[test]
    fn a_raised_securelevel_is_refused_before_the_wipe() {
        use crate::other::Family;
        let t = tree();
        let at = |level: &str| Sys::new(t.root(), Box::new(FakeRunner::default().with("sysctl -n kern.securelevel", level)), true);
        let zfs = zfs_made("{}");
        let ask = |fam, s: &Sys, args: &[&str]| {
            // (The other layout has nothing to assemble.)
            let l = if args.contains(&"assemble") { zfs.clone() } else { layout() };
            let mut a = vec!["--map", "vda=vdb"];
            a.extend(args);
            let o = opts(&a);
            let p = check(&l, &o, s);
            let rows = || crate::load::status::rows(&l, &o, s).0;
            securelevel_problem(fam, s, || would_run(&l, &o, s, &p.system, &p.mapping, &p.built, rows).writes)
        };
        let bsd = Some(Family::FreeBsd);
        for level in ["1\n", "2\n", "3\n"] {
            for args in [&[][..], &["--only", "partition"], &["--only", "assemble"], &["--only", "format"], &["--through", "close", "--repo", "/srv/r"]] {
                let p = ask(bsd, &at(level), args).unwrap_or_else(|| panic!("{level} {args:?}"));
                assert_eq!((p.code, p.code.as_str()), (ProblemCode::Securelevel, "securelevel"));
                assert!(p.text.starts_with(&format!("kern.securelevel is {} in this rescue system. ", level.trim())) && p.text.contains("This run has changed nothing.") && p.text.ends_with("then run load again"), "{}", p.text);
            }
            for stage in ["open", "mount", "restore", "boot", "close"] {
                assert!(ask(bsd, &at(level), &["--only", stage, "--repo", "/srv/r"]).is_none(), "{stage}");
            }
            for fam in [None, Some(Family::NetBsd), Some(Family::OpenBsd)] {
                assert!(ask(fam, &at(level), &[]).is_none(), "{fam:?}");
            }
        }
        // Not raised, or no answer.
        for level in ["-1\n", "0\n", "\n", "x\n"] {
            assert!(ask(bsd, &at(level), &[]).is_none(), "{level:?}");
        }
        assert!(ask(bsd, &Sys::new(t.root(), Box::new(FakeRunner::default()), true), &[]).is_none());
    }

    /// zpool fails until the zfs module is loaded, which nothing on the
    /// rescue system may have done: the plan loads it, and refuses nothing.
    #[test]
    fn zfs_module_is_loaded_before_zpool_is_asked() {
        #[derive(Default)]
        struct Unloaded(std::cell::Cell<bool>);
        impl crate::sys::Runner for Unloaded {
            fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
                match (prog, args) {
                    ("modprobe", ["-q", "zfs"]) => {
                        self.0.set(true);
                        Some(String::new())
                    }
                    ("zpool", ["upgrade", "-v"]) if self.0.get() => Some(UPGRADE_V.into()),
                    _ => None,
                }
            }
        }
        let t = tree();
        let s = Sys::new(t.root(), Box::new(Unloaded::default()), true);
        let b = built_of(&zfs_made("{}"), &s);
        assert_eq!(b.pools, ["rpool"]);
        assert!(failing_tools(&s, &b).is_empty());
        // In a plan, before zpool is asked which features it has.
        let s = Sys::new(t.root(), Box::new(Unloaded::default()), true);
        let newer = zfs_made(r#"{"from_the_future": "active"}"#);
        let p = check(&newer, &opts(&["--map", "vda=vdb"]), &s).problems;
        let has = |c: ProblemCode| p.iter().any(|x| x.code == c);
        assert!(
            has(ProblemCode::ZfsFeatureUnknown) && !has(ProblemCode::ToolFailed),
            "{p:?}"
        );
        // Loaded already, and zpool fails all the same: said, not loaded again.
        t.file("/sys/module/zfs/initstate", "live\n");
        let s = Sys::new(t.root(), Box::new(Unloaded::default()), true);
        assert_eq!(failing_tools(&s, &b).len(), 1);
    }

    /// vgcfgrestore is missed in a run without the partition stage too
    /// where a script runs it (vgname.rs), as where none does.
    #[test]
    fn a_missing_vgcfgrestore_behind_its_script() {
        let t = Tree::new("load-plan-vgcfgrestore");
        t.file("/usr/bin/sh", "").file("/usr/sbin/dmsetup", "");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let opened = crate::load::vgname::Opened { name: "vg0".into(), uuid: None };
        let mut b = built_of(&layout(), &s);
        for (vg, prog) in [("other", "vgcfgrestore"), ("vg0", "sh")] {
            let plain = commands::Cmd::new(&["vgcfgrestore", "--file", "/run/x.vg", vg]);
            let c = crate::load::vgname::restore_step(std::slice::from_ref(&opened), vg, plain);
            assert_eq!(c.argv[0], prog);
            b.stages = vec![(Stage::Assemble, vec![c])];
            for scripts in [&[][..], &[Stage::Assemble]] {
                let said: Vec<String> = missing_tools(&s, &b, scripts).iter().map(ToString::to_string).collect();
                assert_eq!(said, ["vgcfgrestore isn't installed here (the assemble stage runs it)"]);
            }
        }
    }

    /// A thin pool needs lvm2's thin-pool, `thin_check` and dm-thin-pool; a
    /// layout without one asks for none of them.
    #[test]
    fn thin_tools() {
        let vgs = format!(
            r#""lvm": {{"volume_groups": [{}]}}"#,
            crate::probe::lvm::sample::thin_vg().compact()
        );
        let thin = Layout::from_json(
            crate::json::parse(
                &sample::bios_mbr().replace(r#""lvm": {"volume_groups": []}"#, &vgs),
            )
            .unwrap(),
        )
        .unwrap();
        let t = Tree::new("load-plan-thin");
        t.file("/proc/sys/kernel/osrelease", "7.0.0-43-generic\n");
        let lacking = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with("lvm segtypes", "striped\nlinear\n")),
            true,
        );
        assert_eq!(
            thin_problems(&lacking, &thin),
            vec![
                "this system's lvm2 has no thin-pool segment type (lvm segtypes), which the layout's thin pools need",
                "thin_check isn't installed here (thin-provisioning-tools): lvm2 checks a thin pool's metadata with it when it activates the pool",
                "the kernel here (7.0.0-43-generic) has no dm-thin-pool module, which the layout's thin pools need",
            ]
        );
        assert!(thin_problems(&lacking, &layout()).is_empty());
        t.file("/usr/sbin/thin_check", "").file(
            "/usr/lib/modules/7.0.0-43-generic/kernel/drivers/md/dm-thin-pool.ko.zst",
            "",
        );
        let ok = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with("lvm segtypes", "striped\nthin-pool\nthin\n")),
            true,
        );
        assert!(thin_problems(&ok, &thin).is_empty());
    }

    fn opts(a: &[&str]) -> Options {
        let mut v = vec!["l.json".to_string()];
        v.extend(a.iter().map(ToString::to_string));
        match parse_args(&v).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => unreachable!(),
        }
    }

    /// A rescue system with a blank 16 GiB vdb and every tool installed.
    fn tree() -> Tree {
        let t = Tree::new("load-plan");
        t.disk("vdb", "253:16", &[], 512)
            .file("/sys/block/vdb/size", "33554432\n");
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        for p in TOOLS.iter().chain(
            [
                "mkdir",
                "mount",
                "umount",
                "chroot",
                "cp",
                "sh",
                "bash",
                "rustic-bko",
            ]
            .iter(),
        ) {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        t
    }

    fn layout() -> Layout {
        Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap()
    }

    #[test]
    fn clean_plan() {
        let t = tree();
        let runner = FakeRunner::default().with(
            "/usr/sbin/rustic-bko --version",
            "rustic 0.11.4+backotter.4\n",
        );
        let s = Sys::new(t.root(), Box::new(runner), true);
        let (code, out, err) = run(
            &layout(),
            &opts(&["--map", "vda=vdb", "--repo", "/srv/r"]),
            &s,
        );
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(out.contains("#   vda (16 GiB) -> /dev/vdb\n"), "{out}");
        assert!(
            out.contains("# Source: deb13, debian 13, BIOS boot with grub,"),
            "{out}"
        );
        let named = Layout::from_json(
            crate::json::parse(&sample::bios_mbr().replace(
                "\"version_id\": \"13\"",
                "\"version_id\": \"13\", \"pretty_name\": \"Debian GNU/Linux 13 (trixie)\"",
            ))
            .unwrap(),
        )
        .unwrap();
        let (_, out, _) = run(&named, &opts(&["--map", "vda=vdb", "--repo", "/srv/r"]), &s);
        assert!(
            out.contains("# Source: deb13, Debian GNU/Linux 13 (trixie), BIOS"),
            "{out}"
        );
        for st in [
            "partition",
            "assemble",
            "format",
            "mount",
            "restore",
            "boot",
            "close",
        ] {
            assert!(out.contains(&format!("# ---- {st} ----\n")), "{st}");
        }
        assert!(out.contains("--through close --commit"), "{out}");
    }

    /// `--only plan` is the plan of the whole run: refused for what the same
    /// options with no stage are, and with the same targets erased.
    #[test]
    fn only_plan_says_what_no_stage_says() {
        let t = tree();
        t.file("/k/pw", "pw").file("/k/empty", "");
        let ls = format!(
            "/usr/sbin/rustic-bko -P {} --repository /srv/r --password-file /k/pw --no-progress ls nosuch:/etc/fstab",
            crate::load::archprofile::path()
        );
        let version = "/usr/sbin/rustic-bko --version";
        let runner = FakeRunner::default()
            .with(version, "rustic 0.11.4+backotter.4\n")
            .exits(&ls, 1);
        let s = Sys::new(t.root(), Box::new(runner), true);
        let run = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw"];
        let of = |more: &[&str]| {
            let p = check(&layout(), &opts(&[&run[..], more].concat()), &s);
            let erases = p.json.map(|j| (j.plan_sha256, j.partition_runs, j.writes));
            (p.problems.0, p.notes.0, erases)
        };
        for (more, code) in [
            (&["--snapshot", "nosuch"][..], Some(ProblemCode::BackupUnusable)),
            (&["--key-file", "x=/k/empty"], Some(ProblemCode::KeyFileUnsafe)),
            (&["--json"], None),
        ] {
            let whole = of(more);
            let found = whole.0.iter().any(|p| Some(p.code) == code);
            assert_eq!(found, code.is_some(), "{more:?}: {whole:?}");
            if let Some((_, partition, writes)) = &whole.2 {
                let stages = vec!["partition", "format"];
                assert!(*partition && *writes == [("vdb".to_string(), stages)], "{whole:?}");
            }
            assert_eq!(of(&[more, &["--only", "plan"]].concat()), whole, "{more:?}");
        }
    }

    #[test]
    fn fit_largest_plans_a_smaller_target() {
        let t = tree();
        // vdb a GiB smaller than the source's vda.
        t.file(
            "/sys/block/vdb/size",
            format!("{}\n", 33_554_432 - 2_097_152),
        );
        let runner = FakeRunner::default().with(
            "/usr/sbin/rustic-bko --version",
            "rustic 0.11.4+backotter.4\n",
        );
        let s = Sys::new(t.root(), Box::new(runner), true);
        let l = Layout::from_json(crate::json::parse(&sample::fittable()).unwrap()).unwrap();
        // Without the flag a smaller target is refused, and says there is one.
        let (code, out, _) = run(&l, &opts(&["--map", "vda=vdb", "--repo", "/srv/r"]), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS);
        assert!(out.contains("the target is smaller (15 GiB < 16 GiB); version 1 needs the same size or bigger, or --fit-largest PCT"), "{out}");
        // With it, the root gives up the GiB and the plan says what it did.
        let (code, out, err) = run(
            &l,
            &opts(&[
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--fit-largest",
                "10",
            ]),
            &s,
        );
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(
            out.contains("# Fit: this is not the source's geometry"),
            "{out}"
        );
        assert!(out.contains("vda -> /dev/vdb: fitted with --fit-largest 10%: 16 GiB -> 15 GiB, last usable sector 33554431 -> 31457279"), "{out}");
        assert!(
            out.contains("vda3 (btrfs) shrinks by 1 GiB: 27693056 -> 25595904 sectors"),
            "{out}"
        );
        assert!(
            out.contains(
                "vda3 (btrfs): 2 GiB used, 11.2 GiB free; the shrink of 1 GiB needs 2 GiB free"
            ),
            "{out}"
        );
        // The script the partition stage runs carries the new size.
        assert!(
            out.contains("/dev/vdb3 : start=5861376, size=25595904, type=83"),
            "{out}"
        );
        // 2% of the root isn't the GiB it would have to give up.
        let (code, out, _) = run(
            &l,
            &opts(&["--map", "vda=vdb", "--repo", "/srv/r", "--fit-largest", "2"]),
            &s,
        );
        assert_eq!(code, EXIT_PLAN_PROBLEMS);
        assert!(out.contains("more than 2%"), "{out}");
    }

    /// What `zpool upgrade -v` prints: the feature table, a rule, then the
    /// legacy versions.  Only `async_destroy`, `empty_bpobj` and encryption are
    /// known here.
    const UPGRADE_V: &str = "This system supports ZFS pool feature flags.\n\nThe following features are supported:\n\nFEAT DESCRIPTION\n\
         -------------------------------------------------------------\n\
         async_destroy                         (read-only compatible)\n     Destroy filesystems asynchronously.\n\n\
         empty_bpobj                           (read-only compatible)\n     Snapshots use less space.\n\n\
         encryption\n     Support for dataset level encryption\n\n\
         -------------------------------------------------------------\n\n\
         The following legacy versions are also supported:\n\nVER  DESCRIPTION\n---  -----------------------------------------------------\n \
         1   Initial ZFS version\n 2   Ditto blocks (replicated metadata)\n";

    #[test]
    fn zpool_feature_table() {
        assert_eq!(
            zpool_features(UPGRADE_V),
            vec!["async_destroy", "empty_bpobj", "encryption"]
        );
        // Nothing to go on: no features, so zfs_problems checks none (and
        // notes so).
        assert!(zpool_features("zpool: command not found\n").is_empty());
        assert!(zpool_features("").is_empty());
    }

    /// `OpenZFS` 2.4's 47 features, in `zpool upgrade -v`'s order: the
    /// FreeBSD 15.1 rescue image's (2.4.2) and Linux's (Chopin's 2.4.4),
    /// whose tables are byte for byte the same.
    const OPENZFS_2_4: [&str; 47] = [
        "async_destroy",
        "empty_bpobj",
        "lz4_compress",
        "multi_vdev_crash_dump",
        "spacemap_histogram",
        "enabled_txg",
        "hole_birth",
        "extensible_dataset",
        "embedded_data",
        "bookmarks",
        "filesystem_limits",
        "large_blocks",
        "large_dnode",
        "sha512",
        "skein",
        "edonr",
        "userobj_accounting",
        "encryption",
        "project_quota",
        "device_removal",
        "obsolete_counts",
        "zpool_checkpoint",
        "spacemap_v2",
        "allocation_classes",
        "resilver_defer",
        "bookmark_v2",
        "redaction_bookmarks",
        "redacted_datasets",
        "bookmark_written",
        "log_spacemap",
        "livelist",
        "device_rebuild",
        "zstd_compress",
        "draid",
        "zilsaxattr",
        "head_errlog",
        "blake3",
        "block_cloning",
        "vdev_zaps_v2",
        "redaction_list_spill",
        "raidz_expansion",
        "fast_dedup",
        "longname",
        "large_microzap",
        "dynamic_gang_header",
        "block_cloning_endian",
        "physical_rewrite",
    ];

    /// The tables real rescue systems print (tests/fixtures/zpool-upgrade-v,
    /// verbatim, trailing blanks and all), each against its features as
    /// counted apart from this parse.
    #[test]
    fn zpool_feature_tables_from_real_systems() {
        // OmniOS r151060's (the HoltTest illumos rescuer): no `zfs version`,
        // and the 27 the omnios60 corpus dump has enabled or active.
        let illumos = [
            "async_destroy",
            "empty_bpobj",
            "lz4_compress",
            "multi_vdev_crash_dump",
            "spacemap_histogram",
            "enabled_txg",
            "hole_birth",
            "extensible_dataset",
            "embedded_data",
            "bookmarks",
            "filesystem_limits",
            "large_blocks",
            "large_dnode",
            "sha512",
            "skein",
            "edonr",
            "device_removal",
            "obsolete_counts",
            "zpool_checkpoint",
            "spacemap_v2",
            "allocation_classes",
            "resilver_defer",
            "encryption",
            "bookmark_v2",
            "userobj_accounting",
            "project_quota",
            "log_spacemap",
        ];
        for (name, out, want) in [
            (
                "illumos",
                include_str!("../../tests/fixtures/zpool-upgrade-v/illumos.txt"),
                &illumos[..],
            ),
            (
                "freebsd",
                include_str!("../../tests/fixtures/zpool-upgrade-v/freebsd.txt"),
                &OPENZFS_2_4[..],
            ),
            (
                "linux",
                include_str!("../../tests/fixtures/zpool-upgrade-v/linux.txt"),
                &OPENZFS_2_4[..],
            ),
        ] {
            let got = zpool_features(out);
            assert_eq!(got.len(), want.len(), "{name}: {got:?}");
            assert_eq!(got, want, "{name}");
        }
    }

    /// A zpool that answers (exit 0) with no table we can read: its
    /// features go unchecked, which the plan notes, and nothing is refused.
    #[test]
    fn zfs_feature_table_unread() {
        let t = tree();
        let older = zfs_dump(
            "{\"blake3\": \"active\", \"async_destroy\": \"enabled\"}",
            "{}",
        );
        // Oracle Solaris's kind of answer, pool versions and no feature
        // flags; and a zero exit that printed nothing at all, which has as
        // little to check against.
        for out in [
            "This system is currently running ZFS pool version 28.\n\nThe following versions are supported:\n\nVER  DESCRIPTION\n---  ----------------\n 1   Initial ZFS version\n",
            "",
        ] {
            let s = Sys::new(
                t.root(),
                Box::new(FakeRunner::default().with("zpool upgrade -v", out)),
                true,
            );
            let mut notes = Notes::new();
            assert!(zfs_problems(&s, &older, &mut notes).is_empty(), "{out:?}");
            assert_eq!(notes.0.len(), 1, "{out:?}: {:?}", notes.0);
            let n = &notes.0[0];
            assert_eq!(n.code, NoteCode::ZfsFeaturesUnchecked);
            assert!(
                n.starts_with("ZFS pool(s) rpool: this system's zpool upgrade -v printed no feature table bko-holt can read, so the source's features weren't checked"),
                "{}",
                n.text
            );
            assert_eq!(
                n.field("pools").map(crate::json::Value::compact).as_deref(),
                Some(r#"["rpool"]"#)
            );
            // A pool with no feature enabled had nothing to check.
            let mut notes = Notes::new();
            let none = zfs_dump("{\"blake3\": \"disabled\"}", "{}");
            assert!(zfs_problems(&s, &none, &mut notes).is_empty());
            assert!(notes.0.is_empty(), "{:?}", notes.0);
        }
        // A zpool that fails, or isn't there, is no note: failing_tools
        // and missing_tools have those.
        let mute = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let mut notes = Notes::new();
        assert!(zfs_problems(&mute, &older, &mut notes).is_empty());
        assert!(notes.0.is_empty(), "{:?}", notes.0);
        // A table read is no note either.
        let mut notes = Notes::new();
        assert_eq!(zfs_problems(&zfs_sys(&t), &older, &mut notes).len(), 1);
        assert!(notes.0.is_empty(), "{:?}", notes.0);
        // The plan carries the note and exits 0 for it.
        let s = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with("zpool upgrade -v", "no table\n")),
            true,
        );
        let p = check(&older, &opts(&["--map", "vda=vdb"]), &s);
        assert!(
            p.notes
                .0
                .iter()
                .any(|n| n.code == NoteCode::ZfsFeaturesUnchecked),
            "{:?}",
            p.notes.0
        );
        assert!(
            !p.problems
                .0
                .iter()
                .any(|x| matches!(x.code, ProblemCode::ZfsFeatureUnknown)),
            "{:?}",
            p.problems.0
        );
    }

    /// A dump with one pool, rpool, carrying FEATURES and LOCAL: all
    /// `zfs_problems` looks at.
    fn zfs_dump(features: &str, local: &str) -> Layout {
        zfs_dump_on(features, local, "{}")
    }

    /// `zfs_dump`'s pool on vda2, so that assemble makes it.
    fn zfs_made(features: &str) -> Layout {
        let vda2 = r#"{"/dev/vda2": {"vdev_type": "disk", "path": "/dev/vda2"}}"#;
        let vdevs = format!(r#"{{"vdevs": {{"rpool": {{"vdevs": {vda2}}}}}}}"#);
        zfs_dump_on(features, "{}", &vdevs)
    }

    fn zfs_dump_on(features: &str, local: &str, vdevs: &str) -> Layout {
        let pool = format!(
            "{{\"name\": \"rpool\", \"features\": {features}, \"local_properties\": {local}, \"vdevs\": {vdevs}}}"
        );
        let text = sample::bios_mbr().replace(
            "\"zfs\": {\"pools_from_labels\": [], \"tools\": null}",
            &format!("\"zfs\": {{\"pools_from_labels\": [], \"tools\": {{\"imported_pools\": [{pool}], \"datasets\": []}}}}"),
        );
        Layout::from_json(crate::json::parse(&text).unwrap()).unwrap()
    }

    /// A rescue system whose `zpool upgrade -v` answers, and which has the
    /// grub2 compatibility file but no mycustom.
    fn zfs_sys(t: &Tree) -> Sys {
        t.file(
            "/usr/share/zfs/compatibility.d/grub2",
            "async_destroy\nempty_bpobj\n",
        );
        Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with("zpool upgrade -v", UPGRADE_V)),
            true,
        )
    }

    #[test]
    fn zfs_features_the_rescue_system_lacks() {
        let t = tree();
        let s = zfs_sys(&t);
        // Every enabled or active feature known here: nothing to say.
        let known = zfs_dump(
            "{\"async_destroy\": \"enabled\", \"empty_bpobj\": \"active\", \"encryption\": \"disabled\"}",
            "{}",
        );
        assert!(zfs_problems(&s, &known, &mut Notes::new()).is_empty());
        // One unknown active and one unknown enabled: both in one problem.
        let older = zfs_dump(
            "{\"blake3\": \"active\", \"async_destroy\": \"enabled\", \"fast_dedup\": \"enabled\", \"large_dnode\": \"disabled\"}",
            "{}",
        );
        let p = zfs_problems(&s, &older, &mut Notes::new());
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("ZFS pool rpool: this system's ZFS doesn't know the source's feature(s) blake3, fast_dedup,"), "{}", p[0]);
        assert!(
            p[0].contains("older than the source's, so a newer image is needed"),
            "{}",
            p[0]
        );
        // A feature the source had disabled is never passed to zpool create.
        let off = zfs_dump(
            "{\"blake3\": \"disabled\", \"fast_dedup\": \"disabled\"}",
            "{}",
        );
        assert!(zfs_problems(&s, &off, &mut Notes::new()).is_empty());
        // No answer from zpool (none installed, or one that fails):
        // missing_tools' and failing_tools' to say, not this one's
        // (zfs_feature_table_unread has a table we can't read).
        let mute = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert!(zfs_problems(&mute, &older, &mut Notes::new()).is_empty());
        // A layout without pools doesn't even run zpool.
        let runner = FakeRunner::default().with("zpool upgrade -v", UPGRADE_V);
        let plain = Sys::new(t.root(), Box::new(runner), true);
        assert!(zfs_problems(&plain, &layout(), &mut Notes::new()).is_empty());
    }

    #[test]
    fn zfs_compatibility_files() {
        let t = tree();
        let s = zfs_sys(&t);
        let dump = |local: &str| zfs_dump("{}", local);
        // off and legacy name no file, and a file that's there is fine.
        for local in [
            "{}",
            "{\"compatibility\": \"off\"}",
            "{\"compatibility\": \"legacy\"}",
            "{\"compatibility\": \"grub2\"}",
        ] {
            assert!(
                zfs_problems(&s, &dump(local), &mut Notes::new()).is_empty(),
                "{local}"
            );
        }
        let p = zfs_problems(
            &s,
            &dump("{\"compatibility\": \"mycustom\"}"),
            &mut Notes::new(),
        );
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("ZFS pool rpool: its compatibility=mycustom names mycustom, which is in none of /etc/zfs/compatibility.d,"), "{}", p[0]);
        // A list: only the missing one is named.
        let p = zfs_problems(
            &s,
            &dump("{\"compatibility\": \"grub2,mycustom\"}"),
            &mut Notes::new(),
        );
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].contains("names mycustom"), "{}", p[0]);
        // An absolute path is looked for where it says.
        let p = zfs_problems(
            &s,
            &dump("{\"compatibility\": \"/etc/zfs/mine\"}"),
            &mut Notes::new(),
        );
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].contains("names /etc/zfs/mine, which isn't on this system"),
            "{}",
            p[0]
        );
        t.file("/etc/zfs/mine", "async_destroy\n");
        assert!(
            zfs_problems(
                &s,
                &dump("{\"compatibility\": \"/etc/zfs/mine\"}"),
                &mut Notes::new()
            )
            .is_empty()
        );
    }

    /// The whole plan says so, as `check()` makes it.
    #[test]
    fn zfs_problems_reach_the_plan() {
        let t = tree();
        let s = zfs_sys(&t);
        let l = zfs_dump(
            "{\"blake3\": \"active\"}",
            "{\"compatibility\": \"mycustom\"}",
        );
        let (code, out, _) = run(&l, &opts(&["--map", "vda=vdb", "--repo", "/srv/r"]), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS);
        assert!(
            out.contains("doesn't know the source's feature(s) blake3"),
            "{out}"
        );
        assert!(out.contains("names mycustom"), "{out}");
    }

    /// Ubuntu's rpool with its raw key in the keystore, and each of ROOTS, a
    /// dataset below it with a raw key of its own there.  The keystore's LUKS
    /// container is opened as MAPPER, with the key file KEY in crypttab.
    fn zfs_roots(roots: &[&str], mapper: &str, key: &str) -> Layout {
        let dir = env!("CARGO_MANIFEST_DIR");
        let text = std::fs::read_to_string(format!("{dir}/tests/corpus/bs1-ubuntu2610-zfsenc/src.json")).unwrap();
        let text = text.replace("keystore-rpool", mapper);
        let mut v = crate::json::parse(&text).unwrap();
        let sets = v.at_mut(&["storage", "zfs", "tools", "datasets"]).unwrap().as_array_mut().unwrap();
        for root in roots {
            let ds = format!(
                r#"{{"name": "{root}", "type": "filesystem", "mountpoint": "/{root}", "canmount": "on", "encryption": "aes-256-gcm",
                     "encryptionroot": "{root}", "keyformat": "raw", "keylocation": "file:///run/keystore/rpool/{}.key"}}"#,
                root.replace('/', "-")
            );
            sets.push(crate::json::parse(&ds).unwrap());
        }
        let tab = v.at_mut(&["storage", "crypttab"]).unwrap().as_array_mut().unwrap();
        let line = format!(r#"{{"name": "{mapper}", "device": "/dev/zvol/rpool/keystore", "key_file": "{key}", "options": ["luks"]}}"#);
        tab.push(crate::json::parse(&line).unwrap());
        Layout::from_json(v).unwrap()
    }

    /// Two keys with one temporary file: the second would be written over the
    /// first, and the restored system couldn't unlock what has that one.  So
    /// refused before anything is made; a restore that an earlier bko-holt
    /// began goes on, with a warning.
    #[test]
    fn two_keys_in_one_temporary_file_are_refused() {
        let t = Tree::new("plan-shared-key");
        t.disk("sdq", "65:0", &[], 512)
            .file("/sys/block/sdq/size", "1953525168\n")
            .file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let found = |l: &Layout, more: &[&str]| {
            let p = check(l, &opts(&[&["--map", "nvme0n1=sdq", "--repo", "/srv/r"], more].concat()), &s);
            let said = |text: &str| text.contains("temporary key file");
            let refused = p.problems.iter().filter(|p| said(&p.text));
            let refused: Vec<_> = refused.map(|p| (p.code, p.str_field("name").unwrap_or_default().to_string(), p.text.clone())).collect();
            (refused, p.notes.iter().filter(|n| said(&n.text)).count(), p.built)
        };
        let typed = "none";
        for (l, root, other) in [
            (zfs_roots(&["rpool/data/a", "rpool/data_a"], "ks", typed), "rpool/data_a", "ZFS encryption root rpool/data/a"),
            (zfs_roots(&["rpool/x"], "rpool_x", "/etc/ks.key"), "rpool/x", "LUKS container rpool_x"),
            (zfs_roots(&[], "rpool", "/etc/ks.key"), "rpool", "the key of LUKS container rpool too"),
        ] {
            let path = format!("{RUN_DIR}/keys/{}", root.replace('/', "_"));
            for more in [&[][..], &["--only", "partition"], &["--only", "format"]] {
                let (refused, notes, built) = found(&l, more);
                // What it is refused for: two steps make that file.
                let makes = |c: &&commands::Cmd| c.shell().contains("/dev/urandom") && c.shell().contains(&path);
                assert_eq!(built.stages.iter().flat_map(|(_, c)| c).filter(makes).count(), 2, "{root}");
                assert_eq!((refused.len(), notes), (1, 0), "{root} {more:?}: {refused:?}");
                let (code, name, text) = &refused[0];
                assert_eq!((*code, name.as_str()), (ProblemCode::KeyNeeded, root));
                assert!(text.contains(other) && text.contains(&format!("--key-file {root}=FILE")), "{text}");
            }
            // Made already: nothing is written over.
            for stage in ["mount", "restore", "boot", "close"] {
                let (refused, notes, _) = found(&l, &["--only", stage]);
                assert_eq!((refused.len(), notes), (0, 1), "{root} {stage}: {refused:?}");
            }
            // A key of its own.
            let (refused, notes, _) = found(&l, &["--key-file", &format!("{root}=/k/a")]);
            assert_eq!((refused.len(), notes), (0, 0), "{root}: {refused:?}");
        }
        // Other names; a container of that name with no temporary key.
        for l in [
            zfs_roots(&["rpool/data/a", "rpool/data_b"], "ks", typed),
            zfs_roots(&["rpool/x"], "rpool_x", typed),
        ] {
            let (refused, notes, _) = found(&l, &[]);
            assert_eq!((refused.len(), notes), (0, 0), "{refused:?}");
        }
    }

    /// Two roots that the source opened with one key file in the keystore:
    /// two keys would go to that one place there, the second over the first.
    /// So refused too, unless both are given the same key.
    #[test]
    fn two_keys_at_one_place_in_the_keystore_are_refused() {
        let t = Tree::new("plan-one-key-file");
        t.disk("sdq", "65:0", &[], 512)
            .file("/sys/block/sdq/size", "1953525168\n")
            .file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        // ROOTS, each with its key file in the keystore.
        let layout = |roots: [(&str, &str); 2]| {
            let made: Vec<&str> = roots.iter().map(|(r, _)| *r).filter(|r| *r != "rpool").collect();
            let mut v = zfs_roots(&made, "ks", "none").v;
            for ds in v.at_mut(&["storage", "zfs", "tools", "datasets"]).unwrap().as_array_mut().unwrap() {
                if let Some((_, file)) = roots.iter().find(|(r, _)| ds.get_str("name") == Some(r)) {
                    let at = crate::json::parse(&format!(r#""file:///run/keystore/rpool/{file}""#)).unwrap();
                    *ds.at_mut(&["keylocation"]).unwrap() = at;
                }
            }
            Layout::from_json(v).unwrap()
        };
        let found = |l: &Layout, more: &[&str]| {
            let p = check(l, &opts(&[&["--map", "nvme0n1=sdq", "--repo", "/srv/r"], more].concat()), &s);
            let refused = p.problems.iter().filter(|p| p.code == ProblemCode::KeyNeeded);
            let refused: Vec<_> = refused.map(|p| (p.str_field("name").unwrap_or_default().to_string(), p.text.clone())).collect();
            (refused, p.notes.iter().filter(|n| n.text.contains("with one key file")).count(), p.built)
        };
        for (a, b, files) in [
            ("rpool", "rpool/other", ["system.key", "system.key"]),
            ("rpool", "rpool/other", ["system.key", "/./system.key"]),
            // Their temporary file is one too.
            ("rpool/data/a", "rpool/data_a", ["one.key", "one.key"]),
        ] {
            let l = layout([(a, files[0]), (b, files[1])]);
            let (to_a, to_b) = (format!("{a}=/k/a"), format!("{b}=/k/a"));
            let other = format!("{b}=/k/b");
            for (more, name) in [
                (&[][..], b),
                (&["--only", "partition"], b),
                (&["--only", "format"], b),
                // One given, or two that differ.
                (&["--key-file", &to_a], b),
                (&["--key-file", &to_b], a),
                (&["--key-file", &to_a, "--key-file", &other], b),
            ] {
                let (refused, notes, built) = found(&l, more);
                // What it is refused for: two keys go to one place.
                let file = files[0];
                let puts = |c: &&commands::Cmd| c.shell().starts_with("install ") && c.shell().trim_end().ends_with(file);
                assert_eq!(built.stage(Stage::Format).iter().filter(puts).count(), 2, "{a} {b}");
                assert_eq!((refused.len(), notes), (1, 0), "{a} {b} {more:?}: {refused:?}");
                let (named, text) = &refused[0];
                assert_eq!(named, name, "{more:?}");
                assert!(text.contains(&format!("--key-file {a}=FILE --key-file {b}=FILE")), "{text}");
            }
            for stage in ["mount", "restore", "boot", "close"] {
                let (refused, notes, _) = found(&l, &["--only", stage]);
                assert_eq!((refused.len(), notes), (0, 1), "{a} {b} {stage}: {refused:?}");
            }
            // The same key for both.
            let (refused, notes, _) = found(&l, &["--key-file", &to_a, "--key-file", &to_b]);
            assert_eq!((refused.len(), notes), (0, 0), "{a} {b}: {refused:?}");
        }
        let (refused, notes, _) = found(&layout([("rpool", "system.key"), ("rpool/other", "other.key")]), &[]);
        assert_eq!((refused.len(), notes), (0, 0), "{refused:?}");
    }

    /// A pool's log, cache and spare vdevs come back, each under its class
    /// word, a mirrored log as a mirror.
    #[test]
    fn zpool_create_keeps_log_cache_and_spare_vdevs() {
        let part = |n: u32| {
            format!(
                r#"{{"name": "vda{n}", "number": {n}, "start_lba": {}, "sectors": 2048, "type": "0xbf", "bootable": false,
                     "content": {{"type": "zfs_member", "usage": "other", "label": "bpool"}}}}"#,
                4_000_000 + n * 4096
            )
        };
        let disk = |n: u32| {
            format!(
                r#""/dev/vda{n}": {{"name": "/dev/vda{n}", "vdev_type": "disk", "path": "/dev/vda{n}"}}"#
            )
        };
        let parts = format!(
            r#""label": "bpool"}}}}, {}, {}, {}, {}"#,
            part(2),
            part(3),
            part(5),
            part(6)
        );
        let vdevs = format!(
            r#""logs": {{"mirror-1": {{"name": "mirror-1", "vdev_type": "mirror", "vdevs": {{{}, {}}}}}}},
               "l2cache": {{{}}}, "spares": {{{}}},"#,
            disk(2),
            disk(3),
            disk(5),
            disk(6)
        );
        let dump = bpool_dump()
            .replacen(r#""label": "bpool"}}"#, &parts, 1)
            .replace(r#""logs": null, "l2cache": null, "spares": null,"#, &vdevs);
        let l = Layout::from_json(crate::json::parse(&dump).unwrap()).unwrap();
        let b = commands::build(
            &l,
            &opts(&["--map", "vda=vdb"]),
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        );
        let create = b
            .stage(Stage::Assemble)
            .iter()
            .map(commands::Cmd::shell)
            .find(|c| c.contains("zpool create"))
            .unwrap();
        assert!(
            create.trim_end().ends_with(
                " bpool /dev/vdb1 log mirror /dev/vdb2 /dev/vdb3 cache /dev/vdb5 spare /dev/vdb6"
            ),
            "{create}"
        );
    }

    /// A pool shaped like Ubuntu's ZFS install boot pool: most features
    /// disabled, a few enabled or active, and `compatibility` set locally
    /// (the ZFS-on-root guides set it for the boot pool so GRUB can read
    /// it).  Modelled on tests/corpus/ubuntu26-zfs/src.json's bpool.
    fn bpool_dump() -> String {
        r#"{
  "format": "bko-holt", "schema": 1, "privileged": true,
  "host": {"hostname": "ubu26zfs"},
  "os": {"id": "debian", "version_id": "13"},
  "firmware": {"mode": "bios"},
  "storage": {
    "disks": [{
      "name": "vda", "kind": "disk", "size_bytes": 17179869184, "logical_sector_size": 512,
      "model": null, "serial": null, "wwid": null,
      "partition_table": {"type": "dos", "sector_size": 512, "disk_signature": "1f2e3d4c"},
      "partitions": [
        {"name": "vda1", "number": 1, "start_lba": 2048, "sectors": 3407872, "type": "0xbf", "bootable": false,
         "content": {"type": "zfs_member", "usage": "other", "label": "bpool"}}
      ],
      "content": null, "boot_code": {"kind": "grub2"}
    }],
    "md_arrays": [], "dm_devices": [],
    "lvm": {"volume_groups": []},
    "zfs": {"pools_from_labels": [], "tools": {
      "imported_pools": [{
        "name": "bpool",
        "properties": {"ashift": "12", "health": "ONLINE", "compatibility": "grub2"},
        "local_properties": {"ashift": "12", "autotrim": "on", "compatibility": "grub2", "cachefile": "/etc/zfs/zpool.cache"},
        "features": {"async_destroy": "enabled", "empty_bpobj": "active", "lz4_compress": "active",
                     "multi_vdev_crash_dump": "disabled", "extensible_dataset": "enabled",
                     "large_dnode": "disabled", "encryption": "disabled"},
        "vdevs": {"vdevs": {"bpool": {"name": "bpool", "vdev_type": "root",
                   "vdevs": {"/dev/vda1": {"name": "/dev/vda1", "vdev_type": "disk", "path": "/dev/vda1"}}}},
                  "logs": null, "l2cache": null, "spares": null, "special": null, "dedup": null}
      }],
      "datasets": []
    }},
    "btrfs": [], "xfs_external_logs": [],
    "fstab": [], "crypttab": null, "mounts": [], "swaps": []
  },
  "boot": {
    "loader": {"name": "grub", "firmware": "bios", "via_shim": false},
    "efi": null, "grub": null,
    "kernels": {"installed": []}
  }
}"#
        .to_string()
    }

    /// What load's `zpool create` passes for such a pool: the source's
    /// feature flags only (-d), each enabled or active one enabled, no
    /// disabled one, and the pool's local properties.
    #[test]
    fn zpool_create_carries_the_sources_features() {
        let l = Layout::from_json(crate::json::parse(&bpool_dump()).unwrap()).unwrap();
        let b = commands::build(
            &l,
            &opts(&["--map", "vda=vdb"]),
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        );
        let create = b
            .stage(Stage::Assemble)
            .iter()
            .map(commands::Cmd::shell)
            .find(|c| c.contains("zpool create"))
            .unwrap_or_else(|| {
                panic!(
                    "no zpool create in {:?}",
                    b.stage(Stage::Assemble)
                        .iter()
                        .map(commands::Cmd::shell)
                        .collect::<Vec<_>>()
                )
            });
        assert!(create.contains(" -d "), "{create}");
        for f in [
            "async_destroy",
            "empty_bpobj",
            "lz4_compress",
            "extensible_dataset",
        ] {
            assert!(
                create.contains(&format!("-o feature@{f}=enabled")),
                "{f}: {create}"
            );
        }
        for f in ["multi_vdev_crash_dump", "large_dnode", "encryption"] {
            assert!(!create.contains(&format!("feature@{f}")), "{f}: {create}");
        }
        assert!(create.contains("-o compatibility=grub2"), "{create}");
        assert!(
            create.contains("-o ashift=12") && create.contains("-o autotrim=on"),
            "{create}"
        );
        // cachefile is load's own (POOL_PROPS_SKIP), not the source's.
        assert!(
            create.contains("-o cachefile=none") && !create.contains("/etc/zfs/zpool.cache"),
            "{create}"
        );
        assert!(create.contains("bpool /dev/vdb1"), "{create}");
    }

    /// A filesystem bigger than its partition is refused, exit 4, by plan
    /// and by the writing stages, with --fit-largest too: no mke2fs of a
    /// size that can't fit.
    #[test]
    fn a_filesystem_bigger_than_its_partition_is_refused() {
        let t = tree();
        let runner = FakeRunner::default().with(
            "/usr/sbin/rustic-bko --version",
            "rustic 0.11.4+backotter.4\n",
        );
        let s = Sys::new(t.root(), Box::new(runner), true);
        // vda1 is 244224 4 KiB blocks: its ext4 one block more.
        let over = Layout::from_json(
            crate::json::parse(
                &sample::bios_mbr().replace("\"blocks\": 244224", "\"blocks\": 244225"),
            )
            .unwrap(),
        )
        .unwrap();
        let why = "vda1: the dump's ext4 is 954 MiB (1000345600 bytes), bigger than vda1 itself, 954 MiB (1000341504 bytes): the dump is inconsistent";
        for a in [
            &["--map", "vda=vdb", "--repo", "/srv/r"][..],
            &[
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--fit-largest",
                "10",
            ],
        ] {
            let (code, out, err) = run(&over, &opts(a), &s);
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{a:?}: {out}");
            assert!(out.contains(why), "{a:?}: {out}");
            assert!(err.contains("problem"), "{err}");
        }
        let (code, _, err) = crate::load::exec::run(
            &over,
            &opts(&["--map", "vda=vdb", "--through", "format", "--commit"]),
            &s,
            &[Stage::Partition, Stage::Assemble, Stage::Format],
        );
        assert_eq!(code, EXIT_PLAN_PROBLEMS);
        assert!(
            err.contains(why) && err.contains("nothing was written"),
            "{err}"
        );
        // The same filesystem exactly its partition's size is planned.
        let (code, out, err) = run(
            &layout(),
            &opts(&["--map", "vda=vdb", "--repo", "/srv/r"]),
            &s,
        );
        assert_eq!(code, EXIT_OK, "{out}{err}");
    }

    /// `restore --help` of rustic 0.11.4+backotter.3, its options' lines.
    const OLD_HELP: &str = "Restore (a path within) a snapshot

Usage: rustic-bko restore [OPTIONS] <SNAPSHOT[:PATH]> <DESTINATION>

Options:
      --delete
          Remove all files/dirs in destination which are not contained in snapshot.
      --numeric-id
          Use numeric ids instead of user/group when restoring uid/gui
      --sparse <SPARSE>
  -h, --help
          Print help (see a summary with '-h')
      --glob <GLOB>
      --glob-file <FILE>
  -P, --use-profile <PROFILE>
      --no-progress
      --json-progress
      --progress-interval <DURATION>
  -r, --repository <REPOSITORY>
  -p, --password-file <PASSWORD_FILE>
";

    /// An archiver that says it is `BackOtter`'s but is older than an option
    /// the restore stage gives it is refused by the plan, before anything is
    /// erased (audit R2-05, A-MAJ-5): --target-metadata would stop it in the
    /// restore stage, --strict-exit it would ignore.  One that has them all
    /// is not, nor one whose help doesn't answer.
    #[test]
    fn an_archiver_without_the_restores_options_is_refused_first() {
        use crate::load::codes::ProblemCode as C;
        let t = tree();
        let sys = |version: &str, help: Option<&str>| {
            let mut r = FakeRunner::default().with("/usr/sbin/rustic-bko --version", version);
            if let Some(h) = help {
                r = r.with("/usr/sbin/rustic-bko restore --help", h);
            }
            Sys::new(t.root(), Box::new(r), true)
        };
        let with = |more: &[&str]| {
            more.iter().fold(OLD_HELP.to_string(), |h, o| {
                format!("{h}      {o}\n          Its description\n")
            })
        };
        let old = "rustic 0.11.4+backotter.3\n";
        let args = ["--map", "vda=vdb", "--repo", "/srv/r"];
        let s = sys(old, Some(OLD_HELP));
        let (code, out, _) = run(&layout(), &opts(&args), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{out}");
        assert!(
            out.contains("rustic-bko (rustic 0.11.4+backotter.3) has no restore --target-metadata, --strict-exit, which the restore stage gives it"),
            "{out}"
        );
        // A run that would erase stops there too, with nothing written.
        let mut commit = args.to_vec();
        commit.extend(["--through", "restore", "--commit"]);
        let (code, _, err) = crate::load::exec::run(
            &layout(),
            &opts(&commit),
            &s,
            &[Stage::Partition, Stage::Assemble, Stage::Format],
        );
        assert_eq!(code, EXIT_PLAN_PROBLEMS);
        assert!(err.contains("nothing was written"), "{err}");
        let lacks = |s: &Sys, args: &[&str]| {
            check(&layout(), &opts(args), s)
                .problems
                .iter()
                .filter(|p| p.code == C::ArchiverNotBko)
                .map(|p| p.text.clone())
                .collect::<Vec<_>>()
        };
        // An option another's description names is not one it has.
        let named = format!("{OLD_HELP}      --strict-exit\n          Not --target-metadata\n");
        assert_eq!(lacks(&sys(old, Some(&named)), &args).len(), 1);
        // Without a repository load never runs it, nor in a stage of its own
        // after the restore.
        assert!(lacks(&s, &args[..2]).is_empty());
        for only in ["boot", "close"] {
            let mut a = args.to_vec();
            a.extend(["--only", only]);
            assert!(lacks(&s, &a).is_empty(), "{only}");
        }
        let new = "rustic 0.12.0+backotter.10\n";
        for help in [
            Some(with(&["--target-metadata", "--strict-exit"])),
            None,
        ] {
            let s = sys(new, help.as_deref());
            assert!(lacks(&s, &args).is_empty(), "{help:?}");
        }
    }

    /// The codes `check()` gives its own problems, with their fields, and the
    /// mapping's and the builders' carried through in order.
    #[test]
    fn problems_carry_their_codes() {
        use crate::load::codes::ProblemCode as C;
        let t = tree();
        let field = |p: &Problem, k: &str| {
            p.field(k)
                .map(crate::json::Value::compact)
                .unwrap_or_default()
        };
        // Not root; the archiver answers nothing; no target.
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let p = check(&layout(), &opts(&["--repo", "/srv/r"]), &s);
        let find = |c: C| {
            p.problems
                .iter()
                .position(|x| x.code == c)
                .unwrap_or_else(|| panic!("no {c:?} in {:?}", p.problems))
        };
        // In check()'s order: the mapping's, the archiver's, then not root.
        assert!(
            find(C::NotMapped) < find(C::ArchiverNotBko)
                && find(C::ArchiverNotBko) < find(C::NotRoot)
        );
        assert_eq!(find(C::NotRoot), p.problems.len() - 1);
        let a = &p.problems[find(C::ArchiverNotBko)];
        assert_eq!(
            a.text,
            "/usr/sbin/rustic-bko --version failed; restore can't run it"
        );
        assert_eq!(
            (field(a, "program"), field(a, "version")),
            ("\"rustic-bko\"".to_string(), "null".to_string())
        );
        assert!(p.problems[find(C::NotRoot)].starts_with("not running as root:"));
        // Another archiver's, or none at all.
        let runner =
            FakeRunner::default().with("/usr/sbin/rustic-bko --version", "rustic 0.11.4\n");
        let s = Sys::new(t.root(), Box::new(runner), true);
        let p = check(
            &layout(),
            &opts(&["--map", "vda=vdb", "--repo", "/srv/r"]),
            &s,
        );
        let a = p
            .problems
            .iter()
            .find(|x| x.code == C::ArchiverNotBko)
            .unwrap();
        assert_eq!(
            a.text,
            "rustic-bko isn't BackOtter's rustic (rustic 0.11.4); restore needs rustic-bko"
        );
        assert_eq!(field(a, "version"), "\"rustic 0.11.4\"");
        let p = check(
            &layout(),
            &opts(&[
                "--map",
                "vda=vdb",
                "--repo",
                "/srv/r",
                "--archiver",
                "restic-x",
            ]),
            &s,
        );
        let a = p
            .problems
            .iter()
            .find(|x| x.code == C::ArchiverMissing)
            .unwrap();
        assert_eq!(
            (a.text.as_str(), a.str_field("program")),
            (
                "restic-x isn't installed here; restore can't run it",
                Some("restic-x")
            )
        );
        // A tool missing.
        std::fs::remove_file(t.p("/usr/sbin/sfdisk")).unwrap();
        let p = check(&layout(), &opts(&["--map", "vda=vdb"]), &s);
        let m = p
            .problems
            .iter()
            .find(|x| x.code == C::ToolMissing)
            .unwrap();
        assert_eq!(
            (
                m.text.as_str(),
                m.str_field("program"),
                m.str_field("stage")
            ),
            (
                "sfdisk isn't installed here (the partition stage runs it)",
                Some("sfdisk"),
                Some("partition")
            )
        );
        t.file("/usr/sbin/sfdisk", "");
        // A bug report's layout.
        let omitted = Layout::from_json(
            crate::json::parse(&sample::bios_mbr().replacen(
                "\"storage\": {",
                "\"storage\": {\"esp_image_omitted\": 1, ",
                1,
            ))
            .unwrap(),
        )
        .unwrap();
        let p = check(&omitted, &opts(&["--map", "vda=vdb"]), &s);
        assert!(
            p.problems.iter().any(|x| x.code == C::FromBugReport
                && x.starts_with("this layout comes from a bug report")),
            "{:?}",
            p.problems
        );
        // Fields as the documents carry them.
        let j = p
            .problems
            .iter()
            .find(|x| x.code == C::FromBugReport)
            .unwrap()
            .to_json();
        assert_eq!(j.get_str("code"), Some("from_bug_report"));
    }

    #[test]
    fn lvm_thin_and_zfs_codes() {
        use crate::load::codes::ProblemCode as C;
        let t = tree();
        // lvm2 older than 2.03.12, for a layout with a volume group.
        let vg = Layout::from_json(
            crate::json::parse(&sample::bios_mbr().replace(
                r#""lvm": {"volume_groups": []}"#,
                r#""lvm": {"volume_groups": [{"name": "vg0"}]}"#,
            ))
            .unwrap(),
        )
        .unwrap();
        let s = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "lvm version",
                "  LVM version:     2.03.11(2) (2021-01-08)\n",
            )),
            true,
        );
        let p = lvm_problem(&s, &vg).unwrap();
        assert_eq!(
            (p.code, p.text.as_str(), p.str_field("version")),
            (
                C::LvmTooOld,
                "lvm2 2.03.11 is older than 2.03.12, which load's LVM commands need (--devices)",
                Some("2.03.11")
            )
        );
        // Thin pools: the three reasons.
        let vgs = format!(
            r#""lvm": {{"volume_groups": [{}]}}"#,
            crate::probe::lvm::sample::thin_vg().compact()
        );
        let thin = Layout::from_json(
            crate::json::parse(
                &sample::bios_mbr().replace(r#""lvm": {"volume_groups": []}"#, &vgs),
            )
            .unwrap(),
        )
        .unwrap();
        t.file("/proc/sys/kernel/osrelease", "7.0.0-43-generic\n");
        let s = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with("lvm segtypes", "striped\n")),
            true,
        );
        let p = thin_problems(&s, &thin);
        assert_eq!(
            p.iter()
                .map(|x| (x.code, x.str_field("why").unwrap_or("")))
                .collect::<Vec<_>>(),
            [
                (C::ThinUnsupported, "lvm_segtype"),
                (C::ThinUnsupported, "thin_check"),
                (C::ThinUnsupported, "dm_thin_pool")
            ]
        );
        // ZFS: a feature unknown here, a compatibility file missing.
        let s = zfs_sys(&t);
        let p = zfs_problems(
            &s,
            &zfs_dump(
                "{\"blake3\": \"active\"}",
                "{\"compatibility\": \"mycustom\"}",
            ),
            &mut Notes::new(),
        );
        assert_eq!(
            p.iter().map(|x| x.code).collect::<Vec<_>>(),
            [C::ZfsFeatureUnknown, C::ZfsCompatMissing],
            "{p:?}"
        );
        assert_eq!(
            (
                p[0].str_field("pool"),
                p[0].field("features")
                    .map(crate::json::Value::compact)
                    .as_deref()
            ),
            (Some("rpool"), Some(r#"["blake3"]"#))
        );
        assert_eq!(
            (p[1].str_field("pool"), p[1].str_field("file")),
            (Some("rpool"), Some("mycustom"))
        );
        let p = zfs_problems(
            &s,
            &zfs_dump("{}", "{\"compatibility\": \"/etc/zfs/theirs\"}"),
            &mut Notes::new(),
        );
        assert_eq!(
            (p[0].code, p[0].str_field("file")),
            (C::ZfsCompatMissing, Some("/etc/zfs/theirs"))
        );
    }

    /// A-MAJ-14: `blockdev` runs only inside the partition stage's
    /// `sh -c`, after `wipefs` and a `dd`, and `gzip` only in the restore
    /// stage's last step: without one, the plan has to say so, not the step.
    #[test]
    fn a_tool_only_a_script_runs_is_missed_first() {
        let t = tree();
        let missing = |a: &[&str]| -> Vec<String> {
            let runner = FakeRunner::default()
                .with("/usr/sbin/rustic-bko --version", "rustic 0.11.4+backotter.4\n");
            let s = Sys::new(t.root(), Box::new(runner), true);
            let p = check(&layout(), &opts(&[&["--map", "vda=vdb", "--repo", "/srv/r"], a].concat()), &s);
            p.problems
                .iter()
                .filter(|p| p.code == ProblemCode::ToolMissing)
                .map(ToString::to_string)
                .collect()
        };
        assert_eq!(missing(&[]), [""; 0]);
        for p in ["blockdev", "gzip"] {
            std::fs::remove_file(t.p(&format!("/usr/bin/{p}"))).unwrap();
        }
        let blockdev = "blockdev isn't installed here (the partition stage runs it)";
        let gzip = "gzip isn't installed here (the restore stage runs it)";
        assert_eq!(missing(&[]), [blockdev, gzip]);
        assert_eq!(missing(&["--through", "close"]), [blockdev, gzip]);
        // Not a stage this run runs, or nothing is wiped.
        assert_eq!(missing(&["--through", "mount"]), [blockdev]);
        assert_eq!(missing(&["--only", "close"]), [""; 0]);
        assert_eq!(missing(&["--only", "restore"]), [""; 0]);
        // One its script does without (the closing's `if mountpoint -q`).
        std::fs::remove_file(t.p("/usr/bin/mountpoint")).unwrap();
        assert_eq!(missing(&[]), [blockdev, gzip]);
    }

    #[test]
    fn problems_give_exit_4() {
        let t = tree();
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let (code, out, err) = run(&layout(), &opts(&["--repo", "/srv/r"]), &s);
        assert_eq!(code, EXIT_PLAN_PROBLEMS);
        assert!(out.contains("has no target"), "{out}");
        assert!(
            out.contains("/usr/sbin/rustic-bko --version failed"),
            "{out}"
        );
        assert!(err.contains("problem"));
        std::fs::remove_file(t.p("/usr/sbin/sfdisk")).unwrap();
        let (_, out, _) = run(&layout(), &opts(&["--map", "vda=vdb"]), &s);
        assert!(
            out.contains("sfdisk isn't installed here (the partition stage runs it)"),
            "{out}"
        );
        assert!(out.contains("no --repo"), "{out}");
    }

    /// `RustAudit1` HD2-01: every step of assemble and format that makes
    /// something says which source disks it is on (`Cmd::on`), each one a
    /// mapped disk of the layout, for every dump in the corpus with each of its
    /// disks mapped: what the plan's per-target `writes` is worked out from.
    #[test]
    fn every_making_step_says_its_disks() {
        let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("corpus");
        let mut seen = 0;
        let mut dirs: Vec<_> = std::fs::read_dir(&corpus)
            .unwrap()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.join("src.json").is_file())
            .collect();
        dirs.sort();
        for dir in dirs {
            let l = Layout::from_json(
                crate::json::parse(&std::fs::read_to_string(dir.join("src.json")).unwrap())
                    .unwrap(),
            )
            .unwrap();
            let pairs: Vec<(String, String)> = l
                .disks
                .iter()
                .filter(|d| d.used)
                .enumerate()
                .map(|(i, d)| (d.name.clone(), format!("sd{}", (b'q' + i as u8) as char)))
                .collect();
            let m = Mapping {
                pairs,
                ..Mapping::default()
            };
            let o = match parse_args(&["l.json".to_string(), "--repo".into(), "/srv/r".into()])
                .unwrap()
            {
                Parsed::Run(o) => o,
                Parsed::Help => unreachable!(),
            };
            let b = commands::build(&l, &o, &m);
            for s in [Stage::Assemble, Stage::Format] {
                for c in b
                    .stage(s)
                    .iter()
                    .filter(|c| !c.is_note() && c.check.is_none())
                {
                    assert!(
                        !c.on.is_empty(),
                        "{}: {} step on no disk: {}",
                        dir.display(),
                        s.name(),
                        c.shell()
                    );
                    // A mapped one: a step on an unmapped disk alone would be on no target.
                    assert!(
                        c.on.iter().all(|d| m.pairs.iter().any(|(src, _)| src == d)),
                        "{}: {:?} isn't a mapped disk: {}",
                        dir.display(),
                        c.on,
                        c.shell()
                    );
                    seen += 1;
                }
            }
        }
        assert!(seen > 100, "{seen}");
    }

    /// Audit mut-1, residual 3 of its text-mode gate: text mode refuses
    /// a run without --erase only on a target `would_run`'s `writes` names,
    /// so a creating step's `Cmd::on` (from `disks_under`, `pool_disks`)
    /// is now a safety input: a step that makes something on several disks
    /// must name each of them, or a run that remakes it over the source's
    /// own disks would be let by on all but one.  Pinned for a btrfs
    /// filesystem made on two disks' partitions (fedora44-raid: vda3 and
    /// vdb3, `mkfs.btrfs` in format) and a pool on two disks
    /// (ubuntu26-zfsmirror: `zpool create` in assemble), each disk mapped:
    /// the step is on both, and `--only format` or `--only assemble` writes
    /// both targets.
    #[test]
    fn a_step_making_one_thing_on_two_disks_writes_both_targets() {
        let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("corpus");
        let t = tree();
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let system = target::System {
            disks: vec![],
            mounts: vec![],
            pools: vec![],
            pvs: vec![],
            devs: vec![],
            swaps: vec![],
        };
        for (dir, stage, what) in [
            ("fedora44-raid", Stage::Format, "mkfs.btrfs"),
            ("ubuntu26-zfsmirror", Stage::Assemble, "zpool create"),
        ] {
            let l = Layout::from_json(
                crate::json::parse(
                    &std::fs::read_to_string(corpus.join(dir).join("src.json")).unwrap(),
                )
                .unwrap(),
            )
            .unwrap();
            let pairs: Vec<(String, String)> = l
                .disks
                .iter()
                .filter(|d| d.used)
                .enumerate()
                .map(|(i, d)| (d.name.clone(), format!("sd{}", (b'q' + i as u8) as char)))
                .collect();
            let targets: Vec<&str> = pairs
                .iter()
                .filter(|(s, _)| s == "vda" || s == "vdb")
                .map(|(_, t)| t.as_str())
                .collect();
            assert_eq!(targets.len(), 2, "{dir}: {pairs:?}");
            let m = Mapping {
                pairs: pairs.clone(),
                ..Mapping::default()
            };
            let o = opts(&["--repo", "/srv/r", "--only", stage.name()]);
            let b = commands::build(&l, &o, &m);
            let steps: Vec<&commands::Cmd> = b
                .stage(stage)
                .iter()
                .filter(|c| !c.is_note() && c.check.is_none() && c.shell().contains(what))
                .collect();
            assert_eq!(steps.len(), 1, "{dir}: {what}: {:?}", b.stage(stage));
            let c = steps[0];
            for d in ["vda", "vdb"] {
                assert!(
                    c.on.iter().any(|x| x == d),
                    "{dir}: {what} not on {d}: {:?}: {}",
                    c.on,
                    c.shell()
                );
            }
            let would = would_run(&l, &o, &sys, &system, &m, &b, || {
                unreachable!("--only reads no rows")
            });
            for tgt in &targets {
                let w = would.writes.iter().find(|(t, _)| t == tgt).map(|(_, w)| w);
                assert_eq!(
                    w,
                    Some(&vec![stage.name()]),
                    "{dir}: {tgt}: {:?}",
                    would.writes
                );
            }
        }
    }

    /// A password in --repo's URL: refused, and replaced wherever the
    /// --json run would show or record it.
    #[test]
    fn repo_password_redacted() {
        for (r, want) in [
            (
                "rest:https://me:pw@nas:8000/r",
                "rest:https://me:REDACTED@nas:8000/r",
            ),
            ("sftp://u:p:q@h/x", "sftp://u:REDACTED@h/x"),
            ("sftp://u:p@ss@h", "sftp://u:REDACTED@h"),
            ("rest:https://u@h/", "rest:https://u@h/"),
            ("/srv/r", "/srv/r"),
            ("sftp:u@h:/x", "sftp:u@h:/x"),
        ] {
            assert_eq!(repo_redacted(r), want, "{r}");
            assert_eq!(
                repo_has_password(&repo_redacted(r)),
                repo_has_password(r),
                "{r}: still refused"
            );
        }
        let a: Vec<String> = ["l", "--repo", "rest:https://me:pw@nas/r", "--json"]
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(
            args_redacted(&a),
            ["l", "--repo", "rest:https://me:REDACTED@nas/r", "--json"]
        );
        // As a line shows them, --repo's whatever it is, and nothing else.
        let a = ["l@me:x@y", "--repo", "rest:me:p w@nas/r", "--json"].map(String::from);
        assert_eq!(
            args_shown(&a),
            ["l@me:x@y", "--repo", "rest:me:REDACTED@nas/r", "--json"]
        );
        assert_eq!(args_shown(&["--repo".to_string()]), ["--repo"]);
    }

    /// Every URL in a text has its password redacted, not only the first
    /// (ext-audit 006); a whole URL as `repo_redacted` gives it.
    #[test]
    fn text_repo_redacted_every_url() {
        for r in [
            "rest:https://me:pw@nas:8000/r",
            "sftp://u:p:q@h/x",
            "sftp://u:p@ss@h",
            "rest:https://u@h/",
            "/srv/r",
        ] {
            assert_eq!(text_repo_redacted(r), repo_redacted(r), "{r}");
        }
        for (t, want) in [
            (
                "a rest:https://me:pw@nas/r b rest:https://me:pw@nas/r\n",
                "a rest:https://me:REDACTED@nas/r b rest:https://me:REDACTED@nas/r\n",
            ),
            (
                "Fatal: https://plain.example/x then sftp://u:pw@h:/r failed",
                "Fatal: https://plain.example/x then sftp://u:REDACTED@h:/r failed",
            ),
            (
                "[\"bko-holt\", \"--repo\", \"rest:https://me:pw@nas\", \"--commit\"]",
                "[\"bko-holt\", \"--repo\", \"rest:https://me:REDACTED@nas\", \"--commit\"]",
            ),
            (
                "--repository 'sftp://u:p@ss@h' x\nrest:http://v:w@h2/",
                "--repository 'sftp://u:REDACTED@h' x\nrest:http://v:REDACTED@h2/",
            ),
            (
                "https://u@h:1/ :// ://x@y ://",
                "https://u@h:1/ :// ://x@y ://",
            ),
            ("ends with ://", "ends with ://"),
        ] {
            assert_eq!(text_repo_redacted(t), want, "{t}");
        }
        assert!(matches!(
            text_repo_redacted("no URL: u:p@h"),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    /// A password typed with a space or a quote in it (rustic-bko takes
    /// one, percent-encoding it; Go's url.Parse quotes it in its error) is
    /// redacted whole where its URL is quoted: load.log's `{:?}` of the
    /// arguments, `Cmd::shell`'s `'...'` (a `'` in it as `'\''`), Go's
    /// `%q`, a JSON string of any of them.  A quoted URL's span ends at its
    /// closing quote, not at an escaped one, and the next URL is still
    /// seen.  Unquoted, a URL still ends at white space.
    #[test]
    fn text_repo_redacted_quoted_urls() {
        for (t, want) in [
            (
                "==== bko-holt load 1.0 [\"l.json\", \"--repo\", \"rest:https://u:pa ss@h/r\"]",
                "==== bko-holt load 1.0 [\"l.json\", \"--repo\", \"rest:https://u:REDACTED@h/r\"]",
            ),
            (
                "[\"--repo\", \"rest:https://u:a \\\"b\\\" c@h\", \"--commit\"]",
                "[\"--repo\", \"rest:https://u:REDACTED@h\", \"--commit\"]",
            ),
            (
                "rustic-bko --repository 'rest:https://u:it'\\''s me@h/r' restore latest /mnt",
                "rustic-bko --repository 'rest:https://u:REDACTED@h/r' restore latest /mnt",
            ),
            (
                "x '--repo=rest:https://u:p q@h' y",
                "x '--repo=rest:https://u:REDACTED@h' y",
            ),
            (
                "Fatal: parse \"https://u:pa\\\"ss w@h/r\": net/url: invalid userinfo",
                "Fatal: parse \"https://u:REDACTED@h/r\": net/url: invalid userinfo",
            ),
            (
                "{\"text\":\"parse \\\"https://u:pa\\\\\\\"ss w@h/r\\\": invalid\"}",
                "{\"text\":\"parse \\\"https://u:REDACTED@h/r\\\": invalid\"}",
            ),
            (
                "{\"text\":\"\\\"https://h:1\\\" then u@x\"}",
                "{\"text\":\"\\\"https://h:1\\\" then u@x\"}",
            ),
            (
                "\"https://h:1 and https://u:pw@x\"",
                "\"https://h:1 and https://u:REDACTED@x\"",
            ),
            ("see https://h:1 u@x", "see https://h:1 u@x"),
            ("'https://h:1\nu:v@w'", "'https://h:1\nu:v@w'"),
        ] {
            assert_eq!(text_repo_redacted(t), want, "{t}");
        }
        // The JSON lines stay JSON.
        let v = crate::json::Obj::new()
            .set("text", "parse \"https://u:pa\\\"ss w@h/r\": invalid; 'sftp://a:b'\\''c d@h/'")
            .build()
            .compact();
        let r = text_repo_redacted(&v);
        let back = crate::json::parse(&r).unwrap();
        assert_eq!(
            back.get_str("text"),
            Some("parse \"https://u:REDACTED@h/r\": invalid; 'sftp://a:REDACTED@h/'")
        );
    }

    /// A password with a `/`, `#` or `?` in it, where a URL's authority
    /// ends (review of QA 30): redacted whole, and so is its start where Go
    /// says that it is no port, or a bad escape in it.  A port, an image's
    /// name and a usage text's placeholder stay, but not a port before a
    /// later `@`, which may be a part of a password.
    #[test]
    fn text_repo_redacted_authority_ends_early() {
        let said = |t: &str| format!("Fatal: parse {t} after host");
        let json = |t: &str| crate::json::Value::Str(t.into()).compact();
        for (t, want) in [
            (
                "--repo rest:https://u:pa/ss@h:80/r --commit",
                "--repo rest:https://u:REDACTED@h:80/r --commit",
            ),
            (
                "at `https://u:pa/s@s/x@h/r`. Please",
                "at `https://u:REDACTED@h/r`. Please",
            ),
            (
                "'https://u:p/a s'\\''s@h/r' x",
                "'https://u:REDACTED@h/r' x",
            ),
            // Another URL in the same quotes, or a scheme too many.
            (
                "'https://u:pa ss@https://h/r, http://v:q@h/r'",
                "'https://u:REDACTED@https://h/r, http://v:REDACTED@h/r'",
            ),
            (
                &said("\"https://u:pa/ss@h/r/\": invalid port \":pa\""),
                &said("\"https://u:REDACTED@h/r/\": invalid port \":REDACTED\""),
            ),
            (
                &said("\"https://u:p\\\"a\": invalid port \":p\\\"a\""),
                &said("\"https://u:REDACTED\": invalid port \":REDACTED\""),
            ),
            (
                "\"https://u:p%zz@h\": invalid URL escape \"%zz\"",
                "\"https://u:REDACTED@h\": invalid URL escape \"REDACTED\"",
            ),
        ] {
            for (t, want) in [(t.to_string(), want.to_string()), (json(t), json(want))] {
                assert_eq!(text_repo_redacted(&t), want, "{t}");
                assert_eq!(text_repo_redacted(&want), want);
            }
        }
        for t in [
            "https://h:8000/r, https://h:80: refused, 'https://h:80', https://h:",
            "https://h:80OO/r, https://h:x: no, https://h:80OO",
            "docker://quay.io/x:tag@sha256:7 sftp://h/a@b http://u@h/a:c@b",
            "sftp://[USER@]HOST[:PORT]/PATH https://HOST:PORT/x",
            "https://u:REDACTED@h https://u:REDACTED https://u:RED",
        ] {
            assert_eq!(text_repo_redacted(t), t);
        }
        for (t, want) in [
            (
                "https://u:12/34@h/r sftp://h:22/a@b",
                "https://u:REDACTED@h/r sftp://h:REDACTED@b",
            ),
            (
                "https://u:p@s/x@h/r http://[fd00::7]:80/a@b",
                "https://u:REDACTED@h/r http://[fd00:REDACTED@b",
            ),
            (
                "at https://nas:80x/r?pass=a@b c: no",
                "at https://nas:REDACTED c: no",
            ),
        ] {
            assert_eq!(text_repo_redacted(t), want);
        }
    }

    /// OG4 cnames-2: an fstab or crypttab entry the dump marks `ambiguous`
    /// gets one `duplicate_name` Note naming every device, the one taken
    /// and why (udev's link, the mounted one, the first: the dump had no
    /// link), and that the names stay as they were; a Note, never a
    /// Problem.  An entry without it, or with fewer than two devices, none.
    #[test]
    fn duplicate_names_are_noted() {
        let with = |fstab: &str, crypttab: &str| {
            let l = sample::bios_mbr()
                .replace(
                    "{\"spec\": \"UUID=0b0e2c6e-1111-4222-8333-444455556666\", \"file\": \"/boot\", \"type\": \"ext4\", \"options\": \"defaults\", \"freq\": 0, \"passno\": 2, \"resolves_to\": \"vda1\"}",
                    fstab,
                )
                .replace("\"crypttab\": null", &format!("\"crypttab\": [{crypttab}]"));
            Layout::from_json(crate::json::parse(&l).unwrap()).unwrap()
        };
        let fstab = |spec: &str, amb: &str| {
            format!(
                "{{\"spec\": {}, \"file\": \"/boot\", \"type\": \"ext4\", \"options\": \"defaults\", \"freq\": 0, \"passno\": 2, \"resolves_to\": \"vda1\"{amb}}}",
                crate::json::Value::from(spec).compact()
            )
        };
        let l = with(
            &fstab(
                "LABEL=boot",
                ", \"ambiguous\": {\"devices\": [\"vda1\", \"vdb1\"], \"picked_by\": \"udev_link\", \"link\": \"/dev/disk/by-label/boot\"}",
            ),
            "{\"name\": \"c\", \"device\": \"PARTLABEL=my disk\", \"key_file\": null, \"options\": [\"luks\"], \"resolves_to\": \"vda2\", \"ambiguous\": {\"devices\": [\"vda2\", \"vdb2\", \"vdc2\"], \"picked_by\": \"first\", \"link\": \"/dev/disk/by-partlabel/my\\\\x20disk\"}}",
        );
        let n = duplicate_name_notes(&l, None);
        assert_eq!(n.len(), 2, "{n:?}");
        assert!(n.iter().all(|n| n.code == NoteCode::DuplicateName));
        assert_eq!(
            n[0].text,
            "fstab's /boot (LABEL=boot): two filesystems have that label, vda1 and vdb1; vda1 is taken as the one it names, the one udev's link /dev/disk/by-label/boot pointed to on the source; if both are restored with the name, udev may at a later boot give it to the other: relabel one of them"
        );
        assert_eq!(
            n[1].text,
            "crypttab's c (PARTLABEL=my disk): three partitions have that GPT name, vda2, vdb2 and vdc2; vda2 is taken as the one it names, the first found: nothing in the dump says which one udev's link /dev/disk/by-partlabel/my\\x20disk pointed to; if all three are restored with the name, udev may at a later boot give it to another: rename one of the partitions"
        );
        let j = n[0].to_json().compact();
        assert_eq!(
            j,
            r#"{"code":"duplicate_name","text":"fstab's /boot (LABEL=boot): two filesystems have that label, vda1 and vdb1; vda1 is taken as the one it names, the one udev's link /dev/disk/by-label/boot pointed to on the source; if both are restored with the name, udev may at a later boot give it to the other: relabel one of them","spec":"LABEL=boot","mount":"/boot","devices":["vda1","vdb1"],"picked":"vda1","picked_by":"udev_link","link":"/dev/disk/by-label/boot"}"#
        );
        assert_eq!(n[1].str_field("name"), Some("c"));
        // UUID=, PARTUUID=, the mounted one, the one in use, no link, and
        // what the restore keeps (vda: vda1 and vda3 are on it, vdb1 not).
        let vda = ["vda".to_string()];
        let both = "the restored disks keep the name on both, so at a later boot udev may give it to the other";
        for (spec, devs, by, link, restored, want) in [
            (
                "UUID=ab",
                "\"vda1\", \"vda3\"",
                "mounted",
                "null",
                Some(&vda[..]),
                format!("two filesystems have that UUID, vda1 and vda3; vda1 is taken as the one it names, the one the source had mounted; {both}: give one of them a new UUID"),
            ),
            (
                "PARTUUID=cd",
                "\"vda1\", \"vda3\"",
                "first",
                "null",
                Some(&vda[..]),
                format!("two partitions have that UUID, vda1 and vda3; vda1 is taken as the one it names, the first found; {both}: give one of the partitions a new UUID"),
            ),
            (
                "LABEL=b",
                "\"vda1\", \"vdb1\"",
                "in_use",
                "\"/dev/disk/by-label/b\"",
                Some(&vda[..]),
                "two filesystems have that label, vda1 and vdb1; vda1 is taken as the one it names, the one the source had in use (opened or assembled); only vda1 of them is restored, so the restored system has the name once".to_string(),
            ),
            (
                "/dev/disk/by-label/b",
                "\"vda1\", \"vda3\", \"vdb1\"",
                "udev_link",
                "\"/dev/disk/by-label/b\"",
                Some(&vda[..]),
                "three filesystems have that label, vda1, vda3 and vdb1; vda1 is taken as the one it names, the one udev's link /dev/disk/by-label/b pointed to on the source; the restored disks keep the name on two of them, vda1 and vda3, so at a later boot udev may give it to the other: relabel one of them".to_string(),
            ),
            (
                "LABEL=b",
                "\"vda1\", \"vdb1\"",
                "first",
                "null",
                Some(&["vdz".to_string()][..]),
                "two filesystems have that label, vda1 and vdb1; vda1 is taken as the one it names, the first found; none of them is restored".to_string(),
            ),
        ] {
            let l = with(
                &fstab(
                    spec,
                    &format!(
                        ", \"ambiguous\": {{\"devices\": [{devs}], \"picked_by\": \"{by}\", \"link\": {link}}}"
                    ),
                ),
                "",
            );
            let n = duplicate_name_notes(&l, restored);
            assert_eq!(n.len(), 1);
            assert_eq!(n[0].text, format!("fstab's /boot ({spec}): {want}"));
        }
        // The one taken not restored, another one is; a swap area's UUID.
        let l = with(
            &fstab(
                "LABEL=b",
                ", \"ambiguous\": {\"devices\": [\"vdb1\", \"vda1\"], \"picked_by\": \"first\", \"link\": null}",
            )
            .replace("\"resolves_to\": \"vda1\"", "\"resolves_to\": \"vdb1\""),
            "",
        );
        assert_eq!(
            duplicate_name_notes(&l, Some(&vda[..]))[0].text,
            "fstab's /boot (LABEL=b): two filesystems have that label, vdb1 and vda1; vdb1 is taken as the one it names, the first found; only vda1 of them is restored, so the restored system has the name once, on vda1, not on vdb1"
        );
        let l = with(
            &fstab(
                "UUID=ef",
                ", \"ambiguous\": {\"devices\": [\"vda2\", \"vdb2\"], \"picked_by\": \"first\", \"link\": null}",
            )
            .replace("\"resolves_to\": \"vda1\"", "\"resolves_to\": \"vda2\""),
            "",
        );
        assert_eq!(
            duplicate_name_notes(&l, None)[0].text,
            "fstab's /boot (UUID=ef): two swap areas have that UUID, vda2 and vdb2; vda2 is taken as the one it names, the first found; if both are restored with the name, udev may at a later boot give it to the other: give one of them a new UUID (swaplabel -U)"
        );
        // None: no `ambiguous`, or one device only.
        for amb in [
            String::new(),
            ", \"ambiguous\": {\"devices\": [\"vda1\"], \"picked_by\": \"first\", \"link\": null}"
                .to_string(),
        ] {
            assert!(duplicate_name_notes(&with(&fstab("LABEL=boot", &amb), ""), None).is_empty());
        }
    }

    /// The Note reaches the plan's text and stays a Note: exit 0, no
    /// Problem.  sdb isn't restored: the name is vda1's alone after.
    #[test]
    fn duplicate_name_note_in_the_plan() {
        let t = tree();
        let runner = FakeRunner::default().with(
            "/usr/sbin/rustic-bko --version",
            "rustic 0.11.4+backotter.4\n",
        );
        let s = Sys::new(t.root(), Box::new(runner), true);
        let l = sample::bios_mbr().replace(
            "\"spec\": \"UUID=0b0e2c6e-1111-4222-8333-444455556666\", \"file\": \"/boot\", \"type\": \"ext4\", \"options\": \"defaults\", \"freq\": 0, \"passno\": 2, \"resolves_to\": \"vda1\"",
            "\"spec\": \"LABEL=boot\", \"file\": \"/boot\", \"type\": \"ext4\", \"options\": \"defaults\", \"freq\": 0, \"passno\": 2, \"resolves_to\": \"vda1\", \"ambiguous\": {\"devices\": [\"vda1\", \"sdb1\"], \"picked_by\": \"udev_link\", \"link\": \"/dev/disk/by-label/boot\"}",
        );
        let l = Layout::from_json(crate::json::parse(&l).unwrap()).unwrap();
        let (code, out, err) = run(&l, &opts(&["--map", "vda=vdb", "--repo", "/srv/r"]), &s);
        assert_eq!(code, EXIT_OK, "{out}{err}");
        assert!(
            out.contains("#   - fstab's /boot (LABEL=boot): two filesystems have that label, vda1 and sdb1; vda1 is taken as the one it names, the one udev's link /dev/disk/by-label/boot pointed to on the source; only vda1 of them is restored, so the restored system has the name once\n"),
            "{out}"
        );
        assert!(!out.contains("# Problems"), "{out}");
    }

    /// Mutation audit: `plan` itself carries the bystander check, so a disk
    /// left alone whose ESP the restore's proxmox-boot-tool would find by
    /// volume ID stops the run.
    #[test]
    fn a_bystander_the_stages_would_touch_stops_the_plan() {
        let t = tree();
        let esp = crate::probe::fat::sample::fat32(8192, 0x1234_abcd, "EFI");
        t.disk("vdc", "253:32", &[], 512)
            .file("/sys/block/vdc/size", "33554432\n")
            .partition("vdc", "vdc1", "253:33", 1, 2048, 8192, &[])
            .file("/dev/vdc1", &esp);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let o = opts(&["--map", "vda=vdb", "--exclude-disk", "vdc"]);
        let vid = target::scan(&s, &o, &[]).disk("vdc").unwrap().uuids.clone();
        assert!(!vid.is_empty(), "the ESP's volume ID wasn't read");
        let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
        if let crate::json::Value::Obj(top) = &mut v {
            for (k, x) in top.iter_mut() {
                if let ("boot", crate::json::Value::Obj(b)) = (k.as_str(), x) {
                    b.push((
                        "proxmox_boot".into(),
                        crate::json::parse(&format!(r#"{{"uuids": ["{}"]}}"#, vid[0])).unwrap(),
                    ));
                }
            }
        }
        let l = Layout::from_json(v).unwrap();
        let p = check(&l, &o, &s);
        assert!(
            p.problems
                .iter()
                .any(|x| x.code == crate::load::codes::ProblemCode::BystanderTouched),
            "{:?}",
            p.problems
        );
    }

    /// A FreeBSD moved to a machine of the other firmware: said, where the
    /// disk has nothing for it.
    #[test]
    fn a_freebsd_for_the_other_firmware_is_noted() {
        let of = |guest: &str| {
            let p = format!("{}/tests/corpus/{guest}/src.json", env!("CARGO_MANIFEST_DIR"));
            let v = crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
            Layout::from_json(v).unwrap()
        };
        let said = |guest: &str, here: &str| other_firmware(&of(guest), Some(here)).map(|n| n.text);
        // hardenedbsd15: BIOS, no EFI partition.  freebsd15-geli: UEFI, no
        // freebsd-boot.
        let text = said("hardenedbsd15", "uefi").unwrap();
        assert!(text.starts_with("the source started by BIOS and has no EFI partition"), "{text}");
        assert_eq!(said("hardenedbsd15", "bios"), None);
        let text = said("freebsd15-geli", "bios").unwrap();
        assert!(text.starts_with("the source started with UEFI and has no BIOS boot"), "{text}");
        assert_eq!(said("freebsd15-geli", "uefi"), None);
        assert_eq!(other_firmware(&of("freebsd15-geli"), None), None);
    }

    /// The source's own disk beside the target: the restored system would
    /// have a twin at its first start.
    #[test]
    fn the_sources_own_disk_beside_the_target_is_warned_of() {
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let t = tree();
        t.disk("vdc", "253:32", &[], 512)
            .file("/sys/block/vdc/size", "33554432\n");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let mut s = target::scan(&sys, &opts(&[]), &[]);
        assert_eq!(s.disks.len(), 2);
        let twin = |s: &target::System| -> Vec<String> {
            let m = Mapping {
                pairs: vec![(l.disks[0].name.clone(), "vdb".into())],
                ..Mapping::default()
            };
            same_system_beside(&l, s, &m).into_iter().map(|n| n.text).collect()
        };
        assert!(twin(&s).is_empty());
        let content = l.disks[0].parts.iter().find_map(|p| p.content.get_str("uuid")).unwrap();
        for d in &mut s.disks {
            d.uuids = vec![content.to_string()];
        }
        let n = twin(&s);
        assert!(n.len() == 1 && n[0].starts_with("WARNING: /dev/vdc ("), "{n:?}");
    }

    /// What an earlier load left mounted or imported on a target: said
    /// before the run, as FreeBSD writes no disk that is open.
    #[test]
    fn an_earlier_restore_still_open_is_named() {
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let mut built = commands::build(&l, &opts(&[]), &Mapping::default());
        built.pools = vec!["zroot".into()];
        let m = Mapping {
            pairs: vec![("vtbd0".into(), "vtbd2".into())],
            ..Mapping::default()
        };
        let t = tree();
        let bare = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let sys = |mounts: &[(&str, &str)], altroot: &str, dev: &str| target::System {
            mounts: mounts
                .iter()
                .map(|(s, t)| crate::mounts::Mount {
                    source: (*s).to_string(),
                    target: (*t).to_string(),
                    ..Default::default()
                })
                .collect(),
            pools: vec![target::ImportedPool {
                name: "zroot".into(),
                altroot: altroot.into(),
                devices: vec![dev.into()],
            }],
            ..target::scan(&bare, &opts(&[]), &[])
        };
        let at = opts(&[]).target;
        let said = |s: &target::System| -> Vec<String> {
            let p = left_open(&opts(&[]), s, &m, &built);
            assert!(p.iter().all(|p| p.code == ProblemCode::OursBusy));
            p.into_iter().map(|p| p.text).collect()
        };
        let p = said(&sys(&[("/dev/vtbd2p3", at.as_str())], "-", "vtbd2p3"));
        assert!(p.len() == 1 && p[0].contains(&format!("(/dev/vtbd2p3 mounted at {at}),")), "{p:?}");
        let p = said(&sys(&[], &at, "vtbd2p3"));
        assert!(p.len() == 1 && p[0].contains("(pool zroot imported),"), "{p:?}");
        // Another disk's, a memory disk there, another system's pool.
        for s in [
            sys(&[("/dev/vtbd20p3", at.as_str()), ("tmpfs", at.as_str())], "-", "vtbd2p3"),
            sys(&[("/dev/vtbd2p3", "/mnt/else")], &at, "vtbd20p3"),
        ] {
            assert!(said(&s).is_empty());
        }
    }

    /// GELI on a target: attached by an earlier stage, `ours_busy` with close
    /// as the way; another's, `in_use` with geli's own command.
    #[test]
    fn a_geli_provider_still_attached_is_loads_own_or_not() {
        let p = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus/freebsd15-geli/src.json");
        let l = Layout::from_json(crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap()).unwrap();
        let t = tree();
        let tree = "0 DISK vdb 17179869184 512 hd 16 sc 63\n1 PART vdbp3 14757658624 512 i 3 o 1 ty freebsd-zfs\n2 ELI vdbp3.eli 14757654528 4096\n";
        let s = Sys::new(t.root(), Box::new(FakeRunner::default().with("sysctl -n kern.geom.conftxt", tree)), true);
        let m = Mapping {
            pairs: vec![("vtbd0".into(), "vdb".into())],
            ..Mapping::default()
        };
        let mut built = commands::build(&l, &opts(&[]), &m);
        built.stages = vec![(Stage::Close, vec![commands::Cmd::new(&["geli", "detach", "/dev/vdbp3.eli"])])];
        let mut system = target::scan(&s, &opts(&[]), &[]);
        let held = |system: &target::System, built: &Built| {
            let p = geom_held(&s, &l, system, &m, built);
            assert_eq!(p.len(), 1);
            (p[0].code, p[0].text.clone())
        };
        let (code, text) = held(&system, &built);
        assert!(code == ProblemCode::InUse && text.contains("geli detach vdbp3.eli"), "{text}");
        let vdb = system.disks.iter_mut().find(|d| d.b.name == "vdb").unwrap();
        let id = l.disks[0].parts.iter().find_map(|p| p.content.get_str("uuid")).unwrap();
        vdb.uuids = vec![id.to_ascii_lowercase()];
        let (code, text) = held(&system, &built);
        assert!(code == ProblemCode::OursBusy && text.contains("(/dev/vdbp3.eli)") && text.contains("--only close --commit"), "{text}");
    }

    /// Text mode: a key file that isn't there or is empty, and a question
    /// with no terminal to ask it on, are found before the disks are erased
    /// (on 15.1 the first two came after, and geli took the empty one).
    #[test]
    fn text_mode_checks_the_key_files_first() {
        let t = tree();
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
        let ask = |given: bool| commands::KeyAsk {
            kind: "geli",
            group: "vtbd0p3".into(),
            names: vec!["vtbd0p3".into(), "gpt/zfs0".into()],
            devices: vec![],
            provides: vec![],
            unlock: "passphrase",
            given,
            min_bytes: 1,
            max_bytes: 255,
        };
        let found = |args: &[&str], tty: bool| -> Vec<String> {
            let o = opts(args);
            let mut built = commands::build(&l, &o, &Mapping::default());
            let mut slot1 = ask(false);
            slot1.names = vec!["vtbd0p3:1".into(), "gpt/zfs0:1".into()];
            built.keys = vec![ask(args.contains(&"--key-file")), slot1];
            text_key_problems(&o, &s, &built, &|| tty)
                .into_iter()
                .map(|p| p.text)
                .collect()
        };
        t.file("/k/good", "otter");
        t.file("/k/empty", "");
        t.dir("/k/dir");
        assert!(found(&["--key-file", "vtbd0p3=/k/good"], false).is_empty());
        let one = |f: &str, want: &str| {
            let p = found(&["--key-file", &format!("vtbd0p3=/k/{f}")], true);
            assert!(p.len() == 1 && p[0].contains(want), "{f}: {p:?}");
        };
        one("empty", "the file is empty");
        one("nope", "the file can't be read: ");
        one("dir", "the file is a directory");
        t.file("/k/line", "\n").file("/k/second", "\notter\n").file("/k/first", "otter\n\n");
        one("line", "nothing on its first line");
        one("second", "nothing on its first line");
        assert!(found(&["--key-file", "vtbd0p3=/k/first"], true).is_empty());
        std::os::unix::fs::symlink("/dev/null", t.p("/k/null")).unwrap();
        one("null", "is /dev/null");
        // A plan says nothing of a terminal: the same with one and without.
        assert!(found(&[], true).is_empty() && found(&[], false).is_empty());
        let run = ["--repo", "/srv/r", "--through", "close", "--commit"];
        assert!(found(&run, true).is_empty());
        let p = found(&run, false);
        assert!(p.len() == 1 && p[0].ends_with("give it with --key-file vtbd0p3=FILE"), "{p:?}");
        // A name nothing has: said, not refused.
        let o = opts(&["--key-file", "vtbd0p9=/k/good", "--key-file", "gpt/zfs0=/k/good"]);
        let mut built = commands::build(&l, &o, &Mapping::default());
        built.keys = vec![ask(true)];
        let n = unused_key_files(&l, &o, &built);
        assert!(n.len() == 1 && n[0].text.starts_with("--key-file vtbd0p9=...: nothing here"), "{n:?}");
    }

    /// Mutation audit: a ZFS dataset's passphrase file that ends in a
    /// newline is refused, as a LUKS key's is: the newline would be part of
    /// the passphrase the restored pool asks for.
    #[test]
    fn a_dataset_passphrase_file_ending_in_a_newline_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let t = tree();
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let j = sample::bios_mbr().replace(
            r#""zfs": {"pools_from_labels": [], "tools": null}"#,
            r#""zfs": {"pools_from_labels": [], "tools": {"imported_pools": [], "datasets": [{"name": "rpool/secret", "encryptionroot": "rpool/secret", "keyformat": "passphrase"}]}}"#,
        );
        assert_ne!(j, sample::bios_mbr());
        let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
        let mode = |p: &str, m: u32| {
            std::fs::set_permissions(t.p(p), std::fs::Permissions::from_mode(m)).unwrap();
        };
        let built = commands::build(&l, &opts(&[]), &Mapping::default());
        let unsafe_keys = |content: &str| {
            t.file("/keys/secret", content);
            mode("/keys", 0o700);
            mode("/keys/secret", 0o600);
            let o = opts(&["--key-file", "rpool/secret=/keys/secret"]);
            json_problems(&l, &o, &s, &built)
                .iter()
                .filter_map(|p| p.str_field("check").map(str::to_string))
                .collect::<Vec<_>>()
        };
        assert_eq!(unsafe_keys("correct horse"), Vec::<String>::new());
        assert_eq!(unsafe_keys("correct horse\n"), ["newline"]);
    }
}
