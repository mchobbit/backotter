//! Tests of commands/btrfsplan.rs.

use super::{
    BTRFS_UUID, SrcMount, add_fstab, bios_mbr_unlisted, btrfs_line, btrfs_top_dir, built_from,
    changed, json, set, subvolume, text, with_subvolumes,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::btrfsplan::{NotMade, nobara_updater_snapshot, timeshift_snapshot};
use crate::load::commands::{Built, Cmd};
use crate::load::shared::Mount;

const FROM_REPO: [&str; 4] = ["--repo", "/srv/repo", "--password-file", "/run/pw"];

/// ON, each a mount point and its subvolume.
fn mounts(on: &[(&str, &str)]) -> Vec<Mount> {
    let mount = |(target, subvol): &(&str, &str)| Mount {
        target: (*target).into(),
        subvol: (*subvol).into(),
    };
    on.iter().map(mount).collect()
}

fn format_text(b: &Built) -> String {
    text(b.stage(Stage::Format))
}

/// The command that makes the subvolume PATH.
fn makes(path: &str) -> String {
    format!("btrfs subvolume create {}/{path}\n", btrfs_top_dir())
}

/// Asserts that FORMAT burns IDS, and no other: those of subvolumes that
/// aren't made, so that the ones after them keep theirs.
#[track_caller]
fn assert_burnt(format: &str, ids: std::ops::RangeInclusive<u64>) {
    let burnt = makes(".bko-holt-placeholder-");
    let burnt = format.matches(burnt.trim_end()).count();
    assert_eq!(burnt, ids.clone().count(), "{format}");
    for id in ids {
        assert_has!(format, makes(&format!(".bko-holt-placeholder-{id}")));
    }
}

/// V with quotas on: the root's qgroup 0/256 and OTHER's in 1/0.
fn with_quotas(v: &Value, other: &str) -> Value {
    let qgroups = format!(
        r#"[{{"qgroupid": "0/256", "parents": ["1/0"]}}, {{"qgroupid": "{other}", "parents": ["1/0"], "max_referenced": 1000}}, {{"qgroupid": "1/0", "parents": []}}]"#
    );
    let quotas = [
        ("storage.btrfs.0.quota_enabled", "true"),
        ("storage.btrfs.0.qgroups", &qgroups),
    ];
    changed(v, &quotas)
}

/// The steps of STAGE that run btrfs's qgroup and quota commands, as
/// `btrfs ...`, whatever script runs them.
fn quota_steps(b: &Built, stage: Stage) -> Vec<String> {
    let of = |c: &Cmd| {
        let from = c.argv.iter().position(|w| w == "btrfs")?;
        let words = c.argv[from..].join(" ");
        (words.starts_with("btrfs quota ") || words.starts_with("btrfs qgroup ")).then_some(words)
    };
    b.stage(stage).iter().filter_map(of).collect()
}

/// `with_quotas` of a root and a /home, which has both limits, and 1/0 one.
fn with_limits() -> Value {
    let subvolumes = [(256, "@rootfs"), (258, "@home")].map(|(id, p)| subvolume(id, p, 0, false));
    let mut v = with_quotas(&with_subvolumes(&subvolumes), "0/258");
    set(&mut v, "storage.btrfs.0.qgroups.1.max_exclusive", 500u64);
    set(&mut v, "storage.btrfs.0.qgroups.2.max_referenced", 9000u64);
    v
}

/// At the end of the boot stage, as files that share blocks on the source are
/// written in full: on, then the higher groups, each group's place in them, the
/// counting, and the limits.
#[test]
fn quotas_come_back_with_their_groups_and_limits() {
    let v = with_limits();
    let top = btrfs_top_dir();
    for args in [&[][..], &FROM_REPO] {
        let b = built_from(&v, args);
        for stage in [Stage::Format, Stage::Mount, Stage::Restore] {
            assert_eq!(quota_steps(&b, stage), [""; 0], "{stage:?}");
        }
        assert_eq!(
            quota_steps(&b, Stage::Boot),
            [
                format!("btrfs quota enable {top}"),
                format!("btrfs quota rescan -w {top}"),
                format!("btrfs qgroup create 1/0 {top}"),
                format!("btrfs qgroup assign --no-rescan 0/256 1/0 {top}"),
                format!("btrfs qgroup assign --no-rescan 0/258 1/0 {top}"),
                format!("btrfs quota rescan -w {top}"),
                format!("btrfs qgroup limit 1000 0/258 {top}"),
                format!("btrfs qgroup limit -e 500 0/258 {top}"),
                format!("btrfs qgroup limit 9000 1/0 {top}"),
            ]
        );
        // With the top level mounted for them, and nothing after them.
        let boot = text(b.stage(Stage::Boot));
        let (before, after) = boot.split_once("btrfs quota enable").unwrap();
        assert!(
            before.ends_with(&format!(
                "mount -t btrfs -o subvolid=5,noatime /dev/vdb3 {top}\n"
            )),
            "{before}"
        );
        assert!(after.ends_with(&format!("\numount {top}\n")), "{after}");
    }
}

/// A group whose subvolume was gone has a limit and a place that btrfs wouldn't
/// take: left out, and said.
#[test]
fn a_group_of_a_subvolume_that_is_gone_is_left_out() {
    let mut v = with_limits();
    set(&mut v, "storage.btrfs.0.qgroups.1.qgroupid", "0/300");
    let b = built_from(&v, &FROM_REPO);
    let boot = quota_steps(&b, Stage::Boot).join("\n");
    assert!(
        !boot.contains("0/300") && boot.contains("limit 9000 1/0"),
        "{boot}"
    );
    let said = |n: &String| n.contains("subvolumes that were gone aren't made: 0/300");
    assert!(b.notes.iter().any(said), "{:?}", b.notes);
}

/// Simple quotas count only what is written while they are on: the groups and
/// their members are made in the format stage, the limits set by the boot stage.
#[test]
fn limits_of_simple_quotas_wait_for_the_files() {
    let mut v = with_limits();
    set(
        &mut v,
        "storage.btrfs.0.features",
        json(r#"["simple_quota"]"#),
    );
    let top = btrfs_top_dir();
    let b = built_from(&v, &FROM_REPO);
    assert_eq!(
        quota_steps(&b, Stage::Format),
        [
            format!("btrfs qgroup create 1/0 {top}"),
            format!("btrfs qgroup assign --no-rescan 0/256 1/0 {top}"),
            format!("btrfs qgroup assign --no-rescan 0/258 1/0 {top}"),
        ]
    );
    assert_eq!(
        quota_steps(&b, Stage::Boot),
        [
            format!("btrfs qgroup limit 1000 0/258 {top}"),
            format!("btrfs qgroup limit -e 500 0/258 {top}"),
            format!("btrfs qgroup limit 9000 1/0 {top}"),
        ]
    );
}

/// The restore and the boot stage run again: the limits that an earlier boot
/// stage set are off before anything is written.
#[test]
fn a_stage_run_again_takes_the_limits_off_first() {
    let off = |b: &Built, stage| {
        let steps = b.stage(stage).iter();
        let mut off = steps
            .enumerate()
            .filter(|(_, c)| c.shell().contains("limit none"));
        let first = off.next().map(|(i, _)| i);
        assert_eq!(off.count(), 0);
        first
    };
    let b = built_from(&with_limits(), &FROM_REPO);
    let main = b.stage(Stage::Restore).iter().position(|c| c.archiver);
    assert!(off(&b, Stage::Restore).unwrap() < main.unwrap());
    let atimes = b
        .stage(Stage::Boot)
        .iter()
        .position(|c| c.shell().contains("atimes"));
    assert!(off(&b, Stage::Boot).unwrap() < atimes.unwrap());
    // Without limits there is nothing to take off.
    let mut v = with_limits();
    set(
        &mut v,
        "storage.btrfs.0.qgroups",
        json(r#"[{"qgroupid": "0/256", "parents": []}]"#),
    );
    let b = built_from(&v, &FROM_REPO);
    assert_eq!(
        [off(&b, Stage::Restore), off(&b, Stage::Boot)],
        [None, None]
    );
}

/// Runs the step C with a btrfs that lists 0/258 with USED and ALONE bytes, and
/// its limits as MAX has them, and a limit of 0/260; returns its exit status, what it says and what it
/// ran.
#[cfg(target_os = "linux")]
fn run_with_btrfs(c: &Cmd, used: u64, alone: u64, max: &str) -> (Option<i32>, String, String) {
    let dir = std::env::temp_dir().join(format!("bko-holt-quota-steps-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log");
    let tool = |name: &str, text: String| {
        use std::os::unix::fs::PermissionsExt;
        let at = dir.join(name);
        std::fs::write(&at, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    for name in ["mount", "umount", "mkdir"] {
        tool(name, format!("echo {name} >>{}", log.display()));
    }
    tool(
        "btrfs",
        format!(
            r#"[ "$2" = show ] || {{ echo "$*" >>{}; exit 0; }}
echo "Qgroupid    Referenced    Exclusive Max referenced Max exclusive   Path"
echo "--------    ----------    --------- -------------- -------------   ----"
echo "0/5              16384        16384           none          none   <toplevel>"
echo "0/258 {used} {alone} {max} @home"
echo "0/260 1 1 777 none snapshot""#,
            log.display()
        ),
    );
    let path = format!("{}:/usr/bin:/bin", dir.display());
    let mut run = std::process::Command::new(&c.argv[0]);
    let out = run.args(&c.argv[1..]).env("PATH", path).output().unwrap();
    let ran = std::fs::read_to_string(&log).unwrap_or_default();
    std::fs::remove_dir_all(&dir).unwrap();
    let said = String::from_utf8(out.stderr).unwrap();
    (out.status.code(), said, ran)
}

/// A limit that the files take up is set all the same, and said.
#[test]
#[cfg(target_os = "linux")]
fn a_limit_that_is_passed_is_said() {
    let b = built_from(&with_limits(), &[]);
    let of = |words: &str| {
        let mut boot = b.stage(Stage::Boot).iter();
        boot.find(|c| c.shell().contains(words)).unwrap()
    };
    for (words, used, alone, said) in [
        ("limit 1000 0/258", 999, 999, false),
        ("limit 1000 0/258", 1000, 0, true),
        ("limit -e 500 0/258", 9999, 499, false),
        ("limit -e 500 0/258", 9999, 501, true),
    ] {
        let c = of(words);
        assert!(c.warns);
        let (status, err, ran) = run_with_btrfs(c, used, alone, "1000 500");
        assert_eq!(status, Some(0), "{err}");
        assert_eq!(ran, format!("qgroup {words} {}\n", btrfs_top_dir()));
        let warns = err.contains("warning: btrfs ") && err.contains(": @home (qgroup 0/258): ");
        assert_eq!(warns, said, "{words} {used} {alone}: {err}");
        let kind = if words.contains("-e") { "-e " } else { "" };
        let bigger = format!(": btrfs qgroup limit {kind}SIZE 0/258 MOUNTPOINT\n");
        assert_eq!(err.ends_with(&bigger), said, "{err}");
    }
    // The boot stage leaves the limit that isn't one of its own.
    let off = of("limit none");
    let b = built_from(&with_limits(), &FROM_REPO);
    let mut restore = b.stage(Stage::Restore).iter();
    let all_off = restore.find(|c| c.shell().contains("limit none")).unwrap();
    let other = "qgroup limit none 0/260 TOP\n";
    for (off, max, its) in [
        (off, "none none", String::new()),
        (off, "1000 none", "qgroup limit none 0/258 TOP\n".into()),
        (off, "none 500", "qgroup limit -e none 0/258 TOP\n".into()),
        (all_off, "none none", other.into()),
        (
            all_off,
            "1000 none",
            format!("qgroup limit none 0/258 TOP\n{other}"),
        ),
    ] {
        let (status, err, ran) = run_with_btrfs(off, 1, 1, max);
        assert_eq!((status, err.as_str()), (Some(0), ""));
        let its = its.replace("TOP", &btrfs_top_dir());
        assert_eq!(ran, format!("mkdir\nmount\n{its}umount\n"), "{max}");
    }
}

const DEFAULT_SUBVOLUME: &str = "storage.btrfs.0.default_subvolume.id";

// Timeshift's snapshots (Decision 3 of docs/design/biglinux.md).

#[test]
fn timeshift_snapshots_are_told_apart() {
    // autorewritten
    let ms = mounts(&[("/", "@"), ("/home", "@home")]);
    for (path, name) in [
        (
            "timeshift-btrfs/snapshots/2026-11-14_10-00-01/@",
            Some("2026-11-14_10-00-01"),
        ),
        (
            "timeshift-btrfs/snapshots/2026-11-14_10-00-01/@home",
            Some("2026-11-14_10-00-01"),
        ),
        ("timeshift-btrfs/snapshots/X/home", None),
        ("timeshift-btrfs/snapshots/X/@/var", None),
        ("timeshift-btrfs/snapshots//@", None),
        ("timeshift-btrfs/X/@", None),
        ("@/timeshift-btrfs/snapshots/X/@", None),
        ("@snapshots/1/snapshot", None),
    ] {
        assert_eq!(timeshift_snapshot(path, &ms, &[]), name, "{path}");
    }
}

/// Mounted, or in the backup through a mount of the top level: not left out.
#[test]
fn a_timeshift_snapshot_that_a_mount_shows_isnt_one() {
    let path = "timeshift-btrfs/snapshots/X/@";
    for shown in [("/mnt/old", path), ("/mnt/top", "")] {
        let ms = mounts(&[("/", "@"), shown]);
        assert_eq!(timeshift_snapshot(path, &ms, &[]), None, "{shown:?}");
    }
}

/// `BigLinux`'s btrfs with two Timeshift snapshots of / (one read-only,
/// with a qgroup), Arch's @snapshots unmounted, another Timeshift-looking
/// subvolume mounted at /mnt/old, and @var made after them all.
fn with_timeshift() -> Value {
    // autorewritten
    let mut v = with_subvolumes(&[
        subvolume(256, "@rootfs", 0, false),
        subvolume(257, "@snapshots", 0, false),
        subvolume(
            258,
            "timeshift-btrfs/snapshots/2026-11-14_10-00-01/@rootfs",
            256,
            true,
        ),
        subvolume(
            260,
            "timeshift-btrfs/snapshots/2026-11-15_10-00-01/@rootfs",
            256,
            false,
        ),
        subvolume(
            261,
            "timeshift-btrfs/snapshots/2026-11-01_00-00-01/@",
            0,
            false,
        ),
        subvolume(262, "@var", 0, false),
    ]);
    let old = "subvol=timeshift-btrfs/snapshots/2026-11-01_00-00-01/@";
    add_fstab(
        &mut v,
        [
            btrfs_line("/var", "subvol=@var"),
            btrfs_line("/mnt/old", old),
        ],
    );
    with_quotas(&v, "0/258")
}

/// Neither their subvolumes nor their NAME directories, nor their qgroups,
/// IDs or read-only flags.  An unmounted subvolume that isn't one, and a
/// mounted one under timeshift-btrfs, are made as before.
#[test]
fn timeshift_snapshots_are_not_made() {
    // autorewritten
    let b = built_from(&with_timeshift(), &FROM_REPO);
    assert_empty!(b.problems);
    let (format, top) = (format_text(&b), btrfs_top_dir());
    let mounted = "timeshift-btrfs/snapshots/2026-11-01_00-00-01";
    for path in ["@rootfs", "@snapshots", &format!("{mounted}/@"), "@var"] {
        assert_has!(format, makes(path));
    }
    assert_has!(format, format!("mkdir -p {top}/{mounted}\n"));
    for never in ["2026-11-14", "2026-11-15", "subvolume snapshot", "0/258"] {
        assert_lacks!(format, never);
    }
    assert_burnt(&format, 258..=260);
    let restore = text(b.stage(Stage::Restore));
    assert_lacks!(restore, "--exact");
    assert_lacks!(restore, "timeshift");
    let boot = text(b.stage(Stage::Boot));
    assert_lacks!(boot, "timeshift");
    assert_lacks!(boot, "ro true");
    assert_has!(
        boot,
        format!("btrfs qgroup assign --no-rescan 0/256 1/0 {top}\n")
    );
    assert_lacks!(boot, "0/258");
}

#[test]
fn one_note_names_the_timeshift_snapshots() {
    // autorewritten
    let b = built_from(&with_timeshift(), &FROM_REPO);
    assert_has!(
        b.notes,
        "btrfs b7b7b7b7-0000-4000-8000-000000000003: 2 Timeshift snapshots (2026-11-14_10-00-01, 2026-11-15_10-00-01) are not in the backup; not made"
    );
    let notes = b.notes.iter().filter(|n| n.contains("Timeshift"));
    assert_eq!(notes.count(), 1, "{:?}", b.notes);
    assert_lacks!(b.notes, "snapshot of a subvolume that's gone");
    // Arch's @snapshots, mounted nowhere, is made empty, and the plan says so.
    assert_has!(
        b.notes,
        "btrfs b7b7b7b7-0000-4000-8000-000000000003: 1 subvolume is made empty, the backup having none of its files (mounted nowhere, and no mount of the backup's shows it): @snapshots"
    );
}

#[test]
fn a_timeshift_snapshot_as_the_default_subvolume_is_a_problem() {
    let v = changed(&with_timeshift(), &[(DEFAULT_SUBVOLUME, "258")]);
    assert_eq!(
        built_from(&v, &[]).problems,
        [
            "btrfs b7b7b7b7-0000-4000-8000-000000000003: the default subvolume (ID 258) is a Timeshift snapshot, which isn't in the backup"
        ]
    );
}

// nobara-updater's recovery snapshots (docs/design/nobara.md, gap (a)).

const JOB1: &str = "0123456789abcdef0123456789abcdef";
const JOB2: &str = "fedcba9876543210fedcba9876543210";

#[test]
fn nobara_updater_snapshots_are_told_apart() {
    // autorewritten
    let ms = mounts(&[("/", "@"), ("/home", "@home")]);
    for name in ["saved", "root", "displaced"] {
        let path = format!(".nobara-updater/{JOB1}/{name}");
        let job = nobara_updater_snapshot(&path, &ms, &[]);
        assert_eq!(job, Some(JOB1), "{path}");
        let not_made = NotMade::of(&path, &ms, &[]);
        assert_eq!(not_made, Some((NotMade::NobaraUpdater, JOB1)), "{path}");
    }
    for path in [
        ".nobara-updater/1/root",
        ".nobara-updater/0123456789ABCDEF0123456789ABCDEF/root",
        ".nobara-updater/0123456789abcdef0123456789abcdef0/root",
        ".nobara-updater/0123456789abcdef0123456789abcdef/other",
        ".nobara-updater/0123456789abcdef0123456789abcdef/root/var",
        ".nobara-updater/0123456789abcdef0123456789abcdef",
        "@/.nobara-updater/0123456789abcdef0123456789abcdef/root",
        "nobara-updater/0123456789abcdef0123456789abcdef/root",
    ] {
        assert_eq!(nobara_updater_snapshot(path, &ms, &[]), None, "{path}");
    }
    let timeshift = NotMade::of("timeshift-btrfs/snapshots/X/@", &ms, &[]);
    assert_eq!(timeshift, Some((NotMade::Timeshift, "X")));
}

/// The recovery boot's / (`update_recovery.py`'s rootflags=subvol=), or in the
/// backup through a mount of the top level: not left out.
#[test]
fn a_nobara_updater_snapshot_that_a_mount_shows_isnt_one() {
    let path = format!(".nobara-updater/{JOB1}/root");
    for ms in [&[("/", &*path)][..], &[("/", "@"), ("/mnt/top", "")]] {
        let job = nobara_updater_snapshot(&path, &mounts(ms), &[]);
        assert_eq!(job, None, "{ms:?}");
    }
}

/// Nobara 44's btrfs after two updates with nobara-updater's recovery: each
/// job's `saved` (read-only, a snapshot of /, with a qgroup) and `root` (a
/// snapshot of `saved`) under `.nobara-updater/JOB/`, mounted nowhere; a
/// subvolume under `.nobara-updater` that isn't a job's; @var made after them
/// all.
fn with_nobara_updater() -> Value {
    // autorewritten
    let job = |job: &str, name: &str| format!(".nobara-updater/{job}/{name}");
    let mut v = with_subvolumes(&[
        subvolume(256, "@rootfs", 0, false),
        subvolume(258, &job(JOB1, "saved"), 256, true),
        subvolume(259, &job(JOB1, "root"), 258, false),
        subvolume(260, &job(JOB2, "saved"), 256, true),
        subvolume(261, &job(JOB2, "root"), 260, false),
        subvolume(262, ".nobara-updater/manual/root", 256, false),
        subvolume(263, "@var", 0, false),
    ]);
    add_fstab(&mut v, [btrfs_line("/var", "subvol=@var")]);
    with_quotas(&v, "0/258")
}

/// As Timeshift's, neither the jobs' subvolumes nor their directories are
/// made, nor their qgroups, IDs or read-only flags.  Another subvolume under
/// `.nobara-updater`, mounted nowhere, is made empty as before.
#[test]
fn nobara_updater_snapshots_are_not_made() {
    // autorewritten
    let b = built_from(&with_nobara_updater(), &FROM_REPO);
    assert_empty!(b.problems);
    let (format, top) = (format_text(&b), btrfs_top_dir());
    assert_has!(format, makes("@rootfs"));
    assert_has!(format, makes("@var"));
    assert_has!(
        format,
        format!("btrfs subvolume snapshot {top}/@rootfs {top}/.nobara-updater/manual/root\n")
    );
    // (The source had no 257 either.)
    assert_burnt(&format, 257..=261);
    assert_lacks!(format, "0/258");
    let restore = text(b.stage(Stage::Restore));
    let boot = text(b.stage(Stage::Boot));
    for job in [JOB1, JOB2] {
        assert_lacks!(format, job);
        assert_lacks!(restore, job);
        assert_lacks!(boot, job);
    }
    assert_lacks!(restore, "--exact");
    assert_lacks!(boot, "ro true");
    assert_has!(
        boot,
        format!("btrfs qgroup assign --no-rescan 0/256 1/0 {top}\n")
    );
    assert_lacks!(boot, "0/258");
}

/// Their recovery entries, restored with /boot, boot nothing now.
#[test]
fn one_note_names_the_nobara_updater_jobs() {
    // autorewritten
    let notes = built_from(&with_nobara_updater(), &FROM_REPO).notes;
    assert_has!(
        notes,
        format!(
            "btrfs {BTRFS_UUID}: 2 nobara-updater recovery jobs ({JOB1}, {JOB2}): their snapshots are not in the backup; not made"
        )
    );
    let jobs = notes.iter().filter(|n| n.contains("recovery job"));
    assert_eq!(jobs.count(), 1, "{notes:?}");
    assert_has!(
        notes,
        format!(
            "btrfs {BTRFS_UUID}: nobara-updater's recovery entries (/boot/loader/entries/nobara-recovery-{JOB1}.conf and /boot/nobara-updater/{JOB1}/; /boot/loader/entries/nobara-recovery-{JOB2}.conf and /boot/nobara-updater/{JOB2}/), restored with /boot, boot nothing: their root (.nobara-updater/JOB/root) isn't made, and nobara-updater, with no .nobara-updater to look in, won't remove them; delete them, and unset nobara_fallback in /boot/grub2/grubenv if it is set"
        )
    );
    assert_has!(
        notes,
        format!(
            "btrfs {BTRFS_UUID}: 1 subvolume is made empty, the backup having none of its files (mounted nowhere, and no mount of the backup's shows it): .nobara-updater/manual/root"
        )
    );
    for never in [
        "recovery root",
        "snapshot of a subvolume that's gone",
        "which isn't made",
    ] {
        assert_lacks!(notes, never);
    }
}

#[test]
fn the_note_of_one_nobara_updater_job_is_in_the_singular() {
    let one_job = with_nobara_updater().compact();
    let one_job = one_job.replace(&format!("{JOB2}/"), "manual2/");
    assert_one_is!(
        built_from(&one_job, &[]).notes,
        format!(
            "btrfs {BTRFS_UUID}: 1 nobara-updater recovery job ({JOB1}): its snapshots are not in the backup; not made"
        )
    );
}

#[test]
fn a_nobara_updater_snapshot_as_the_default_subvolume_is_a_problem() {
    let v = changed(&with_nobara_updater(), &[(DEFAULT_SUBVOLUME, "259")]);
    assert_eq!(
        built_from(&v, &[]).problems,
        [format!(
            "btrfs {BTRFS_UUID}: the default subvolume (ID 259) is a Nobara updater snapshot, which isn't in the backup"
        )]
    );
}

/// Booted into job 1's recovery root.
fn booted_into_recovery() -> Built {
    let mut v = with_nobara_updater();
    let root = format!("defaults,subvol=/.nobara-updater/{JOB1}/root");
    set(&mut v, "storage.fstab.0.options", root);
    built_from(&v, &[])
}

/// That one is /: made, as a plain subvolume, as its `saved` isn't.
#[test]
fn a_booted_nobara_recovery_root_is_made() {
    // autorewritten
    let b = booted_into_recovery();
    assert_empty!(b.problems);
    let format = format_text(&b);
    assert_has!(
        format,
        format!("mkdir -p {}/.nobara-updater/{JOB1}\n", btrfs_top_dir())
    );
    assert_has!(format, makes(&format!(".nobara-updater/{JOB1}/root")));
    assert_lacks!(format, format!("{JOB1}/saved"));
    assert_lacks!(format, JOB2);
}

/// The booted job's entry boots the restored root; job 2's, nothing.
/// @rootfs, mounted nowhere now, is made empty.
#[test]
fn a_booted_nobara_recovery_roots_notes() {
    // autorewritten
    let notes = booted_into_recovery().notes;
    for want in [
        format!(
            ".nobara-updater/{JOB1}/root was a snapshot of .nobara-updater/{JOB1}/saved, which isn't made (not in the backup); it's made as a plain subvolume"
        ),
        format!(
            "2 nobara-updater recovery jobs ({JOB1}, {JOB2}): their snapshots are not in the backup; not made"
        ),
        "2 subvolumes are made empty, the backup having none of their files (mounted nowhere, and no mount of the backup's shows them): @rootfs, .nobara-updater/manual/root".into(),
        format!(
            "the source ran from nobara-updater's recovery root .nobara-updater/{JOB1}/root (at /), restored there: its entry nobara-recovery-{JOB1} boots it; an entry whose root is one made empty (@rootfs, .nobara-updater/manual/root) boots an empty root"
        ),
        format!(
            "nobara-updater's recovery entry (/boot/loader/entries/nobara-recovery-{JOB2}.conf and /boot/nobara-updater/{JOB2}/), restored with /boot, boots nothing: its root"
        ),
    ] {
        assert_has!(notes, format!("btrfs {BTRFS_UUID}: {want}"));
    }
    assert_lacks!(notes, format!("nobara-recovery-{JOB1}.conf"));
}

/// After a rollback (`update_btrfs.py`'s `restore_root_layout`): the
/// recovered root took @rootfs's name (a new ID, a snapshot of the job's
/// `saved`), and the old @rootfs (ID 256) is the job's `displaced`, with
/// `saved` beside it.  Neither is made; @rootfs is made as a plain
/// subvolume (its origin `saved` isn't made), and the IDs below it,
/// 256 included, are burnt so that it keeps its own.
#[test]
fn nobara_updater_displaced_root_is_not_made() {
    // autorewritten
    let job = |name: &str| format!(".nobara-updater/{JOB1}/{name}");
    let v = with_subvolumes(&[
        subvolume(256, &job("displaced"), 0, false),
        subvolume(258, &job("saved"), 256, true),
        subvolume(259, "@rootfs", 258, false),
    ]);
    let b = built_from(&v, &[]);
    assert_empty!(b.problems);
    let format = format_text(&b);
    assert_burnt(&format, 256..=258);
    assert_has!(format, makes("@rootfs"));
    assert_lacks!(format, JOB1);
    assert_has!(
        b.notes,
        format!(
            "btrfs {BTRFS_UUID}: 1 nobara-updater recovery job ({JOB1}): its snapshots are not in the backup; not made"
        )
    );
    assert_has!(
        b.notes,
        format!(
            "btrfs {BTRFS_UUID}: @rootfs was a snapshot of .nobara-updater/{JOB1}/saved, which isn't made (not in the backup); it's made as a plain subvolume"
        )
    );
    assert_has!(b.notes, format!("nobara-recovery-{JOB1}.conf"));
    assert_lacks!(b.notes, "made empty");
}

// A btrfs subvolume on a noauto fstab line the source hadn't mounted is in the
// backup all the same when another mount shows it.

/// The top level of the sample's btrfs mounted at TARGET.
fn top_level_at(target: &str) -> SrcMount<'_> {
    // autorewritten
    SrcMount {
        target,
        device: "vda3",
        fstype: "btrfs",
        root: "/",
        options: "rw,relatime",
        super_options: "rw,space_cache=v2,subvolid=5,subvol=/",
        subvol: Some("/"),
    }
}

/// The sample with btrfs subvolumes @nasv (on a noauto fstab line at
/// /mnt/nasv, not mounted when the source was dumped), a read-only
/// snapshot of it at the top level and one nested in it.  The top level, if
/// it is mounted at `SHOWN_AT` by an fstab line, is a backup source.
fn noauto_subvolume(shown_at: Option<&str>) -> Built {
    // autorewritten
    let on: Vec<SrcMount<'_>> = shown_at.into_iter().map(top_level_at).collect();
    let mut v = changed(
        &bios_mbr_unlisted(&on),
        &[(
            "storage.btrfs.0.subvolumes",
            r#"[{"id": 256, "gen": 86, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "uuid": "e3af679a-2461-d144-86b0-1f6a6e42200f", "properties": {"compression": "zstd"}},
                {"id": 257, "gen": 85, "top_level": 5, "path": "<FS_TREE>/@nasv", "readonly": false, "uuid": "423e17ca-b86e-4147-8a7a-d8e7ec7f71aa"},
                {"id": 258, "gen": 84, "top_level": 5, "path": "<FS_TREE>/@nasv-snap1", "readonly": true, "uuid": "507271af-6a86-a841-a4f4-8dce97546ae7", "parent_uuid": "423e17ca-b86e-4147-8a7a-d8e7ec7f71aa"},
                {"id": 259, "gen": 85, "top_level": 257, "path": "<FS_TREE>/@nasv/.snaps/s1", "readonly": true, "uuid": "0bb5b7f7-2992-624f-b78e-c9cce9a2650d", "parent_uuid": "423e17ca-b86e-4147-8a7a-d8e7ec7f71aa"}]"#,
        )],
    );
    let shown = shown_at.map(|at| btrfs_line(at, "subvolid=5"));
    let nasv = btrfs_line("/mnt/nasv", "noauto,subvol=@nasv");
    add_fstab(&mut v, [nasv].into_iter().chain(shown));
    built_from(&v, &["--repo", "/r", "--password-file", "/k/pw"])
}

/// The one note of B that names /mnt/nasv.
#[track_caller]
fn note_of_nasv(b: &Built) -> &String {
    let notes: Vec<&String> = b.notes.iter().filter(|n| n.contains("/mnt/nasv")).collect();
    assert_eq!(notes.len(), 1, "{:?}", b.notes);
    notes[0]
}

/// The top level at `/mnt/btr_pool` holds @nasv at `/mnt/btr_pool/@nasv`.  It is
/// restored from there, not left out as an alias of a mount the restore
/// doesn't make (that dropped its only copy: 0 of 22 files on a VM).
/// /mnt/nasv isn't mounted (cmds2-7), and the note says where its files come
/// from.
#[test]
fn a_noauto_btrfs_subvolume_shown_by_the_top_level_is_restored_from_there() {
    // autorewritten
    let b = noauto_subvolume(Some("/mnt/btr_pool"));
    let mount = text(b.stage(Stage::Mount));
    assert_has!(mount, " /dev/vdb3 /mnt/bko-target/mnt/btr_pool\n");
    assert_lacks!(mount, "/mnt/nasv");
    let restore = text(b.stage(Stage::Restore));
    assert_lacks!(restore, "!/mnt/btr_pool/@nasv");
    assert_lacks!(restore, "/mnt/nasv");
    let note = note_of_nasv(&b);
    assert_has!(note, "its files come back through /mnt/btr_pool/@nasv");
    assert_lacks!(note, "has none of its files");
}

/// With @nasv not mounted for the restore, nothing is made before them to
/// snapshot, and they come back as full copies, as any snapshot of an
/// unmounted subvolume does.
#[test]
fn a_noauto_btrfs_subvolumes_snapshots_come_back_as_full_copies() {
    // autorewritten
    let b = noauto_subvolume(Some("/mnt/btr_pool"));
    for path in ["@nasv-snap1", "@nasv/.snaps/s1"] {
        assert_has!(
            b.notes,
            format!(
                "{path}: nothing restored before it to make it from, so it is restored as a full copy"
            )
        );
    }
}

/// Not in the backup, made empty, and said so.  The general note names its
/// snapshots, not @nasv again.
#[test]
fn a_noauto_btrfs_subvolume_no_mount_shows_is_made_empty() {
    // autorewritten
    let b = noauto_subvolume(None);
    assert_lacks!(text(b.stage(Stage::Mount)), "/mnt/nasv");
    assert_has!(note_of_nasv(&b), "the backup has none of its files");
    let general = "made empty, the backup having none of their files (mounted nowhere, and no mount of the backup's shows them): @nasv-snap1, @nasv/.snaps/s1";
    assert!(
        b.notes.iter().any(|n| n.ends_with(general)),
        "{:?}",
        b.notes
    );
}

/// The btrfs top level mounted with no fstab line (at /mnt/top), by
/// subvolid=5 (load/unlisted.rs `unlisted_options`): the shared
/// snapshots' and aliases' plan knows the mount stage mounts it, so the
/// restore leaves out the root's subvolume seen again under it, as it does
/// when an fstab line mounts it there.
#[test]
fn an_unlisted_btrfs_mount_is_in_the_btrfs_plan() {
    // autorewritten
    let unlisted = json(&bios_mbr_unlisted(&[top_level_at("/mnt/top")]));
    let mut listed = unlisted.clone();
    add_fstab(&mut listed, [btrfs_line("/mnt/top", "subvol=/")]);
    let unlisted = built_from(&unlisted, &FROM_REPO);
    let listed = built_from(&listed, &FROM_REPO);
    assert_empty!(unlisted.problems);
    assert_empty!(listed.problems);
    assert_has!(
        text(unlisted.stage(Stage::Mount)),
        "\nmount -t btrfs -o subvolid=5 /dev/vdb3 /mnt/bko-target/mnt/top\n"
    );
    let left_out = text(listed.stage(Stage::Restore));
    assert_has!(left_out, "/mnt/top/@rootfs");
    assert_eq!(text(unlisted.stage(Stage::Restore)), left_out);
}
