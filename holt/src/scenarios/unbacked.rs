// ---- what a restore makes anew with nothing of the backup in it ----
//
// load/unbacked.rs and the dump's warnings beside it (audit 2026-12-14
// r2stacks-3, r2bugreport-1, -2 and -5): what the audit's own tests there
// leave unheld.  The noauto line, the controls (a mounted filesystem, an
// automount of a share or of a disk not here, Ubuntu Core with no other
// disk) and --leave-out-disk on an own-tree system other than SteamOS.

use super::audit_probe::{SECTORS, START, ext4, machine, mbr_disk, planned, uuid};
use super::audit_r2bugreport::{add_data_disk, planned_on};
use super::{arr, kdelinux_runner, kdelinux_tree, run, ubuntu_core};
use crate::json::Value;
use crate::load::codes::NoteCode;
use crate::load::commands::{self, Built};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{Parsed, parse_args};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// The dump's warnings that hold WHAT.
fn warned<'a>(v: &'a Value, what: &str) -> Vec<&'a str> {
    arr(v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|w| w.contains(what))
        .collect()
}

/// `machine` with a second disk sdk, an ext4 (UUID 33...) on sdk1.
fn with_sdk(name: &str, fstab: &str, mounts: &str) -> Tree {
    let t = machine(name, fstab, mounts);
    let img = mbr_disk(&ext4(0x33, "data"));
    t.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    t
}

/// An ext4 that fstab mounts `noauto`, unmounted when the dump was made:
/// the dump warns, naming the line, and the plan has a `not_restored` note
/// for it, not a problem (a restore of the rest is still wanted).  The
/// same line mounted is backed up, and nothing is said.
#[test]
fn an_unmounted_noauto_filesystem_is_said_and_a_mounted_one_is_not() {
    const AT: &str = "/mnt/data";
    let fstab = format!("UUID={} {AT} ext4 noauto 0 2\n", uuid(0x33));
    for mounted in [false, true] {
        let mounts = if mounted {
            format!("24 22 8:161 / {AT} rw,relatime shared:3 - ext4 /dev/sdk1 rw\n")
        } else {
            String::new()
        };
        let v = run(
            &with_sdk("unbacked-noauto", &fstab, &mounts),
            true,
            FakeRunner::default(),
        );
        let b = planned(&v);
        let w = warned(&v, "sdk1");
        let notes: Vec<_> = b
            .coded_notes()
            .iter()
            .filter(|n| n.code == NoteCode::NotRestored)
            .cloned()
            .collect();
        assert!(b.problems.is_empty(), "mounted {mounted}: {:?}", b.problems);
        if mounted {
            assert!(w.is_empty() && notes.is_empty(), "{w:?} {notes:?}");
            continue;
        }
        assert!(
            w.len() == 1 && w[0].contains("noauto") && w[0].contains(AT),
            "{:?}",
            arr(&v, &["warnings"])
        );
        assert_eq!(notes.len(), 1, "{:?}", b.notes);
        let n = &notes[0];
        let f = |k: &str| n.field(k).and_then(Value::as_str);
        assert_eq!(
            (f("device"), f("what"), f("mount")),
            (Some("sdk1"), Some("unmounted_fs"), Some(AT)),
            "{n:?}"
        );
        assert!(
            n.text.contains("WARNING") && n.text.contains("EMPTY") && n.text.contains("noauto"),
            "{}",
            n.text
        );
    }
}

/// fstab automounts that name no device here are never listed nor warned
/// about (a share; a disk not plugged in: listing would wait for systemd's
/// device timeout).  The one of a device here that listing didn't mount is
/// warned about once, by its spec and device, and gets load's note.
#[test]
fn only_an_automount_of_a_device_here_is_listed_and_warned_about() {
    let auto = |id: u32, at: &str| {
        format!(
            "{id} 22 0:{id} / {at} rw,relatime shared:{id} - autofs systemd-1 rw,fd=50,pgrp=1,timeout=60,minproto=5,maxproto=5,direct\n"
        )
    };
    let fstab = format!(
        "//nas.example.lan/share /mnt/nas cifs x-systemd.automount,credentials=/etc/nas 0 0\nUUID={} /mnt/gone ext4 x-systemd.automount,nofail 0 2\nUUID={} /mnt/data ext4 x-systemd.automount 0 2\n",
        uuid(0x44),
        uuid(0x33)
    );
    let mounts = format!(
        "{}{}{}",
        auto(41, "/mnt/nas"),
        auto(42, "/mnt/gone"),
        auto(43, "/mnt/data")
    );
    let v = run(
        &with_sdk("unbacked-auto", &fstab, &mounts),
        true,
        FakeRunner::default(),
    );
    for at in ["/mnt/nas", "/mnt/gone"] {
        assert!(warned(&v, at).is_empty(), "{:?}", arr(&v, &["warnings"]));
    }
    let w = warned(&v, "sdk1");
    assert!(
        w.len() == 1
            && w[0].contains("/mnt/data")
            && w[0].contains(&format!("UUID={}", uuid(0x33))),
        "{:?}",
        arr(&v, &["warnings"])
    );
    let b = planned(&v);
    assert!(
        b.coded_notes()
            .iter()
            .any(|n| n.code == NoteCode::NotRestored
                && n.text.contains("sdk1")
                && n.text.contains("automount")),
        "{:?}",
        b.notes
    );
}

/// Ubuntu Core with no disk but its own: none of its other mounts (the
/// base and gadget snaps, the binds of its four partitions) is warned
/// about as left out of the tree.
#[test]
fn ubuntu_core_warns_of_no_mount_of_its_own_disk() {
    let t = ubuntu_core::snapcore_tree(false);
    let v = ubuntu_core::snapcore_run(&ubuntu_core::snapcore_sys(&t, ""));
    assert!(
        warned(&v, "not in the backup tree").is_empty(),
        "{:?}",
        arr(&v, &["warnings"])
    );
}

/// The plan of layout L with only nvme0n1 on vdb.
fn plan_system_only(l: &Layout) -> Built {
    let Ok(Parsed::Run(o)) = parse_args(&["/run/x/l.json".to_string()]) else {
        unreachable!()
    };
    commands::build(
        l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

/// KDE Linux with a data disk (its files not in the backup, which is the
/// system's own tree): the plan with it refuses, naming the flag, and its
/// ext4 gets a `not_in_tree` note.  `--leave-out-disk sdk` leaves it out,
/// and the plan then has no problem about it and no command on it.  The
/// system's disk can't be left out, and a layout whose backup is its
/// mounts leaves no disk out.
#[test]
fn leave_out_disk_on_kde_linux() {
    let t = kdelinux_tree(true);
    add_data_disk(&t, "/var/mnt/data");
    let v = run(&t, true, kdelinux_runner());
    let all = planned_on(&v, "nvme0n1");
    assert!(
        all.problems
            .iter()
            .any(|p| p.starts_with("KDE Linux: the dump has sdk (")
                && p.contains(
                    "give load --leave-out-disk sdk; or dump again with --only-disk nvme0n1"
                )),
        "{:?}",
        all.problems
    );
    assert!(
        all.coded_notes()
            .iter()
            .any(|n| n.code == NoteCode::NotRestored
                && n.field("device").and_then(Value::as_str) == Some("sdk1")
                && n.field("what").and_then(Value::as_str) == Some("not_in_tree")),
        "{:?}",
        all.notes
    );
    let l = Layout::from_json(v.clone()).unwrap();
    let left = l.leave_out_disks(&["sdk".to_string()]);
    assert!(left.problems.is_empty(), "{:?}", left.problems);
    assert_eq!(left.disks.len(), 1);
    assert!(left.layout.disk("sdk").is_none());
    let b = plan_system_only(&left.layout);
    assert!(
        !b.problems.iter().any(|p| p.contains("sdk")),
        "{:?}",
        b.problems
    );
    assert!(
        !b.stages.iter().flat_map(|(_, c)| c).any(|c| c
            .argv
            .iter()
            .any(|a| a.contains("sdk") || a.contains("vdc"))),
        "a command names the disk left out"
    );
    let sys = l.leave_out_disks(&["nvme0n1".to_string()]);
    assert!(
        sys.problems
            .iter()
            .any(|p| p.starts_with("--leave-out-disk nvme0n1: it holds KDE Linux's backup tree")),
        "{:?}",
        sys.problems
    );
    let plain = Layout::from_json(planned_dump()).unwrap();
    let x = plain.leave_out_disks(&["sdk".to_string()]);
    assert!(
        x.problems
            .iter()
            .any(|p| p.contains("only SteamOS's backup")),
        "{:?}",
        x.problems
    );
}

/// A Debian dump with sdk1 mounted at /mnt/data.
fn planned_dump() -> Value {
    run(
        &with_sdk(
            "unbacked-plain",
            "",
            "24 22 8:161 / /mnt/data rw,relatime shared:3 - ext4 /dev/sdk1 rw\n",
        ),
        true,
        FakeRunner::default(),
    )
}
