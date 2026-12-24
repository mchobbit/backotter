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
/// same UUID made anew by an earlier restore (another creation time, or
/// none and less space used), this session's own table there, or a run
/// that wipes and formats nothing.  `--accept-empty sdk1` restores with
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
    // No creation time: by the space used.
    let src0 = machine("unbacked-only-copy-0", "", "");
    let img0 = mbr_disk(&data_ext4(0, 100));
    src0.disk("sdk", "8:160", &img0, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img0);
    let v0 = run(&src0, true, FakeRunner::default());
    let t = rescue_of(&src0, "rescue-only-copy-used", &img0);
    assert_eq!(only_copy(&v0, &t, &[]).len(), 1);
    let t = rescue_of(&src0, "rescue-only-copy-emptier", &mbr_disk(&data_ext4(0, 16000)));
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
        assert_eq!(on(&plain, &t, &[]), [""; 0], "{name}");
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
