// ---- audit 20261214, "records": what dump records against what load reads back ----

//! One test a finding (find-records.md): the real dump of a fake system
//! tree, then the real plan of it.  Each has a control that passes beside
//! the case that shows the defect.

use super::debian::{md_raid1_tree, md_raid1_tree_as};
use super::{MIB, arr, bios_btrfs, bios_btrfs_runner, put, run, s, uefi_shim};
use crate::bytes::MemSource;
use crate::json::{Obj, Value};
use crate::load::codes::ProblemCode;
use crate::load::commands::{self, Built, Cmd};
use crate::load::layout::Layout;
use crate::load::readback::differences;
use crate::load::target::Mapping;
use crate::load::{Parsed, Stage};
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, ext, fat};
use crate::sys::FakeRunner;
use crate::testutil::{TempDir, Tree};

/// The layout V planned onto other disks, PAIRS (source, target).
fn plan(v: &Value, pairs: &[(&str, &str)]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: pairs
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            ..Mapping::default()
        },
    )
}

/// STAGE's commands that run PROG.
fn cmds<'a>(b: &'a Built, stage: Stage, prog: &'a str) -> impl Iterator<Item = &'a Cmd> {
    b.stage(stage)
        .iter()
        .filter(move |c| c.argv.first().is_some_and(|p| p == prog))
}

/// The argument after FLAG.
fn after<'a>(c: &'a Cmd, flag: &str) -> Option<&'a str> {
    let i = c.argv.iter().position(|a| a == flag)?;
    c.argv.get(i + 1).map(String::as_str)
}

/// Everything a restore of V says: the dump's warnings, the plan's
/// problems and notes.
fn said(v: &Value, b: &Built) -> Vec<String> {
    v.at(&["warnings"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .chain(b.problems.iter().cloned())
        .chain(b.notes.iter().cloned())
        .collect()
}

fn replace(img: &mut [u8], from: &[u8], to: &[u8]) {
    assert_eq!(from.len(), to.len());
    let at: Vec<usize> = img
        .windows(from.len())
        .enumerate()
        .filter_map(|(i, w)| (w == from).then_some(i))
        .collect();
    assert!(!at.is_empty(), "{from:?} isn't in the image");
    for i in at {
        img[i..i + to.len()].copy_from_slice(to);
    }
}

// records-1

const FAT_SECTORS: u32 = 71680;

/// `uefi_shim` and a second disk with a FAT32 data partition whose label is
/// LABEL, the bytes as they are on disk.
fn fat_data_tree(label: &[u8]) -> Tree {
    let t = uefi_shim();
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000bbbb",
            parts: vec![(
                "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7",
                "bbbbbbbb-0000-4000-8000-000000000001",
                2048,
                2048 + u64::from(FAT_SECTORS) - 1,
                0,
                "",
            )],
        },
    );
    let holder = "#".repeat(label.len());
    let mut vol = fat::sample::fat32(FAT_SECTORS, 0x5a5a_1234, &holder);
    // The boot sector's copy and the root directory's entry.
    replace(&mut vol, holder.as_bytes(), label);
    put(&mut img, 2048, &vol);
    t.disk("sdb", "8:16", &img, 512).partition(
        "sdb",
        "sdb1",
        "8:17",
        1,
        2048,
        u64::from(FAT_SECTORS),
        &img,
    );
    t
}

/// C, a mkfs.fat, run for real on an image file of the volume's size, with
/// load's environment (load/exec.rs: LC_ALL=C, then the command's own): the
/// new volume's label bytes (the root directory's entry), or mkfs.fat's
/// error.
fn mkfs_fat_for_real(c: &Cmd) -> Result<Vec<u8>, String> {
    let tool = ["/usr/sbin/mkfs.fat", "/sbin/mkfs.fat", "/usr/bin/mkfs.fat"]
        .into_iter()
        .find(|p| std::path::Path::new(p).is_file())
        .expect("mkfs.fat (dosfstools) isn't installed on this host");
    let d = TempDir::new("records-mkfs-fat");
    let img = d.path().join("vol.img");
    std::fs::File::create(&img)
        .unwrap()
        .set_len(u64::from(FAT_SECTORS) * 512)
        .unwrap();
    let out = std::process::Command::new(tool)
        .args(&c.argv[1..c.argv.len() - 1])
        .arg(&img)
        .env("LC_ALL", "C")
        .envs(c.env.iter().map(|(k, v)| (k, v)))
        .output()
        .unwrap();
    if !out.status.success() {
        return Err(format!(
            "{}: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let b = std::fs::read(&img).unwrap();
    let le16 = |o: usize| usize::from(u16::from_le_bytes([b[o], b[o + 1]]));
    let fatsz = u32::from_le_bytes([b[36], b[37], b[38], b[39]]) as usize;
    let root = (le16(14) + usize::from(b[16]) * fatsz) * le16(11);
    Ok(b[root..root + 512]
        .chunks_exact(32)
        .find(|e| e[11] & 0x08 != 0 && e[11] & 0x0f != 0x0f)
        .map(|e| e[..11].to_vec())
        .unwrap_or_default())
}

/// A FAT label is in the OEM code page: "DONNÉES" is 44 4f 4e 4e 90 45 53
/// (CP437 and CP850).  The restore makes the volume with those bytes, or
/// (B16 option 3, load/misread.rs) refuses before anything is written:
/// mkfs.fat, run with load's LC_ALL=C, takes no label that isn't ASCII.
#[test]
fn records_1_fat_label_in_the_oem_code_page() {
    for label in [&b"DONNEES"[..], b"DONN\x90ES"] {
        let t = fat_data_tree(label);
        let v = run(&t, true, FakeRunner::default());
        let b = plan(&v, &[("nvme1n1", "nvme9n1"), ("sdb", "sdz")]);
        let refused = b.coded_problems().iter().any(|p| {
            p.code == ProblemCode::DumpMisread
                && p.str_field("what") == Some("fat_label")
                && p.str_field("dev") == Some("sdb1")
        });
        if refused {
            assert!(!label.is_ascii(), "the ASCII label {label:?} is refused: {:?}", b.problems);
            continue;
        }
        let mk = cmds(&b, Stage::Format, "mkfs.fat")
            .find(|c| c.argv.last().is_some_and(|d| d == "/dev/sdz1"))
            .unwrap_or_else(|| panic!("no mkfs.fat of /dev/sdz1: {:?}", b.problems));
        let mut want = label.to_vec();
        want.resize(11, b' ');
        let mut wrong = Vec::new();
        if let Some(n) = after(mk, "-n").filter(|n| n.contains('\u{fffd}')) {
            wrong.push(format!("load gives mkfs.fat -n {n:?}"));
        }
        match mkfs_fat_for_real(mk) {
            Ok(got) if got != want => wrong.push(format!("the new label is {got:02x?}")),
            Ok(_) => {}
            Err(e) => wrong.push(format!("mkfs.fat fails: {e}")),
        }
        assert!(
            wrong.is_empty(),
            "source label {want:02x?}: {wrong:#?}\nplan problems {:?}",
            b.problems
        );
    }
}

// records-2

/// fstab(5) writes a space as \040, in the options too: libmount decodes it
/// on the source; `mount -o` on a command line doesn't.
#[test]
fn records_2_fstab_subvol_option_with_a_space() {
    const ROOT: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    const BOOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let t = bios_btrfs();
    t.file(
        "/etc/fstab",
        format!(
            "UUID={ROOT} / btrfs defaults,subvol=@rootfs 0 0\nUUID={BOOT} /boot ext4 defaults 0 2\nUUID={ROOT} /home/alice/VirtualBox\\040VMs btrfs subvol=@VirtualBox\\040VMs 0 0\n"
        ),
    )
    .file(
        "/proc/self/mountinfo",
        "26 1 0:25 /@rootfs / rw,relatime shared:1 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=256,subvol=/@rootfs\n27 26 254:1 / /boot rw,relatime shared:2 - ext4 /dev/vda1 rw\n29 26 0:25 /@VirtualBox\\040VMs /home/alice/VirtualBox\\040VMs rw,relatime shared:3 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=257,subvol=/@VirtualBox\\040VMs\n",
    );
    let v = run(
        &t,
        true,
        bios_btrfs_runner().with(
            "btrfs subvolume list -a -p -u -q /",
            "ID 256 gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000001 path @rootfs\nID 257 gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000002 path @VirtualBox VMs\n",
        ),
    );
    let b = plan(&v, &[("vda", "vdb")]);
    // Format makes the subvolume under its real name.
    assert!(
        cmds(&b, Stage::Format, "btrfs").any(|c| {
            c.argv.get(2).is_some_and(|a| a == "create")
                && c.argv
                    .last()
                    .is_some_and(|p| p.ends_with("/@VirtualBox VMs"))
        }),
        "{:?}",
        b.stage(Stage::Format)
    );
    let m = cmds(&b, Stage::Mount, "mount")
        .find(|c| {
            c.argv
                .last()
                .is_some_and(|d| d.ends_with("/home/alice/VirtualBox VMs"))
        })
        .unwrap_or_else(|| panic!("{:?}", b.stage(Stage::Mount)));
    assert_eq!(
        after(m, "-o"),
        Some("subvol=@VirtualBox VMs"),
        "plan problems {:?}",
        b.problems
    );
}

// records-3

/// An md array's UUID and name are in its members' superblocks too: without
/// udev's database (mdev, Alpine's default) the restore still makes the
/// array with them.
#[test]
#[ignore = "records-3: an md array loses its UUID and name without udev"]
fn records_3_md_identity_without_udev() {
    for udev in [true, false] {
        let t = md_raid1_tree();
        if !udev {
            std::fs::remove_dir_all(t.p("/run/udev")).unwrap();
        }
        let v = run(&t, true, FakeRunner::default());
        let b = plan(&v, &[("sda", "sdc"), ("sdb", "sdd")]);
        let create = cmds(&b, Stage::Assemble, "mdadm")
            .find(|c| c.argv.iter().any(|a| a == "--create"))
            .unwrap_or_else(|| panic!("no mdadm --create: {:?}", b.problems));
        let missing: Vec<&str> = [
            "--uuid=30313233:34353637:38393a3b:3c3d3e3f",
            "--homehost=cinqcent",
            "--name=0",
        ]
        .into_iter()
        .filter(|w| !create.argv.iter().any(|a| a == w))
        .collect();
        assert!(
            missing.is_empty(),
            "udev database {udev}: {:?} lacks {missing:?}\nsaid {:#?}",
            create.argv,
            said(&v, &b)
        );
    }
}

/// An array the kernel has by a name, not a number (`CREATE names=yes` in
/// mdadm.conf: `md_home`), or an old partitionable one (`md_d0`), is an
/// array: a restore asks for the two disks it is on, not for a third
/// (QA 26).
#[test]
fn a_named_md_array_is_not_a_disk() {
    for (kname, name) in [("md0", "0"), ("md_home", "home"), ("md_d0", "d0")] {
        let v = run(&md_raid1_tree_as(kname, name), true, FakeRunner::default());
        let disks: Vec<String> = Layout::from_json(v.clone())
            .unwrap()
            .disks
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(disks, ["sda", "sdb"], "{kname}");
        let md = &arr(&v, &["storage", "md_arrays"])[0];
        assert_eq!((s(md, &["name"]), s(md, &["kind"])), (kname, "md"));
        assert_eq!(s(md, &["md", "level"]), "raid1");
        assert_eq!(arr(md, &["md", "members"]).len(), 2);
        let b = plan(&v, &[("sda", "sdc"), ("sdb", "sdd")]);
        let create = cmds(&b, Stage::Assemble, "mdadm")
            .find(|c| c.argv.iter().any(|a| a == "--create"))
            .unwrap_or_else(|| panic!("{kname}: no mdadm --create: {:?}", b.problems));
        for w in [
            format!("/dev/md/{name}").as_str(),
            &format!("--name={name}"),
            "/dev/sdc2",
            "/dev/sdd2",
        ] {
            assert!(
                create.argv.iter().any(|a| a == w),
                "{kname}: {:?} lacks {w}",
                create.argv
            );
        }
    }
}

// records-4

/// A subvolume mounted at its own path beside the top level is not a
/// directory of that mount: a backup reads it, whatever its name.
#[test]
#[ignore = "records-4: a btrfs subvolume with a space is not a backup source"]
fn records_4_subvolume_with_a_space_is_a_backup_source() {
    for name in ["@VMImages", "@VM Images"] {
        let esc = name.replace(' ', "\\040");
        let t = bios_btrfs();
        t.file(
            "/proc/self/mountinfo",
            format!(
                "26 1 0:25 /@rootfs / rw,relatime shared:1 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=256,subvol=/@rootfs\n27 26 254:1 / /boot rw,relatime shared:2 - ext4 /dev/vda1 rw\n29 26 0:25 / /mnt/btr_pool rw,relatime shared:3 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=5,subvol=/\n30 26 0:25 /{esc} /var/lib/vms rw,relatime shared:4 - btrfs /dev/vda6 rw,space_cache=v2,subvolid=257,subvol=/{esc}\n"
            ),
        );
        let v = run(&t, true, bios_btrfs_runner());
        let paths: Vec<&str> = arr(&v, &["storage", "backup_sources"])
            .iter()
            .map(|x| s(x, &["path"]))
            .collect();
        let mount = arr(&v, &["storage", "mounts"])
            .iter()
            .find(|m| s(m, &["target"]) == "/var/lib/vms")
            .map(Value::compact);
        assert!(
            paths.contains(&"/var/lib/vms"),
            "{name:?}: backup_sources {paths:?}\nits mount {mount:?}"
        );
    }
}

// records-5

const RAID_FSID: &str = "e0e1e2e3-e4e5-e6e7-e8e9-eaebecedeeef";

/// Whole-disk member DEVID of a two-device btrfs.
fn btrfs_member(devid: u8) -> Vec<u8> {
    let mut img = vec![0u8; 16 * MIB];
    let sb = btrfs::sample::image("backup", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    img[..sb.len()].copy_from_slice(&sb);
    let s = &mut img[0x10000..0x11000];
    for (i, b) in (0u8..).zip(s[0x20..0x30].iter_mut()) {
        *b = 0xe0 + i;
    }
    s[0x70..0x78].copy_from_slice(&(32 * MIB as u64).to_le_bytes());
    s[0x88..0x90].copy_from_slice(&2u64.to_le_bytes());
    s[0xc9..0xd1].copy_from_slice(&u64::from(devid).to_le_bytes());
    s[0xd1..0xd9].copy_from_slice(&(16 * MIB as u64).to_le_bytes());
    s[0x10b] = 0xd0 + devid;
    img
}

/// A two-disk btrfs RAID1: mounted, its profiles are read and mkfs.btrfs
/// gets them.  Not mounted (a noauto backup array), sysfs has none: the
/// restore must get them some other way, or say that it couldn't.
#[test]
#[ignore = "records-5: an unmounted btrfs RAID1 loses its profiles"]
fn records_5_unmounted_btrfs_raid1_profiles() {
    for mounted in [true, false] {
        let t = bios_btrfs();
        t.disk("vdc", "254:32", &btrfs_member(1), 512)
            .disk("vdd", "254:48", &btrfs_member(2), 512);
        if mounted {
            for kind in ["data", "metadata", "system"] {
                t.dir(&format!(
                    "/sys/fs/btrfs/{RAID_FSID}/allocation/{kind}/raid1"
                ));
            }
        }
        let v = run(&t, true, bios_btrfs_runner());
        let b = plan(&v, &[("vda", "vdx"), ("vdc", "vdy"), ("vdd", "vdz")]);
        let mk = cmds(&b, Stage::Format, "mkfs.btrfs")
            .find(|c| {
                ["/dev/vdy", "/dev/vdz"]
                    .iter()
                    .all(|d| c.argv.iter().any(|a| a == d))
            })
            .unwrap_or_else(|| panic!("no mkfs.btrfs of the pair: {:?}", b.problems));
        let kept = after(mk, "-d") == Some("raid1") && after(mk, "-m") == Some("raid1");
        let told: Vec<String> = said(&v, &b)
            .into_iter()
            .filter(|x| {
                let x = x.to_lowercase();
                x.contains("profile") || x.contains("raid")
            })
            .collect();
        assert!(
            kept || !told.is_empty(),
            "mounted {mounted}: {:?} has no -d/-m raid1, and nothing says so\nsaid {:#?}",
            mk.argv,
            said(&v, &b)
        );
    }
}

// records-6

/// A subvolume's name is the rest of its `btrfs subvolume list` line, which
/// btrfs-progs prints as it is: two spaces, a tab and a trailing space stay.
/// (The single space is the control.)
#[test]
#[ignore = "records-6: a btrfs subvolume name loses its white space"]
fn records_6_subvolume_names_keep_their_white_space() {
    let names = [
        "@rootfs/srv/one space",
        "@rootfs/home/alice/Photos  2019",
        "@rootfs/srv/a\tb",
        "@rootfs/srv/old ",
    ];
    let mut list = "ID 256 gen 99 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000001 path @rootfs\n".to_string();
    for (i, n) in names.iter().enumerate() {
        list += &format!(
            "ID {} gen 99 parent 256 top level 256 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-00000000001{i} path {n}\n",
            257 + i
        );
    }
    let v = run(
        &bios_btrfs(),
        true,
        bios_btrfs_runner().with("btrfs subvolume list -a -p -u -q /", &list),
    );
    let recorded: Vec<&str> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    let b = plan(&v, &[("vda", "vdb")]);
    let made: Vec<&str> = cmds(&b, Stage::Format, "btrfs")
        .filter(|c| c.argv.get(2).is_some_and(|a| a == "create"))
        .filter_map(|c| c.argv.last().map(String::as_str))
        .collect();
    let mut wrong = Vec::new();
    for n in names {
        if !recorded.contains(&n) {
            wrong.push(format!("the dump doesn't record {n:?}"));
        }
        if !made.iter().any(|m| m.ends_with(&format!("/{n}"))) {
            wrong.push(format!("format doesn't create {n:?}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{wrong:#?}\nrecorded {recorded:?}\ncreated {made:?}\nplan problems {:?}",
        b.problems
    );
}

// records-7

const DATA_UUID: &str = "20212223-2425-2627-2829-2a2b2c2d2e2f";

/// `bios_btrfs` and a whole-disk ext4 (vdc) labelled LABEL (its bytes),
/// which fstab mounts at MOUNT_POINT by SPEC.
fn ext_data_tree(label: &[u8], spec: &[u8], mount_point: &[u8]) -> Tree {
    let t = bios_btrfs();
    let holder = "#".repeat(label.len());
    let mut img = ext::sample::image(0x4, 0x2 | 0x40 | 0x80, 0x1, &holder);
    replace(&mut img, holder.as_bytes(), label);
    // Its own UUID (the sample's is /boot's).
    for (i, b) in (0u8..).zip(img[1024 + 104..1024 + 120].iter_mut()) {
        *b = 0x20 + i;
    }
    img.resize(64 * MIB, 0);
    let fstab = std::fs::read(t.p("/etc/fstab")).unwrap();
    let mounts = std::fs::read(t.p("/proc/self/mountinfo")).unwrap();
    let line = [spec, b" ", mount_point, b" ext4 defaults 0 2\n"].concat();
    let mount = [
        &b"32 26 254:32 / "[..],
        mount_point,
        b" rw,relatime shared:5 - ext4 /dev/vdc rw\n",
    ]
    .concat();
    t.disk("vdc", "254:32", &img, 512)
        .file("/etc/fstab", [fstab, line].concat())
        .file("/proc/self/mountinfo", [mounts, mount].concat());
    t
}

/// C, an mke2fs of DEV, run for real with load's environment on an image
/// file in DEV's place: the new file system's first 64 KiB.
fn mke2fs_for_real(c: &Cmd, dev: &str) -> Vec<u8> {
    let tool = ["/usr/sbin/mke2fs", "/sbin/mke2fs", "/usr/bin/mke2fs"]
        .into_iter()
        .find(|p| std::path::Path::new(p).is_file())
        .expect("mke2fs (e2fsprogs) isn't installed on this host");
    let d = TempDir::new("records-mke2fs");
    let img = d.path().join("vol.img");
    std::fs::File::create(&img)
        .unwrap()
        .set_len(64 * MIB as u64)
        .unwrap();
    let out = std::process::Command::new(tool)
        .args(c.argv[1..].iter().map(|a| {
            if a == dev {
                img.as_os_str().to_os_string()
            } else {
                a.into()
            }
        }))
        .env("LC_ALL", "C")
        .envs(c.env.iter().map(|(k, v)| (k, v)))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "mke2fs: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut head = vec![0u8; 65536];
    std::io::Read::read_exact(&mut std::fs::File::open(&img).unwrap(), &mut head).unwrap();
    head
}

/// An ext4 label is bytes.  A Latin-1 one ("Donn\xe9es", fstab mounting by
/// LABEL=) is made again as it was, or the restore says it can't be.
#[test]
fn records_7a_latin1_ext_label() {
    for label in [&b"Donnees"[..], b"Donn\xe9es"] {
        let spec = [&b"LABEL="[..], label].concat();
        let t = ext_data_tree(label, &spec, b"/srv/data");
        let v = run(&t, true, bios_btrfs_runner());
        let b = plan(&v, &[("vda", "vdx"), ("vdc", "vdy")]);
        let mk = cmds(&b, Stage::Format, "mke2fs")
            .find(|c| c.argv.iter().any(|a| a == "/dev/vdy"))
            .unwrap_or_else(|| panic!("no mke2fs of /dev/vdy: {:?}", b.problems));
        let made = mke2fs_for_real(mk, "/dev/vdy");
        let got = &made[1024 + 120..1024 + 136];
        let mut want = label.to_vec();
        want.resize(16, 0);
        // What load's own read-back of the new file system says of it.
        let c = ext::probe(&MemSource(made.clone())).unwrap();
        let read = Obj::new()
            .set("type", c.kind.as_str())
            .set("uuid", c.uuid.as_deref())
            .set("label", c.label.as_deref())
            .build();
        let complaints: Vec<String> = b
            .stage(Stage::Format)
            .iter()
            .filter_map(|c| c.check.as_ref())
            .filter(|(d, _)| d == "/dev/vdy")
            .flat_map(|(d, source)| differences(d, source, &read))
            .filter(|x| x.contains("label"))
            .collect();
        let told = said(&v, &b)
            .iter()
            .any(|x| x.contains("UTF-8") || x.contains('\u{fffd}'));
        assert!(
            got == want || told,
            "source label {want:02x?}, the new one {got:02x?} (mke2fs -L {:?}), and nothing says so\nread-back's label complaints {complaints:?}\nsaid {:#?}",
            after(mk, "-L"),
            said(&v, &b)
        );
    }
}

/// A mount point that isn't UTF-8 is mounted at its own bytes for the
/// restore, or the restore says it can't be: at another path the files
/// under it land on the file system below.
#[test]
fn records_7b_latin1_mount_point() {
    let uuid = format!("UUID={DATA_UUID}");
    for point in [&b"/srv/donnees"[..], b"/srv/donn\xe9es"] {
        let t = ext_data_tree(b"data", uuid.as_bytes(), point);
        let v = run(&t, true, bios_btrfs_runner());
        let b = plan(&v, &[("vda", "vdx"), ("vdc", "vdy")]);
        let m = cmds(&b, Stage::Mount, "mount")
            .find(|c| c.argv.iter().any(|a| a == "/dev/vdy"))
            .unwrap_or_else(|| panic!("no mount of /dev/vdy: {:?}", b.stage(Stage::Mount)));
        let dir = m.argv.last().map(String::as_str).unwrap_or_default();
        let told = said(&v, &b)
            .iter()
            .any(|x| x.contains("UTF-8") || x.contains('\u{fffd}'));
        assert!(
            !dir.contains('\u{fffd}') || told,
            "source mount point {:?}: mounted at {dir:?}, and nothing says so\nsaid {:#?}",
            point.escape_ascii().to_string(),
            said(&v, &b)
        );
    }
}
