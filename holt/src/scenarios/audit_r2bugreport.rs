// ---- audit 2026-12-14, round 2, area "r2bugreport": dump through load ----
//
// One test a finding.  r2bugreport-1 and -2: a system whose backup is its own
// tree only, with a second disk (sdk, ext4) mounted: a restore formats that
// disk and puts nothing back, so the plan must say so.  r2bugreport-5: an ext4
// behind an idle x-systemd.automount.

use super::audit_probe::{SECTORS, START, ext4, machine, mbr_disk, planned, uuid};
use super::kdelinux::{kdelinux_runner, kdelinux_tree};
use super::{arr, easyos, puppy, run, s, steamos, tinyhat, ubuntu_core, zimaos};
use crate::json::Value;
use crate::load::commands::{self, Built, Cmd};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{Parsed, Stage, parse_args};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// Where the data disk is mounted (mountinfo only: no fstab line).
const DATA_AT: &str = "/var/mnt/data";

/// A second disk, sdk: an MBR table and an ext4 on sdk1, mounted at AT.
pub(super) fn add_data_disk(t: &Tree, at: &str) {
    let img = mbr_disk(&ext4(0x33, "data"));
    t.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img)
        .file("/sys/block/sdk/device/model", "");
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        format!("{mi}90 1 8:161 / {at} rw,relatime shared:90 - ext4 /dev/sdk1 rw\n"),
    );
}

/// Whether dump V lists AT among what is backed up.
fn backed_up(v: &Value, at: &str) -> bool {
    arr(v, &["storage", "backup_sources"])
        .iter()
        .any(|x| s(x, &["path"]) == at)
}

/// load's plan for V: the system's disk SYSTEM onto vdb, sdk onto vdc.
pub(super) fn planned_on(v: &Value, system: &str) -> Built {
    for d in [system, "sdk"] {
        assert!(
            arr(v, &["storage", "disks"])
                .iter()
                .any(|x| s(x, &["name"]) == d),
            "no disk {d} in the dump"
        );
    }
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = parse_args(&["/run/x/l.json".to_string()]) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![(system.into(), "vdb".into()), ("sdk".into(), "vdc".into())],
            ..Mapping::default()
        },
    )
}

/// The plan's commands that make a filesystem on the data disk's target.
fn formats_data_disk(b: &Built) -> Vec<String> {
    b.stage(Stage::Format)
        .iter()
        .filter(|c| {
            c.argv.iter().any(|a| a.starts_with("mk")) && c.argv.iter().any(|a| a == "/dev/vdc1")
        })
        .map(Cmd::shell)
        .collect()
}

/// The plan's problems and notes that name the data disk (or AT) and say its
/// files are not in the backup, or that it is erased or left empty.
fn said(b: &Built, at: &str) -> Vec<String> {
    b.problems
        .iter()
        .chain(b.notes.iter())
        .map(|m| m.to_string())
        .filter(|m| m.contains("sdk") || m.contains(at))
        .filter(|m| {
            let m = m.to_lowercase();
            ["backup", "backed up", "erase", "empty"]
                .iter()
                .any(|w| m.contains(w))
        })
        .collect()
}

/// r2bugreport-1: KDE Linux, Tiny Hat, Puppy, `EasyOS` and `ZimaOS` back up
/// their own tree only.  A restore that makes a second disk's ext4 anew, with
/// nothing to put into it, is refused or says so (as `SteamOS`'s and GNOME
/// OS's plans do); a disk the plan leaves alone is fine too.
#[test]
fn r2bugreport_1_another_disk_is_not_erased_unsaid() {
    let kde = || {
        let t = kdelinux_tree(true);
        add_data_disk(&t, DATA_AT);
        ("KDE Linux", "nvme0n1", run(&t, true, kdelinux_runner()))
    };
    let th = || {
        let t = tinyhat::live_tree(&tinyhat::Th::default());
        add_data_disk(&t, DATA_AT);
        let v = run(&t, true, tinyhat::runner("/dev/vda2", "/dev/vda3"));
        ("Tiny Hat", "vda", v)
    };
    let pup = || {
        let t = puppy::live_tree(12, false);
        add_data_disk(&t, DATA_AT);
        ("Puppy", "vda", puppy::live_run(&t).0)
    };
    let easy = || {
        let t = easyos::live_tree(false, Some("0"));
        add_data_disk(&t, DATA_AT);
        ("EasyOS", "vda", easyos::live_run(&t).0)
    };
    let zima = || {
        let t = zimaos::live_tree(false);
        add_data_disk(&t, DATA_AT);
        ("ZimaOS", "vda", zimaos::live_run(&t).0)
    };
    let mut silent = Vec::new();
    for (name, system, v) in [kde(), th(), pup(), easy(), zima()] {
        let b = planned_on(&v, system);
        let format = formats_data_disk(&b);
        if !backed_up(&v, DATA_AT) && !format.is_empty() && said(&b, DATA_AT).is_empty() {
            silent.push(format!(
                "{name}: {DATA_AT} isn't in the backup, and the plan says nothing of it while it runs {}problems: {:?}\nnotes naming it: {:?}\ndump warnings naming it: {:?}",
                format.concat(),
                b.problems,
                b.notes
                    .iter()
                    .map(|n| n.to_string())
                    .filter(|n| n.contains("sdk") || n.contains(DATA_AT))
                    .collect::<Vec<_>>(),
                arr(&v, &["warnings"])
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|w| w.contains(DATA_AT))
                    .collect::<Vec<_>>(),
            ));
        }
    }
    assert!(silent.is_empty(), "\n{}", silent.join("\n"));
}

/// r2bugreport-2: Ubuntu Core backs up the gadget's four partitions only.  A
/// data disk mounted at /mnt/data is warned about by the dump (as the other
/// such systems' dumps do) and named by load's plan, which formats it.
#[test]
fn r2bugreport_2_ubuntu_core_says_another_disk_is_left_out() {
    const AT: &str = "/mnt/data";
    let t = ubuntu_core::snapcore_tree(false);
    add_data_disk(&t, AT);
    let v = ubuntu_core::snapcore_run(&ubuntu_core::snapcore_sys(&t, ""));
    let b = planned_on(&v, "vda");
    let format = formats_data_disk(&b);
    let warnings: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let mut silent = Vec::new();
    if !backed_up(&v, AT) {
        if !warnings
            .iter()
            .any(|w| (w.contains(AT) || w.contains("sdk")) && w.contains("back"))
        {
            silent.push("dump gives no warning that /mnt/data is not backed up");
        }
        if !format.is_empty() && said(&b, AT).is_empty() {
            silent.push("load's plan formats the data disk with no problem or note about it");
        }
    }
    assert!(
        silent.is_empty(),
        "{silent:#?}\ndump warnings: {warnings:?}\nplan: {}problems: {:?}\nnotes: {:?}",
        format.concat(),
        b.problems,
        b.notes,
    );
}

/// The A6 refusal (r2bugreport-1 and -2) is coded `disk_not_in_backup`, with
/// the disks `--leave-out-disk` takes, the system's disks and the system's
/// name beside its text, so that bko-rescue can offer to leave them out
/// (holt-json.md, "Plan problems").  And load takes the text's advice:
/// `--leave-out-disk` with the disks it names is no problem and leaves out
/// those alone (on `ZimaOS` load refused it until 2026-12-23).
#[test]
fn r2bugreport_a6_refusal_names_its_disks() {
    use crate::load::codes::ProblemCode;
    let kde = || {
        let t = kdelinux_tree(true);
        add_data_disk(&t, DATA_AT);
        ("KDE Linux", "nvme0n1", run(&t, true, kdelinux_runner()))
    };
    let th = || {
        let t = tinyhat::live_tree(&tinyhat::Th::default());
        add_data_disk(&t, DATA_AT);
        let v = run(&t, true, tinyhat::runner("/dev/vda2", "/dev/vda3"));
        ("Tiny Hat", "vda", v)
    };
    let pup = || {
        let t = puppy::live_tree(12, false);
        add_data_disk(&t, DATA_AT);
        ("Puppy", "vda", puppy::live_run(&t).0)
    };
    let easy = || {
        let t = easyos::live_tree(false, Some("0"));
        add_data_disk(&t, DATA_AT);
        ("EasyOS", "vda", easyos::live_run(&t).0)
    };
    let core = || {
        let t = ubuntu_core::snapcore_tree(false);
        add_data_disk(&t, "/mnt/data");
        let v = ubuntu_core::snapcore_run(&ubuntu_core::snapcore_sys(&t, ""));
        ("Ubuntu Core", "vda", v)
    };
    let zima = || {
        let t = zimaos::live_tree(false);
        add_data_disk(&t, DATA_AT);
        ("ZimaOS", "vda", zimaos::live_run(&t).0)
    };
    // Its own check (load/steamos.rs), the same problem.
    let steam = || {
        let st = steamos::Steam::default();
        let t = steamos::steamos_tree(st);
        add_data_disk(&t, DATA_AT);
        ("SteamOS", "vda", run(&t, true, steamos::steamos_runner(st)))
    };
    for (name, system, v) in [kde(), th(), pup(), easy(), core(), zima(), steam()] {
        let b = planned_on(&v, system);
        let coded: Vec<_> = b
            .coded_problems()
            .0
            .into_iter()
            .filter(|p| p.code == ProblemCode::DiskNotInBackup)
            .collect();
        assert!(
            coded.len() == 1
                && coded[0].text.starts_with(&format!("{name}: the dump has sdk ("))
                && coded[0]
                    .text
                    .contains("give load --leave-out-disk sdk; or dump again with --only-disk ")
                && coded[0].field("disks") == Some(&Value::Arr(vec!["sdk".into()]))
                && coded[0].field("system") == Some(&Value::Arr(vec![system.into()]))
                && coded[0].str_field("os") == Some(name)
                && coded[0].field("images") == Some(&Value::Arr(vec![])),
            "{name}: {coded:?}\nall: {:?}",
            b.coded_problems().0
        );
        // The dump says it before any restore, with the option (SteamOS's in
        // steamos.rs, in its own words).
        let says = match name {
            "SteamOS" => "SteamOS: disk sdk isn't the system's, so its files are not in the backup",
            _ => "nothing of the backup's tree is on sdk (",
        };
        let marks: Vec<_> = arr(&v, &["restore_refused"])
            .iter()
            .filter(|x| s(x, &["text"]).contains(says))
            .map(|x| s(x, &["accept"]).to_string())
            .collect();
        assert_eq!(marks, ["--leave-out-disk"], "{name}");
        // The JSON a plan document carries.
        let j = coded[0].to_json();
        assert_eq!(j.get("code").and_then(Value::as_str), Some("disk_not_in_backup"), "{name}");
        // The advice, taken: sdk is left out, and it alone.
        let l = Layout::from_json(v).unwrap();
        let left = l.leave_out_disks(&["sdk".to_string()]);
        assert!(left.problems.is_empty(), "{name}: {:?}", left.problems);
        assert!(left.layout.disk("sdk").is_none(), "{name}");
        assert_eq!(left.layout.disks.len(), l.disks.len() - 1, "{name}");
    }
}

/// r2bugreport-5: a data ext4 behind x-systemd.automount, idle at dump time,
/// shows in mountinfo as the autofs alone.  It is backed up, or the dump or
/// the plan says it isn't; load makes it from fstab's line.  The control (the
/// same ext4 mounted) is backed up.
#[test]
fn r2bugreport_5_an_idle_automount_is_not_left_out_unsaid() {
    const AT: &str = "/mnt/data";
    let fstab = format!(
        "UUID={} {AT} ext4 x-systemd.automount,x-systemd.idle-timeout=60 0 2\n",
        uuid(0x33)
    );
    let autofs = format!(
        "23 22 0:40 / {AT} rw,relatime shared:2 - autofs systemd-1 rw,fd=50,pgrp=1,timeout=60,minproto=5,maxproto=5,direct\n"
    );
    let ext = format!("24 23 8:161 / {AT} rw,relatime shared:3 - ext4 /dev/sdk1 rw\n");
    for idle in [false, true] {
        let mounts = if idle {
            autofs.clone()
        } else {
            format!("{autofs}{ext}")
        };
        let t = machine("audit-r2bugreport5", &fstab, &mounts);
        let img = mbr_disk(&ext4(0x33, "data"));
        t.disk("sdk", "8:160", &img, 512)
            .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
        let v = run(&t, true, FakeRunner::default());
        let b = planned(&v);
        if !idle {
            assert!(backed_up(&v, AT), "control: {AT} mounted is backed up");
            assert!(b.problems.is_empty(), "control: {:?}", b.problems);
            continue;
        }
        let warnings: Vec<&str> = arr(&v, &["warnings"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let warned = warnings
            .iter()
            .any(|w| w.contains(AT) || w.contains("sdk1"));
        let format: Vec<String> = b
            .stage(Stage::Format)
            .iter()
            .filter(|c| {
                c.argv.iter().any(|a| a.starts_with("mk"))
                    && c.argv.iter().any(|a| a == "/dev/sdr1")
            })
            .map(Cmd::shell)
            .collect();
        assert!(
            backed_up(&v, AT) || warned || !said(&b, AT).is_empty() || format.is_empty(),
            "{AT} (an idle automount) isn't backed up, and neither dump nor load says so, while load makes it anew.\nbackup_sources: {:?}\ndump warnings: {warnings:?}\nplan problems: {:?}\nnotes: {:?}\nformat:\n{}",
            arr(&v, &["storage", "backup_sources"])
                .iter()
                .map(|x| s(x, &["path"]))
                .collect::<Vec<_>>(),
            b.problems,
            b.notes,
            format.concat(),
        );
    }
}
