// ---- what a restore makes anew with nothing of the backup in it ----
//
// load/unbacked.rs and the dump's warnings beside it (audit 2026-12-14
// r2stacks-3, r2bugreport-1, -2 and -5): what the audit's own tests there
// leave unheld.  The noauto line, the controls (a mounted filesystem, an
// automount of a share or of a disk not here, Ubuntu Core with no other
// disk) and --leave-out-disk on an own-tree system other than SteamOS.

use super::audit_probe::{SECTORS, START, ext4, machine, mbr_disk, planned, uuid};
use super::audit_r2bugreport::{add_data_disk, planned_on};
use super::kdelinux::{kdelinux_runner, kdelinux_tree};
use super::{MIB, arr, run, ubuntu_core};
use crate::json::Value;
use crate::load::codes::{NoteCode, Problem, ProblemCode};
use crate::load::commands::{self, Built};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{Parsed, parse_args};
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
    assert!(only_copy_of(&kept, &t, &[], "dm-9").is_empty());
    // A dump that doesn't say which luksFormat made it.
    let bare = luks_salted(LUKS_U, 0);
    let (src0, v0) = container_source("only-copy-in-luks-bare", &bare, "");
    let vb = over_sdk1(&v0, "dm-9", false, "crypt", &fs);
    let t = rescue_of(&src0, "rescue-in-luks-bare", &mbr_disk(&bare));
    assert!(only_copy_of(&vb, &t, &[], "dm-9").is_empty());

    // An LV over sdk1: vgcfgrestore puts it back; the note alone.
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
