// ---- what a restore makes anew with nothing of the backup in it ----
//
// load/unbacked.rs and the dump's warnings beside it (audit 2026-12-14
// r2stacks-3, r2bugreport-1, -2 and -5): what the audit's own tests there
// leave unheld.  The noauto line, the controls (a mounted filesystem, an
// automount of a share or of a disk not here, Ubuntu Core with no other
// disk) and --leave-out-disk on an own-tree system other than SteamOS.

use super::audit_probe::{SECTORS, START, ext4, machine, mbr_disk, planned, uuid};
use super::audit_r2bugreport::{add_data_disk, planned_on};
use super::cachyos::limine_fallback;
use super::kdelinux::{kdelinux_runner, kdelinux_tree};
use super::{MIB, arr, run, ubuntu_core};
use crate::json::Value;
use crate::load::codes::{NoteCode, Problem, ProblemCode};
use crate::load::commands::{self, Built};
use crate::load::layout::Layout;
use crate::load::target::{self, Mapping};
use crate::load::unbacked::dump_warning;
use crate::load::{Options, Parsed, parse_args};
use crate::sys::{FakeRunner, Sys};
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

/// load's `not_restored` notes for dump V, each "DEVICE MOUNT WHAT", in a
/// plan with no problem.
fn not_restored(v: &Value) -> Vec<String> {
    let b = planned(v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b.coded_notes()
        .iter()
        .filter(|n| n.code == NoteCode::NotRestored)
        .map(|n| {
            let f = |k: &str| n.field(k).and_then(Value::as_str).unwrap_or("-");
            format!("{} {} {}", f("device"), f("mount"), f("what"))
        })
        .collect()
}

/// The ESP as /boot, the kernels on it (`CachyOS`'s Limine), that fstab
/// mounts but this boot didn't: the dump says so as on Gentoo, once and
/// whatever type fstab's line has, and load's plan has its note.  Nothing
/// is said of one that is mounted, at /boot or elsewhere, that fstab
/// doesn't name (as on Proxmox), or whose place has no kernels.  fstab's
/// `/boot/` or `//boot` is /boot, and said so; in a dump made before QA 24,
/// which has it as fstab does, too.
#[test]
fn an_unmounted_esp_is_said_where_fstab_has_it_at_boot() {
    const SPEC: &str = "PARTUUID=1b5f04ed-e731-4ac6-933e-83ff25657722";
    const ROOT: &str = "UUID=10111213-1415-1617-1819-1a1b1c1d1e1f / ext4 defaults 0 1";
    for (line, at, said) in [
        ("/boot vfat umask=0077 0 2", None, true),
        ("/boot auto noauto,nofail 0 2", None, true),
        ("/boot/ vfat umask=0077 0 2", None, true),
        ("//boot vfat umask=0077 0 2", None, true),
        ("/boot vfat umask=0077 0 2", Some("/boot"), false),
        ("/boot/ vfat umask=0077 0 2", Some("/boot"), false),
        ("/boot vfat noauto 0 2", Some("/mnt/esp"), false),
        ("/efi auto noauto 0 2", None, false),
        ("", None, false),
    ] {
        let t = limine_fallback(true);
        let esp = if line.is_empty() { "#" } else { SPEC };
        t.file("/etc/fstab", format!("{ROOT}\n{esp} {line}\n"));
        let mut mounts = "26 1 254:2 / / rw shared:1 - ext4 /dev/vda2 rw\n".to_string();
        if let Some(at) = at {
            mounts += &format!("27 26 254:1 / {at} rw shared:2 - vfat /dev/vda1 rw,fmask=0077\n");
        }
        t.file("/proc/self/mountinfo", mounts);
        if at != Some("/boot") {
            std::fs::remove_dir_all(t.p("/boot")).unwrap();
            t.dir("/boot");
        }
        let v = run(&t, true, FakeRunner::default());
        let w: Vec<&str> = arr(&v, &["warnings"])
            .iter()
            .filter_map(Value::as_str)
            .filter(|w| w.contains("vfat") || w.contains("vda1"))
            .collect();
        let notes = not_restored(&v);
        if said {
            let text = format!(
                "fstab mounts a vfat /boot ({SPEC}), but nothing is mounted there: this dump has no ESP and a backup would have none of its files; mount /boot and dump again"
            );
            assert_eq!(w, [text], "{line}");
            assert_eq!(notes, ["vda1 /boot unmounted_fs"], "{line}");
            let old = v
                .compact()
                .replace(r#""file":"/boot""#, r#""file":"/boot/""#);
            let old = not_restored(&crate::json::parse(&old).unwrap());
            assert_eq!(old, ["vda1 /boot/ unmounted_fs"], "{line}");
        } else {
            assert!(w.is_empty(), "{line}, at {at:?}: {w:?}");
            assert!(notes.is_empty(), "{line}, at {at:?}: {notes:?}");
        }
    }
}

/// The same with something else mounted at /boot, so that this dump may have
/// another ESP: said as any other filesystem.
#[test]
fn an_unmounted_esp_is_said_where_another_is_mounted_at_boot() {
    let t = limine_fallback(true);
    let fstab = "UUID=10111213-1415-1617-1819-1a1b1c1d1e1f / ext4 defaults 0 1\nPARTUUID=1b5f04ed-e731-4ac6-933e-83ff25657722 /boot vfat umask=0077 0 2\n";
    t.file("/etc/fstab", fstab);
    let mounts =
        "26 1 254:2 / / rw shared:1 - ext4 /dev/vda2 rw\n27 26 0:50 / /boot rw - tmpfs tmpfs rw\n";
    t.file("/proc/self/mountinfo", mounts);
    let v = run(&t, true, FakeRunner::default());
    let w = warned(&v, "vda1");
    let what = "vda1 holds vfat";
    let how =
        " that nothing had mounted (fstab's line for /boot): no backup of files has what is on it";
    assert!(
        w.len() == 1 && w[0].starts_with(what) && w[0].contains(how),
        "{w:?}"
    );
}

/// Another system's ESP, on a disk of its own, that fstab has at /boot and
/// nothing had mounted, beside a system whose backup is its own tree: said
/// once, as any other filesystem there, and not that the dump has no ESP or
/// that mounting this one helps.
#[test]
fn another_systems_esp_at_boot_is_said_once_beside_an_own_tree() {
    let mut img = mbr_disk(&crate::probe::fat::sample::fat16(20_000, 7, "OLD"));
    img[446 + 4] = 0xef;
    for line in ["/boot vfat", "/boot/ auto"] {
        for kde in [true, false] {
            let t = if kde {
                kdelinux_tree(true)
            } else {
                ubuntu_core::snapcore_tree(false)
            };
            t.disk("sdk", "8:160", &img, 512)
                .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
            let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap_or_default();
            t.file(
                "/etc/fstab",
                format!("{fstab}/dev/sdk1 {line} noauto 0 2\n"),
            );
            let v = if kde {
                run(&t, true, kdelinux_runner())
            } else {
                ubuntu_core::snapcore_run(&ubuntu_core::snapcore_sys(&t, ""))
            };
            let w = warned(&v, "sdk1");
            let what = "sdk1 holds vfat \"OLD\" that nothing had mounted (fstab's line for /boot, noauto): no backup of files has what is on it";
            assert!(w.len() == 1 && w[0].starts_with(what), "{line}: {w:#?}");
        }
    }
}

/// An ext4 /boot in a partition of the ESP's type (parted's `boot` flag on
/// a GPT gives it that), unmounted when the dump was made: said as any
/// other filesystem, by the dump and by load.
#[test]
fn an_unmounted_ext4_boot_typed_as_an_esp_is_said() {
    for on in ["/boot", "/boot/"] {
        let fstab = format!("UUID={} {on} ext4 noauto 0 2\n", uuid(0x33));
        let t = machine("unbacked-ext4-esp", &fstab, "");
        let mut img = mbr_disk(&ext4(0x33, "boot"));
        img[446 + 4] = 0xef;
        t.disk("sdk", "8:160", &img, 512)
            .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
        let v = run(&t, true, FakeRunner::default());
        let w = warned(&v, "/boot");
        let what =
            "sdk1 holds ext4 \"boot\" that nothing had mounted (fstab's line for /boot, noauto): ";
        assert!(w.len() == 1 && w[0].starts_with(what), "{on}: {w:?}");
        assert_eq!(not_restored(&v), ["sdk1 /boot unmounted_fs"], "{on}");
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
    // The dump says it too, with the flag, and marks it as refused.
    let refused = arr(&v, &["restore_refused"]);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert_eq!(refused[0].get_str("accept"), Some("--leave-out-disk"));
    assert!(
        refused[0].get_str("text").is_some_and(|x| x
            .starts_with("KDE Linux: nothing of the backup's tree is on sdk (")
            && x.contains("refuses this layout unless given --leave-out-disk sdk;")
            && x.ends_with("--only-disk nvme0n1")),
        "{refused:?}"
    );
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
    assert_eq!(dump_warning(&left.layout.v), None);
    // Nor does a ZFS pool's label on it change that.
    let mut zfs = v.clone();
    let Some(Value::Arr(disks)) = zfs.at_mut(&["storage", "disks"]) else {
        unreachable!()
    };
    let sdk = disks
        .iter_mut()
        .find(|d| d.get_str("name") == Some("sdk"))
        .unwrap();
    let Some(Value::Arr(parts)) = sdk.get_mut("partitions") else {
        unreachable!()
    };
    parts[0].put(
        "content",
        crate::json::parse(r#"{"type":"zfs_member"}"#).unwrap(),
    );
    let (text, accept) = dump_warning(&zfs).unwrap();
    assert_eq!(accept, Some("--leave-out-disk"));
    let todo = "refuses this layout unless given --leave-out-disk sdk; or dump again";
    assert!(text.contains(todo), "{text}");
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

/// load's help and its refusal of --leave-out-disk on another system name
/// every system the option is for.
#[test]
fn leave_out_disk_names_every_system() {
    let own = "KDE Linux, Tiny Hat, Puppy, EasyOS, Ubuntu Core, ZimaOS)";
    let help: Vec<&str> = crate::load::USAGE.split_whitespace().collect();
    assert!(help.join(" ").contains(&format!("(SteamOS, {own}")));
    let l = Layout::from_json(planned_dump()).unwrap();
    let refusal = l.leave_out_disks(&["sdk".into()]).problems.concat();
    assert!(refusal.contains(own), "{refusal}");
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

// r2stacks-3 on a VM: warned was not enough.  The restore onto the
// source's own disks (`--erase`, bko-rescue's form) erased the only copy
// and exited 0.

/// `ext4(0x33, "data")` made at MKFS (its creation time), with FREE free
/// blocks of its 16384.
fn data_ext4(mkfs: u32, free: u32) -> Vec<u8> {
    let mut e = ext4(0x33, "data");
    e[1024 + 12..1024 + 16].copy_from_slice(&free.to_le_bytes());
    e[1024 + 264..1024 + 268].copy_from_slice(&mkfs.to_le_bytes());
    e
}

/// The rescue system: vdb holds the source's system disk as found, vdc
/// DATA (a disk image).
fn rescue_of(src: &Tree, name: &str, data: &[u8]) -> Tree {
    let t = Tree::new(name);
    let sda = std::fs::read(src.p("/dev/sda")).unwrap();
    t.disk("vdb", "253:16", &sda, 512)
        .partition("vdb", "vdb1", "253:17", 1, START, SECTORS, &sda);
    t.disk("vdc", "253:32", data, 512);
    if !data.iter().all(|&b| b == 0) {
        t.partition("vdc", "vdc1", "253:33", 1, START, SECTORS, data);
    }
    t.file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    t
}

/// The `only_copy` problems of a plan of V on rescue system T, its
/// targets named with --erase, with EXTRA.
fn only_copy(v: &Value, t: &Tree, extra: &[&str]) -> Vec<Problem> {
    let (l, o, sys) = run_on(v, t, extra);
    let p = crate::load::plan::check(&l, &o, &sys);
    // --accept-empty sdk1 names something the layout has.
    assert!(
        !p.problems.iter().any(|x| x.text.contains("--accept-empty sdk1: not")),
        "{:?}",
        p.problems
    );
    p.problems
        .0
        .into_iter()
        .filter(|x| x.code == ProblemCode::OnlyCopy)
        .collect()
}

/// What load gets for that.
fn run_on(v: &Value, t: &Tree, extra: &[&str]) -> (Layout, Options, Sys) {
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a: Vec<String> = [
        "/run/x/l.json",
        "--map",
        "sda=vdb",
        "--map",
        "sdk=vdc",
        "--erase",
        "/dev/vdb",
        "--erase",
        "/dev/vdc",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = parse_args(&a) else {
        unreachable!()
    };
    (l, o, Sys::new(t.root(), Box::new(FakeRunner::default()), true))
}

/// An ext4 on sdk1 that nothing had mounted when the dump was made, its
/// disk restored in place: the target holds it as the dump found it, its
/// only copy, so the plan refuses (`only_copy`), naming it and the way on.
/// Not when the target doesn't hold it as found: blank (a new disk), the
/// same UUID made anew by an earlier restore (another creation time), this
/// session's own table there, or a run that wipes and formats nothing.  `--accept-empty sdk1` restores with
/// it made anew empty, as before; mounted at the dump, it is backed up and
/// nothing is said.
#[test]
fn r2stacks_3_the_only_copy_of_an_unmounted_filesystem_is_not_erased() {
    const MKFS: u32 = 1_765_000_000;
    let src = machine("unbacked-only-copy", "", "");
    let img = mbr_disk(&data_ext4(MKFS, 100));
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let v = run(&src, true, FakeRunner::default());

    let t = rescue_of(&src, "rescue-only-copy", &img);
    let p = only_copy(&v, &t, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    let f = |k: &str| p[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("type"), f("mount")),
        (
            Some("sdk1".into()),
            Some("vdc".into()),
            Some("ext4".into()),
            Some(String::new())
        )
    );
    assert_eq!(
        (f("why"), f("way")),
        (Some("unmounted".into()), Some("mount it".into()))
    );
    for w in [
        "sdk1: its ext4 \"data\" is on /dev/vdc1 right now, as the dump found it",
        "mounted nowhere when the dump was made",
        "only copy",
        "--accept-empty sdk1",
    ] {
        assert!(p[0].text.contains(w), "{w:?}: {}", p[0].text);
    }
    // Given: no problem, and the note still says it comes back empty.
    assert!(only_copy(&v, &t, &["--accept-empty", "sdk1"]).is_empty());
    // A run that wipes and formats nothing (a resume of later stages).
    assert!(only_copy(&v, &t, &["--only", "mount"]).is_empty());
    // --only format would make it anew.
    assert_eq!(only_copy(&v, &t, &["--only", "format"]).len(), 1);

    // Blank, or made anew by an earlier restore under the same UUID.
    for (name, img) in [
        ("rescue-only-copy-blank", vec![0u8; 72 * MIB]),
        ("rescue-only-copy-remade", mbr_disk(&data_ext4(MKFS + 86_400, 100))),
    ] {
        let t = rescue_of(&src, name, &img);
        assert!(only_copy(&v, &t, &[]).is_empty(), "{name}");
    }
    // No creation time, as mke2fs always gives one: only the dump's own.
    let src0 = machine("unbacked-only-copy-0", "", "");
    let img0 = mbr_disk(&data_ext4(0, 100));
    src0.disk("sdk", "8:160", &img0, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img0);
    let v0 = run(&src0, true, FakeRunner::default());
    let t = rescue_of(&src0, "rescue-only-copy-used", &img0);
    assert_eq!(only_copy(&v0, &t, &[]).len(), 1);
    let t = rescue_of(&src0, "rescue-only-copy-emptier", &mbr_disk(&data_ext4(0, 16000)));
    assert_eq!(only_copy(&v0, &t, &[]).len(), 1);
    // One with a creation time is new, but what is on it since is in no backup
    // either; one with the inodes that mke2fs uses alone has nothing on it.
    let new = data_ext4(MKFS, 16000);
    let mut fresh = new.clone();
    fresh[1024 + 16..1024 + 20].copy_from_slice(&(8192u32 - 12).to_le_bytes());
    let t = rescue_of(&src0, "rescue-only-copy-new", &mbr_disk(&new));
    assert_eq!(only_copy(&v0, &t, &[]).len(), 1);
    let t = rescue_of(&src0, "rescue-only-copy-fresh", &mbr_disk(&fresh));
    assert!(only_copy(&v0, &t, &[]).is_empty());

    // This session's partition stage wrote vdc: load's own.
    let t = rescue_of(&src, "rescue-only-copy-recorded", &img);
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = parse_args(&[
        "/run/x/l.json".to_string(),
        "--map".into(),
        "sda=vdb".into(),
        "--map".into(),
        "sdk=vdc".into(),
    ]) else {
        unreachable!()
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    for (path, text) in crate::load::target::prepare(&l, &o, &sys).mapping.records {
        if path.ends_with("/vdc") {
            t.file(&path, text);
        }
    }
    assert!(only_copy(&v, &t, &[]).is_empty());

    // Mounted at the dump: backed up, and nothing refused.
    let m = machine(
        "unbacked-only-copy-mounted",
        "",
        "24 22 8:161 / /mnt/data rw,relatime shared:3 - ext4 /dev/sdk1 rw\n",
    );
    m.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let vm = run(&m, true, FakeRunner::default());
    let t = rescue_of(&m, "rescue-only-copy-mounted", &img);
    assert!(only_copy(&vm, &t, &[]).is_empty());
}

/// Where bko-backup left something out (Windows on sdk1, and /data on a disk
/// the layout doesn't have; QA 22), each target that isn't blank is asked
/// about, whatever is on it and whether that can be read, and `--accept-empty`
/// with the target answers.  Not a blank one, nor by a run that erases
/// nothing, nor what this session's load wrote; and nothing is asked without
/// the list.
#[test]
fn a_target_that_isnt_blank_is_asked_about_where_something_was_left_out() {
    let mut windows = vec![0u8; 65536];
    windows[3..11].copy_from_slice(b"NTFS    ");
    windows[11..13].copy_from_slice(&512u16.to_le_bytes());
    windows[13] = 8;
    windows[0x28..0x30].copy_from_slice(&(SECTORS - 1).to_le_bytes());
    windows[0x48..0x50].copy_from_slice(&0x0123_4567_89ab_cdef_u64.to_le_bytes());
    windows[510..512].copy_from_slice(&[0x55, 0xaa]);
    let windows = mbr_disk(&windows);
    let src = machine("left-out", "", "");
    src.disk("sdk", "8:160", &windows, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &windows);
    let plain = run(&src, true, FakeRunner::default());
    let mut v = plain.clone();
    let list = vec!["sdk1 (ntfs, UUID 0123456789ABCDEF)", "/data"];
    v.at_mut(&["storage"]).unwrap().put("left_out", list);
    // (It marks the device too.)
    let disks = v.at_mut(&["storage", "disks"]).and_then(Value::as_array_mut).unwrap();
    let sdk = disks.iter_mut().find(|d| d.get_str("name") == Some("sdk")).unwrap();
    sdk.at_mut(&["partitions", "0"]).unwrap().put("left_out", true);

    let on = |v: &Value, t: &Tree, extra: &[&str]| -> Vec<String> {
        let p = only_copy(v, t, extra);
        p.iter().filter_map(|p| p.str_field("dev").map(str::to_string)).collect()
    };
    let blank = vec![0u8; 72 * MIB];
    // (Data that nothing recognises, on a disk without a table.)
    let mut unknown = blank.clone();
    unknown[MIB..MIB + 512].fill(7);
    for (name, now, asks) in [
        ("its", &windows, true),
        ("another", &mbr_disk(&ext4(0x77, "other")), true),
        ("unknown", &unknown, true),
        ("blank", &blank, false),
    ] {
        let t = rescue_of(&src, &format!("rescue-left-out-{name}"), &blank);
        t.disk("vdc", "253:32", now, 512);
        if now[510..512] == [0x55, 0xaa] {
            t.partition("vdc", "vdc1", "253:33", 1, START, SECTORS, now);
        }
        // (The system's old disk is on vdb.)
        let all = if asks { vec!["/dev/vdb", "/dev/vdc"] } else { vec!["/dev/vdb"] };
        assert_eq!(on(&v, &t, &[]), all, "{name}");
        // (Without the list, what nothing had mounted is asked about by itself.)
        let itself = if name == "its" { vec!["sdk1"] } else { vec![] };
        assert_eq!(on(&plain, &t, &[]), itself, "{name}");
        assert_eq!(on(&v, &t, &["--accept-empty", "/dev/vdb"]), all[1..], "{name}");
        let both = ["--accept-empty", "/dev/vdb", "--accept-empty", "/dev/vdc"];
        assert_eq!(on(&v, &t, &both), [""; 0], "{name}");
    }

    let t = rescue_of(&src, "rescue-left-out", &windows);
    let p = only_copy(&v, &t, &["--accept-empty", "/dev/vdb"]);
    let says = "/dev/vdc: it isn't blank (vdc1: ntfs UUID=0123456789ABCDEF), and the restore would erase everything on it; not in the backup, as bko-backup left it out: sdk1 (ntfs, UUID 0123456789ABCDEF), /data; ";
    assert!(p.len() == 1 && p[0].text.starts_with(says), "{p:?}");
    for stage in ["open", "mount", "restore", "boot", "close"] {
        assert_eq!(on(&v, &t, &["--repo", "/r", "--only", stage]), [""; 0], "{stage}");
    }
    // A disk that can't be read may hold anything.
    let empty = rescue_of(&src, "rescue-left-out-no-root", &blank);
    let (l, o, _) = run_on(&v, &empty, &[]);
    let sys = Sys::new(empty.root(), Box::new(FakeRunner::default()), false);
    let p = crate::load::plan::check(&l, &o, &sys).problems.0;
    assert_eq!(p.iter().filter(|p| p.code == ProblemCode::OnlyCopy).count(), 2, "{p:?}");
    // Go on: this session's partition stage wrote both.
    let (l, o, sys) = run_on(&v, &t, &[]);
    let system = target::scan(&sys, &o, &[]);
    for (src, tgt) in [("sda", "vdb"), ("sdk", "vdc")] {
        let (d, on) = (l.disk(src).unwrap(), system.disk(tgt).unwrap());
        t.file(&target::table_record(tgt), &target::table_record_text(&l, d, on, &sys));
    }
    assert_eq!(on(&v, &t, &[]), [""; 0]);
}

/// A file system nothing mounted that isn't in that list keeps its own
/// question, as the disk's doesn't name it; one that is in it is marked, and
/// has the disk's alone.
#[test]
fn what_the_list_has_not_is_asked_about_beside_the_disk() {
    let img = mbr_disk(&ext4(0x77, "photos"));
    let src = machine("left-out-beside", "", "");
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let mut v = run(&src, true, FakeRunner::default());
    v.at_mut(&["storage"]).unwrap().put("left_out", vec!["/data"]);
    let mut listed = v.clone();
    let sdk = listed.at_mut(&["storage", "disks"]).and_then(Value::as_array_mut).unwrap();
    let sdk = sdk.iter_mut().find(|d| d.get_str("name") == Some("sdk")).unwrap();
    sdk.at_mut(&["partitions", "0"]).unwrap().put("left_out", true);
    let t = rescue_of(&src, "rescue-left-out-beside", &img);
    let on = |v: &Value, extra: &[&str]| -> Vec<String> {
        let p = only_copy(v, &t, &[&["--accept-empty", "/dev/vdb"], extra].concat());
        p.iter().filter_map(|p| p.str_field("dev").map(str::to_string)).collect()
    };
    assert_eq!(on(&v, &[]), ["sdk1", "/dev/vdc"]);
    assert_eq!(on(&v, &["--accept-empty", "/dev/vdc"]), ["sdk1"]);
    assert_eq!(on(&v, &["--accept-empty", "/dev/vdc", "--accept-empty", "sdk1"]), [""; 0]);
    assert_eq!(on(&listed, &[]), ["/dev/vdc"]);
}

// ---- rank 6: only_copy for closed containers and for filesystems on md
// or LUKS (audit crypto-1; list A item 8, A27's md and LUKS exclusions) --

/// What a probe of IMG finds first, as the dump writes a device's content.
fn probed(img: &[u8]) -> Value {
    crate::probe::probe_all(&crate::bytes::MemSource(img.to_vec()))
        .first()
        .unwrap_or_else(|| panic!("nothing probed"))
        .to_json()
}

/// The `only_copy` problems of a plan of V on T (`only_copy`'s targets and
/// --erase, with EXTRA), and whether --accept-empty DEV (when EXTRA gives
/// it) named something the plan knows.
fn only_copy_of(v: &Value, t: &Tree, extra: &[&str], dev: &str) -> Vec<Problem> {
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a: Vec<String> = [
        "/run/x/l.json",
        "--map",
        "sda=vdb",
        "--map",
        "sdk=vdc",
        "--erase",
        "/dev/vdb",
        "--erase",
        "/dev/vdc",
    ]
    .iter()
    .map(ToString::to_string)
    .collect();
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = parse_args(&a) else {
        unreachable!()
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let p = crate::load::plan::check(&l, &o, &sys);
    let bad = format!("--accept-empty {dev}: not");
    assert!(
        !p.problems.iter().any(|x| x.text.starts_with(&bad)),
        "{:?}",
        p.problems
    );
    p.problems
        .0
        .into_iter()
        .filter(|x| x.code == ProblemCode::OnlyCopy)
        .collect()
}

/// A source whose sdk1 holds IMG (a container's first bytes), dumped.
fn container_source(name: &str, img: &[u8], crypttab: &str) -> (Tree, Value) {
    let src = machine(name, "", "");
    let disk = mbr_disk(img);
    src.disk("sdk", "8:160", &disk, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &disk);
    if !crypttab.is_empty() {
        src.file("/etc/crypttab", crypttab);
    }
    let v = run(&src, true, FakeRunner::default());
    (src, v)
}

/// A LUKS2 header of UUID, its binary header's salt all SALT (0: none, a
/// header from before `format_id`'s probe can't be told from one).
fn luks_salted(uuid: &str, salt: u8) -> Vec<u8> {
    let mut img = crate::probe::luks::sample::luks2(uuid, "");
    img[104..168].fill(salt);
    img
}

/// An md 1.2 member's superblock (8 MiB, its data 1 MiB in), made at
/// CREATED (a creation time).
fn md_member(created: u64) -> Vec<u8> {
    let mut img = crate::probe::md::sample::v1(8 * MIB, 4096, "old:9", 1, 0, 0);
    img[4096 + 64..4096 + 72].copy_from_slice(&created.to_le_bytes());
    img
}

const LUKS_U: &str = "5ca1ab1e-0000-4000-8000-0000000000c1";

/// crypto-1: a LUKS container on sdk1 that crypttab opens `noauto` and was
/// closed when the dump was made.  Load makes sdk1 anew with nothing on it,
/// not even the header, so in place (its target holds the container as the
/// dump found it) the plan refuses, `only_copy`, naming it, the container
/// and the way on (`--accept-empty sdk1`, which the frontends' buttons
/// pass); the note stays.  Not refused: a blank target, another
/// container there (another UUID, or the same UUID made by another
/// luksFormat), this session's own table there, a run whose partition stage
/// doesn't run (`--only format` makes nothing on it either).
#[test]
fn crypto_1_a_closed_luks_containers_only_copy_is_not_erased() {
    let img = luks_salted(LUKS_U, 0x5a);
    let tab = format!("cold UUID={LUKS_U} none luks,noauto\n");
    let (src, v) = container_source("only-copy-closed-luks", &img, &tab);
    let c = arr(&v, &["storage", "disks"])
        .iter()
        .find(|d| d.get_str("name") == Some("sdk"))
        .and_then(|d| d.at(&["partitions"]))
        .and_then(Value::as_array)
        .and_then(|p| p.first())
        .and_then(|p| p.get("content"))
        .cloned()
        .unwrap();
    assert_eq!(c.get_str("type"), Some("crypto_LUKS"));
    assert!(c.get_str("format_id").is_some(), "{c:?}");

    let t = rescue_of(&src, "rescue-closed-luks", &mbr_disk(&img));
    let p = only_copy_of(&v, &t, &[], "sdk1");
    assert_eq!(p.len(), 1, "{p:?}");
    let f = |k: &str| p[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("type"), f("mount")),
        (
            Some("sdk1".into()),
            Some("vdc".into()),
            Some("crypto_LUKS".into()),
            Some(String::new())
        )
    );
    assert_eq!(
        (f("container"), f("container_at")),
        (Some("crypto_LUKS".into()), Some("vdc1".into()))
    );
    for w in [
        &format!("sdk1: it holds a LUKS container (crypttab's cold) (UUID {LUKS_U}) that was closed when the dump was made, and it is on /dev/vdc1 right now, as the dump found it"),
        "this is its only copy",
        "not even the LUKS header",
        "cryptsetup open",
        "before restoring onto /dev/vdc",
        "--accept-empty sdk1",
    ] {
        assert!(p[0].text.contains(w), "{w:?}: {}", p[0].text);
    }
    // The way through (a plan as before); runs that don't wipe.
    assert!(only_copy_of(&v, &t, &["--accept-empty", "sdk1"], "sdk1").is_empty());
    assert!(only_copy_of(&v, &t, &["--only", "mount"], "sdk1").is_empty());
    assert!(only_copy_of(&v, &t, &["--only", "format"], "sdk1").is_empty());
    // Blank; another container; the same UUID by another luksFormat.
    for (name, img) in [
        ("rescue-closed-luks-blank", vec![0u8; 72 * MIB]),
        (
            "rescue-closed-luks-other",
            mbr_disk(&luks_salted("5ca1ab1e-0000-4000-8000-0000000000c2", 0x5a)),
        ),
        ("rescue-closed-luks-again", mbr_disk(&luks_salted(LUKS_U, 0x5b))),
    ] {
        let t = rescue_of(&src, name, &img);
        assert!(only_copy_of(&v, &t, &[], "sdk1").is_empty(), "{name}");
    }
    // This session's partition stage wrote vdc.
    let t = rescue_of(&src, "rescue-closed-luks-recorded", &mbr_disk(&img));
    record_tables(&v, &t);
    assert!(only_copy_of(&v, &t, &[], "sdk1").is_empty());
    // The note is still there, and the plan without --erase's in-place
    // target is the blank one's.
    let b = planned(&v);
    assert!(
        b.notes.iter().any(|n| n.starts_with("sdk1: it holds a LUKS container (crypttab's cold) that was closed")),
        "{:?}",
        b.notes
    );
}

/// The partition records this session's partition stage would leave on T
/// for V's disks (`only_copy`'s mapping): load's own tables there.
fn record_tables(v: &Value, t: &Tree) {
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = parse_args(&[
        "/run/x/l.json".to_string(),
        "--map".into(),
        "sda=vdb".into(),
        "--map".into(),
        "sdk=vdc".into(),
    ]) else {
        unreachable!()
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    for (path, text) in crate::load::target::prepare(&l, &o, &sys).mapping.records {
        if path.ends_with("/vdc") {
            t.file(&path, text);
        }
    }
}

/// List A item 8: sdk1 is a member of an md array that wasn't running when
/// the dump was made (none of the dump's arrays has it).  Load makes sdk1
/// anew with nothing on it, which the plan now says (a note), and in place
/// (its target holds that member, made at the same time) refuses,
/// `only_copy`.  Not refused: a member made at another time there (an
/// earlier restore's `mdadm --create`), a blank target.
#[test]
fn an_unassembled_md_members_only_copy_is_not_erased() {
    const MADE: u64 = 1_765_000_000;
    let img = md_member(MADE);
    let (src, v) = container_source("only-copy-closed-md", &img, "");
    let b = planned(&v);
    let said: Vec<&String> = b.notes.iter().filter(|n| n.starts_with("sdk1: it is a member of an md array \"old:9\"")).collect();
    assert_eq!(said.len(), 1, "{:?}", b.notes);
    assert!(said[0].contains("wasn't running when the dump was made") && said[0].contains("mdadm --assemble"), "{}", said[0]);

    let t = rescue_of(&src, "rescue-closed-md", &mbr_disk(&img));
    let p = only_copy_of(&v, &t, &[], "sdk1");
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(
        (p[0].str_field("dev"), p[0].str_field("type"), p[0].str_field("container_at")),
        (Some("sdk1"), Some("linux_raid_member"), Some("vdc1"))
    );
    for w in [
        "sdk1: it is a member of an md array \"old:9\"",
        "that wasn't running when the dump was made, and it is on /dev/vdc1 right now, as the dump found it",
        "not even the md superblock",
        "mdadm --assemble",
        "--accept-empty sdk1",
    ] {
        assert!(p[0].text.contains(w), "{w:?}: {}", p[0].text);
    }
    assert!(only_copy_of(&v, &t, &["--accept-empty", "sdk1"], "sdk1").is_empty());
    for (name, img) in [
        ("rescue-closed-md-blank", vec![0u8; 72 * MIB]),
        ("rescue-closed-md-again", mbr_disk(&md_member(MADE + 86_400))),
    ] {
        let t = rescue_of(&src, name, &img);
        assert!(only_copy_of(&v, &t, &[], "sdk1").is_empty(), "{name}");
    }
}

/// Review of rank 6: sdk1 is a member of an md array that was running when
/// the dump was made, degraded, without it (removed, or kicked out at
/// assembly): no array lists it as a slave, but one has its array UUID.  It
/// holds a stale copy of what that array has, which the backup has, so it
/// isn't the only copy: no `only_copy` in place, and no note that the array
/// wasn't running (as before rank 6).
#[test]
fn a_member_kicked_out_of_a_running_md_array_is_not_an_only_copy() {
    const MADE: u64 = 1_765_000_000;
    let img = md_member(MADE);
    let (src, v0) = container_source("only-copy-kicked-md", &img, "");
    let member_uuid = arr(&v0, &["storage", "disks"])
        .iter()
        .find(|d| d.get_str("name") == Some("sdk"))
        .and_then(|d| d.at(&["partitions"]))
        .and_then(Value::as_array)
        .and_then(|p| p.first())
        .and_then(|p| p.at(&["content", "uuid"]))
        .and_then(Value::as_str)
        .unwrap()
        .replace('-', "");
    // mdadm's form of the array's UUID, as the dump's md_arrays has it.
    let mdadm_uuid = (0..4)
        .map(|i| &member_uuid[i * 8..i * 8 + 8])
        .collect::<Vec<_>>()
        .join(":");
    let fs = probed(&data_ext4(1_765_000_100, 100));
    let mut v = over_sdk1(&v0, "md9", true, "", &fs);
    for a in v
        .at_mut(&["storage", "md_arrays"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
    {
        a.put("slaves", vec![Value::from("sdz1")]);
        a.at_mut(&["md"]).unwrap().put("uuid", mdadm_uuid.as_str());
        a.at_mut(&["md"]).unwrap().put(
            "members",
            crate::json::parse(r#"[{"device": "sdz1", "slot": "0", "state": "in_sync"}]"#).unwrap(),
        );
        a.put("content", Value::Null);
    }
    let b = planned(&v);
    assert!(
        !b.notes.iter().any(|n| n.starts_with("sdk1: it is a member of an md array")),
        "{:?}",
        b.notes
    );
    let t = rescue_of(&src, "rescue-kicked-md", &mbr_disk(&img));
    assert!(only_copy_of(&v, &t, &[], "sdk1").is_empty());
    // The same member with no array of its UUID running: refused, as
    // `an_unassembled_md_members_only_copy_is_not_erased` has it.
    assert_eq!(only_copy_of(&v0, &t, &[], "sdk1").len(), 1);
}

/// V with a device NAME put over sdk1 (an md array, or a dm device of
/// TARGET), holding CONTENT and mounted nowhere, sdk1 its slave.
fn over_sdk1(v: &Value, name: &str, md: bool, target: &str, content: &Value) -> Value {
    let mut v = v.clone();
    let mut e = crate::json::parse(&format!(
        r#"{{"name": "{name}", "path": "/dev/{name}", "kind": "{}", "size_bytes": 7340032, "holders": [], "slaves": ["sdk1"], "partition_table": null, "partitions": [], "mounted_at": []}}"#,
        if md { "md" } else { "dm" }
    ))
    .unwrap();
    if md {
        e.put(
            "md",
            crate::json::parse(
                r#"{"level": "raid1", "raid_disks": 1, "metadata_version": "1.2", "members": [{"device": "sdk1", "slot": "0", "state": "in_sync"}]}"#,
            )
            .unwrap(),
        );
    } else {
        e.put(
            "dm",
            crate::json::parse(&format!(r#"{{"dm_name": "old", "target": "{target}"}}"#)).unwrap(),
        );
    }
    e.put("content", content.clone());
    let sect = if md { "md_arrays" } else { "dm_devices" };
    if v.at(&["storage", sect]).and_then(Value::as_array).is_none() {
        v.get_mut("storage").unwrap().put(sect, Vec::<Value>::new());
    }
    v.at_mut(&["storage", sect])
        .and_then(Value::as_array_mut)
        .unwrap()
        .push(e);
    v
}

/// List A item 8, A27's md and LUKS exclusions: an ext4 mounted nowhere at
/// dump time on an md array (md9) or in an open LUKS container (dm-9) over
/// sdk1.  Format makes it anew, so in place, where the target holds the
/// container under it as the dump found it, the plan refuses (`only_copy`,
/// its `dev` the filesystem's device, with `container`, `container_at`).
/// Not refused: that container made again by an earlier restore (an md
/// member made at another time, a LUKS header from another luksFormat), a
/// LUKS header the dump kept (luksHeaderRestore puts the same one back) or
/// one from a dump that doesn't say which luksFormat made it, an LV (LVM
/// over sdk1), a blank target, `--accept-empty DEV`.
#[test]
fn a27_an_unmounted_filesystem_on_md_or_luks_is_not_erased_in_place() {
    const MADE: u64 = 1_765_000_000;
    let fs = probed(&data_ext4(1_765_000_100, 100));
    assert_eq!(fs.get_str("type"), Some("ext4"));

    // md.
    let md_img = md_member(MADE);
    let (src, v0) = container_source("only-copy-on-md", &md_img, "");
    let v = over_sdk1(&v0, "md9", true, "", &fs);
    let b = planned(&v);
    assert!(
        b.coded_notes().iter().any(|n| n.code == NoteCode::NotRestored && n.text.starts_with("md9: WARNING")),
        "{:?}",
        b.notes
    );
    assert!(!b.notes.iter().any(|n| n.starts_with("sdk1: it is a member")), "{:?}", b.notes);
    let t = rescue_of(&src, "rescue-on-md", &mbr_disk(&md_img));
    let p = only_copy_of(&v, &t, &[], "md9");
    assert_eq!(p.len(), 1, "{p:?}");
    let f = |k: &str| p[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("type"), f("container"), f("container_at")),
        (
            Some("md9".into()),
            Some("vdc".into()),
            Some("ext4".into()),
            Some("linux_raid_member".into()),
            Some("vdc1".into())
        )
    );
    for w in [
        "md9: its ext4 \"data\" is on md9, over the md array member sdk1",
        "which is on /dev/vdc1 right now, as the dump found it",
        "mounted nowhere when the dump was made",
        "only copy",
        "--accept-empty md9",
    ] {
        assert!(p[0].text.contains(w), "{w:?}: {}", p[0].text);
    }
    assert!(only_copy_of(&v, &t, &["--accept-empty", "md9"], "md9").is_empty());
    for (name, img) in [
        ("rescue-on-md-blank", vec![0u8; 72 * MIB]),
        ("rescue-on-md-again", mbr_disk(&md_member(MADE + 86_400))),
    ] {
        let t = rescue_of(&src, name, &img);
        assert!(only_copy_of(&v, &t, &[], "md9").is_empty(), "{name}");
    }

    // LUKS.
    let luks = luks_salted(LUKS_U, 0x5a);
    let (src, v0) = container_source("only-copy-in-luks", &luks, "");
    let v = over_sdk1(&v0, "dm-9", false, "crypt", &fs);
    let t = rescue_of(&src, "rescue-in-luks", &mbr_disk(&luks));
    let p = only_copy_of(&v, &t, &[], "dm-9");
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(
        (p[0].str_field("dev"), p[0].str_field("container"), p[0].str_field("container_at")),
        (Some("dm-9"), Some("crypto_LUKS"), Some("vdc1"))
    );
    assert!(
        p[0].text.contains(&format!("dm-9: its ext4 \"data\" is on dm-9, over the LUKS container sdk1 (UUID {LUKS_U}), which is on /dev/vdc1 right now")),
        "{}",
        p[0].text
    );
    assert!(only_copy_of(&v, &t, &["--accept-empty", "dm-9"], "dm-9").is_empty());
    // An earlier restore's container (another luksFormat), a blank target.
    for (name, img) in [
        ("rescue-in-luks-blank", vec![0u8; 72 * MIB]),
        ("rescue-in-luks-again", mbr_disk(&luks_salted(LUKS_U, 0x5b))),
    ] {
        let t = rescue_of(&src, name, &img);
        assert!(only_copy_of(&v, &t, &[], "dm-9").is_empty(), "{name}");
    }
    // A header the dump kept.
    let mut kept = v.clone();
    kept.get_mut("storage").unwrap().put(
        "luks_headers",
        vec![crate::json::Obj::new().set("device", "sdk1").set("file", "sdk1.luks").build()],
    );
    let p = only_copy_of(&kept, &t, &[], "dm-9");
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)));
    assert!(
        p[0].text.contains("dm-9: its ext4 \"data\" is on /dev/vdc1 right now, in LUKS (or one that a restore has made there since: it doesn't show which)"),
        "{}",
        p[0].text
    );
    assert!(only_copy_of(&kept, &t, &["--accept-empty", "dm-9"], "dm-9").is_empty());
    // A dump that doesn't say which luksFormat made it.
    let bare = luks_salted(LUKS_U, 0);
    let (src0, v0) = container_source("only-copy-in-luks-bare", &bare, "");
    let vb = over_sdk1(&v0, "dm-9", false, "crypt", &fs);
    let t = rescue_of(&src0, "rescue-in-luks-bare", &mbr_disk(&bare));
    let p = only_copy_of(&vb, &t, &[], "dm-9");
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)));
    assert!(
        p[0].text.contains(
            "which is on /dev/vdc1 right now (or one that a restore has made there since"
        ),
        "{}",
        p[0].text
    );
    assert!(p[0].text.contains("may be its only copy"), "{}", p[0].text);
    assert!(only_copy_of(&vb, &t, &["--accept-empty", "dm-9"], "dm-9").is_empty());

    // An LV over sdk1, whose PV isn't there (it is: not_in_backup/on_lvm.rs).
    let pv = crate::json::parse(
        r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-0000aa", "label": null, "version": "LVM2 001"}"#,
    )
    .unwrap();
    let mut vl = over_sdk1(&v0, "dm-9", false, "lvm", &fs);
    for d in vl
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .filter(|d| d.get_str("name") == Some("sdk"))
    {
        d.at_mut(&["partitions"])
            .and_then(Value::as_array_mut)
            .unwrap()[0]
            .put("content", pv.clone());
    }
    let t = rescue_of(&src0, "rescue-on-lv", &mbr_disk(&bare));
    assert!(only_copy_of(&vl, &t, &[], "dm-9").is_empty());
}

/// crypto-1 on md: a LUKS container on an md array (md9 over sdk1) that
/// was closed when the dump was made.  The partition stage zeroes the
/// members' first 4 MiB, the array's data 1 MiB in, and with it the
/// header: refused in place where the member is the dump's.  Its data 5
/// MiB in, the header is left (assemble makes the array again over it):
/// not refused.
#[test]
fn crypto_1_a_closed_luks_container_on_md_is_not_erased_unasked() {
    const MADE: u64 = 1_765_000_000;
    let md_img = md_member(MADE);
    let (src, v0) = container_source("only-copy-closed-on-md", &md_img, "");
    let luks = probed(&luks_salted(LUKS_U, 0x5a));
    let at = |v: &Value, off: u64| {
        let mut v = over_sdk1(v, "md9", true, "", &luks);
        for d in v
            .at_mut(&["storage", "disks"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .iter_mut()
            .filter(|d| d.get_str("name") == Some("sdk"))
        {
            d.at_mut(&["partitions"])
                .and_then(Value::as_array_mut)
                .unwrap()[0]
                .get_mut("content")
                .unwrap()
                .put("data_offset_bytes", off);
        }
        v
    };
    let t = rescue_of(&src, "rescue-closed-on-md", &mbr_disk(&md_img));
    let v = at(&v0, 1 << 20);
    let p = only_copy_of(&v, &t, &[], "md9");
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(
        (p[0].str_field("dev"), p[0].str_field("type"), p[0].str_field("container"), p[0].str_field("container_at")),
        (Some("md9"), Some("crypto_LUKS"), Some("linux_raid_member"), Some("vdc1"))
    );
    assert!(
        p[0].text.contains("md9: it holds a LUKS container")
            && p[0].text.contains("and the md array member sdk1 (UUID ")
            && p[0].text.contains("under it is on /dev/vdc1 right now"),
        "{}",
        p[0].text
    );
    assert!(only_copy_of(&v, &t, &["--accept-empty", "md9"], "md9").is_empty());
    assert!(only_copy_of(&at(&v0, 5 << 20), &t, &[], "md9").is_empty());
}

/// Rank 6's containers with fix 11's unread case (the user's decisions,
/// 2026-12-22): where no target holds the container and its place on its
/// own source disk's target can't be read (the block with its header or
/// superblock fails), it isn't known whether it is still there, so the
/// plan refuses as well, `unread` (why) in place of `container_at`.  A
/// closed LUKS container, an unassembled md member, an ext4 mounted
/// nowhere in a LUKS container.  `--accept-empty DEV` goes on; a target
/// whose serial shows it is another disk isn't asked about.
#[test]
fn a_container_whose_place_cant_be_read_is_asked_about() {
    // A closed LUKS container on sdk1.
    let img = luks_salted(LUKS_U, 0x5a);
    let tab = format!("cold UUID={LUKS_U} none luks,noauto\n");
    let (src, v) = container_source("only-copy-closed-luks-unread", &img, &tab);
    let t = rescue_of(&src, "rescue-closed-luks-unread", &mbr_disk(&img));
    crate::bytes::fail_read(&t.p("/dev/vdc1"), 0);
    let p = only_copy_of(&v, &t, &[], "sdk1");
    assert_eq!(p.len(), 1, "{p:?}");
    let f = |k: &str| p[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("type"), f("mount")),
        (
            Some("sdk1".into()),
            Some("vdc".into()),
            Some("crypto_LUKS".into()),
            Some(String::new())
        )
    );
    assert_eq!(
        (f("container"), f("container_at")),
        (Some("crypto_LUKS".into()), None)
    );
    let unread = f("unread").unwrap();
    assert!(unread.starts_with("vdc1 can't be read at byte 0 ("), "{unread}");
    for w in [
        &format!("sdk1: it holds a LUKS container (crypttab's cold) (UUID {LUKS_U}) that was closed when the dump was made, and vdc1 can't be read at byte 0 ("),
        "so it isn't known whether it is still on /dev/vdc;",
        "this may be its only copy",
        "not even the LUKS header",
        "copy off what can still be read of /dev/vdc",
        "--accept-empty sdk1",
    ] {
        assert!(p[0].text.contains(w), "{w:?}: {}", p[0].text);
    }
    assert!(only_copy_of(&v, &t, &["--accept-empty", "sdk1"], "sdk1").is_empty());
    assert!(only_copy_of(&v, &t, &["--only", "format"], "sdk1").is_empty());
    // Both disks have a serial: another one is another disk.
    let mut named = v.clone();
    for d in named
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .filter(|d| d.get_str("name") == Some("sdk"))
    {
        d.put("serial", "OLD-1");
    }
    t.file("/sys/block/vdc/serial", "NEW-1\n");
    assert!(only_copy_of(&named, &t, &[], "sdk1").is_empty());
    t.file("/sys/block/vdc/serial", "OLD-1\n");
    assert_eq!(only_copy_of(&named, &t, &[], "sdk1").len(), 1);

    // An md member of no running array, its superblock 4 KiB in.
    let md_img = md_member(1_765_000_000);
    let (src, v) = container_source("only-copy-closed-md-unread", &md_img, "");
    let t = rescue_of(&src, "rescue-closed-md-unread", &mbr_disk(&md_img));
    crate::bytes::fail_read(&t.p("/dev/vdc1"), 4096);
    let p = only_copy_of(&v, &t, &[], "sdk1");
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(
        (p[0].str_field("type"), p[0].str_field("container"), p[0].str_field("container_at")),
        (Some("linux_raid_member"), Some("linux_raid_member"), None)
    );
    assert!(
        p[0].str_field("unread").is_some_and(|u| u.starts_with("vdc1 can't be read at byte ")),
        "{p:?}"
    );
    assert!(
        p[0].text.contains("that wasn't running when the dump was made, and vdc1 can't be read")
            && p[0].text.contains("so it isn't known whether it is still on /dev/vdc;"),
        "{}",
        p[0].text
    );
    assert!(only_copy_of(&v, &t, &["--accept-empty", "sdk1"], "sdk1").is_empty());

    // An ext4 mounted nowhere in an open LUKS container (dm-9) over sdk1.
    let fs = probed(&data_ext4(1_765_000_100, 100));
    let (src, v0) = container_source("only-copy-in-luks-unread", &img, "");
    let v = over_sdk1(&v0, "dm-9", false, "crypt", &fs);
    let t = rescue_of(&src, "rescue-in-luks-unread", &mbr_disk(&img));
    crate::bytes::fail_read(&t.p("/dev/vdc1"), 0);
    let p = only_copy_of(&v, &t, &[], "dm-9");
    assert_eq!(p.len(), 1, "{p:?}");
    let f = |k: &str| p[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("type"), f("container"), f("container_at")),
        (
            Some("dm-9".into()),
            Some("vdc".into()),
            Some("ext4".into()),
            Some("crypto_LUKS".into()),
            None
        )
    );
    assert!(f("unread").is_some_and(|u| u.starts_with("vdc1 can't be read at byte 0 (")), "{p:?}");
    for w in [
        "dm-9: vdc1 can't be read at byte 0 (",
        &format!("so it isn't known whether the LUKS container sdk1 (UUID {LUKS_U}) under its ext4 \"data\" is still on /dev/vdc;"),
        "mounted nowhere when the dump was made",
        "this may be its only copy",
        "--accept-empty dm-9",
    ] {
        assert!(p[0].text.contains(w), "{w:?}: {}", p[0].text);
    }
    assert!(only_copy_of(&v, &t, &["--accept-empty", "dm-9"], "dm-9").is_empty());
}

/// Off Linux a disk or partition has no node in /dev by the scan's name as
/// a rule (NetBSD's ld3 is /dev/rld3d): a closed container there, on a Linux
/// disk beside the system's own, goes by what the scan read.  A blank target
/// isn't one that can't be read; on its own disk, or where another source
/// disk goes now, it is the only copy; where the scan couldn't read, it is
/// asked about.
#[test]
fn a_closed_container_is_found_where_devices_have_no_node() {
    use crate::load::{target, unbacked};
    use crate::other::Family;
    let luks = luks_salted(LUKS_U, 0x5a);
    let md = md_member(1_765_000_000);
    for (what, img, ty) in [
        ("luks", &luks, "crypto_LUKS"),
        ("md", &md, "linux_raid_member"),
    ] {
        let (src, v) = container_source(&format!("closed-{what}-no-node"), img, "");
        let l = Layout::from_json(v).unwrap();
        // DATA on vdc, sdk's target, or with MOVED sda's.
        let look = |data: &[u8], moved: bool, unread: bool| -> Vec<Vec<Problem>> {
            let t = rescue_of(&src, &format!("rescue-{what}-no-node"), data);
            let maps = if moved {
                ["sda=vdc", "sdk=vdb"]
            } else {
                ["sda=vdb", "sdk=vdc"]
            };
            let a = ["l.json", "--map", maps[0], "--map", maps[1]];
            let a = a
                .into_iter()
                .chain(["--erase", "/dev/vdb", "--erase", "/dev/vdc"]);
            let a: Vec<String> = a.map(ToString::to_string).collect();
            let Ok(Parsed::Run(o)) = parse_args(&a) else {
                unreachable!()
            };
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let mut p = target::prepare(&l, &o, &sys);
            let built = commands::build(&p.layout, &o, &p.mapping);
            assert_eq!(built.closed, ["sdk1"]);
            for d in ["vdb", "vdb1", "vdc", "vdc1"] {
                let _ = std::fs::remove_file(t.p(&format!("/dev/{d}")));
            }
            if unread {
                let mut disks = p.system.disks.iter_mut();
                let d = disks.find(|d| d.b.name == "vdc").unwrap();
                d.signatures.clear();
                d.unread = Some("vdc can't be read at byte 0 (test)".into());
            }
            let families = [
                Family::NetBsd,
                Family::OpenBsd,
                Family::Illumos,
                Family::Haiku,
            ];
            families
                .into_iter()
                .map(|f| {
                    let (s, m) = (&p.system, &p.mapping);
                    unbacked::only_copy_problems(Some(f), &p.layout, &o, &sys, s, m, &built)
                })
                .collect()
        };
        let disk = mbr_disk(img);
        // (Where it is looked for doesn't depend on the type.)
        let all = ty == "crypto_LUKS";
        for moved in if all { &[false, true][..] } else { &[false] } {
            for p in look(&disk, *moved, false) {
                assert_eq!(p.len(), 1, "{what} {moved}: {p:?}");
                let f = |k: &str| p[0].str_field(k);
                assert_eq!(
                    [
                        f("dev"),
                        f("target"),
                        f("container"),
                        f("container_at"),
                        f("unread")
                    ],
                    [Some("sdk1"), Some("vdc"), Some(ty), Some("vdc1"), None]
                );
                assert!(
                    p[0].text
                        .contains("and it is on vdc1 right now, as the dump found it")
                        && p[0].text.contains("this is its only copy"),
                    "{}",
                    p[0].text
                );
            }
        }
        // Another container of the type there.
        let other = if all {
            luks_salted("5ca1ab1e-0000-4000-8000-0000000000c2", 0x5a)
        } else {
            let mut m = md.clone();
            m[4096 + 16..4096 + 32].fill(0x77);
            m
        };
        for p in look(&mbr_disk(&other), false, false) {
            assert!(p.is_empty(), "{what}, another: {p:?}");
        }
        if !all {
            continue;
        }
        for p in look(&vec![0u8; 72 * MIB], false, false) {
            assert!(p.is_empty(), "{what}, blank: {p:?}");
        }
        for p in look(&disk, false, true) {
            assert_eq!(p.len(), 1, "{what}, unread: {p:?}");
            assert_eq!(
                (p[0].str_field("container_at"), p[0].str_field("unread")),
                (None, Some("vdc can't be read at byte 0 (test)"))
            );
        }
    }
}

/// The kernel's names have moved since the dump: the disk with the only
/// copy is the target of the other source disk, and is wiped all the same.
/// What can't be read there isn't asked about.  Of two clones, the one that
/// is there is, unless it was mounted at the dump (so it is backed up); of a
/// btrfs on two disks, the one of them that is there, and once.
#[test]
fn the_only_copy_on_another_source_disks_target_is_not_erased() {
    let src = machine("unbacked-moved", "", "");
    let img = mbr_disk(&data_ext4(1_765_000_000, 100));
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let v = run(&src, true, FakeRunner::default());
    // vdb, sda's target, was sdk; vdc, sdk's, was sda.
    let sda = std::fs::read(src.p("/dev/sda")).unwrap();
    let t = rescue_of(&src, "rescue-moved", &sda);
    t.disk("vdb", "253:16", &img, 512)
        .partition("vdb", "vdb1", "253:17", 1, START, SECTORS, &img);
    let p = only_copy(&v, &t, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(
        (p[0].str_field("dev"), p[0].str_field("target")),
        (Some("sdk1"), Some("vdb"))
    );
    for w in [
        "sdk1: its ext4 \"data\" is on /dev/vdb1 right now, as the dump found it",
        "before restoring onto /dev/vdb,",
    ] {
        assert!(p[0].text.contains(w), "{w:?}: {}", p[0].text);
    }
    assert!(only_copy(&v, &t, &["--accept-empty", "sdk1"]).is_empty());
    crate::bytes::fail_read(&t.p("/dev/vdb1"), 0);
    assert!(only_copy(&v, &t, &[]).is_empty(), "unread");
    // sdk's own target can't be read: found on the other, it isn't asked
    // about as unread too.
    let t = rescue_of(&src, "rescue-moved-unread", &sda);
    t.disk("vdb", "253:16", &img, 512)
        .partition("vdb", "vdb1", "253:17", 1, START, SECTORS, &img);
    let asked = |t: &Tree| {
        let p = only_copy(&v, t, &[]);
        assert_eq!(p.len(), 1, "{p:?}");
        let target = p[0].str_field("target").unwrap().to_string();
        (target, p[0].str_field("unread").is_some())
    };
    crate::bytes::fail_read(&t.p("/dev/vdc1"), 0);
    assert_eq!(asked(&t), ("vdb".to_string(), false));
    crate::bytes::fail_read(&t.p("/dev/vdb1"), 0);
    assert_eq!(asked(&t), ("vdc".to_string(), true));

    // sdl a clone of sdk, and the only one of the two that is there.
    src.disk("sdl", "8:176", &img, 512)
        .partition("sdl", "sdl1", "8:177", 1, START, SECTORS, &img);
    let v = run(&src, true, FakeRunner::default());
    let t = rescue_of(&src, "rescue-clone", &vec![0u8; 72 * MIB]);
    t.disk("vdd", "253:48", &img, 512)
        .partition("vdd", "vdd1", "253:49", 1, START, SECTORS, &img);
    let sdl = ["--map", "sdl=vdd", "--erase", "/dev/vdd"];
    let p = only_copy(&v, &t, &sdl);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].str_field("dev"), Some("sdl1"));
    let src = machine(
        "unbacked-clone-mounted",
        "",
        "24 22 8:177 / /mnt/data rw,relatime shared:3 - ext4 /dev/sdl1 rw\n",
    );
    for (disk, major) in [("sdk", 160), ("sdl", 176)] {
        let (part, dev) = (format!("{disk}1"), format!("8:{}", major + 1));
        src.disk(disk, &format!("8:{major}"), &img, 512)
            .partition(disk, &part, &dev, 1, START, SECTORS, &img);
    }
    let v = run(&src, true, FakeRunner::default());
    assert!(only_copy(&v, &t, &sdl).is_empty());

    // A btrfs on sdk1 and sdl1, sdk replaced.
    let src = machine("unbacked-btrfs-two", "", "");
    let of = |id: u8| {
        let mut b = crate::probe::btrfs::sample::image("data", 0x1);
        b[0x10088] = 2;
        b[0x100c9] = id;
        b[0x1010b] = 0xd0 + id;
        mbr_disk(&b)
    };
    for (disk, major, id) in [("sdk", 160, 1), ("sdl", 176, 2)] {
        let (part, dev, img) = (format!("{disk}1"), format!("8:{}", major + 1), of(id));
        src.disk(disk, &format!("8:{major}"), &img, 512)
            .partition(disk, &part, &dev, 1, START, SECTORS, &img);
    }
    let v = run(&src, true, FakeRunner::default());
    let t = rescue_of(&src, "rescue-btrfs-two", &vec![0u8; 72 * MIB]);
    t.disk("vdd", "253:48", &of(2), 512).partition(
        "vdd",
        "vdd1",
        "253:49",
        1,
        START,
        SECTORS,
        &of(2),
    );
    let p = only_copy(&v, &t, &sdl);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(
        (p[0].str_field("dev"), p[0].str_field("target")),
        (Some("sdl1"), Some("vdd"))
    );
}

/// An only copy that uses less than at the dump (a file on it was deleted
/// since) is asked about (`undated`), unless it holds no more than mkfs
/// puts there: an ext or XFS by the inodes in use, however much space its
/// log takes (an ext with a creation time and no log to replay).  A btrfs
/// always: its superblock doesn't tell small files from the subvolumes an
/// earlier restore made.  `--accept-empty` answers it.
#[test]
fn an_only_copy_that_uses_less_now_is_asked_about_unless_empty() {
    // (creation time, blocks free, inodes in use)
    let ext = |mkfs: u32, free: u32, used: u32| {
        let mut e = data_ext4(mkfs, free);
        e[1024 + 16..1024 + 20].copy_from_slice(&(8192 - used).to_le_bytes());
        e
    };
    let mut unclean = ext(1_766_000_000, 16000, 12);
    unclean[1024 + 96] |= 0x04;
    let xfs = |free: u64, used: u64| {
        let mut x = crate::probe::xfs::sample::image("data");
        x[128..136].copy_from_slice(&64u64.to_be_bytes());
        x[136..144].copy_from_slice(&(64 - used).to_be_bytes());
        x[144..152].copy_from_slice(&free.to_be_bytes());
        x
    };
    // (nodes in use, generation)
    let btrfs = |nodes: u64, generation: u64| {
        let mut b = crate::probe::btrfs::sample::image("data", 0x1);
        b[0x10048..0x10050].copy_from_slice(&generation.to_le_bytes());
        b[0x10078..0x10080].copy_from_slice(&(nodes * 16384).to_le_bytes());
        b
    };
    let cases = [
        (
            "ext4",
            ext(0, 100, 500),
            vec![
                (ext(0, 101, 499), true),
                (ext(1_766_000_000, 16000, 13), true),
                (ext(1_766_000_000, 16000, 12), false),
                (ext(0, 16000, 12), true),
                (unclean, true),
            ],
        ),
        (
            "xfs",
            xfs(1000, 40),
            vec![
                (xfs(1001, 39), true),
                (xfs(200_000, 4), true),
                (xfs(200_000, 3), false),
            ],
        ),
        (
            "btrfs",
            btrfs(900, 40),
            vec![
                (btrfs(899, 41), true),
                // An earlier restore's: with five subvolumes, with small
                // files (inside the nodes) since, as mkfs made it.
                (btrfs(15, 14), true),
                (btrfs(9, 11), true),
                (btrfs(9, 8), true),
            ],
        ),
    ];
    for (ty, then, now) in cases {
        let src = machine(&format!("unbacked-less-{ty}"), "", "");
        let img = mbr_disk(&then);
        src.disk("sdk", "8:160", &img, 512)
            .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
        let v = run(&src, true, FakeRunner::default());
        for (i, (fs, asked)) in now.iter().enumerate() {
            let t = rescue_of(&src, &format!("rescue-less-{ty}-{i}"), &mbr_disk(fs));
            let p = only_copy(&v, &t, &[]);
            assert_eq!(p.len(), usize::from(*asked), "{ty} {i}: {p:?}");
            if let Some(p) = p.first() {
                assert_eq!(p.str_field("type"), Some(ty));
                // (mke2fs gives every ext a creation time: one without, as the
                // dump's was, isn't an earlier restore's.)
                let sure = ty == "ext4" && matches!(i, 0 | 3);
                let (is, copy) = if sure {
                    (", as the dump found it", "is")
                } else {
                    (" (or one that a restore has made there since: it doesn't show which)", "may be")
                };
                assert!(p.text.contains(&format!(" right now{is}, but ")), "{}", p.text);
                assert!(p.text.contains(&format!("this {copy} its only copy")), "{}", p.text);
                assert_eq!(p.field("undated"), (!sure).then_some(&Value::from(true)));
            }
            assert!(only_copy(&v, &t, &["--accept-empty", "sdk1"]).is_empty());
        }
    }
}

/// Where the only copy would be can't be read: not known isn't "not there",
/// so the plan refuses (`only_copy` with `unread`), saying which device and
/// why, with the same way on.  Not for a bad sector elsewhere (the
/// filesystem is still recognised, or its place is all read, and blank), a
/// disk whose serial says it is another one, nor a run that wipes nothing.
#[test]
fn the_only_copy_on_a_disk_that_cant_be_read_is_asked_about() {
    let src = machine("unbacked-unread", "", "");
    let img = mbr_disk(&data_ext4(1_765_000_000, 100));
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let v = run(&src, true, FakeRunner::default());
    let bad = |t: &Tree, dev: &str, at: u64| crate::bytes::fail_read(&t.p(dev), at);

    // The partition's superblock is in a sector that can't be read.
    let t = rescue_of(&src, "rescue-unread-part", &img);
    bad(&t, "/dev/vdc1", 1024);
    let p = only_copy(&v, &t, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    let unread = p[0].str_field("unread").unwrap();
    assert!(
        unread.starts_with("vdc1 can't be read at byte 0 ("),
        "{unread}"
    );
    let f = |k: &str| p[0].str_field(k).map(str::to_string);
    assert_eq!(
        (f("dev"), f("target"), f("type"), f("undated")),
        (
            Some("sdk1".into()),
            Some("vdc".into()),
            Some("ext4".into()),
            None
        )
    );
    for w in [
        "sdk1: vdc1 can't be read at byte 0 (",
        "so it isn't known whether its ext4 \"data\" is still on /dev/vdc;",
        "mounted nowhere when the dump was made",
        "this may be its only copy",
        "--accept-empty sdk1",
    ] {
        assert!(p[0].text.contains(w), "{w:?}: {}", p[0].text);
    }
    assert!(only_copy(&v, &t, &["--accept-empty", "sdk1"]).is_empty());
    assert!(only_copy(&v, &t, &["--only", "mount"]).is_empty());
    assert_eq!(only_copy(&v, &t, &["--only", "format"]).len(), 1);

    // Both disks have a serial: another one is another disk, whatever is
    // on it; the same one may be the source's.
    let mut named = v.clone();
    let disks = named
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut);
    for d in disks.unwrap() {
        if d.get_str("name") == Some("sdk") {
            d.put("serial", "OLD-1");
        }
    }
    t.file("/sys/block/vdc/serial", "NEW-1\n");
    assert!(only_copy(&named, &t, &[]).is_empty());
    t.file("/sys/block/vdc/serial", "OLD-1\n");
    assert_eq!(only_copy(&named, &t, &[]).len(), 1);

    // The whole disk can't be read, so nothing says what partitions it has.
    for gone in [false, true] {
        let t = rescue_of(
            &src,
            &format!("rescue-unread-disk-{gone}"),
            &vec![0u8; 72 * MIB],
        );
        if gone {
            std::fs::remove_file(t.p("/dev/vdc")).unwrap();
        } else {
            bad(&t, "/dev/vdc", 0);
        }
        let p = only_copy(&v, &t, &[]);
        assert_eq!(p.len(), 1, "{gone}: {p:?}");
        let why = if gone {
            "vdc can't be opened ("
        } else {
            "vdc can't be read at byte 0 ("
        };
        assert!(
            p[0].str_field("unread").unwrap().starts_with(why),
            "{:?}",
            p[0]
        );
    }

    // It is recognised all the same: as before, with no `unread`.
    let t = rescue_of(&src, "rescue-unread-elsewhere", &img);
    bad(&t, "/dev/vdc1", 65_536);
    bad(&t, "/dev/vdc", 0);
    let p = only_copy(&v, &t, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].text
            .contains("is on /dev/vdc1 right now, as the dump found it"),
        "{}",
        p[0].text
    );
    assert_eq!(p[0].str_field("unread"), None);
    // Its place is all read, and blank; the bad sector is the disk's, or
    // another partition's.
    let blank = mbr_disk(&vec![0u8; 4096]);
    let t = rescue_of(&src, "rescue-unread-blank", &blank);
    t.partition("vdc", "vdc2", "253:34", 2, START + SECTORS, 2048, &blank);
    bad(&t, "/dev/vdc", 65_536);
    bad(&t, "/dev/vdc2", 0);
    assert!(only_copy(&v, &t, &[]).is_empty());
}

/// The only copy is on the disk itself, beside what is left of an older GPT
/// that lists nothing (`wholedisk`): a place there that can't be read is asked
/// about too, whatever table the disk has.  The dump says what it couldn't
/// read there, as of a disk with no table.
#[test]
fn the_only_copy_over_an_old_table_that_cant_be_read_is_asked_about() {
    use crate::parttable::build::{GptSpec, write_gpt};
    let mut img = vec![0u8; 72 * MIB];
    let guid = "11111111-2222-3333-4444-555555555555";
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: guid,
            parts: vec![],
        },
    );
    img[512..1024].fill(0);
    let fs = crate::probe::btrfs::sample::image("data", 0x1);
    super::put(&mut img, 128, &fs[0x10000..0x11000]);
    let blank = vec![0u8; 72 * MIB];
    let src = machine("unbacked-unread-itself", "", "");
    src.disk("sdk", "8:160", &img, 512);
    let v = run(&src, true, FakeRunner::default());
    let sdk = Layout::from_json(v.clone()).unwrap();
    let sdk = sdk.disk("sdk").unwrap();
    assert!(sdk.table.is_none() && sdk.content.get_str("type") == Some("btrfs"));

    let t = rescue_of(&src, "rescue-itself", &blank);
    t.file("/dev/vdc", &img);
    let p = only_copy(&v, &t, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].str_field("unread"), None);
    assert!(p[0].text.contains("is on /dev/vdc right now"), "{p:?}");
    crate::bytes::fail_read(&t.p("/dev/vdc"), 65_536);
    let p = only_copy(&v, &t, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    let unread = p[0].str_field("unread").unwrap();
    assert!(unread.starts_with("vdc can't be read at byte 65536 ("), "{unread}");
    // Another disk's there, all read.
    let t = rescue_of(&src, "rescue-itself-blank", &blank);
    assert!(only_copy(&v, &t, &[]).is_empty());

    crate::bytes::fail_read(&src.p("/dev/sdk"), 65_536);
    let w = super::warning_texts(&run(&src, true, FakeRunner::default()));
    let w: Vec<&String> = w.iter().filter(|w| w.starts_with("/dev/sdk: ")).collect();
    assert_eq!(w.len(), 1, "{w:?}");
    assert!(w[0].contains("can't be read at byte 65536 ("), "{w:?}");
}

/// The disk's table can't all be read, so this system may not show the
/// partition the only copy is on: a GPT whose start is bad (its backup is
/// still read, but Linux makes no partitions from it), a logical partition
/// whose link is.  Asked about, by what the scan of the table met, or by the
/// table alone where it names the partition.  One that is read, and names no
/// such partition, says it isn't there.
#[test]
fn the_only_copy_behind_a_table_that_cant_be_read_is_asked_about() {
    use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
    let fs = data_ext4(1_765_000_000, 100);
    let unread = |v: &Value, t: &Tree| -> Vec<String> {
        let p = only_copy(v, t, &[]);
        p.iter()
            .map(|x| x.str_field("unread").unwrap_or("not unread").to_string())
            .collect()
    };

    let mut gpt = vec![0u8; 72 * MIB];
    write_gpt(
        &mut gpt,
        512,
        &GptSpec {
            disk_guid: "11111111-2222-3333-4444-555555555555",
            parts: vec![(
                "0fc63daf-8483-4772-8e79-3d69d8477de4",
                "aaaaaaaa-0000-0000-0000-000000000001",
                START,
                START + SECTORS - 1,
                0,
                "data",
            )],
        },
    );
    super::put(&mut gpt, START as usize, &fs);
    let src = machine("unbacked-unread-gpt", "", "");
    src.disk("sdk", "8:160", &gpt, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &gpt);
    let v = run(&src, true, FakeRunner::default());
    // vdc with no partitions: its first block (MBR and header), then the
    // second (the entries).
    const LISTED: &str = "vdc's table lists a partition there that this system doesn't show";
    let blank = vec![0u8; 72 * MIB];
    for at in [0, 4096] {
        let t = rescue_of(&src, &format!("rescue-unread-gpt-{at}"), &blank);
        t.file("/dev/vdc", &gpt);
        assert_eq!(unread(&v, &t), [LISTED], "{at}: all read");
        crate::bytes::fail_read(&t.p("/dev/vdc"), at);
        let u = unread(&v, &t);
        assert_eq!(u.len(), 1, "{at}: {u:?}");
        assert!(
            u[0].starts_with(&format!("vdc can't be read at byte {at} (")),
            "{u:?}"
        );
    }

    // Another table, with one partition, elsewhere: nothing is there, unless
    // that one can't be read.
    let mut other = vec![0u8; 72 * MIB];
    mbr_entry(&mut other[..512], 0, 0, 0x83, 4096, 131_072);
    let t = rescue_of(&src, "rescue-unread-elsewhere", &blank);
    t.file("/dev/vdc", &other)
        .partition("vdc", "vdc1", "253:33", 1, 4096, SECTORS, &other);
    assert!(unread(&v, &t).is_empty(), "elsewhere");
    crate::bytes::fail_read(&t.p("/dev/vdc1"), 0);
    let u = unread(&v, &t);
    assert_eq!(u.len(), 1, "{u:?}");
    assert!(u[0].starts_with("vdc1 can't be read at byte 0 ("), "{u:?}");

    // A logical partition: sdk5, in the extended sdk1; vdc's kernel shows
    // vdc1 alone.
    const LINK: usize = 2048;
    let mut mbr = vec![0u8; 72 * MIB];
    mbr_entry(&mut mbr[..512], 0, 0, 0x05, LINK as u32, 140_000);
    mbr_entry(
        &mut mbr[LINK * 512..][..512],
        0,
        0,
        0x83,
        2048,
        SECTORS as u32,
    );
    super::put(&mut mbr, LINK + 2048, &fs);
    // (An old btrfs of the whole disk, still recognised, is no answer.)
    let old = crate::probe::btrfs::sample::image("old", 0x1);
    super::put(&mut mbr, 128, &old[0x10000..0x11000]);
    let src = machine("unbacked-unread-ebr", "", "");
    src.disk("sdk", "8:160", &mbr, 512)
        .partition("sdk", "sdk1", "8:161", 1, LINK as u64, 2, &mbr)
        .partition("sdk", "sdk5", "8:165", 5, LINK as u64 + 2048, SECTORS, &mbr);
    let v = run(&src, true, FakeRunner::default());
    let t = rescue_of(&src, "rescue-unread-ebr", &blank);
    t.file("/dev/vdc", &mbr)
        .partition("vdc", "vdc1", "253:33", 1, LINK as u64, 2, &mbr);
    assert_eq!(unread(&v, &t), [LISTED], "all read");
    crate::bytes::fail_read(&t.p("/dev/vdc"), LINK as u64 * 512);
    let u = unread(&v, &t);
    assert_eq!(u.len(), 1, "{u:?}");
    assert!(
        u[0].starts_with("vdc can't be read at byte 1048576 ("),
        "{u:?}"
    );

    // Sectors of 4096 bytes: the table counts in those, the kernel in 512.
    let mut big = vec![0u8; 72 * MIB];
    write_gpt(
        &mut big,
        4096,
        &GptSpec {
            disk_guid: "11111111-2222-3333-4444-555555555555",
            parts: vec![(
                "0fc63daf-8483-4772-8e79-3d69d8477de4",
                "aaaaaaaa-0000-0000-0000-000000000001",
                START / 8,
                (START + SECTORS) / 8 - 1,
                0,
                "data",
            )],
        },
    );
    super::put(&mut big, START as usize, &fs);
    let src = machine("unbacked-unread-4k", "", "");
    src.disk("sdk", "8:160", &big, 4096)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &big);
    let v = run(&src, true, FakeRunner::default());
    let t = rescue_of(&src, "rescue-unread-4k", &blank);
    t.disk("vdc", "253:32", &big, 4096);
    assert_eq!(unread(&v, &t), [LISTED]);
    // Shown, and blank: it isn't there, whatever else can't be read.
    t.partition("vdc", "vdc1", "253:33", 1, START, SECTORS, &blank)
        .partition("vdc", "vdc2", "253:34", 2, START + SECTORS, 2048, &blank);
    crate::bytes::fail_read(&t.p("/dev/vdc2"), 0);
    assert!(unread(&v, &t).is_empty(), "shown");
    crate::bytes::fail_read(&t.p("/dev/vdc1"), 0);
    assert_eq!(unread(&v, &t).len(), 1);

    // On the whole disk, with no table.
    let src = machine("unbacked-unread-whole", "", "");
    let mut whole = fs.clone();
    whole.resize(72 * MIB, 0);
    src.disk("sdk", "8:160", &whole, 512);
    let v = run(&src, true, FakeRunner::default());
    let t = rescue_of(&src, "rescue-unread-whole", &blank);
    assert!(unread(&v, &t).is_empty(), "blank");
    crate::bytes::fail_read(&t.p("/dev/vdc"), 0);
    let u = unread(&v, &t);
    assert_eq!(u.len(), 1, "{u:?}");
    assert!(u[0].starts_with("vdc can't be read at byte 0 ("), "{u:?}");
}

/// A filesystem of the only copy's type and UUID, whose figures don't say
/// whether an earlier restore made it (a FAT has no creation time, and its
/// space used isn't read): asked about too (`undated`), as one that may be
/// the only copy.  Not where another UUID is there, or nothing.
#[test]
fn an_only_copy_that_cant_be_told_from_a_restores_own_is_asked_about() {
    let fat = |id: u32| {
        mbr_disk(&crate::probe::fat::sample::fat32(
            SECTORS as u32,
            id,
            "DATA",
        ))
    };
    let src = machine("unbacked-undated", "", "");
    let img = fat(0x1234_5678);
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let v = run(&src, true, FakeRunner::default());
    let t = rescue_of(&src, "rescue-undated", &img);
    let p = only_copy(&v, &t, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].str_field("type"), Some("vfat"));
    assert_eq!(p[0].str_field("unread"), None);
    assert!(
        p[0].fields
            .iter()
            .any(|(k, x)| *k == "undated" && *x == Value::from(true)),
        "{p:?}"
    );
    for w in [
        "sdk1: its vfat \"DATA\" is on /dev/vdc1 right now (or one that a restore has made there since: it doesn't show which), but ",
        "this may be its only copy",
        "--accept-empty sdk1",
    ] {
        assert!(p[0].text.contains(w), "{w:?}: {}", p[0].text);
    }
    assert!(only_copy(&v, &t, &["--accept-empty", "sdk1"]).is_empty());
    for (name, img) in [
        ("rescue-undated-other", fat(0x8765_4321)),
        ("rescue-undated-blank", vec![0u8; 72 * MIB]),
    ] {
        let t = rescue_of(&src, name, &img);
        assert!(only_copy(&v, &t, &[]).is_empty(), "{name}");
    }
}
