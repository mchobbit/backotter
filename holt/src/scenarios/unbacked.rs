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
use crate::fatfs::testimg::{Node, dir, fat16, file};
use crate::json::Value;
use crate::load::codes::{NoteCode, Problem, ProblemCode};
use crate::load::commands::{self, Built};
use crate::load::layout::Layout;
use crate::load::status::{self, State};
use crate::load::target::Mapping;
use crate::load::{Options, Parsed, Stage, parse_args};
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
    only_copy_on(["sda=vdb", "sdk=vdc"], v, t, extra)
}

/// The same with --map MAPS.
fn only_copy_on(maps: [&str; 2], v: &Value, t: &Tree, extra: &[&str]) -> Vec<Problem> {
    let (l, o, sys) = run_on(maps, v, t, extra);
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
fn run_on(maps: [&str; 2], v: &Value, t: &Tree, extra: &[&str]) -> (Layout, Options, Sys) {
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a: Vec<String> = [
        "/run/x/l.json",
        "--map",
        maps[0],
        "--map",
        maps[1],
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

/// An NTFS boot sector (serial 0123456789ABCDEF), in 64 KiB.
fn ntfs() -> Vec<u8> {
    let mut b = vec![0u8; 65536];
    b[3..11].copy_from_slice(b"NTFS    ");
    b[11..13].copy_from_slice(&512u16.to_le_bytes());
    b[13] = 8;
    b[0x28..0x30].copy_from_slice(&(SECTORS - 1).to_le_bytes());
    b[0x48..0x50].copy_from_slice(&0x0123_4567_89ab_cdef_u64.to_le_bytes());
    b[510..512].copy_from_slice(&[0x55, 0xaa]);
    b
}

/// What bko-backup's setup may leave out on a recorded disk (QA 22: a
/// Windows partition, a BSD's beside Linux, a container nothing had open,
/// one with nothing recognised on it) doesn't stop the restore of the rest:
/// the plan makes nothing on its partition and says that it comes back
/// without what was on it.
#[test]
fn what_a_backup_left_out_leaves_its_partition_empty() {
    let src = machine("unbacked-left-out", "", "");
    let img = mbr_disk(&ntfs());
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let v = run(&src, true, FakeRunner::default());
    let member = |ty: &str| {
        crate::json::parse(&format!(
            r#"{{"type": "{ty}", "usage": "raid", "uuid": "a1a1a1a1-0000-4000-8000-000000000001"}}"#
        ))
        .unwrap()
    };
    for (content, says) in [
        (None, "its ntfs isn't made again, its partition is left EMPTY"),
        (
            crate::json::parse(r#"{"type": "ufs", "usage": "filesystem", "uuid": "0123456789abcdef"}"#).ok(),
            "its ufs isn't made again, its partition is left EMPTY",
        ),
        (Some(member("LVM2_member")), "its content doesn't come back"),
        (Some(member("linux_raid_member")), "its content doesn't come back"),
        (Some(member("crypto_LUKS")), "its content don't come back"),
        (Some(Value::Null), "comes back as an empty partition"),
    ] {
        let mut v = v.clone();
        let disks = v.at_mut(&["storage", "disks"]).and_then(Value::as_array_mut).unwrap();
        let sdk = disks.iter_mut().find(|d| d.get_str("name") == Some("sdk")).unwrap();
        let p = sdk.at_mut(&["partitions", "0"]).unwrap();
        assert_eq!(p.str_at(&["content", "type"]), Some("ntfs"));
        if let Some(c) = content {
            p.put("content", c);
        }
        let b = planned_on(&v, "sda");
        assert!(b.problems.is_empty(), "{says}: {:?}", b.problems);
        let notes: Vec<&String> = b.notes.iter().filter(|n| n.starts_with("sdk1: ")).collect();
        assert!(notes.len() == 1 && notes[0].contains(says), "{says}: {notes:?}");
        assert!(!b.filesystems.iter().any(|(d, _, _)| d == "/dev/vdc1"), "{says}");
    }

    // On the disk it is on now, only when told to.
    let t = rescue_of(&src, "rescue-left-out", &img);
    let p = only_copy(&v, &t, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].text.contains("the restore would erase it and leave its partition EMPTY"),
        "{}",
        p[0].text
    );
    assert!(only_copy(&v, &t, &["--accept-empty", "sdk1"]).is_empty());
    let t = rescue_of(&src, "rescue-left-out-blank", &vec![0u8; 72 * MIB]);
    assert!(only_copy(&v, &t, &[]).is_empty());
}

/// A machine with IMG on sdk, its dump, and that with the mark of what
/// bko-backup's setup left out (`left_out`) on sdk1.
fn marked(name: &str, img: &[u8]) -> (Tree, Value, Value) {
    let src = machine(name, "", "");
    src.disk("sdk", "8:160", img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, img);
    let plain = run(&src, true, FakeRunner::default());
    let mut marked = plain.clone();
    let disks = marked.at_mut(&["storage", "disks"]).and_then(Value::as_array_mut).unwrap();
    let sdk = disks.iter_mut().find(|d| d.get_str("name") == Some("sdk")).unwrap();
    // (It says which BitLocker volume it is, as no dump does.)
    let part = crate::bytes::MemSource(img[START as usize * 512..].to_vec());
    let volume = crate::probe::bitlocker(&part);
    let mark = volume.unwrap_or(Value::Bool(true));
    sdk.at_mut(&["partitions", "0"]).unwrap().put("left_out", mark);
    (src, plain, marked)
}

/// A second ESP (Windows's) that bko-backup's setup left out, as its mark
/// in the layout says (QA 22): the boot stage puts nothing into it, so the
/// plan says that it comes back empty, and asks before it erases it on the
/// disk it is on now.  Not on a blank disk, nor where an earlier restore
/// made it anew: a FAT with no file in it.  One without the mark is the
/// boot stage's, and nothing is said.
#[test]
fn a_left_out_esp_is_said_and_asked_about() {
    let esp = |files: &[Node]| {
        let mut img = mbr_disk(&fat16(32768, 0xabcd_1234, "SYSTEM", files));
        img[446 + 4] = 0xef;
        img
    };
    let windows = esp(&[dir("EFI", vec![dir("Microsoft", vec![file("bootmgfw.efi", "MZ")])])]);
    let (src, plain, marked) = marked("unbacked-left-out-esp", &windows);
    let here = rescue_of(&src, "rescue-left-out-esp", &windows);
    let said = |v: &Value| {
        let b = planned_on(v, "sda");
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        b.notes.iter().filter(|n| n.starts_with("sdk1: ")).cloned().collect::<Vec<_>>()
    };
    assert!(said(&plain).is_empty(), "{:?}", said(&plain));
    assert!(only_copy(&plain, &here, &[]).is_empty());

    let notes = said(&marked);
    assert!(
        notes.len() == 1 && notes[0].contains("its vfat \"SYSTEM\" is made anew, EMPTY"),
        "{notes:?}"
    );
    let p = only_copy(&marked, &here, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].text.contains("sdk1: its vfat \"SYSTEM\" is on /dev/vdc1 right now"),
        "{}",
        p[0].text
    );
    assert!(only_copy(&marked, &here, &["--accept-empty", "sdk1"]).is_empty());
    for (name, img) in [
        ("rescue-left-out-esp-blank", vec![0u8; 72 * MIB]),
        ("rescue-left-out-esp-remade", esp(&[])),
    ] {
        let t = rescue_of(&src, name, &img);
        assert!(only_copy(&marked, &t, &[]).is_empty(), "{name}");
    }
}

/// A JFS on the disk it was dumped from: nothing in it says whether an
/// earlier restore made it, so the note alone says that it comes back
/// empty, but for one that bko-backup's setup left out, which the plan asks
/// about.
#[test]
fn a_left_out_filesystem_is_asked_about_in_doubt() {
    let mut fs = vec![0u8; 0x8100];
    fs[0x8000..0x8004].copy_from_slice(b"JFS1");
    fs[0x8004] = 2;
    fs[0x8000 + 136..0x8000 + 152].fill(0x77);
    let img = mbr_disk(&fs);
    let (src, plain, marked) = marked("unbacked-left-out-jfs", &img);
    let here = rescue_of(&src, "rescue-left-out-jfs", &img);
    assert_eq!(only_copy(&plain, &here, &[]).len(), 0);
    assert_eq!(only_copy(&marked, &here, &[]).len(), 1);
}

/// `mbr_disk(FS)`, its table signed SIG.
fn signed(sig: u32, fs: &[u8]) -> Vec<u8> {
    let mut img = mbr_disk(fs);
    img[440..444].copy_from_slice(&sig.to_le_bytes());
    img
}

/// Mac OS's HFS+, which bko-holt doesn't recognise.
fn hfsplus() -> Vec<u8> {
    let mut b = vec![0u8; 2048];
    b[1024..1026].copy_from_slice(b"H+");
    b
}

/// An XFS with FREE free blocks.
fn xfs(free: u64) -> Vec<u8> {
    let mut x = crate::probe::xfs::sample::image("data");
    x[144..152].copy_from_slice(&free.to_be_bytes());
    x
}

/// What setup left out is asked about whatever it was, and so is anything
/// else that is in its place by now, by that place.  Not where nothing is,
/// or only swap, nor on another disk; nor the same BitLocker volume or closed
/// LUKS container, of which the plan only says that they come back empty.
#[test]
fn what_setup_left_out_is_asked_about_whatever_it_is() {
    const DISK: u32 = 0x5eed_0002;
    let bitlocker = |id: u8| {
        let mut b = vec![0u8; 8192];
        b[176..184].copy_from_slice(&4096u64.to_le_bytes());
        b[510..512].copy_from_slice(&[0x55, 0xaa]);
        for at in [3, 4096] {
            b[at..at + 8].copy_from_slice(b"-FVE-FS-");
        }
        b[4096 + 80..4096 + 96].fill(id);
        b
    };
    let member = crate::probe::md::sample::v1(1 << 20, 4096, "deb13:0", 1, 0, 0);
    let luks = crate::probe::luks::sample::luks2(&uuid(0x55), "");
    let made = |mkfs: u32| data_ext4(mkfs, 100);
    let its = |ty: &str| format!("sdk1: its {ty} is on /dev/vdc1 right now, and bko-backup left it out");
    let there = "sdk1: something bko-holt doesn't recognise is on /dev/vdc1 right now, where it was, and bko-backup left it out";
    let new = |what: &str| format!("/dev/vdc1: the backup doesn't have what is on /dev/vdc1 right now ({what})");
    let unknown = "/dev/vdc1: bko-holt doesn't recognise what is on /dev/vdc1 right now, so it can't tell whether the backup has it".to_string();
    for (name, then, now, asked) in [
        ("hfsplus", hfsplus(), hfsplus(), Some(there.to_string())),
        ("xfs-emptier", xfs(1000), xfs(1001), Some(its("xfs \"data\""))),
        ("ext4-remade", made(1), made(2), Some(its("ext4 \"data\""))),
        ("ntfs-now-ext4", ntfs(), made(1), Some(new("ext4 \"data\""))),
        ("ntfs-now-hfsplus", ntfs(), hfsplus(), Some(unknown.clone())),
        ("md-member", member.clone(), member, Some(its("md array member \"deb13:0\""))),
        ("ext4-now-luks", made(1), luks.clone(), Some(new("LUKS container"))),
        ("luks", luks.clone(), luks.clone(), None),
        ("bitlocker", bitlocker(1), bitlocker(1), None),
        ("another-bitlocker", bitlocker(1), bitlocker(2), Some(new("BitLocker volume"))),
        ("hfsplus-now-bitlocker", hfsplus(), bitlocker(1), Some(new("BitLocker volume"))),
        ("bitlocker-now-hfsplus", bitlocker(1), hfsplus(), Some(unknown.clone())),
        ("bitlocker-now-luks", bitlocker(1), luks, Some(new("LUKS container"))),
        ("hfsplus-now-swap", hfsplus(), crate::probe::misc::sample::swap(16, ""), None),
        ("hfsplus-now-blank", hfsplus(), Vec::new(), None),
    ] {
        let (src, plain, marked) = marked(&format!("left-out-{name}"), &signed(DISK, &then));
        let here = rescue_of(&src, &format!("rescue-left-out-{name}"), &signed(DISK, &now));
        assert!(only_copy(&plain, &here, &[]).is_empty(), "{name}");
        let p = only_copy(&marked, &here, &[]);
        assert_eq!(p.len(), usize::from(asked.is_some()), "{name}: {p:?}");
        let Some(says) = asked else { continue };
        assert!(p[0].text.starts_with(&says), "{name}: {}", p[0].text);
        let (dev, by) = if says.starts_with("sdk1") { ("sdk1", "setup") } else { ("/dev/vdc1", "found") };
        assert!(p[0].text.contains(&format!("--accept-empty {dev} ")), "{name}: {}", p[0].text);
        // (load makes no NTFS, and nothing on a member that nothing is on.)
        let or = p[0].text.contains(", or the empty one that an earlier restore made there, and the restore would");
        assert_eq!(or, ["xfs-emptier", "ext4-remade"].contains(&name), "{name}: {}", p[0].text);
        let f = |k: &str| p[0].str_field(k);
        assert_eq!((f("dev"), f("target"), f("by")), (Some(dev), Some("vdc"), Some(by)));
        for (yes, left) in [(dev, 0), ("sda1", 1)] {
            assert_eq!(only_copy(&marked, &here, &["--accept-empty", yes]).len(), left, "{name}");
        }
        // This run wipes nothing there.
        assert!(only_copy(&marked, &here, &["--only", "mount"]).is_empty(), "{name}");
    }
    let (src, _, v) = marked("left-out-swapped", &signed(DISK, &ntfs()));
    // (Without root nothing can be read.)
    let here = rescue_of(&src, "rescue-left-out-no-root", &signed(DISK, &ntfs()));
    let (l, o, _) = run_on(["sda=vdb", "sdk=vdc"], &v, &here, &[]);
    let sys = Sys::new(here.root(), Box::new(FakeRunner::default()), false);
    let p = crate::load::plan::check(&l, &o, &sys).problems.0;
    assert!(p.iter().all(|p| p.code != ProblemCode::OnlyCopy), "{p:?}");
    // Its disk given to the system's instead: erased all the same.
    for (now, says) in [(ntfs(), its("ntfs")), (hfsplus(), unknown)] {
        let here = rescue_of(&src, "rescue-left-out-swapped", &signed(DISK, &now));
        let p = only_copy_on(["sda=vdc", "sdk=vdb"], &v, &here, &[]);
        assert!(p.len() == 1 && p[0].text.starts_with(&says), "{p:?}");
        assert_eq!(p[0].str_field("target"), Some("vdc"));
    }
}

/// Only a run that would erase it asks: one that wipes its disk, or makes
/// something anew on that.  One without --erase that finds all it would make
/// goes on, and leaves it as it is.
#[test]
fn what_setup_left_out_is_asked_about_when_it_would_be_erased() {
    const DISK: u32 = 0x5eed_000b;
    for (name, fs, asks) in [
        // (format can't make that.)
        ("ntfs", ntfs(), ["partition"].as_slice()),
        ("ext4", data_ext4(1, 100), &["partition", "format"]),
    ] {
        let img = signed(DISK, &fs);
        let (src, _, v) = marked(&format!("left-out-erased-{name}"), &img);
        let here = rescue_of(&src, &format!("rescue-left-out-erased-{name}"), &img);
        for stage in ["partition", "assemble", "format", "mount", "restore", "boot", "close"] {
            let p = only_copy(&v, &here, &["--repo", "/r", "--only", stage]);
            assert_eq!(p.len(), usize::from(asks.contains(&stage)), "{name} {stage}: {p:?}");
        }
        let kept = |t: &Tree, extra: &[&str]| {
            let (l, mut o, sys) = run_on(["sda=vdb", "sdk=vdc"], &v, t, extra);
            o.erase.clear();
            let p = crate::load::plan::check(&l, &o, &sys).problems.0;
            p.iter().filter(|p| p.code == ProblemCode::OnlyCopy).count()
        };
        // Its partition was moved: this run writes a new table.
        let moved = rescue_of(&src, &format!("rescue-left-out-moved-{name}"), &[0; 1024]);
        let mut img = [&img[..], &[0; MIB]].concat();
        img.copy_within(START as usize * 512..START as usize * 512 + fs.len(), (START as usize + 2048) * 512);
        img[454..458].copy_from_slice(&(START as u32 + 2048).to_le_bytes());
        moved
            .disk("vdc", "253:32", &img, 512)
            .partition("vdc", "vdc1", "253:33", 1, START + 2048, SECTORS, &img);
        for extra in [&[][..], &["--repo", "/r", "--through", "boot"], &["--through", "mount"]] {
            assert_eq!((kept(&here, extra), kept(&moved, extra)), (0, 1), "{name} {extra:?}");
        }
    }
}

/// A target that isn't the disk something was left out on isn't asked about,
/// whatever it holds.  One without a serial number is told by its table's
/// identifier, and where it has no partitions either, by its size.
#[test]
fn what_setup_left_out_is_asked_about_on_its_own_disk() {
    const DISK: u32 = 0x5eed_000a;
    let (src, plain, mut v) = marked("left-out-disk", &signed(DISK, &ntfs()));
    // (It answers for whatever will be there.)
    for (name, place) in [("/dev/vdc1", true), ("/dev/vdc:2048", true), ("/dev/vdd1", false), ("/dev/vdc 1", false)] {
        assert_eq!((takes(&v, name), takes(&plain, name)), (place, false), "{name}");
    }
    let (_, _, mut unsigned) = marked("left-out-disk-unsigned", &signed(0, &ntfs()));
    // The backup has what was on sdk2, which is deleted by now.
    for v in [&mut v, &mut unsigned] {
        second_on_sdk(v, &format!(r#""content": {{"type": "ext4", "uuid": "{}"}}"#, uuid(0x66)));
    }
    // Something else is in its place, which doesn't say whose it is.
    let there = |sig: u32| signed(sig, &hfsplus());
    let empty = |sig: u32| {
        let mut img = there(sig);
        img[446..510].fill(0);
        img
    };
    let bare = [vec![0; 512], there(0)[512..].to_vec()].concat();
    let larger = |img: &[u8]| [img, &[0; 1 << 20]].concat();
    let mut both = bare.clone();
    let second = (START + SECTORS) as usize * 512;
    both[second..second + 2048].copy_from_slice(&hfsplus());
    // What is there may be a part of this.
    let mut whole = both.clone();
    let fs = data_ext4(1, 100);
    whole[..fs.len()].copy_from_slice(&fs);
    let [one, two] = [START, START + SECTORS].map(|n| format!("/dev/vdc:{n}"));
    for (name, v, now, asked) in [
        ("its", &v, there(DISK), &["/dev/vdc1"][..]),
        ("another", &v, there(DISK + 1), &[]),
        ("another-bare", &v, larger(&bare), &[]),
        // (An MBR without one has 0.)
        ("another-unsigned", &unsigned, larger(&there(0)), &[]),
        ("bare", &v, bare, &[&*one]),
        ("both", &v, both, &[&*one, &two]),
        ("empty", &v, empty(DISK + 1), &[&*one]),
        ("whole", &v, whole, &["/dev/vdc"]),
    ] {
        let here = rescue_of(&src, &format!("rescue-left-out-{name}"), &[0; 1024]);
        here.disk("vdc", "253:32", &now, 512);
        let p = only_copy(v, &here, &[]);
        let devs: Vec<&str> = p.iter().filter_map(|p| p.str_field("dev")).collect();
        assert_eq!(devs, asked, "{name}: {p:?}");
    }
    // The system's disk, by its serial number, that has a copy of it now.
    let serial = Value::from("S-1");
    v.at_mut(&["storage", "disks", "0"]).unwrap().put("serial", serial);
    let here = rescue_of(&src, "rescue-left-out-copy", &[0; 1024]);
    let copy = signed(DISK, &ntfs());
    here.disk("vdb", "253:16", &copy, 512)
        .partition("vdb", "vdb1", "253:17", 1, START, SECTORS, &copy)
        .file("/sys/block/vdb/serial", "S-1\n");
    let p = only_copy(&v, &here, &[]);
    assert!(p.len() == 1 && p[0].text.starts_with("sdk1: its ntfs is on /dev/vdb1 "), "{p:?}");
    // Behind a partition that --fit makes larger: where it was, not where the
    // new one begins.
    let mut img = signed(DISK, &data_ext4(1, 100));
    let (src, mut v, _) = marked("left-out-behind", &img);
    second_on_sdk(&mut v, r#""content": null, "left_out": true"#);
    img[second..second + 2048].copy_from_slice(&hfsplus());
    let here = rescue_of(&src, "rescue-left-out-behind", &[img, vec![0; 32 * MIB]].concat());
    for fit in [&[][..], &["--fit", "sdk=fill"]] {
        let p = only_copy(&v, &here, &[&["--accept-empty", "sdk1"], fit].concat());
        assert!(p.len() == 1 && p[0].str_field("dev") == Some("sdk2"), "{fit:?}: {p:?}");
    }
}

/// A second partition on V's sdk, with MORE.
fn second_on_sdk(v: &mut Value, more: &str) {
    let disks = v.at_mut(&["storage", "disks"]).and_then(Value::as_array_mut).unwrap();
    let sdk = disks.iter_mut().find(|d| d.get_str("name") == Some("sdk")).unwrap();
    let entry = format!(
        r#"{{"name": "sdk2", "path": "/dev/sdk2", "number": 2, "type": "0x83", "start_lba": {}, "sectors": 8192,
            "holders": [], "mounted_at": [], {more}}}"#,
        START + SECTORS
    );
    let parts = sdk.at_mut(&["partitions"]).and_then(Value::as_array_mut).unwrap();
    parts.push(crate::json::parse(&entry).unwrap());
}

/// What load makes of V with MAPS, each a disk and its target, and ARGS.
fn built(v: &Value, maps: &[[&str; 2]], args: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = std::iter::once(&"l.json").chain(args).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = parse_args(&args) else { unreachable!() };
    let pairs = maps.iter().map(|[d, t]| (d.to_string(), t.to_string())).collect();
    commands::build(&l, &o, &Mapping { pairs, ..Mapping::default() })
}

/// Whether --accept-empty takes NAME, with sdk's target vdc.
fn takes(v: &Value, name: &str) -> bool {
    let b = built(v, &[["sda", "vdb"], ["sdk", "vdc"]], &["--accept-empty", name]);
    !b.problems.iter().any(|p| p.starts_with("--accept-empty"))
}

/// ENTRY added to V's list AT, over sdk1.
fn over_sdk1(v: &mut Value, at: &[&str], entry: &str) {
    let new = |t: &str| crate::json::parse(t).unwrap();
    for n in 1..=at.len() {
        if v.at(&at[..n]).is_none_or(Value::is_null) {
            let list = if n == at.len() { "[]" } else { "{}" };
            v.at_mut(&at[..n - 1]).unwrap().put(at[n - 1], new(list));
        }
    }
    v.at_mut(at).and_then(Value::as_array_mut).unwrap().push(new(entry));
}

/// One that lies on something else (an md array, a partition of it, a
/// volume, an open LUKS container, a pool's dataset) is asked about where a
/// target holds that.
#[test]
fn what_setup_left_out_on_an_array_or_a_volume_is_asked_about() {
    let member = crate::probe::md::sample::v1(1 << 20, 4096, "deb13:0", 1, 0, 0);
    let pv = crate::probe::lvm::sample::pv(512, 1 << 20);
    let luks = crate::probe::luks::sample::luks2(&uuid(0x55), "");
    let label = crate::json::parse(
        r#"{"version": 5000, "name": "tank", "state": 0, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/sdk1", "ashift": 12}}"#,
    )
    .unwrap();
    let vdev = crate::probe::zfs::pack::vdev(64 * MIB, &label);
    let fs = r#"{"type": "ext4", "usage": "filesystem", "uuid": "33333333-3333-3333-3333-333333333333", "label": "data"}"#;
    let on = |name: &str, more: &str| {
        format!(
            r#"{{"name": "{name}", "path": "/dev/{name}", "links": [], "size_bytes": 4194304, "slaves": ["sdk1"],
                "holders": [], "mounted_at": [], {more}}}"#
        )
    };
    let whole = format!(r#""partition_table": null, "partitions": [], "content": {fs}, "left_out": true"#);
    let raid1 = r#""md": {"level": "raid1", "raid_disks": 1, "metadata_version": "1.2", "members": [{"device": "sdk1", "slot": "0", "state": "in_sync"}]}"#;
    let md: &[&str] = &["storage", "md_arrays"];
    let dm: &[&str] = &["storage", "dm_devices"];
    let on_md = "it was on is on /dev/vdc1 right now";
    for (what, img, at, entry, dev, says) in [
        ("array", &member, md, on("md0", &format!("{whole}, {raid1}")), "md0", "md array"),
        (
            "partition of an array",
            &member,
            md,
            on(
                "md0",
                &format!(
                    r#""partition_table": {{"type": "dos"}}, "content": null, {raid1}, "partitions": [{{"name": "md0p1", "path": "/dev/md0p1", "number": 1, "type": "0x83",
                        "start_lba": 2048, "sectors": 4096, "holders": [], "mounted_at": [], "content": {fs}, "left_out": true}}]"#
                ),
            ),
            "md0p1",
            "md array",
        ),
        (
            "volume",
            &pv,
            dm,
            on(
                "dm-5",
                &format!(r#"{whole}, "dm": {{"dm_name": "vg0-root", "target": "lvm", "vg": "vg0", "lv": "root", "lv_layer": null}}"#),
            ),
            "vg0/root",
            "LVM physical volume",
        ),
        (
            "open LUKS container",
            &luks,
            dm,
            on("dm-6", &format!(r#"{whole}, "dm": {{"dm_name": "data", "target": "crypt"}}"#)),
            "mapper/data",
            "LUKS container",
        ),
        (
            "dataset",
            &vdev,
            &["storage", "zfs", "tools", "datasets"][..],
            r#"{"name": "tank/old", "type": "filesystem", "mountpoint": "/tank/old", "canmount": "on", "mounted": "no", "left_out": true}"#.to_string(),
            "tank/old",
            "ZFS pool",
        ),
    ] {
        let src = machine("left-out-over", "", "");
        let img = signed(0x5eed_0002, img);
        src.disk("sdk", "8:160", &img, 512)
            .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
        let mut v = run(&src, true, FakeRunner::default());
        over_sdk1(&mut v, at, &entry);
        let here = rescue_of(&src, "rescue-left-out-over", &img);
        let p = only_copy(&v, &here, &[]);
        assert_eq!(p.len(), 1, "{what}: {p:?}");
        assert!(
            p[0].text.starts_with(&format!("{dev}: the {says} {on_md}")),
            "{what}: {}",
            p[0].text
        );
        assert_eq!((p[0].str_field("dev"), p[0].str_field("target")), (Some(dev), Some("vdc")));
        assert!(only_copy(&v, &here, &["--accept-empty", dev]).is_empty(), "{what}");
        let blank = rescue_of(&src, "rescue-left-out-over-blank", &vec![0u8; 72 * MIB]);
        assert!(only_copy(&v, &blank, &[]).is_empty(), "{what}");
    }
    // What this session's partition stage began to make there is load's, also
    // with --fit.
    let img = signed(0x5eed_0002, &pv);
    let src = machine("left-out-over", "", "");
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let mut v = run(&src, true, FakeRunner::default());
    let volume = r#""dm": {"dm_name": "vg0-root", "target": "lvm", "vg": "vg0", "lv": "root", "lv_layer": null}"#;
    over_sdk1(&mut v, dm, &on("dm-5", &format!("{whole}, {volume}")));
    let larger = [&img[..], &vec![0; 8 * MIB]].concat();
    for fit in [&[][..], &["--fit", "sdk=fill"]] {
        let here = rescue_of(&src, "rescue-left-out-made", &larger);
        assert_eq!(only_copy(&v, &here, fit).len(), 1, "{fit:?}");
        let (l, o, sys) = run_on(["sda=vdb", "sdk=vdc"], &v, &here, fit);
        for (path, text) in crate::load::target::prepare(&l, &o, &sys).mapping.records {
            here.file(&path, text);
        }
        assert!(only_copy(&v, &here, fit).is_empty(), "{fit:?}");
    }
    // What was in a container is asked about where it is itself, first, and
    // where that is.
    let img = signed(0x5eed_0002, &luks);
    let src = machine("left-out-over", "", "");
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let mut v = run(&src, true, FakeRunner::default());
    over_sdk1(&mut v, dm, &on("dm-6", &format!(r#"{whole}, "dm": {{"dm_name": "data", "target": "crypt"}}"#)));
    let here = rescue_of(&src, "rescue-left-out-over", &img);
    let shut = signed(1, &data_ext4(1, 100));
    here.disk("vdb", "253:16", &shut, 512)
        .partition("vdb", "vdb1", "253:17", 1, START, SECTORS, &shut);
    let p = only_copy_on(["sda=vdc", "sdk=vdb"], &v, &here, &[]);
    let says = "mapper/data: its ext4 \"data\" is on /dev/vdb1, on /dev/vdc1 right now";
    assert!(p.len() == 1 && p[0].text.starts_with(says), "{p:?}");
    // ZFS partitions an array it is given whole.
    let img = signed(0x5eed_0002, &member);
    let src = machine("left-out-array-pool", "", "");
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let mut v = run(&src, true, FakeRunner::default());
    let pool = r#"{"type": "zfs_member", "usage": "filesystem", "uuid": "900", "label": "tank"}"#;
    let part = format!(
        r#""partition_table": {{"type": "gpt"}}, "content": null, {raid1}, "partitions": [{{"name": "md0p1", "path": "/dev/md0p1", "number": 1,
            "start_lba": 2048, "sectors": 4096, "holders": [], "mounted_at": [], "content": {pool}}}]"#
    );
    over_sdk1(&mut v, md, &on("md0", &part));
    let zfs = |k: &'static str| ["storage", "zfs", k];
    let label = r#"{"name": "tank", "pool_guid": 900, "state": 0, "member_devices": ["md0p1"]}"#;
    over_sdk1(&mut v, &zfs("pools_from_labels"), label);
    let old = r#"{"name": "tank/old", "type": "filesystem", "mountpoint": "/tank/old", "canmount": "on", "mounted": "no", "left_out": true}"#;
    over_sdk1(&mut v, &["storage", "zfs", "tools", "datasets"], old);
    let p = only_copy(&v, &rescue_of(&src, "rescue-left-out-array-pool", &img), &[]);
    let says = format!("tank/old: the md array {on_md}");
    assert!(p.len() == 1 && p[0].text.starts_with(&says), "{p:?}");
}

/// Everything left out in one pool (Docker's layers: hundreds) goes with the
/// pool's devices, so it is one question, with one name to answer it.
#[test]
fn what_setup_left_out_in_a_pool_is_asked_about_at_once() {
    let label = crate::json::parse(
        r#"{"version": 5000, "name": "tank", "state": 0, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/sdk1", "ashift": 12}}"#,
    )
    .unwrap();
    let img = signed(0x5eed_0002, &crate::probe::zfs::pack::vdev(64 * MIB, &label));
    let src = machine("left-out-in-a-pool", "", "");
    src.disk("sdk", "8:160", &img, 512)
        .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
    let mut v = run(&src, true, FakeRunner::default());
    let mut sets = vec!["tank/vm".to_string(), "tank/a".into(), "tank/a/under".into()];
    sets.extend((0..6).map(|n| format!("tank/docker/{n}")));
    for (name, ty) in sets.iter().zip(std::iter::once("volume").chain(std::iter::repeat("filesystem"))) {
        let size = match &**name {
            "tank/a" => 98_304,
            "tank/docker/0" => 5 << 20,
            _ => 0,
        };
        let size = Some(size).filter(|n| *n > 0).map_or("null".into(), |n: u64| n.to_string());
        let set = format!(r#"{{"name": "{name}", "type": "{ty}", "mounted": "no", "referenced": {size}, "left_out": true}}"#);
        over_sdk1(&mut v, &["storage", "zfs", "tools", "datasets"], &set);
    }
    let here = rescue_of(&src, "rescue-left-out-in-a-pool", &img);
    let p = only_copy(&v, &here, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    // (One without files has that much, or one with a few.)
    let all = "tank/vm, tank/a (96 KiB: maybe empty), tank/docker/0 (5 MiB), tank/docker/1, tank/docker/2 and 3 more";
    for says in ["tank/vm: the ZFS pool ", &format!(" and bring {all} back EMPTY; "), "--accept-empty tank/vm "] {
        assert!(p[0].text.contains(says), "{says:?}: {}", p[0].text);
    }
    assert_eq!((p[0].str_field("dev"), p[0].field("more")), (Some("tank/vm"), Some(&Value::from(7))));
    for (named, answers) in [("tank/vm", true), ("tank/a", false), ("tank/docker/5", false)] {
        let left = only_copy(&v, &here, &["--accept-empty", named]);
        assert_eq!(left.is_empty(), answers, "{named}");
        assert_eq!(takes(&v, named), answers, "{named}");
    }
}

/// RESCUE with a mapping or an array of its own on vdc: the kernel shows no
/// partition of it.
fn unseen(rescue: Tree) -> Tree {
    std::fs::remove_dir_all(rescue.p("/sys/block/vdc/vdc1")).unwrap();
    std::fs::remove_file(rescue.p("/dev/vdc1")).unwrap();
    rescue
}

/// What setup left out is found by the target's own table where the kernel
/// shows none of its partitions.
#[test]
fn what_setup_left_out_is_asked_about_on_a_disk_in_use_here() {
    let luks = crate::probe::luks::sample::luks2(&uuid(0x55), "");
    let unknown = "something bko-holt doesn't recognise is on /dev/vdc1 right now, where it was";
    for (name, fs, asked) in [
        ("ntfs", ntfs(), Some("its ntfs is on /dev/vdc1 right now")),
        ("hfsplus", hfsplus(), Some(unknown)),
        ("luks", luks, None),
    ] {
        let img = signed(0x5eed_0002, &fs);
        let (src, _, marked) = marked(&format!("left-out-unseen-{name}"), &img);
        let here = unseen(rescue_of(&src, &format!("rescue-left-out-unseen-{name}"), &img));
        let p = only_copy(&marked, &here, &[]);
        assert_eq!(p.len(), usize::from(asked.is_some()), "{name}: {p:?}");
        let says = |x: &&str| p[0].text.starts_with(&format!("sdk1: {x}"));
        assert!(asked.as_ref().is_none_or(says), "{name}: {p:?}");
        assert!(only_copy(&marked, &here, &["--accept-empty", "sdk1"]).is_empty(), "{name}");
    }
}

/// Mapping DM over SLAVES on T, with its NAME, its UUID and what it holds.
fn mapping(t: &Tree, dm: &str, name: &str, uuid: &str, slaves: &[&str], img: &[u8]) {
    let b = format!("/sys/block/{dm}");
    t.disk(dm, &format!("253:{}", &dm[3..]), img, 512)
        .file(&format!("{b}/dm/name"), format!("{name}\n"))
        .file(&format!("{b}/dm/uuid"), format!("{uuid}\n"));
    for s in slaves {
        t.file(&format!("{b}/slaves/{s}"), "")
            .file(&format!("/sys/block/{s}/holders/{dm}"), "");
    }
}

/// The same on a partition of a multipath disk or of a dmraid array, sdk and
/// sdl under it.  The kernel shows no partition of those, so the layout has
/// nothing of what they hold; either disk is asked about all the same, by its
/// place where nothing says what it is.
#[test]
fn what_setup_left_out_on_a_multipath_disk_is_asked_about() {
    const PATHS: [&str; 2] = ["mpath-3600", "part1-mpath-3600"];
    const STRIPE: [&str; 2] = ["DMRAID-abc", "part1-DMRAID-abc"];
    let label = crate::json::parse(
        r#"{"version": 5000, "name": "tank", "state": 1, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/dm-1", "ashift": 12}}"#,
    )
    .unwrap();
    let pool = crate::probe::zfs::pack::vdev(64 * MIB, &label);
    let member = crate::probe::md::sample::v1(1 << 20, 4096, "deb13:0", 1, 0, 0);
    let pv = crate::probe::lvm::sample::pv(512, 1 << 20);
    let luks = crate::probe::luks::sample::luks2(&uuid(0x55), "");
    let data = data_ext4(1, 100);
    let it = |its: &str| Some(format!("mapper/disk1: its {its} is on /dev/vdc1 right now"));
    let there = || Some("/dev/vdc1: bko-holt doesn't recognise what is on /dev/vdc1 right now, so it can't tell whether the backup has it".to_string());
    // BARE: load would refuse its content, so only the mark has that.
    for (what, ids, fs, bare, asked) in [
        ("ext4", PATHS, &data, false, it("ext4 \"data\"")),
        ("ntfs", PATHS, &ntfs(), true, it("ntfs")),
        ("md member", PATHS, &member, false, it("md array member \"deb13:0\"")),
        ("pool", PATHS, &pool, true, it("ZFS pool \"tank\"")),
        ("hfsplus", PATHS, &hfsplus(), false, there()),
        ("striped ext4", STRIPE, &data, false, there()),
        ("closed LUKS", PATHS, &luks, false, None),
        ("striped LUKS", STRIPE, &luks, false, there()),
    ] {
        // (Nowhere on a disk of a stripe is it whole.)
        let on_disk = if ids == STRIPE { vec![1u8; 4096] } else { fs.clone() };
        let img = signed(0x5eed_0002, &on_disk);
        let src = machine("left-out-paths", "", "");
        src.disk("sdk", "8:160", &img, 512).disk("sdl", "8:176", &img, 512);
        let map = signed(0x5eed_0002, fs);
        let part = &map[START as usize * 512..(START + SECTORS) as usize * 512];
        mapping(&src, "dm-0", "disk", ids[0], &["sdk", "sdl"], &map);
        mapping(&src, "dm-1", "disk1", ids[1], &["dm-0"], part);
        let mut v = run(&src, true, FakeRunner::default());
        let maps = v.at_mut(&["storage", "dm_devices"]).and_then(Value::as_array_mut).unwrap();
        let p = maps.iter_mut().find(|d| d.get_str("name") == Some("dm-1")).unwrap();
        let held = p.get("content").unwrap().clone();
        assert_eq!(held.is_null(), what == "hfsplus", "{held:?}");
        if bare {
            p.put("content", Value::Null);
        }
        p.put("left_out", if bare { held } else { Value::Bool(true) });
        // (Nor has bko-backup's layout a pool of it.)
        v.at_mut(&["storage", "zfs"]).unwrap().put("pools_from_labels", Vec::<Value>::new());

        let blank = rescue_of(&src, "rescue-left-out-paths-blank", &vec![0u8; 72 * MIB]);
        for path in ["sdk=vdc", "sdl=vdc"] {
            let maps = ["sda=vdb", path];
            for shown in [true, false] {
                let mut here = rescue_of(&src, "rescue-left-out-paths", &img);
                if !shown {
                    here = unseen(here);
                }
                let p = only_copy_on(maps, &v, &here, &[]);
                assert_eq!(p.len(), usize::from(asked.is_some()), "{what}, {path}: {p:?}");
                let says = |x: &String| p[0].text.starts_with(x);
                assert!(asked.as_ref().is_none_or(says), "{what}, {path}: {p:?}");
                let yes = p.first().and_then(|p| p.str_field("dev")).unwrap_or("mapper/disk1");
                assert!(only_copy_on(maps, &v, &here, &["--accept-empty", yes]).is_empty());
            }
            assert!(only_copy_on(maps, &v, &blank, &[]).is_empty(), "{what}, {path}");
        }
        let b = planned_on(&v, "sda");
        let notes: Vec<&String> = b.notes.iter().filter(|n| n.starts_with("mapper/disk1: ")).collect();
        assert!(
            notes.len() == 1 && notes[0].contains("bko-backup left") && notes[0].ends_with("it doesn't come back"),
            "{what}: {notes:?}"
        );
        // Nothing is lost when none of its disks is restored.
        let b = built(&v, &[["sda", "vdb"]], &[]);
        assert!(!b.notes.iter().any(|n| n.starts_with("mapper/disk1: ")), "{what}: {:?}", b.notes);
    }
    // On a volume of a group there.
    let img = signed(0x5eed_0002, &pv);
    let src = machine("left-out-paths-lv", "", "");
    src.disk("sdk", "8:160", &img, 512).disk("sdl", "8:176", &img, 512);
    let part = &img[START as usize * 512..(START + SECTORS) as usize * 512];
    mapping(&src, "dm-0", "disk", PATHS[0], &["sdk", "sdl"], &img);
    mapping(&src, "dm-1", "disk1", PATHS[1], &["dm-0"], part);
    let lv = format!("LVM-{}", "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv".repeat(2));
    mapping(&src, "dm-5", "vg0-root", &lv, &["dm-1"], &data);
    let mut v = run(&src, true, FakeRunner::default());
    let maps = v.at_mut(&["storage", "dm_devices"]).and_then(Value::as_array_mut).unwrap();
    let p = maps.iter_mut().find(|d| d.get_str("name") == Some("dm-5")).unwrap();
    p.put("left_out", Value::Bool(true));
    // (Its group's volumes, here not active, are `lv_unread`'s.)
    v.at_mut(&["storage", "lvm"]).unwrap().put("volume_groups", Vec::<Value>::new());
    let p = only_copy(&v, &unseen(rescue_of(&src, "rescue-left-out-paths-lv", &img)), &[]);
    let says = "vg0/root: the LVM physical volume it was on is on /dev/vdc1 right now";
    assert!(p.len() == 1 && p[0].text.starts_with(says), "{p:?}");
}

/// What the layout has only in the mark, as nothing could make it again (a
/// pool that isn't imported): found by that, one question for all of its
/// devices, answered for any of them, and the plan makes nothing there.
#[test]
fn what_the_mark_alone_names_is_asked_about_once() {
    let label = crate::json::parse(
        r#"{"version": 5000, "name": "tank", "state": 1, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/sdk1", "ashift": 12}}"#,
    )
    .unwrap();
    let img = signed(0x5eed_0002, &crate::probe::zfs::pack::vdev(64 * MIB, &label));
    let (src, _, mut v) = marked("left-out-pool", &img);
    let pool = r#"{"type": "zfs_member", "usage": "filesystem", "uuid": "900", "label": "tank"}"#;
    v.at_mut(&["storage", "zfs"]).unwrap().put("pools_from_labels", Vec::<Value>::new());
    let disks = v.at_mut(&["storage", "disks"]).and_then(Value::as_array_mut).unwrap();
    for d in disks {
        // On sda too, as sda2, where no target has it.
        let parts = d.at_mut(&["partitions"]).and_then(Value::as_array_mut).unwrap();
        if parts[0].get_str("name") == Some("sda1") {
            let mut p = parts[0].clone();
            for (k, x) in [("name", "sda2"), ("path", "/dev/sda2")] {
                p.put(k, x);
            }
            p.put("number", 2);
            p.put("start_lba", START + SECTORS);
            p.put("sectors", 2048);
            p.put("mounted_at", Vec::<Value>::new());
            parts.push(p);
        }
        let last = parts.last_mut().unwrap();
        last.put("content", Value::Null);
        last.put("left_out", crate::json::parse(pool).unwrap());
    }
    let here = rescue_of(&src, "rescue-left-out-pool", &img);
    let p = only_copy(&v, &here, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].text.starts_with("sdk1: its ZFS pool \"tank\" is on /dev/vdc1 right now"),
        "{}",
        p[0].text
    );
    for dev in ["sdk1", "sda2"] {
        assert!(only_copy(&v, &here, &["--accept-empty", dev]).is_empty(), "{dev}");
    }
    let b = planned_on(&v, "sda");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let notes: Vec<&String> = b.notes.iter().filter(|n| n.starts_with("sdk1: ")).collect();
    assert_eq!(
        notes,
        ["sdk1: bko-backup left out its ZFS pool \"tank\": nothing is made there, and it comes back as an empty partition"]
    );
}

/// One that something had mounted as the run dumped is asked about by the
/// same rule, not once more for being mounted, and the restore mounts
/// nothing there.  What fstab mounts keeps its own question: the restored
/// system waits for it on any disk.
#[test]
fn what_setup_left_out_is_asked_about_once_when_it_was_mounted() {
    let img = signed(0x5eed_0002, &hfsplus());
    let at = "/run/media/m/Mac";
    let mount = format!("24 22 8:161 / {at} rw,relatime shared:3 - hfsplus /dev/sdk1 rw\n");
    for in_fstab in [false, true] {
        let fstab = if in_fstab { format!("/dev/sdk1 {at} hfsplus defaults 0 0\n") } else { String::new() };
        let src = machine("left-out-mounted", &fstab, &mount);
        src.disk("sdk", "8:160", &img, 512)
            .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
        let mut v = run(&src, true, FakeRunner::default());
        let disks = v.at_mut(&["storage", "disks"]).and_then(Value::as_array_mut).unwrap();
        let sdk = disks.iter_mut().find(|d| d.get_str("name") == Some("sdk")).unwrap();
        sdk.at_mut(&["partitions", "0"]).unwrap().put("left_out", Value::Bool(true));
        let sources = v.at_mut(&["storage", "backup_sources"]).and_then(Value::as_array_mut).unwrap();
        sources.retain(|s| s.get_str("device") != Some("sdk1"));

        let here = rescue_of(&src, "rescue-left-out-mounted", &img);
        assert_eq!(only_copy(&v, &here, &[]).len(), usize::from(!in_fstab));
        let b = planned_on(&v, "sda");
        let unknown = |p: &&Problem| p.code == ProblemCode::FsUnrecognised;
        assert_eq!(b.coded_problems().0.iter().filter(unknown).count(), usize::from(in_fstab));
        let mounts = |c: &commands::Cmd| c.argv.iter().any(|a| a.contains("vdc1")) && c.argv[0] == "mount";
        assert!(in_fstab || !b.stages.iter().flat_map(|(_, c)| c).any(mounts));
        assert!(only_copy(&v, &here, &["--accept-empty", "sdk1"]).is_empty());
    }
}

/// Where load doesn't make what it is on (an array's partition, a ZFS
/// volume's), the plan has no question for fstab's line: this one is asked.
#[test]
fn what_setup_left_out_and_nothing_makes_is_asked_about_in_fstab_too() {
    let member = crate::probe::md::sample::v1(1 << 20, 4096, "deb13:0", 1, 0, 0);
    let label = crate::json::parse(
        r#"{"version": 5000, "name": "tank", "state": 0, "txg": 9, "pool_guid": 900, "top_guid": 2, "guid": 2,
            "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 2, "path": "/dev/sdk1", "ashift": 12}}"#,
    )
    .unwrap();
    let vdev = crate::probe::zfs::pack::vdev(64 * MIB, &label);
    let of = |whole: &str, more: &str| {
        format!(
            r#"{{"name": "{whole}", "path": "/dev/{whole}", "size_bytes": 4194304, "holders": [], "mounted_at": [], {more},
                "partition_table": {{"type": "dos"}}, "content": null, "partitions": [{{"name": "{whole}p1", "path": "/dev/{whole}p1", "number": 1, "type": "0xaf",
                "start_lba": 2048, "sectors": 4096, "holders": [], "mounted_at": [], "content": null, "left_out": true}}]}}"#
        )
    };
    let raid1 = r#""slaves": ["sdk1"], "links": [], "md": {"level": "raid1", "raid_disks": 1, "metadata_version": "1.2", "members": [{"device": "sdk1", "slot": "0", "state": "in_sync"}]}"#;
    for (whole, at, more, img, says) in [
        ("md0", "md_arrays", raid1, &member, "md array"),
        ("zd0", "disks", r#""slaves": [], "kind": "disk", "links": ["/dev/zvol/tank/vm"]"#, &vdev, "ZFS pool"),
    ] {
        for options in ["", "nofail", "noauto", "defaults"] {
            let src = machine("left-out-unmade", "", "");
            let img = signed(0x5eed_0002, img);
            src.disk("sdk", "8:160", &img, 512)
                .partition("sdk", "sdk1", "8:161", 1, START, SECTORS, &img);
            let mut v = run(&src, true, FakeRunner::default());
            let dev = format!("{whole}p1");
            over_sdk1(&mut v, &["storage", at], &of(whole, more));
            if !options.is_empty() {
                let line = format!(
                    r#"{{"spec": "/dev/{dev}", "file": "/mnt/mac", "type": "hfsplus", "options": "{options}", "resolves_to": "{dev}"}}"#
                );
                over_sdk1(&mut v, &["storage", "fstab"], &line);
            }
            let here = rescue_of(&src, "rescue-left-out-unmade", &img);
            let p = only_copy(&v, &here, &[]);
            let says = format!("{dev}: the {says} it was on is on /dev/vdc1 right now");
            assert!(p.len() == 1 && p[0].text.starts_with(&says), "{options}: {p:?}");
            assert!(only_copy(&v, &here, &["--accept-empty", &dev]).is_empty(), "{dev} {options}");
        }
    }
}

/// A restore is over, and status says so, with one of them that load makes
/// nothing on: a closed LUKS container, a member of an array that wasn't
/// running, a physical volume of no group.  Status waits for one without the
/// mark, as before.
#[test]
fn what_setup_left_out_and_nothing_makes_is_not_waited_for() {
    let close = |v: &Value, t: &Tree| {
        let a = ["l.json", "--map", "sda=vdb", "--map", "sdk=vdc"].map(str::to_string);
        let Ok(Parsed::Run(o)) = parse_args(&a) else { unreachable!() };
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let (rows, _) = status::rows(&Layout::from_json(v.clone()).unwrap(), &o, &sys);
        let r = rows.into_iter().find(|r| r.0 == Stage::Close).unwrap();
        (r.1, r.2)
    };
    let member = crate::probe::md::sample::v1(1 << 20, 4096, "deb13:0", 1, 0, 0);
    let pv = crate::probe::lvm::sample::pv(512, 1 << 20);
    let luks = crate::probe::luks::sample::luks2(&uuid(0x55), "");
    for (name, img) in [("luks", luks), ("md-member", member), ("pv", pv)] {
        let (src, mut plain, mut marked) =
            marked(&format!("left-out-done-{name}"), &signed(0x5eed_0002, &img));
        for v in [&mut plain, &mut marked] {
            v.at_mut(&["storage", "lvm"]).unwrap().put("volume_groups", Vec::<Value>::new());
        }
        // Its partition, made again with nothing on it.
        let made = rescue_of(&src, &format!("rescue-left-out-done-{name}"), &signed(0x5eed_0002, &[]));
        assert_eq!(close(&marked, &made), (State::Done, String::new()), "{name}");
        let (state, why) = close(&plain, &made);
        assert!(state == State::NotDone && why.starts_with("not made: /dev/vdc1"), "{name}: {why}");
    }
    // What load does make is still waited for.
    let (src, _, marked) = marked("left-out-done-ext4", &signed(0x5eed_0002, &data_ext4(1, 100)));
    let made = rescue_of(&src, "rescue-left-out-done-ext4", &signed(0x5eed_0002, &[]));
    assert_eq!(close(&marked, &made).0, State::NotDone);
}
