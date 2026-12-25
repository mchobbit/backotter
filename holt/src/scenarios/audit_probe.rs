// ---- audit 2026-12-14, area "probe": dump through load's plan ----
//
// One test a finding, each on a Debian 13 BIOS machine whose own plan has no
// problem, with one thing added.  Each asserts what a restore must do; the
// controls beside them differ only in the trigger.

use super::{MIB, arr, put, run, s, u};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::codes::ProblemCode;
use crate::load::commands::{self, Built, Cmd};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{Parsed, Stage, parse_args};
use crate::parttable::build::mbr_entry;
use crate::probe::{ext, md, xfs};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// Partition 1 of every disk here: 64 MiB at 1 MiB.
pub(super) const START: u64 = 2048;
pub(super) const SECTORS: u64 = 131_072;

/// The UUID whose sixteen bytes are all ID.
pub(super) fn uuid(id: u8) -> String {
    let h = |n: usize| format!("{id:02x}").repeat(n);
    format!("{}-{}-{}-{}-{}", h(4), h(2), h(2), h(2), h(6))
}

/// A 64 MiB ext4's superblock, its UUID all ID.
pub(super) fn ext4(id: u8, label: &str) -> Vec<u8> {
    let mut e = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, label);
    e[1024 + 104..1024 + 120].fill(id);
    e
}

/// A 72 MiB disk image: an MBR table, partition 1 holding FS.
pub(super) fn mbr_disk(fs: &[u8]) -> Vec<u8> {
    let mut img = vec![0u8; 72 * MIB];
    mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, 131_072);
    put(&mut img, 2048, fs);
    img
}

/// The machine: GRUB in sda's MBR, / ext4 on sda1.  FSTAB and MOUNTS are
/// the lines for what a test adds.
pub(super) fn machine(name: &str, fstab: &str, mounts: &str) -> Tree {
    with_sda(name, fstab, mounts, 72 * MIB)
}

/// `machine` with an image of LEN bytes for its 72 MiB sda, all zero past
/// them: quicker to write.
pub(super) fn with_sda(name: &str, fstab: &str, mounts: &str, len: usize) -> Tree {
    let t = Tree::new(name);
    t.debian13();
    let mut img = vec![0u8; len];
    img[..512].copy_from_slice(&grub::grub2_boot_img(1));
    img[440..444].copy_from_slice(&0x5eed_0001u32.to_le_bytes());
    put(&mut img, 1, &grub::grub2_diskboot_img());
    mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, 131_072);
    put(&mut img, 2048, &ext4(0x11, ""));
    let root = uuid(0x11);
    t.disk("sda", "8:0", &img, 512)
        .partition("sda", "sda1", "8:1", 1, START, SECTORS, &img)
        .file("/sys/block/sda/size", format!("{}\n", 72 * MIB / 512))
        .file(
            "/run/udev/data/b8:0",
            "S:disk/by-path/pci-0000:00:04.0\nE:ID_PATH=pci-0000:00:04.0\nE:ID_PART_TABLE_TYPE=dos\n",
        )
        .file(
            "/proc/self/mountinfo",
            format!("22 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n{mounts}"),
        )
        .file("/proc/cmdline", format!("root=UUID={root} ro quiet\n"))
        .file("/proc/sys/kernel/osrelease", "6.12.48+deb13-amd64\n")
        .file("/proc/sys/kernel/hostname", "deb13\n")
        .file(
            "/etc/fstab",
            format!("UUID={root} / ext4 errors=remount-ro 0 1\n{fstab}"),
        )
        .file("/var/lib/dpkg/status", "Package: grub-pc\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.12-9+deb13u2\n\nPackage: initramfs-tools\nStatus: install ok installed\nArchitecture: all\nVersion: 0.148.3\n")
        .file("/var/cache/debconf/config.dat", "Name: grub-pc/install_devices\nTemplate: grub-pc/install_devices\nValue: /dev/disk/by-path/pci-0000:00:04.0\nOwners: grub-pc\nFlags: seen\n\n")
        .file("/boot/grub/i386-pc/normal.mod", "x")
        .file("/boot/grub/i386-pc/core.img", "x")
        .file("/boot/grub/grub.cfg", format!("insmod part_msdos\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {root}\nmenuentry 'Debian GNU/Linux' {{\n\tlinux\t/boot/vmlinuz-6.12.48+deb13-amd64 root=UUID={root} ro quiet\n\tinitrd\t/boot/initrd.img-6.12.48+deb13-amd64\n}}\n"))
        .file("/boot/vmlinuz-6.12.48+deb13-amd64", "k")
        .file("/boot/initrd.img-6.12.48+deb13-amd64", "i")
        .file("/usr/sbin/update-initramfs", "");
    t
}

/// load's plan for dump V, every disk it uses on a target of its own (sdq
/// on, in the dump's order).
pub(super) fn planned(v: &Value) -> Built {
    planned_with(v, &[])
}

/// The same, with load's options ARGS.
pub(super) fn planned_with(v: &Value, args: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let pairs: Vec<(String, String)> = l
        .disks
        .iter()
        .filter(|d| d.used)
        .enumerate()
        .map(|(i, d)| {
            (
                d.name.clone(),
                format!("sd{}", char::from(b"qrstuvwxyz"[i])),
            )
        })
        .collect();
    // (As the partition stage records them.)
    let record = |(d, target): &(String, String)| {
        let made = l.str_at(&["generated"]).unwrap_or("-");
        let text = format!(
            "layout {} {made}\nsource {d}\ntarget {target} size=1 serial= wwid=\ntable -\n",
            l.hostname()
        );
        (crate::load::target::table_record(target), text)
    };
    let records = pairs.iter().map(record).collect();
    let args: Vec<String> = ["l.json"]
        .iter()
        .chain(args)
        .map(ToString::to_string)
        .collect();
    let Ok(Parsed::Run(o)) = parse_args(&args) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs,
            records,
            ..Mapping::default()
        },
    )
}

fn lines(b: &Built, stage: Stage) -> String {
    b.stage(stage).iter().map(|c| c.shell() + "\n").collect()
}

/// The disk entry NAME of dump V.
fn disk<'a>(v: &'a Value, name: &str) -> &'a Value {
    arr(v, &["storage", "disks"])
        .iter()
        .find(|d| d.get("name").and_then(Value::as_str) == Some(name))
        .unwrap_or_else(|| panic!("no disk {name}"))
}

/// probe-1: /dev/sdb was once formatted whole, then given an MBR table by a
/// tool that didn't wipe: the old ext4 superblock is still at byte 1024.
/// load makes partition 1's filesystem and none on the whole disk, over the
/// table it has just written.
#[test]
fn probe_1_a_stale_whole_disk_signature_is_not_formatted() {
    let fstab = format!("UUID={} /srv ext4 defaults 0 2\n", uuid(0x33));
    let mounts = "23 22 8:17 / /srv rw - ext4 /dev/sdb1 rw\n";
    // The control (no old superblock) first.
    for stale in [false, true] {
        let t = machine("audit-probe1", &fstab, mounts);
        let mut img = mbr_disk(&ext4(0x33, "part"));
        if stale {
            img[1024..2048].copy_from_slice(&ext4(0x22, "OLDWHOLE")[1024..2048]);
        }
        t.disk("sdb", "8:16", &img, 512)
            .partition("sdb", "sdb1", "8:17", 1, START, SECTORS, &img);
        let v = run(&t, true, FakeRunner::default());
        let d = disk(&v, "sdb");
        assert_eq!(s(d, &["partition_table", "type"]), "dos");
        assert_eq!(s(d, &["partitions", "0", "content", "label"]), "part");
        let b = planned(&v);
        assert!(b.problems.is_empty(), "stale={stale}: {:?}", b.problems);
        let format = lines(&b, Stage::Format);
        assert!(format.contains("/dev/sdr1"), "stale={stale}: {format}");
        let whole: Vec<String> = b
            .stage(Stage::Format)
            .iter()
            .filter(|c| {
                c.argv.iter().any(|a| a.starts_with("mk")) && c.argv.iter().any(|a| a == "/dev/sdr")
            })
            .map(Cmd::shell)
            .collect();
        assert!(
            whole.is_empty(),
            "stale={stale}: a filesystem is made on the whole disk, over its partition table: {whole:?}"
        );
    }
}

/// probe-2: an md RAID1 over two whole disks, partitioned, md0p1 mounted at
/// /data.  load makes md0p1 and mounts it for the restore, or refuses.
#[test]
fn probe_2_an_md_arrays_partitions_are_made() {
    // The control first: the same array with the ext4 on md0 itself.
    for partitioned in [false, true] {
        let (dev, devno) = if partitioned {
            ("md0p1", "259:0")
        } else {
            ("md0", "9:0")
        };
        let t = machine(
            "audit-probe2",
            &format!("/dev/{dev} /data ext4 defaults 0 2\n"),
            &format!("23 22 {devno} / /data rw - ext4 /dev/{dev} rw\n"),
        );
        for (n, d, i) in [("sdb", "8:16", 0u16), ("sdc", "8:32", 1)] {
            let m = md::sample::v1(73 * MIB, 4096, "deb13:0", 1, u32::from(i), i);
            t.disk(n, d, &m, 512)
                .file(&format!("/sys/block/{n}/holders/md0"), "");
        }
        let array = if partitioned {
            mbr_disk(&ext4(0x44, "data"))
        } else {
            let mut a = vec![0u8; 72 * MIB];
            put(&mut a, 0, &ext4(0x44, "data"));
            a
        };
        t.disk("md0", "9:0", &array, 512)
            .file("/sys/block/md0/slaves/sdb", "")
            .file("/sys/block/md0/slaves/sdc", "")
            .file("/sys/block/md0/md/level", "raid1\n")
            .file("/sys/block/md0/md/raid_disks", "2\n")
            .file("/sys/block/md0/md/metadata_version", "1.2\n")
            .file("/sys/block/md0/md/array_state", "clean\n")
            .file("/sys/block/md0/md/dev-sdb/slot", "0\n")
            .file("/sys/block/md0/md/dev-sdc/slot", "1\n");
        if partitioned {
            t.partition("md0", "md0p1", "259:0", 1, START, SECTORS, &array);
        }
        let v = run(&t, true, FakeRunner::default());
        // The dump has what a restore needs.
        let a = v.at(&["storage", "md_arrays", "0"]).unwrap();
        if partitioned {
            assert_eq!(s(a, &["partitions", "0", "name"]), "md0p1");
            assert_eq!(s(a, &["partitions", "0", "content", "type"]), "ext4");
        } else {
            assert_eq!(s(a, &["content", "type"]), "ext4");
        }
        let data = arr(&v, &["storage", "fstab"])
            .iter()
            .find(|e| e.get("file").and_then(Value::as_str) == Some("/data"))
            .unwrap();
        assert_eq!(s(data, &["resolves_to"]), dev);
        let b = planned(&v);
        let mount = lines(&b, Stage::Mount);
        let made = mount.contains("/mnt/bko-target/data");
        if !partitioned {
            assert!(b.problems.is_empty() && made, "{:?}\n{mount}", b.problems);
            continue;
        }
        assert!(
            made || !b.problems.is_empty(),
            "md0p1 (/data) is neither made and mounted nor refused.\nnotes: {:?}\npartition:\n{}assemble:\n{}format:\n{}mount:\n{mount}",
            b.notes,
            lines(&b, Stage::Partition),
            lines(&b, Stage::Assemble),
            lines(&b, Stage::Format),
        );
    }
}

/// probe-3: `ReiserFS` on the whole of /dev/sdb (no table), mounted at /data.
/// load can't make it: the dump warns and the plan refuses it
/// (`fs_unrecognised`), as README and holt-json.md say.
#[test]
fn probe_3_an_unrecognised_whole_disk_is_refused() {
    let t = machine(
        "audit-probe3",
        "/dev/sdb /data reiserfs defaults 0 2\n",
        "23 22 8:16 / /data rw - reiserfs /dev/sdb rw\n",
    );
    let mut img = vec![0u8; MIB];
    img[65536 + 52..65536 + 61].copy_from_slice(b"ReIsEr2Fs");
    t.disk("sdb", "8:16", &img, 512);
    let v = run(&t, true, FakeRunner::default());
    let d = disk(&v, "sdb");
    assert_eq!(d.get("content"), Some(&Value::Null));
    assert!(d.get("partition_table").is_none_or(Value::is_null));
    let data = arr(&v, &["storage", "fstab"])
        .iter()
        .find(|e| e.get("file").and_then(Value::as_str) == Some("/data"))
        .unwrap();
    assert_eq!(s(data, &["resolves_to"]), "sdb");
    let refused = |b: &Built| {
        b.coded_problems()
            .0
            .iter()
            .any(|p| p.code == ProblemCode::FsUnrecognised)
    };
    // The control: the same dump without sdb's boot_code is refused.
    let mut c = v.clone();
    let disks = c
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap();
    for d in disks {
        if d.get("name").and_then(Value::as_str) == Some("sdb") {
            if let Value::Obj(o) = d {
                o.retain(|(k, _)| k != "boot_code");
            }
        }
    }
    let control = planned(&c);
    assert!(refused(&control), "control: {:?}", control.problems);
    let b = planned(&v);
    let warned = v
        .get("warnings")
        .and_then(Value::as_array)
        .is_some_and(|w| {
            w.iter()
                .any(|w| w.as_str().is_some_and(|w| w.starts_with("sdb: ")))
        });
    assert!(
        refused(&b) && warned,
        "sdb: refused {}, warned {warned}; boot_code {}; problems {:?}; notes {:?}",
        refused(&b),
        d.get("boot_code").map(Value::compact).unwrap_or_default(),
        b.problems,
        b.notes,
    );
}

/// probe-4: an Intel firmware (IMSM) RAID1 volume, md126 in container md127,
/// mounted at /data.  Its metadata_version, external:/md127/0, is no
/// `mdadm --create --metadata=` value (mdadm 4.4: "unrecognised metadata
/// identifier"), and assemble runs after the targets are wiped: load
/// refuses at plan time, or makes the container and volume.
#[test]
fn probe_4_a_firmware_raid_volume_is_not_created_as_native_md() {
    let t = machine(
        "audit-probe4",
        "/dev/md126 /data ext4 defaults 0 2\n",
        "23 22 9:126 / /data rw - ext4 /dev/md126 rw\n",
    );
    let mut data = vec![0u8; 72 * MIB];
    put(&mut data, 0, &ext4(0x44, "data"));
    for (n, d) in [("sdb", "8:16"), ("sdc", "8:32")] {
        t.disk(n, d, &data, 512)
            .file(&format!("/sys/block/{n}/holders/md126"), "")
            .file(&format!("/sys/block/{n}/holders/md127"), "")
            .file(
                &format!("/run/udev/data/b{d}"),
                "E:ID_FS_TYPE=isw_raid_member\nE:ID_FS_USAGE=raid\n",
            );
    }
    // The container has no size.
    t.disk("md127", "9:127", &[], 512)
        .file("/sys/block/md127/md/metadata_version", "external:imsm\n")
        .file("/sys/block/md127/md/level", "\n")
        .file("/sys/block/md127/md/array_state", "inactive\n");
    t.disk("md126", "9:126", &data, 512)
        .file("/sys/block/md126/slaves/sdb", "")
        .file("/sys/block/md126/slaves/sdc", "")
        .file("/sys/block/md126/md/level", "raid1\n")
        .file("/sys/block/md126/md/raid_disks", "2\n")
        .file(
            "/sys/block/md126/md/metadata_version",
            "external:/md127/0\n",
        )
        .file("/sys/block/md126/md/array_state", "active\n")
        .file("/sys/block/md126/md/dev-sdb/slot", "0\n")
        .file("/sys/block/md126/md/dev-sdc/slot", "1\n");
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(
        s(&v, &["storage", "md_arrays", "0", "md", "metadata_version"]),
        "external:/md127/0"
    );
    let b = planned(&v);
    let assemble = lines(&b, Stage::Assemble);
    assert!(
        !assemble.contains("--metadata=external:") || !b.problems.is_empty(),
        "no problem, so the load goes ahead, wipes the targets and then runs an mdadm that fails.\nwarnings: {:?}\nnotes: {:?}\npartition:\n{}assemble:\n{assemble}",
        v.get("warnings").map(Value::compact),
        b.notes,
        lines(&b, Stage::Partition),
    );
}

/// probe-5: XFS on sdb1 with its realtime section on sdc1.  load makes the
/// filesystem with a realtime section (mkfs.xfs -r rtdev=), or refuses.
#[test]
fn probe_5_an_xfs_realtime_section_is_remade_or_refused() {
    // The control first: the same filesystem with no realtime section.
    for rt in [false, true] {
        let opts = if rt { "rtdev=/dev/sdc1" } else { "defaults" };
        let t = machine(
            "audit-probe5",
            &format!("/dev/sdb1 /big xfs {opts} 0 0\n"),
            &format!(
                "23 22 8:17 / /big rw - xfs /dev/sdb1 rw{}\n",
                if rt { ",rtdev=/dev/sdc1" } else { "" }
            ),
        );
        // 64 MiB of data blocks in 4 AGs; a realtime section of as many
        // blocks in 64 KiB extents.
        let mut x = xfs::sample::image("big");
        x[8..16].copy_from_slice(&16384u64.to_be_bytes());
        x[84..88].copy_from_slice(&4096u32.to_be_bytes());
        x[96..100].copy_from_slice(&2560u32.to_be_bytes());
        if rt {
            x[16..24].copy_from_slice(&16384u64.to_be_bytes());
            x[24..32].copy_from_slice(&1024u64.to_be_bytes());
            x[80..84].copy_from_slice(&16u32.to_be_bytes());
        }
        let big = mbr_disk(&x);
        let rtdisk = mbr_disk(&[]);
        t.disk("sdb", "8:16", &big, 512)
            .partition("sdb", "sdb1", "8:17", 1, START, SECTORS, &big)
            .disk("sdc", "8:32", &rtdisk, 512)
            .partition("sdc", "sdc1", "8:33", 1, START, SECTORS, &rtdisk);
        let v = run(&t, true, FakeRunner::default());
        let c = disk(&v, "sdb").at(&["partitions", "0", "content"]).unwrap();
        assert_eq!(u(c, &["realtime_blocks"]), if rt { 16384 } else { 0 });
        let b = planned(&v);
        let format = lines(&b, Stage::Format);
        let mkfs = format
            .lines()
            .find(|l| l.contains("mkfs.xfs"))
            .unwrap_or_else(|| panic!("no mkfs.xfs: {format}"));
        if !rt {
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            continue;
        }
        assert!(
            mkfs.contains("rtdev=") || !b.problems.is_empty(),
            "the realtime section is neither remade nor refused.\nmkfs: {mkfs}\nwarnings: {:?}\nnotes: {:?}\nmount:\n{}",
            v.get("warnings").map(Value::compact),
            b.notes,
            lines(&b, Stage::Mount),
        );
    }
}

// ---- B2 (open-findings-B): refused at load, warned at dump ----

/// The `unsupported` problems' `what` of B.
fn unsupported(b: &Built) -> Vec<String> {
    b.coded_problems()
        .iter()
        .filter(|p| p.code == ProblemCode::Unsupported)
        .filter_map(|p| p.str_field("what").map(str::to_string))
        .collect()
}

fn warnings(v: &Value) -> Vec<String> {
    v.get("warnings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// probe-4's machine: an IMSM RAID1 volume md126 in container md127 (sdb,
/// sdc), mounted at /data.
fn imsm_machine() -> Tree {
    let t = machine(
        "b2-imsm",
        "/dev/md126 /data ext4 defaults 0 2\n",
        "23 22 9:126 / /data rw - ext4 /dev/md126 rw\n",
    );
    let mut data = vec![0u8; 72 * MIB];
    put(&mut data, 0, &ext4(0x44, "data"));
    for (n, d) in [("sdb", "8:16"), ("sdc", "8:32")] {
        t.disk(n, d, &data, 512)
            .file(&format!("/sys/block/{n}/holders/md126"), "")
            .file(&format!("/sys/block/{n}/holders/md127"), "")
            .file(
                &format!("/run/udev/data/b{d}"),
                "E:ID_FS_TYPE=isw_raid_member\nE:ID_FS_USAGE=raid\n",
            );
    }
    t.disk("md127", "9:127", &[], 512)
        .file("/sys/block/md127/md/metadata_version", "external:imsm\n")
        .file("/sys/block/md127/md/level", "\n")
        .file("/sys/block/md127/md/array_state", "inactive\n");
    t.disk("md126", "9:126", &data, 512)
        .file("/sys/block/md126/slaves/sdb", "")
        .file("/sys/block/md126/slaves/sdc", "")
        .file("/sys/block/md126/md/level", "raid1\n")
        .file("/sys/block/md126/md/raid_disks", "2\n")
        .file(
            "/sys/block/md126/md/metadata_version",
            "external:/md127/0\n",
        )
        .file("/sys/block/md126/md/array_state", "active\n")
        .file("/sys/block/md126/md/dev-sdb/slot", "0\n")
        .file("/sys/block/md126/md/dev-sdc/slot", "1\n");
    t
}

/// probe-4 (B2): firmware RAID is warned of at dump (once, by its volume)
/// and refused at load (`unsupported`, `md_external_metadata`), before any
/// write.  The same dump with native metadata isn't.
#[test]
fn b2_firmware_raid_is_warned_at_dump_and_refused_at_load() {
    let v = run(&imsm_machine(), true, FakeRunner::default());
    let w = warnings(&v);
    let fw: Vec<&String> = w.iter().filter(|l| l.contains("firmware RAID")).collect();
    assert_eq!(fw.len(), 1, "{w:#?}");
    assert!(
        fw[0].starts_with("md126 is firmware RAID (md metadata external:/md127/0: Intel Matrix Storage/IMSM or DDF")
            && fw[0].contains("bko-holt load can't make it, and refuses to restore this layout"),
        "{}",
        fw[0]
    );
    let b = planned(&v);
    let what = unsupported(&b);
    assert!(
        !what.is_empty() && what.iter().all(|w| w == "md_external_metadata"),
        "{:?}",
        b.problems
    );
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("md array md126: firmware RAID (metadata external:/md127/0")),
        "{:?}",
        b.problems
    );
    // The neighbours: the same arrays with native metadata.
    for meta in ["1.2", "0.90"] {
        let native = crate::json::parse(
            &v.compact()
                .replace("external:/md127/0", meta)
                .replace("external:imsm", meta),
        )
        .unwrap();
        let b = planned(&native);
        assert!(
            !unsupported(&b).iter().any(|w| w == "md_external_metadata"),
            "{meta}: {:?}",
            b.problems
        );
    }
}

/// XFS on sdb1, its realtime section (if RT) on sdc1.
fn xfs_rt_dump(rt: bool) -> Value {
    let opts = if rt { "rtdev=/dev/sdc1" } else { "defaults" };
    let t = machine(
        "b2-xfsrt",
        &format!("/dev/sdb1 /big xfs {opts} 0 0\n"),
        &format!(
            "23 22 8:17 / /big rw - xfs /dev/sdb1 rw{}\n",
            if rt { ",rtdev=/dev/sdc1" } else { "" }
        ),
    );
    let mut x = xfs::sample::image("big");
    x[8..16].copy_from_slice(&16384u64.to_be_bytes());
    x[84..88].copy_from_slice(&4096u32.to_be_bytes());
    x[96..100].copy_from_slice(&2560u32.to_be_bytes());
    if rt {
        x[16..24].copy_from_slice(&16384u64.to_be_bytes());
        x[24..32].copy_from_slice(&1024u64.to_be_bytes());
        x[80..84].copy_from_slice(&16u32.to_be_bytes());
    }
    let big = mbr_disk(&x);
    let rtdisk = mbr_disk(&[]);
    t.disk("sdb", "8:16", &big, 512)
        .partition("sdb", "sdb1", "8:17", 1, START, SECTORS, &big)
        .disk("sdc", "8:32", &rtdisk, 512)
        .partition("sdc", "sdc1", "8:33", 1, START, SECTORS, &rtdisk);
    run(&t, true, FakeRunner::default())
}

/// probe-5 (B2): an XFS with a realtime section is warned of at dump and
/// refused at load (`unsupported`, `xfs_realtime`); one without isn't.
#[test]
fn b2_xfs_realtime_is_warned_at_dump_and_refused_at_load() {
    let v = xfs_rt_dump(true);
    let w = warnings(&v);
    assert!(
        w.iter().any(|l| l.starts_with("sdb1 holds an XFS with a realtime section (16384 blocks, on a realtime device of its own): bko-holt load can't make an XFS realtime section, and refuses to restore this filesystem")),
        "{w:#?}"
    );
    let b = planned(&v);
    assert_eq!(unsupported(&b), ["xfs_realtime"], "{:?}", b.problems);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("sdb1: its XFS has a realtime section (16384 blocks")),
        "{:?}",
        b.problems
    );
    // The neighbour: ordinary XFS.
    let v = xfs_rt_dump(false);
    assert!(
        !warnings(&v).iter().any(|l| l.contains("realtime")),
        "{:?}",
        warnings(&v)
    );
    let b = planned(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(lines(&b, Stage::Format).contains("mkfs.xfs"));
}

/// An XFS on sdb1 whose external log is sdc1, at sector 63 (an old MBR
/// disk's alignment), so in sdc's first 256 KiB: the whole disk's scan
/// reached the log's records, and sdc, listed before sdc1, was taken for
/// the log's device, which load gave mkfs.xfs as `-l logdev=` of the whole
/// target disk, over the table its partition stage had written.  The log
/// is sdc1's, mounted or not, and its target's partition is mkfs.xfs's log
/// device.  The control: the same log at 1 MiB, past the disk's scan.
#[test]
fn an_xfs_log_partition_at_sector_63_is_the_log_device_not_its_disk() {
    let mount = "23 22 8:17 / /big rw - xfs /dev/sdb1 rw,logdev=/dev/sdc1\n";
    for (start, mounted) in [(63, false), (63, true), (START, false)] {
        let fstab = "/dev/sdb1 /big xfs logdev=/dev/sdc1 0 0\n";
        let t = machine("xfs-log63", fstab, if mounted { mount } else { "" });
        let mut x = xfs::sample::image("big");
        x[48..56].fill(0);
        let big = mbr_disk(&x);
        let mut logdisk = vec![0u8; 72 * MIB];
        let (at, n) = (start as u32, SECTORS as u32);
        mbr_entry(&mut logdisk[..512], 0, 0, 0x83, at, n);
        put(&mut logdisk, start as usize, &xfs::sample::log_record(0xa0));
        t.disk("sdb", "8:16", &big, 512)
            .partition("sdb", "sdb1", "8:17", 1, START, SECTORS, &big)
            .disk("sdc", "8:32", &logdisk, 512)
            .partition("sdc", "sdc1", "8:33", 1, start, SECTORS, &logdisk);
        let v = run(&t, true, FakeRunner::default());
        let logs = arr(&v, &["storage", "xfs_external_logs"]);
        assert_eq!(logs.len(), 1, "{start} {mounted}");
        assert_eq!(s(&logs[0], &["log_device"]), "sdc1", "{start} {mounted}");
        assert_eq!(disk(&v, "sdc").get("content"), Some(&Value::Null));
        let p = disk(&v, "sdc").at(&["partitions", "0", "content"]).unwrap();
        assert_eq!(s(p, &["type"]), "xfs_external_log");
        let b = planned(&v);
        let format = lines(&b, Stage::Format);
        let mkfs = format
            .lines()
            .find(|l| l.contains("mkfs.xfs"))
            .unwrap_or_else(|| panic!("no mkfs.xfs: {format}"));
        let log = mkfs.split_whitespace().skip_while(|w| *w != "-l").nth(1);
        assert!(
            log.is_some_and(|l| l.split(',').any(|o| o == "logdev=/dev/sds1")),
            "{start} {mounted}: {mkfs}\n{:?}",
            b.problems
        );
    }
}
