//! D9 (docs/design/stick-stacks.md): a dump made in a tree `bko-holt source
//! open` opened, where an ESP copy the installed system never mounts is
//! mounted on the stick, outside the tree (E2: under the opener's tmpfs at
//! /run/bko-holt/source/esp, which the stick's /run, bound into the tree for
//! the dump, shows), and the backup has it at /run/bko-esp/PARTUUID; and
//! load's side of it.

use super::*;
use crate::sys::{SourceChroot, TreeEsp};

const COPY_PU: &str = "0c0c0c0c-0000-4000-8000-000000000001";
/// Where source open mounted the copy on the stick (E2).
const COPY_AT: &str = "/run/bko-holt/source/esp/0c0c0c0c-0000-4000-8000-000000000001";

/// Chopin's layout (`uefi_shim`) and a second disk holding a copy of its
/// ESP, which source open mounted on the stick (the lines in mountinfo: the
/// stick's /run, bound over the tree's for the dump, the opener's tmpfs and
/// the copy on it).
fn with_copy() -> Tree {
    let t = uefi_shim();
    let mut img = vec![0u8; 48 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000bbbb",
            parts: vec![(ESP, COPY_PU, 2048, 73727, 0, "")],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x5678_abcd, ""));
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.disk("nvme2n1", "259:3", &img, 512)
        .partition("nvme2n1", "nvme2n1p1", "259:4", 1, 2048, 71680, &img)
        .file("/sys/block/nvme2n1/device/model", "CT2000P3SSD8\n")
        .file("/sys/block/nvme2n1/device/serial", "2240E6789ABD\n")
        .file(
            "/proc/self/mountinfo",
            format!("{mi}42 26 0:41 / /run rw,nosuid,nodev shared:11 - tmpfs tmpfs rw,mode=755\n43 42 0:42 / /run/bko-holt/source/esp rw,relatime shared:12 - tmpfs bko-esp rw,size=1024k,nr_inodes=4096,mode=700\n44 43 259:4 / {COPY_AT} ro,relatime shared:13 - vfat /dev/nvme2n1p1 ro,fmask=0077,dmask=0077\n"),
        )
        // What the dump's own read-only mount of the copy shows.
        .file(&format!("{}/esp-nvme2n1p1/EFI/debian/shimx64.efi", crate::sys::RUN_DIR), vec![1u8; 300])
        .file(&format!("{}/esp-nvme2n1p1/EFI/debian/grubx64.efi", crate::sys::RUN_DIR), vec![2u8; 400]);
    t
}

fn dump(t: &Tree) -> Value {
    dump_of(t, &[("nvme2n1p1", COPY_PU)])
}

/// T's dump, COPIES (a device and the name of its place) opened with it.
fn dump_of(t: &Tree, copies: &[(&str, &str)]) -> Value {
    let mut runner = FakeRunner::default();
    for (dev, _) in copies {
        let at = format!("{}/esp-{dev}", crate::sys::RUN_DIR);
        runner = runner
            .with(&format!("mount -t vfat -o ro,noexec,nodev,nosuid /dev/{dev} {at}"), "")
            .with(&format!("umount {at}"), "");
    }
    let tree_esp = |(dev, name): &(&str, &str)| TreeEsp {
        dev: (*dev).into(),
        path: format!("/run/bko-esp/{name}"),
        options: "ro,umask=0077,utf8".into(),
        at: format!("/run/bko-holt/source/esp/{name}"),
    };
    let sys = Sys::new(t.root(), Box::new(runner), true).with_source(Some(SourceChroot {
        altroot: "/mnt/bko-src".into(),
        etc_upper: None,
        tree_esps: copies.iter().map(tree_esp).collect(),
        ..Default::default()
    }));
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
    v
}

#[test]
fn an_esp_copy_in_the_tree_is_in_boot_esps_and_backup_sources() {
    let t = with_copy();
    let v = dump(&t);
    let path = format!("/run/bko-esp/{COPY_PU}");
    // boot.esps: fstab's first (D10), the copy after it, read on its own
    // mount, at its path in the tree.
    let esps = arr(&v, &["boot", "esps"]);
    assert_eq!(
        esps.len(),
        2,
        "{}",
        v.at(&["boot", "esps"]).unwrap().pretty()
    );
    assert_eq!(s(&esps[0], &["device"]), "nvme1n1p1");
    assert_eq!(s(&esps[0], &["mounted_at"]), "/boot/efi");
    assert_eq!(s(&esps[1], &["device"]), "nvme2n1p1");
    assert_eq!(s(&esps[1], &["mounted_at"]), path);
    assert_eq!(arr(&esps[1], &["contents", "files"]).len(), 2);
    // backup_sources: the copy, with the mount a backup makes; not as a
    // mount the running system has.
    let src = arr(&v, &["storage", "backup_sources"])
        .iter()
        .find(|b| b.get("path").and_then(Value::as_str) == Some(path.as_str()))
        .unwrap_or_else(|| panic!("{}", v.at(&["storage", "backup_sources"]).unwrap().pretty()));
    assert!(src.get("from").unwrap().is_null());
    assert_eq!(s(src, &["device"]), "nvme2n1p1");
    assert_eq!(s(src, &["mount", "fstype"]), "vfat");
    // Read with source open's options (fstab's ESP's, the kernel's FAT
    // defaults), read-only.
    assert_eq!(s(src, &["mount", "options"]), "ro,umask=0077,utf8");
    // Neither its path nor where the stick has it is a mount of the
    // installed system's.
    assert!(
        !arr(&v, &["storage", "mounts"]).iter().any(|m| {
            m.get("target")
                .and_then(Value::as_str)
                .is_some_and(|t| t == path || t.starts_with("/run/bko-holt/"))
        }),
        "{}",
        v.at(&["storage", "mounts"]).unwrap().pretty()
    );
    assert!(
        !arr(&v, &["storage", "backup_sources"])
            .iter()
            .any(|b| b.get("path").and_then(Value::as_str).is_some_and(|p| p.starts_with("/run/bko-holt/"))),
        "{}",
        v.at(&["storage", "backup_sources"]).unwrap().pretty()
    );
}

#[test]
fn load_fills_the_copy_and_takes_its_directories_away() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let t = with_copy();
    let v = dump(&t);
    let layout = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(opts)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let plan = commands::build(
        &layout,
        &opts,
        &Mapping {
            pairs: vec![
                ("nvme1n1".into(), "vda".into()),
                ("nvme2n1".into(), "vdb".into()),
            ],
            ..Mapping::default()
        },
    );
    let tgt = opts.target.clone();
    let line = |c: &commands::Cmd| c.argv.join(" ");
    let mount: Vec<String> = plan.stage(Stage::Mount).iter().map(line).collect();
    let copy = format!("{tgt}/run/bko-esp/{COPY_PU}");
    // Written with the options the backup read it with, less ro.
    let at = mount
        .iter()
        .position(|c| {
            c.starts_with("mount -t vfat -o umask=0077,utf8")
                && c.ends_with(&format!("/dev/vdb1 {copy}"))
        })
        .unwrap_or_else(|| panic!("{mount:#?}"));
    assert!(
        mount[..at].contains(&format!("mkdir -p {copy}")),
        "{mount:#?}"
    );
    let boot: Vec<String> = plan.stage(Stage::Boot).iter().map(line).collect();
    let off = boot
        .iter()
        .position(|c| c == &format!("sh -c ! mountpoint -q {copy} || umount {copy}"))
        .unwrap_or_else(|| panic!("{boot:#?}"));
    let rm = &boot[off + 1];
    assert!(
        rm.contains(&format!("rmdir {copy}")) && rm.contains(&format!("rmdir {tgt}/run/bko-esp")),
        "{rm}"
    );
    assert!(
        rm.contains(&format!("touch -r {tgt}/run"))
            && rm.contains(&format!("touch -c -r \"$r\" {tgt}/run")),
        "{rm}"
    );
    // Before anything the boot stage does in the tree.
    assert!(off <= 2, "{boot:#?}");
    assert!(
        !plan.problems.iter().any(|p| p.contains("bko-esp")),
        "{:?}",
        plan.problems
    );
    // If a reference for /run's times can't be had, /run is left alone.
    assert!(
        rm.contains("touch -r") && rm.contains("|| { rm -f \"$r\"; exit 1; }"),
        "{rm}"
    );
}

/// Two copies on cloned disks, with one PARTUUID: source open gave each its
/// own place (by its volume ID; by its kernel name where that is the same
/// too), the dump lists both with their own files, and load mounts each
/// place's files on the disk they are from.
#[test]
fn copies_with_one_partuuid_go_back_each_to_its_own_disk() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    for (volume, places) in [
        (0x1234_abcd, ["5678-ABCD", "1234-ABCD"]),
        (0x5678_abcd, ["nvme2n1p1", "nvme3n1p1"]),
    ] {
        let mut img = vec![0u8; 48 * MIB];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "6f1c2c3d-0000-4000-8000-00000000bbbb",
                parts: vec![(ESP, COPY_PU, 2048, 73727, 0, "")],
            },
        );
        put(&mut img, 2048, &fat::sample::fat32(71680, volume, ""));
        let t = with_copy();
        t.disk("nvme3n1", "259:5", &img, 512)
            .partition("nvme3n1", "nvme3n1p1", "259:6", 1, 2048, 71680, &img)
            .file("/sys/block/nvme3n1/device/model", "CT2000P3SSD8\n")
            .file("/sys/block/nvme3n1/device/serial", "2240E6789ABE\n")
            .file(&format!("{}/esp-nvme3n1p1/EFI/other/x.efi", crate::sys::RUN_DIR), vec![3u8; 500]);
        let [b, c] = places;
        // Mounted on the stick as source open did it.
        let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        let [at_b, at_c] = places.map(|name| format!("/run/bko-holt/source/esp/{name}"));
        t.file(
            "/proc/self/mountinfo",
            format!("{}45 43 259:6 / {at_c} ro,relatime shared:14 - vfat /dev/nvme3n1p1 ro,fmask=0077,dmask=0077\n", mi.replace(COPY_AT, &at_b)),
        );
        let v = dump_of(&t, &[("nvme2n1p1", b), ("nvme3n1p1", c)]);
        // A volume ID in a place is redacted as anywhere else.
        let (redacted, _) = crate::redact::redact(&v);
        assert!(!redacted.pretty().contains("-ABCD"), "{}", redacted.pretty());
        let [b, c] = places.map(|name| format!("/run/bko-esp/{name}"));
        let esps = arr(&v, &["boot", "esps"]);
        let read: Vec<(&str, &str, usize)> = esps[1..]
            .iter()
            .map(|e| {
                let files = arr(e, &["contents", "files"]).len();
                (s(e, &["device"]), s(e, &["mounted_at"]), files)
            })
            .collect();
        assert_eq!(read, [("nvme2n1p1", b.as_str(), 2), ("nvme3n1p1", c.as_str(), 1)]);
        let layout = Layout::from_json(v).unwrap();
        let Ok(Parsed::Run(opts)) = crate::load::parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        // (The disks the other way round: the place says which is which.)
        let pairs = [("nvme1n1", "vda"), ("nvme2n1", "vdc"), ("nvme3n1", "vdb")];
        let mapping = Mapping {
            pairs: pairs.map(|(from, to)| (from.into(), to.into())).to_vec(),
            ..Mapping::default()
        };
        let plan = commands::build(&layout, &opts, &mapping);
        // (The fixture has no initramfs generator, which isn't at issue.)
        let others = plan.problems.iter().filter(|p| !p.contains("initramfs"));
        assert_eq!(others.count(), 0, "{:?}", plan.problems);
        let line = |c: &commands::Cmd| c.argv.join(" ");
        let mounts: Vec<String> = plan.stage(Stage::Mount).iter().map(line).collect();
        let boot: Vec<String> = plan.stage(Stage::Boot).iter().map(line).collect();
        for (dev, path) in [("/dev/vdc1", &b), ("/dev/vdb1", &c)] {
            let at = format!("{}{path}", opts.target);
            let on: Vec<&String> = mounts.iter().filter(|m| m.ends_with(&format!(" {at}")) && m.starts_with("mount ")).collect();
            assert_eq!(on.len(), 1, "{mounts:#?}");
            assert!(on[0].ends_with(&format!(" {dev} {at}")), "{mounts:#?}");
            assert!(boot.contains(&format!("sh -c ! mountpoint -q {at} || umount {at}")), "{boot:#?}");
        }
    }
}

/// With only ESP copies in boot.esps (fstab's ESP missing, a degraded
/// array's disk), GRUB's boot stage never names /run/bko-esp, which the
/// boot stage's first steps took away.
#[test]
fn grub_never_installs_onto_a_tree_esp() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let t = with_copy();
    let mut v = dump(&t);
    if let Some(esps) = v.at_mut(&["boot", "esps"]).and_then(Value::as_array_mut) {
        esps.remove(0);
    }
    assert!(s(&v, &["boot", "esps", "0", "mounted_at"]).starts_with("/run/bko-esp/"));
    let layout = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(opts)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let plan = commands::build(
        &layout,
        &opts,
        &Mapping {
            pairs: vec![
                ("nvme1n1".into(), "vda".into()),
                ("nvme2n1".into(), "vdb".into()),
            ],
            ..Mapping::default()
        },
    );
    let boot: Vec<String> = plan
        .stage(Stage::Boot)
        .iter()
        .map(|c| c.argv.join(" "))
        .collect();
    let rm = boot
        .iter()
        .position(|c| c.contains("rmdir"))
        .unwrap_or_else(|| panic!("{boot:#?}"));
    assert!(
        !boot[rm + 1..].iter().any(|c| c.contains("bko-esp")),
        "{boot:#?}"
    );
}

/// `with_copy`'s dump as `bko-stick-stacks heal` writes the DEGRADED layout
/// of a backup whose /boot/efi was on a missing disk: fstab's line (by UUID,
/// C92A-80C8, as Subiquity writes it) resolves to nothing, that ESP is gone,
/// and the copy has UUID.
fn stand_in(uuid: &str) -> Value {
    let mut v = dump(&with_copy());
    let esps = v.at_mut(&["boot", "esps"]).and_then(Value::as_array_mut).unwrap();
    esps.remove(0);
    for (sect, key) in [("mounts", "target"), ("backup_sources", "path")] {
        if let Some(a) = v.at_mut(&["storage", sect]).and_then(Value::as_array_mut) {
            a.retain(|m| m.get(key).and_then(Value::as_str) != Some("/boot/efi"));
        }
    }
    for e in v.at_mut(&["storage", "fstab"]).and_then(Value::as_array_mut).unwrap() {
        if e.get("file").and_then(Value::as_str) == Some("/boot/efi") {
            *e.at_mut(&["resolves_to"]).unwrap() = Value::Null;
            *e.at_mut(&["spec"]).unwrap() = "/dev/disk/by-uuid/C92A-80C8".into();
        }
    }
    for d in v.at_mut(&["storage", "disks"]).and_then(Value::as_array_mut).unwrap() {
        for p in d.at_mut(&["partitions"]).and_then(Value::as_array_mut).into_iter().flatten() {
            let name = p.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            if name == "nvme2n1p1" {
                *p.at_mut(&["content", "uuid"]).unwrap() = uuid.into();
            }
        }
    }
    v
}

/// The ESP fstab mounts was on a missing disk, and a copy has its UUID: the
/// mount stage mounts the copy only where the backup has its files, the boot
/// stage at /boot/efi, once, after the copies are unmounted and before
/// grub-install; with any other UUID on it, or fstab's line resolved, the
/// plan is as it was.
#[test]
fn a_degraded_builds_esp_copy_is_boot_efi_in_the_boot_stage_only() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let plan_of = |v: Value| {
        let layout = Layout::from_json(v).unwrap();
        let Ok(Parsed::Run(opts)) = crate::load::parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        let plan = commands::build(
            &layout,
            &opts,
            &Mapping {
                pairs: vec![
                    ("nvme1n1".into(), "vda".into()),
                    ("nvme2n1".into(), "vdb".into()),
                ],
                ..Mapping::default()
            },
        );
        let stage = |s| -> Vec<String> {
            plan.stage(s).iter().map(|c| c.argv.join(" ")).collect()
        };
        let (m, b) = (stage(Stage::Mount), stage(Stage::Boot));
        (m, b, plan, opts.target.clone())
    };
    let whole = dump(&with_copy());
    let (mount, boot, plan, tgt) = plan_of(stand_in("c92a-80c8"));
    let at = format!("{tgt}/boot/efi");
    assert!(!mount.iter().any(|c| c.ends_with(&at)), "{mount:#?}");
    assert!(
        mount.iter().any(|c| c.contains("/dev/vdb1") && c.ends_with(&format!("{tgt}/run/bko-esp/{COPY_PU}"))),
        "{mount:#?}"
    );
    let is_mount = |c: &String| c.starts_with(&format!("sh -c mountpoint -q {at} || mount -t vfat -o "));
    assert_eq!(boot.iter().filter(|c| is_mount(c)).count(), 1, "{boot:#?}");
    let m = boot.iter().position(is_mount).unwrap();
    assert!(
        boot[m].ends_with(&format!(" /dev/vdb1 {at}")) && boot[m].contains("noatime"),
        "{}",
        boot[m]
    );
    let rm = boot.iter().position(|c| c.contains("rmdir")).unwrap();
    let grub = boot.iter().position(|c| c.contains("grub-install")).unwrap();
    assert!(rm < m && m < grub, "{boot:#?}");
    assert!(boot[grub].contains("--efi-directory=/boot/efi"), "{}", boot[grub]);
    // The plan says why the mount has the options it has.
    let why = plan.stage(Stage::Boot)[m].why.clone().unwrap_or_default();
    assert!(why.contains("an ESP copy the backup has") && (why.contains("local-time stamps") || !boot[m].contains("tz=")), "{why}");
    assert!(plan.notes.iter().any(|n| n.contains("the ESP copy nvme2n1p1 has its UUID now")), "{:?}", plan.notes);
    assert!(!plan.notes.iter().any(|n| n.contains("/boot/efi (vfat) isn't on the layout's disks")), "{:?}", plan.notes);
    assert!(
        plan.notes.iter().filter(|n| n.contains("no UEFI boot entry is made for /dev/vdb1, the ESP copy nvme2n1p1")).count() == 1,
        "{:?}",
        plan.notes
    );
    // Type auto, as vfat.  A second /boot/efi line: nothing, if it resolves.
    let with = |f: &dyn Fn(&mut Vec<Value>)| {
        let mut v = stand_in("C92A-80C8");
        f(v.at_mut(&["storage", "fstab"]).and_then(Value::as_array_mut).unwrap());
        plan_of(v).1
    };
    let efi = |a: &Vec<Value>| a.iter().position(|e| e.get("file").and_then(Value::as_str) == Some("/boot/efi")).unwrap();
    let boot = with(&|a| {
        let i = efi(a);
        *a[i].at_mut(&["type"]).unwrap() = "auto".into();
    });
    assert_eq!(boot.iter().filter(|c| is_mount(c)).count(), 1, "{boot:#?}");
    for (resolves, want) in [(Value::Null, 1), ("nvme2n1p1".into(), 0)] {
        let boot = with(&|a| {
            let i = efi(a);
            let mut e = a[i].clone();
            *e.at_mut(&["spec"]).unwrap() = "UUID=1111-2222".into();
            *e.at_mut(&["resolves_to"]).unwrap() = resolves.clone();
            a.insert(i, e);
        });
        assert_eq!(boot.iter().filter(|c| is_mount(c)).count(), want, "{boot:#?}");
    }
    // A copy with its own UUID: no mount, and the note as before.
    let (_, boot, plan, _) = plan_of(stand_in("5678-ABCD"));
    assert!(!boot.iter().any(|c| c.contains("mountpoint -q /mnt/bko-target/boot/efi")), "{boot:#?}");
    assert!(plan.notes.iter().any(|n| n.contains("/boot/efi (vfat) isn't on the layout's disks; not mounted")), "{:?}", plan.notes);
    // Fstab's own ESP there: mounted by the mount stage, once.
    let (mount, boot, _, _) = plan_of(whole);
    assert_eq!(mount.iter().filter(|c| c.starts_with("mount ") && c.ends_with(&at)).count(), 1, "{mount:#?}");
    assert!(!boot.iter().any(|c| c.contains(&format!("mountpoint -q {at}"))), "{boot:#?}");
}

/// gpt-auto: an ESP at /efi that no fstab line mounts, which the backup
/// has there, is mounted there for the restore when source open put it
/// there (a dump in an opened source marks it `gpt_auto`); a running
/// dump's too, since the A100's neon (2026-12-15, the user's "fix it"),
/// as any filesystem mounted where no fstab line mounts it
/// (load/unlisted.rs): before, its files went into the root's /efi and the
/// ESP came back empty.
#[test]
fn load_mounts_a_gpt_auto_esp_where_the_dump_had_it() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let plan_of = |v: Value| {
        let layout = Layout::from_json(v).unwrap();
        let Ok(Parsed::Run(opts)) = crate::load::parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        let plan = commands::build(
            &layout,
            &opts,
            &Mapping {
                pairs: vec![("nvme1n1".into(), "vda".into())],
                ..Mapping::default()
            },
        );
        let mount: Vec<String> = plan
            .stage(Stage::Mount)
            .iter()
            .map(|c| c.argv.join(" "))
            .collect();
        (plan, mount, opts.target.clone())
    };
    let t = uefi_shim();
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo"))
        .unwrap()
        .replace("/boot/efi", "/efi");
    t.file("/proc/self/mountinfo", mi).file(
        "/etc/fstab",
        "UUID=10111213-1415-1617-1819-1a1b1c1d1e1f / ext4 errors=remount-ro 0 1\n",
    );
    for f in ["shimx64.efi", "grubx64.efi", "mmx64.efi", "grub.cfg"] {
        let from = format!("/boot/efi/EFI/debian/{f}");
        let data = std::fs::read(t.p(&from)).unwrap();
        t.file(&format!("/efi/EFI/debian/{f}"), data);
    }
    // The running system's dump: no mark, but mounted there all the same,
    // as a mount no fstab line made.
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/efi");
    assert!(v.at(&["boot", "esps", "0", "gpt_auto"]).is_none());
    let (plan, mount, tgt) = plan_of(v);
    assert_eq!(
        mount
            .iter()
            .filter(|c| c.starts_with("mount -t vfat -o ")
                && c.ends_with(&format!("/dev/vda1 {tgt}/efi")))
            .count(),
        1,
        "{mount:#?}"
    );
    assert!(
        !plan.notes.iter().any(|n| n.contains("gpt-auto")),
        "{:?}",
        plan.notes
    );
    assert!(
        plan.notes.iter().any(|n| n.starts_with(
            "the vfat on nvme1n1p1 was mounted at /efi when backed up, though fstab has no line for it"
        )),
        "{:?}",
        plan.notes
    );
    // The same machine dumped in a source the stick opened.
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true).with_source(Some(
        SourceChroot {
            altroot: "/mnt/bko-src".into(),
            ..SourceChroot::default()
        },
    ));
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/efi");
    assert_eq!(v.at(&["boot", "esps", "0", "gpt_auto"]), Some(&Value::Bool(true)));
    let (plan, mount, tgt) = plan_of(v);
    assert!(
        mount
            .iter()
            .any(|c| c.starts_with("mount -t vfat -o ")
                && c.ends_with(&format!("/dev/vda1 {tgt}/efi"))),
        "{mount:#?}"
    );
    assert!(
        plan.notes.iter().any(|n| n.contains("gpt-auto")),
        "{:?}",
        plan.notes
    );
}
