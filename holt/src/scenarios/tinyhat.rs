// ---- Tiny Hat 1 -------------------------------------------------------------

use super::{arr, put, s, u, without_sizes};
use crate::bootcode::samples as grub;
use crate::fatfs::testimg::{dir, fat16, file};
use crate::json::Value;
use crate::parttable::build::mbr_entry;
use crate::probe::xfs;
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;
use crate::tinyhat::tests::{MKFS_TIME, bzimage, squashfs};
use crate::tinyhat::{code, root_dir_name};

/// The fixed XFS UUID every TINYHAT has, and the THDATA of the scenario.
const BOOT_UUID: [u8; 16] = [
    0x74, 0x17, 0xa7, 0x00, 0, 0, 0x40, 0, 0x80, 0, 0, 0, 0, 0, 0x74, 0x17,
];
const DATA_UUID: [u8; 16] = [
    0x5e, 0x1f, 0x0d, 0xa7, 0x11, 0x22, 0x43, 0x33, 0x84, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xaa,
];
/// Where dump's own read-only mounts go.
const OWN_BOOT: &str = "/run/bko-holt/tinyhat-boot";
const OWN_DATA: &str = "/run/bko-holt/tinyhat-data";
const OWN_XFS: &str = crate::tinyhat::OWN_XFS_OPTIONS;

/// How the scenario's machine differs from tinyhat64 after its build.
#[derive(Clone)]
pub(super) struct Th {
    /// p3 THDATA there (else the image never booted).
    data: bool,
    /// The kernel's command line's persistence words.
    cmdline: &'static str,
    /// arch.cfg's line (None: no arch.cfg).
    arch_cfg: Option<&'static str>,
    /// /persist mounted (from THDATA, or from machine mode's save file).
    persist: Persist,
    /// A second Tiny Hat disk attached (vdb, its TINYHAT and THDATA).
    second_disk: bool,
    /// Booted from the .iso.
    iso: bool,
    /// pacman's lock in the root.
    pacman_lock: bool,
    /// A USB stick mounted at /mnt/usb.
    usb: bool,
    /// /run/tinyhat/persistroot there.
    persistroot: bool,
    /// os-release's ID (tinyhat; arch32 for 1.0.6 and older).
    os_id: &'static str,
}

#[derive(Clone, Copy, PartialEq)]
enum Persist {
    Thdata,
    SaveFile,
    None,
}

impl Default for Th {
    fn default() -> Self {
        Self {
            data: true,
            cmdline: "tinyhat.label=TINYHAT tinyhat.persist=stick console=ttyS0,115200",
            arch_cfg: Some("set tinyhat_arch=x86_64\n"),
            persist: Persist::Thdata,
            second_disk: false,
            iso: false,
            pacman_lock: false,
            usb: false,
            persistroot: true,
            os_id: "tinyhat",
        }
    }
}

fn xfs_with(label: &str, uuid: [u8; 16]) -> Vec<u8> {
    let mut img = xfs::sample::image(label);
    img[32..48].copy_from_slice(&uuid);
    img
}

/// The ESP as mkimg.sh makes it (FAT16 1234-ABCD with no label: shim as
/// BOOTX64.EFI, GRUB, the 32-bit loader, the empty grubenv grub-editenv
/// left with th_cmdline set by make-tinyhat.sh).
fn esp() -> Vec<u8> {
    fat16(
        32768,
        0x1234_abcd,
        "NO NAME",
        &[
            dir(
                "EFI",
                vec![dir(
                    "BOOT",
                    vec![
                        file("BOOTX64.EFI", "MZshim"),
                        file("BOOTIA32.EFI", "MZgrub32"),
                        file("grubx64.efi", "MZgrub"),
                        file("mmx64.efi", "MZmm"),
                    ],
                )],
            ),
            dir(
                "tinyhat",
                vec![file(
                    "grubenv",
                    crate::snapcore::tests::grubenv(&[
                        "th_mode=stick",
                        "th_cmdline=console=ttyS0,115200",
                    ]),
                )],
            ),
            file("TINY_HAT_SECURE_BOOT.cer", [0x30u8, 0x82]),
        ],
    )
}

/// The 32-bit image's ESP (tinyhat32-1.0.8.img): GRUB's BOOTIA32.EFI and
/// the grubenv only, no shim, no x64 GRUB, no certificate.
fn esp32() -> Vec<u8> {
    fat16(
        32768,
        0x1234_abcd,
        "NO NAME",
        &[
            dir(
                "EFI",
                vec![dir("BOOT", vec![file("BOOTIA32.EFI", "MZgrub32")])],
            ),
            dir(
                "tinyhat",
                vec![file(
                    "grubenv",
                    crate::snapcore::tests::grubenv(&[
                        "th_mode=stick",
                        "th_cmdline=console=ttyS0,115200",
                    ]),
                )],
            ),
        ],
    )
}

/// An MBR disk as tinyhat64-1.0.8.img makes it, shrunk: the id
/// 0x7417a700, p1 the 16 MiB ESP at 2048, p2 TINYHAT (bootable), p3
/// THDATA when DATA; GRUB's boot.img in the MBR and core.img in sectors 1
/// to 438.
fn disk(data: bool) -> Vec<u8> {
    disk_with(data, &esp())
}

/// disk, with ESP as p1's file system (tinyhat32's: `esp32`).
fn disk_with(data: bool, esp: &[u8]) -> Vec<u8> {
    let (p2, p3, n) = (34816u32, 35072u32, 256u32);
    let mut img = vec![0u8; (p3 as usize + n as usize) * 512];
    img[..440].copy_from_slice(&grub::grub2_boot_img(1)[..440]);
    img[440..444].copy_from_slice(&0x7417_a700u32.to_le_bytes());
    mbr_entry(&mut img, 0, 0, 0xef, 2048, 32768);
    mbr_entry(&mut img, 1, 0x80, 0x83, p2, n);
    if data {
        mbr_entry(&mut img, 2, 0, 0x83, p3, n);
    }
    let mut core = grub::grub2_diskboot_img();
    core.resize(438 * 512, 0x5a);
    put(&mut img, 1, &core);
    put(&mut img, 2048, esp);
    put(&mut img, p2 as usize, &xfs_with("TINYHAT", BOOT_UUID));
    if data {
        put(&mut img, p3 as usize, &xfs_with("THDATA", DATA_UUID));
    }
    img
}

/// TINYHAT's files at BASE.
fn boot_files(t: &Tree, base: &str, arch_cfg: Option<&str>) {
    t.file(&format!("{base}/tinyhat/root.sfs"), squashfs(4096))
        .file(
            &format!("{base}/boot/vmlinuz"),
            bzimage("7.3.5-tinyhat64 (tinyhat@tinyhat) #1 SMP PREEMPT @1795256159\0"),
        )
        .file(
            &format!("{base}/boot/initramfs.img"),
            [0x28u8, 0xb5, 0x2f, 0xfd],
        )
        .file(
            &format!("{base}/boot/grub/grub.cfg"),
            "load_env -f \"$th_env\" th_mode th_cmdline\n",
        );
    if let Some(a) = arch_cfg {
        t.file(&format!("{base}/boot/grub/arch.cfg"), a);
    }
}

/// THDATA's files at BASE: the running root's upper (a mark, a package
/// installed with pacman) and work, and the state persist bind-mounts.
fn data_files(t: &Tree, base: &str) {
    let r = format!("{base}/{}", root_dir_name(MKFS_TIME));
    t.file(&format!("{r}/upper/etc/bko-mark"), "tinyhat64\n")
        .file(
            &format!("{r}/upper/var/lib/pacman/local/htop-3.4.1-1/desc"),
            "%NAME%\nhtop\n\n%VERSION%\n3.4.1-1\n",
        )
        .dir(&format!("{r}/work/work"))
        .file(&format!("{base}/home/tinyhat/notes.txt"), "hi\n")
        .dir(&format!("{base}/state"))
        .dir(&format!("{base}/dropbear"));
}

/// A running tinyhat64 (docs/design/tinyhat.md, "Guests"): `/` the
/// overlay of the squashfs (loop0, its backing file on the detached
/// TINYHAT) and THDATA's root-<mkfs time>/upper, THDATA at /persist with
/// persist's binds, TINYHAT detached, the ESP automounted at /media/vda1.
pub(super) fn live_tree(th: &Th) -> Tree {
    let t = Tree::new("scn-tinyhat");
    let img = disk(th.data);
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 32768, &img)
        .partition("vda", "vda2", "254:2", 2, 34816, 256, &img)
        .file("/sys/block/vda/device/model", "")
        .disk("loop0", "7:0", &[0u8; 4096], 512)
        .file(
            "/sys/block/loop0/loop/backing_file",
            "/run/tinyhat/boot/tinyhat/root.sfs\n",
        );
    if th.data {
        t.partition("vda", "vda3", "254:3", 3, 35072, 256, &img);
    }
    if th.second_disk {
        let other = disk(true);
        t.disk("vdb", "254:16", &other, 512)
            .partition("vdb", "vdb1", "254:17", 1, 2048, 32768, &other)
            .partition("vdb", "vdb2", "254:18", 2, 34816, 256, &other)
            .partition("vdb", "vdb3", "254:19", 3, 35072, 256, &other)
            .file("/sys/block/vdb/device/model", "");
    }
    let root = root_dir_name(MKFS_TIME);
    let mut mi = format!(
        "20 1 0:20 / / rw,relatime shared:1 - overlay overlay rw,lowerdir=/run/tinyhat/lower,upperdir=/run/tinyhat/data/{root}/upper,workdir=/run/tinyhat/data/{root}/work\n\
         22 20 0:21 / /run rw,nosuid,nodev shared:2 - tmpfs tmpfs rw,mode=755\n\
         23 22 7:0 / /run/tinyhat/lower ro,relatime shared:3 - squashfs /dev/loop0 ro\n"
    );
    match th.persist {
        Persist::Thdata => mi.push_str(
            "30 20 254:3 / /persist rw,noatime shared:4 - xfs /dev/vda3 rw,lazytime,attr2,inode64,logbufs=8,logbsize=32k,noquota\n\
             31 20 254:3 /home /home rw,noatime shared:4 - xfs /dev/vda3 rw,lazytime,attr2,inode64,noquota\n\
             32 20 254:3 /state /var/lib/tinyhat rw,noatime shared:4 - xfs /dev/vda3 rw,lazytime,attr2,inode64,noquota\n",
        ),
        Persist::SaveFile => {
            t.disk("loop1", "7:1", &xfs_with("THCONFIG", DATA_UUID), 512)
                .file(
                    "/sys/block/loop1/loop/backing_file",
                    "/run/tinyhat/host/tinyhat/config.img\n",
                );
            mi.push_str(
                "30 20 7:1 / /persist rw,noatime shared:4 - xfs /dev/loop1 rw,lazytime,attr2,inode64,noquota\n",
            );
        }
        Persist::None => {}
    }
    // Tiny Hat's udev rule (90-tinyhat-automount.rules) mounts the ESP
    // read-write at /media/vda1, as the tinyhat64 guest shows.
    mi.push_str("35 20 254:1 / /media/vda1 rw,nosuid,nodev,relatime shared:7 - vfat /dev/vda1 rw,uid=1000,fmask=0022,dmask=0022\n");
    if th.iso {
        mi.push_str("24 22 11:0 / /run/tinyhat/boot ro,relatime shared:5 - iso9660 /dev/sr0 ro\n");
    }
    if th.usb {
        let usb = super::ext4_with("photos", "c0ffee00-0000-4000-8000-000000000001");
        t.disk("sdb", "8:16", &usb, 512)
            .file("/sys/block/sdb/device/model", "");
        mi.push_str("40 20 8:16 / /mnt/usb rw,relatime shared:6 - ext4 /dev/sdb rw\n");
    }
    t.file("/proc/self/mountinfo", mi)
        .file(
            "/etc/os-release",
            crate::osrel::tests::TINYHAT.replace("ID=tinyhat", &format!("ID={}", th.os_id)),
        )
        .file("/usr/lib/os-release", "NAME=\"Arch Linux 32\"\nID=arch32\nID_LIKE=arch\nBUILD_ID=rolling\n")
        .file("/usr/lib/tinyhat/persist", "#!/bin/sh\n")
        .file("/etc/fstab", "# Static information about the filesystems.\n# <file system> <dir> <type> <options> <dump> <pass>\n")
        .file("/etc/hostname", "tinyhat\n")
        .file("/proc/sys/kernel/osrelease", "7.3.5-tinyhat64\n")
        .file(
            "/proc/cmdline",
            format!("vt.global_cursor_default=0 quiet {} \n", th.cmdline),
        )
        .file("/run/tinyhat/bootdev", "/dev/vda2\n")
        .file(
            "/var/lib/pacman/local/bash-5.3.3-1/desc",
            "%NAME%\nbash\n\n%VERSION%\n5.3.3-1\n\n%ARCH%\nx86_64\n",
        )
        .file(
            "/var/lib/pacman/local/htop-3.4.1-1/desc",
            "%NAME%\nhtop\n\n%VERSION%\n3.4.1-1\n\n%ARCH%\nx86_64\n",
        );
    if th.persistroot {
        t.file("/run/tinyhat/persistroot", format!("{root}\n"));
    }
    if th.pacman_lock {
        t.file("/var/lib/pacman/db.lck", "");
    }
    boot_files(&t, OWN_BOOT, th.arch_cfg);
    if th.persist == Persist::Thdata {
        data_files(&t, "/persist");
    }
    t
}

/// dump's commands: its read-only mount of TINYHAT (vda2) and THDATA
/// (offline: vdb2, vdb3), and unsquashfs on the squashfs.
pub(super) fn runner(boot_dev: &str, data_dev: &str) -> FakeRunner {
    let sfs = format!("{OWN_BOOT}/tinyhat/root.sfs");
    FakeRunner::default()
        .with(
            &format!("mount -t xfs -o {OWN_XFS} {boot_dev} {OWN_BOOT}"),
            "",
        )
        .with(&format!("umount {OWN_BOOT}"), "")
        .with(
            &format!("mount -t xfs -o {OWN_XFS} {data_dev} {OWN_DATA}"),
            "",
        )
        .with(&format!("umount {OWN_DATA}"), "")
        .with(
            &format!("unsquashfs -cat {sfs} etc/os-release"),
            crate::osrel::tests::TINYHAT,
        )
        .with(
            &format!("unsquashfs -l {sfs} var/lib/pacman/local"),
            "squashfs-root\nsquashfs-root/var/lib/pacman/local\nsquashfs-root/var/lib/pacman/local/bash-5.3.3-1\nsquashfs-root/var/lib/pacman/local/bash-5.3.3-1/desc\nsquashfs-root/var/lib/pacman/local/tinyhat-base-1.0.8-1/desc\n",
        )
}

fn live_run(th: &Th) -> Value {
    let t = live_tree(th);
    super::run(&t, true, runner("/dev/vda2", "/dev/vda3"))
}

fn th(v: &Value) -> &Value {
    v.at(&["boot", "tinyhat"]).expect("boot.tinyhat")
}

fn codes(v: &Value, k: &str) -> Vec<String> {
    arr(th(v), &[k])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// tinyhat64 running (docs/design/tinyhat.md, TH2): boot.tinyhat from
/// TINYHAT (read through dump's own read-only mount), the ESP (read off the
/// partition) and THDATA at /persist; the MBR's code and core.img in the
/// gap; the live pacman database; `backup_sources` the three roots in place
/// of the overlay and persist's binds, TINYHAT with the
/// read-only mount a backup makes.
#[test]
fn tinyhat_guest() {
    let v = live_run(&Th::default());
    // (THDATA's free space is the test directory's, through statvfs: its
    // warning, should that be nearly full, isn't this test's.)
    let warnings: Vec<&Value> = arr(&v, &["warnings"])
        .iter()
        .filter(|w| {
            !w.as_str()
                .is_some_and(|w| w.starts_with("Tiny Hat: THDATA has under"))
        })
        .collect();
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(s(&v, &["os", "id"]), "tinyhat");
    assert_eq!(crate::tinyhat::refusal(&v), None);
    let t = th(&v);
    assert_eq!(t.get("live"), Some(&Value::Bool(true)));
    assert_eq!((s(t, &["disk"]), s(t, &["disk_id"])), ("vda", "7417a700"));
    assert_eq!(s(t, &["mode"]), "stick");
    let roles: Vec<(&str, &str, &str)> = arr(t, &["partitions"])
        .iter()
        .map(|p| (s(p, &["role"]), s(p, &["device"]), s(p, &["at"])))
        .collect();
    assert_eq!(
        roles,
        [
            ("esp", "vda1", "/run/tinyhat/esp"),
            ("boot", "vda2", "/run/tinyhat/boot"),
            ("data", "vda3", "/persist"),
        ]
    );
    assert_eq!(s(t, &["partitions", "1", "fs_label"]), "TINYHAT");
    assert_eq!(
        s(t, &["partitions", "1", "fs_uuid"]),
        "7417a700-0000-4000-8000-000000007417"
    );
    assert_eq!(s(t, &["grubenv", "th_mode"]), "stick");
    assert_eq!(s(t, &["grubenv", "th_cmdline"]), "console=ttyS0,115200");
    assert_eq!(
        (
            t.at(&["esp", "bootx64"]),
            t.at(&["esp", "bootia32"]),
            s(t, &["esp", "volume_id"])
        ),
        (
            Some(&Value::Bool(true)),
            Some(&Value::Bool(true)),
            "1234-ABCD"
        )
    );
    let sq = t.at(&["boot", "squashfs"]).unwrap();
    assert_eq!(u(sq, &["size_bytes"]), 4096);
    assert_eq!(
        s(sq, &["sha256"]),
        crate::bytes::sha256_hex(&squashfs(4096))
    );
    assert_eq!(u(sq, &["mkfs_time"]), u64::from(MKFS_TIME));
    assert_eq!(s(sq, &["created"]), "2026-11-25T21:58:18Z");
    assert_eq!(s(sq, &["compression"]), "xz");
    assert_eq!(s(sq, &["root_dir"]), "root-1795643898");
    assert_eq!(s(t, &["boot", "arch_cfg", "arch"]), "x86_64");
    assert_eq!(s(t, &["boot", "kernel", "version"]), "7.3.5-tinyhat64");
    assert_eq!(s(t, &["data", "current_root"]), "root-1795643898");
    assert_eq!(s(t, &["data", "persistroot"]), "root-1795643898");
    let roots = arr(t, &["data", "roots"]);
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].get("current"), Some(&Value::Bool(true)));
    assert_eq!(roots[0].get("work"), Some(&Value::Bool(true)));
    assert_eq!(s(t, &["lower"]), "/run/tinyhat/boot/tinyhat/root.sfs");
    assert_eq!(s(t, &["packages", "source"]), "pacman database");
    assert_eq!(
        arr(t, &["packages", "list"]),
        &vec![Value::from("bash 5.3.3-1"), Value::from("htop 3.4.1-1")]
    );
    // The MBR's 440 bytes and the gap (sectors 1-438), each with its hash.
    let a = t.at(&["boot_areas"]).unwrap();
    assert_eq!(s(a, &["mbr_code_kind"]), "grub2");
    assert_eq!(u(a, &["grub_core_lba"]), 1);
    assert_eq!(u(a, &["first_partition_lba"]), 2048);
    let code = crate::bytes::unbase64(s(a, &["mbr_code_b64"])).unwrap();
    assert_eq!(code.len(), 440);
    assert_eq!(s(a, &["mbr_code_sha256"]), crate::bytes::sha256_hex(&code));
    let gap = crate::bytes::unbase64(s(a, &["gap", "image_b64"])).unwrap();
    assert_eq!((gap.len(), u(a, &["gap", "last_sector"])), (438 * 512, 438));
    assert_eq!(s(a, &["gap", "sha256"]), crate::bytes::sha256_hex(&gap));
    assert!(codes(&v, "refusal_codes").is_empty());
    assert!(
        codes(&v, "warning_codes")
            .iter()
            .all(|c| c == code::PERSIST_LOW_FREE)
    );
    // backup_sources: the three roots; THDATA where it is, the others
    // with the read-only mount a backup makes.
    let bs = arr(&v, &["storage", "backup_sources"]);
    let paths: Vec<(&str, Option<&str>, Option<&str>, Option<&str>)> = bs
        .iter()
        .map(|b| {
            (
                s(b, &["path"]),
                b.get("from").and_then(Value::as_str),
                b.at(&["mount", "device"]).and_then(Value::as_str),
                b.at(&["mount", "options"]).and_then(Value::as_str),
            )
        })
        .collect();
    assert_eq!(
        paths,
        [
            ("/persist", Some("/persist"), None, None),
            (
                "/run/tinyhat/boot",
                None,
                Some("/dev/vda2"),
                Some("ro,nouuid,nodev,nosuid,noexec")
            ),
            // Read where the automount has it: a second, read-only mount
            // of it would fail.
            ("/run/tinyhat/esp", Some("/media/vda1"), None, None),
        ]
    );
    assert!(bs.iter().all(|b| s(b, &["note"]).starts_with("Tiny Hat: ")));
}

/// grubenv changed since another dump in this boot: the ESP is read
/// through its own node, as it is now, not through the whole disk's, whose
/// cache (vda here) the mounted partitions have kept from that dump.
#[test]
fn tinyhat_live_reads_the_esp_as_it_is_now() {
    let t = live_tree(&Th::default());
    let mut now = esp();
    let at = now.windows(5).position(|w| w == b"ttyS0").unwrap();
    now[at + 4] = b'1';
    t.file("/dev/vda1", now);
    let v = super::run(&t, true, runner("/dev/vda2", "/dev/vda3"));
    assert_eq!(
        s(th(&v), &["grubenv", "th_cmdline"]),
        "console=ttyS1,115200"
    );
}

/// Each refusal the live dump makes (docs/design/tinyhat.md, "dump"), by
/// its code, and the dump (lib's check) refused with it.
#[test]
fn tinyhat_live_refusals() {
    let base = Th::default();
    for (case, want) in [
        (
            Th {
                iso: true,
                data: false,
                persist: Persist::None,
                persistroot: false,
                ..base.clone()
            },
            code::ISO,
        ),
        (
            Th {
                data: false,
                persist: Persist::SaveFile,
                cmdline: "tinyhat.label=TINYHAT tinyhat.persist=machine",
                ..base.clone()
            },
            code::MACHINE_SAVE_FILE,
        ),
        (
            Th {
                data: false,
                persist: Persist::None,
                persistroot: false,
                ..base.clone()
            },
            code::NO_THDATA,
        ),
        (
            Th {
                persist: Persist::None,
                persistroot: false,
                cmdline: "tinyhat.label=TINYHAT tinyhat.persist=none",
                ..base.clone()
            },
            code::NO_THDATA,
        ),
        (
            Th {
                persist: Persist::None,
                persistroot: false,
                ..base.clone()
            },
            code::PERSIST_NOT_THDATA,
        ),
        (
            Th {
                arch_cfg: Some("set tinyhat_arch=aarch64\n"),
                ..base.clone()
            },
            code::ARCH,
        ),
        (
            Th {
                arch_cfg: None,
                ..base.clone()
            },
            code::ARCH,
        ),
        // The 32-bit image is dumped offline only.
        (
            Th {
                arch_cfg: Some("set tinyhat_arch=i686\n"),
                ..base.clone()
            },
            code::ARCH,
        ),
        (
            Th {
                second_disk: true,
                ..base.clone()
            },
            code::DUPLICATE,
        ),
    ] {
        let t = live_tree(&case);
        let sys = Sys::new(t.root(), Box::new(runner("/dev/vda2", "/dev/vda3")), true);
        let os = crate::osrel::read(&sys);
        let v = crate::report::build(&sys, os.as_ref(), "2026-12-07T00:00:00Z");
        let got = codes(&v, "refusal_codes");
        assert!(
            got.iter().any(|c| c == want),
            "{want}: {got:?} {:?}",
            th(&v).get("refusals")
        );
        let e = crate::dump(&sys).unwrap_err();
        assert!(e.starts_with("Tiny Hat: "), "{want}: {e}");
        if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
            panic!("{want}: redaction: {e}");
        }
    }
}

/// 1.0.6 and older (no os-release of their own; the squashfs's is
/// archlinux32's, or a 64-bit one's might say arch) are refused by
/// persist's marker, never taken for Arch.
#[test]
fn tinyhat_without_its_os_release_is_refused() {
    for id in ["arch32", "arch"] {
        let t = live_tree(&Th {
            os_id: id,
            ..Th::default()
        });
        let sys = Sys::new(t.root(), Box::new(runner("/dev/vda2", "/dev/vda3")), true);
        let e = crate::dump(&sys).unwrap_err();
        assert!(
            e.contains("Tiny Hat without an os-release of its own")
                && e.contains(&format!("(ID={id})")),
            "{e}"
        );
    }
}

/// The warnings: pacman's lock, an upper in RAM (no persistroot), and a
/// mounted file system that isn't in the tree; each with its code, none a
/// refusal.
#[test]
fn tinyhat_live_warnings() {
    let v = live_run(&Th {
        pacman_lock: true,
        usb: true,
        persistroot: false,
        ..Th::default()
    });
    assert_eq!(crate::tinyhat::refusal(&v), None);
    let w = codes(&v, "warning_codes");
    for c in [code::PACMAN_LOCKED, code::OTHER_MOUNT, code::UPPER_IN_RAM] {
        assert!(w.iter().any(|x| x == c), "{c}: {w:?}");
    }
    let all = v.get("warnings").unwrap().compact();
    assert!(
        all.contains("/mnt/usb (sdb) is not in the backup tree"),
        "{all}"
    );
    // No persistroot: no root is the running one's.
    assert!(
        th(&v)
            .at(&["data", "current_root"])
            .is_some_and(Value::is_null)
    );
    // The USB stick isn't among the sources.
    assert_eq!(arr(&v, &["storage", "backup_sources"]).len(), 3);
}

/// A root --sysroot dump (`Sys::sysroot`, privileged) of a running
/// tinyhat64 runs no command, so it makes no read-only mount of the
/// detached TINYHAT, and nothing in the tree for one: no
/// /run/bko-holt/tinyhat-boot, no /run/bko-holt.  The whole dump leaves
/// the tree as it was; so does `report-bug --sysroot`'s (its own dump of
/// the tree, `crate::bugreport::build`, with the `Sys` it makes).
#[test]
fn tinyhat_sysroot_untouched() {
    let t = live_tree(&Th::default());
    // dump's own mount's contents, which the scenario lays out where a
    // fake mount would show them: no mount here, so none.
    std::fs::remove_dir_all(t.p("/run/bko-holt")).unwrap();
    let none = t.p("/nonexistent");
    let before = super::tree_state(t.root(), &none);
    let sys = Sys::sysroot(t.root(), true);
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-11-04T00:00:00Z");
    assert_eq!(s(&v, &["os", "id"]), "tinyhat");
    assert!(v.at(&["boot", "tinyhat"]).is_some());
    assert!(!t.p("/run/bko-holt").exists());
    let after = super::tree_state(t.root(), &none);
    let changed: Vec<_> = before
        .iter()
        .filter(|l| !after.contains(l))
        .chain(after.iter().filter(|l| !before.contains(l)))
        .collect();
    assert!(changed.is_empty(), "{changed:#?}");
    // Nothing mounted, so nothing said of a failed mount.
    let w = v.get("warnings").map(Value::compact).unwrap_or_default();
    assert!(!w.contains("read-only mount"), "{w}");
    // report-bug --sysroot: the same.
    let args = crate::bugreport::Args::default();
    let report = crate::bugreport::build(&Sys::sysroot(t.root(), true), &args, "2026-11-04T00:00:00Z");
    // (Its dump refuses the tree, TINYHAT unread, as dump's own would.)
    assert!(
        report.notes.iter().any(|n| n.contains("TINYHAT (vda2) couldn't be read")),
        "{:?}",
        report.notes
    );
    assert!(!t.p("/run/bko-holt").exists());
    let after = super::tree_state(t.root(), &none);
    let changed: Vec<_> = before
        .iter()
        .filter(|l| !after.contains(l))
        .chain(after.iter().filter(|l| !before.contains(l)))
        .collect();
    assert!(changed.is_empty(), "{changed:#?}");
}

/// The disks of tinyhat64 attached to the rescue system as vdb (`dump
/// --disk /dev/vdb`): TINYHAT and THDATA through dump's own read-only
/// mounts, os-release and the packages out of the squashfs (with the
/// upper's), the architecture from arch.cfg, every root with the mount a
/// backup makes.
fn offline_tree(data: bool, arch_cfg: &str) -> Tree {
    offline_tree_of(disk(data), data, arch_cfg)
}

/// The disks of tinyhat32 (the 32-bit image, docs/design/tinyhat.md, TH9)
/// as offline_tree has tinyhat64's: the same layout, its ESP with GRUB's
/// BOOTIA32.EFI only, arch.cfg i686.
fn offline_tree32() -> Tree {
    offline_tree_of(disk_with(true, &esp32()), true, "set tinyhat_arch=i686\n")
}

fn offline_tree_of(img: Vec<u8>, data: bool, arch_cfg: &str) -> Tree {
    let t = Tree::new("scn-tinyhat-offline");
    t.file("/dev/vdb", &img);
    boot_files(&t, OWN_BOOT, Some(arch_cfg));
    if data {
        data_files(&t, OWN_DATA);
    }
    t
}

/// `xfs_logprint -t`'s answer for a clean log and a dirty one.
const LOG_CLEAN: &str = "    log tail: 26 head: 26 state: <CLEAN>\n";
const LOG_DIRTY: &str = "    log tail: 26 head: 58 state: <DIRTY>\n";

/// The offline runner: both XFS with clean logs, unless `dirty_data`.
fn offline_runner(dirty_data: bool) -> FakeRunner {
    runner("/dev/vdb2", "/dev/vdb3")
        .with("xfs_logprint -t /dev/vdb2", LOG_CLEAN)
        .with(
            "xfs_logprint -t /dev/vdb3",
            if dirty_data { LOG_DIRTY } else { LOG_CLEAN },
        )
}

fn offline_run(t: &Tree) -> Result<Value, String> {
    offline_run_with(t, offline_runner(false))
}

fn offline_run_with(t: &Tree, r: FakeRunner) -> Result<Value, String> {
    let sys = Sys::new(t.root(), Box::new(r), true);
    crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-07T00:00:00Z")
        .map(without_sizes)
}

/// The device-mapper snapshot dump makes of THDATA (vdb3) to replay its
/// log into: its name and the runner's answers for making it and mounting it.
fn replay_runner(r: FakeRunner) -> (FakeRunner, String) {
    let name = format!("bko-holt-{}-tinyhat-data", std::process::id());
    let replay = crate::xfslog::REPLAY_OPTIONS;
    let r = r
        .with("blockdev --getsz /dev/vdb3", "16384\n")
        .with(
            &format!("losetup --find --show /run/bko-holt/{name}.cow"),
            "/dev/loop7\n",
        )
        .with(
            &format!("dmsetup create {name} --table 0 16384 snapshot /dev/vdb3 /dev/loop7 N 8"),
            "",
        )
        .with("losetup -d /dev/loop7", "")
        .with(
            &format!("mount -t xfs -o {replay} /dev/mapper/{name} {OWN_DATA}"),
            "",
        )
        .with(&format!("dmsetup remove --deferred {name}"), "");
    (r, name)
}

/// A backup source's path, from, mount device, options and command.
type Hint = (String, Option<String>, String, String, Option<String>);

/// The backup sources' hints.
fn hints(v: &Value) -> Vec<Hint> {
    arr(v, &["storage", "backup_sources"])
        .iter()
        .map(|b| {
            (
                s(b, &["path"]).to_string(),
                b.get("from").and_then(Value::as_str).map(str::to_string),
                s(b, &["mount", "device"]).to_string(),
                s(b, &["mount", "options"]).to_string(),
                b.at(&["mount", "command"]).and_then(Value::as_array).map(|c| {
                    c.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                }),
            )
        })
        .collect()
}

#[test]
fn tinyhat_offline() {
    let t = offline_tree(true, "set tinyhat_arch=x86_64\n");
    let v = offline_run(&t).unwrap();
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(
        (
            s(&v, &["os", "id"]),
            s(&v, &["os", "version_id"]),
            s(&v, &["os", "machine"])
        ),
        ("tinyhat", "1.0.8", "x86_64")
    );
    assert_eq!(v.at(&["os", "read_offline"]), Some(&Value::Bool(true)));
    let mut boots: Vec<&str> = arr(&v, &["firmware", "boots"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    boots.sort_unstable();
    assert_eq!(boots, ["bios", "uefi"]);
    let t2 = th(&v);
    assert_eq!(t2.get("live"), Some(&Value::Bool(false)));
    assert_eq!(s(t2, &["mode"]), "stick");
    assert_eq!(
        s(t2, &["boot", "os_release", "source"]),
        "tinyhat/root.sfs etc/os-release"
    );
    assert_eq!(s(t2, &["data", "current_root"]), "root-1795643898");
    assert_eq!(s(t2, &["packages", "source"]), "squashfs and upper");
    assert_eq!(
        arr(t2, &["packages", "list"]),
        &vec![
            Value::from("bash 5.3.3-1"),
            Value::from("htop 3.4.1-1"),
            Value::from("tinyhat-base 1.0.8-1")
        ]
    );
    assert_eq!(u(t2, &["boot_areas", "gap", "last_sector"]), 438);
    // Neither the ESP's image nor the generic gap: boot.tinyhat has them.
    let d = &arr(&v, &["storage", "disks"])[0];
    assert!(d.at(&["boot_code", "gap_b64"]).is_none_or(Value::is_null));
    assert!(
        arr(d, &["partitions"])
            .iter()
            .all(|p| p.get("esp_image").is_none())
    );
    // Both logs clean: each XFS with the read-only mount that replays
    // nothing, as dump read it.
    let own = OWN_XFS.to_string();
    assert_eq!(
        hints(&v),
        [
            ("/persist".into(), None, "/dev/vdb3".into(), own.clone(), None),
            ("/run/tinyhat/boot".into(), None, "/dev/vdb2".into(), own, None),
            (
                "/run/tinyhat/esp".into(),
                None,
                "/dev/vdb1".into(),
                "ro,nodev,nosuid,noexec".into(),
                None
            ),
        ]
    );
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
}

/// Offline, THDATA's log dirty (Tiny Hat never unmounts it cleanly, TH6):
/// dump reads it through a throwaway snapshot where the kernel replays the
/// log, never THDATA itself with recovery (a write to the source) nor
/// without it (stale); the snapshot goes with the mount.  The backup's hint
/// is `bko-holt xfs-mount`, which does the same.  TINYHAT's log is clean:
/// mounted as ever.
#[test]
fn tinyhat_offline_dirty_thdata() {
    let tree = offline_tree(true, "set tinyhat_arch=x86_64\n");
    let (r, name) = replay_runner(offline_runner(true));
    let calls = r.calls.clone();
    let v = offline_run_with(&tree, r).unwrap();
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert!(codes(&v, "refusal_codes").is_empty());
    let t2 = th(&v);
    assert_eq!(s(t2, &["data", "current_root"]), "root-1795643898");
    assert_eq!(s(t2, &["packages", "source"]), "squashfs and upper");
    let calls = calls.borrow();
    let at = |c: &str| {
        calls
            .iter()
            .position(|x| x == c)
            .unwrap_or_else(|| panic!("{c}: {calls:#?}"))
    };
    let mount = format!(
        "mount -t xfs -o {} /dev/mapper/{name} {OWN_DATA}",
        crate::xfslog::REPLAY_OPTIONS
    );
    assert!(at(&format!("dmsetup create {name} --table 0 16384 snapshot /dev/vdb3 /dev/loop7 N 8")) < at("losetup -d /dev/loop7"));
    assert!(at("losetup -d /dev/loop7") < at(&mount));
    assert!(at(&mount) < at(&format!("dmsetup remove --deferred {name}")));
    assert!(at(&format!("dmsetup remove --deferred {name}")) < at(&format!("umount {OWN_DATA}")));
    // THDATA itself is never mounted; TINYHAT is, without recovery.
    assert!(!calls.iter().any(|c| c.starts_with("mount") && c.contains("/dev/vdb3")), "{calls:#?}");
    at(&format!("mount -t xfs -o {OWN_XFS} /dev/vdb2 {OWN_BOOT}"));
    assert!(!tree.p(&format!("/run/bko-holt/{name}.cow")).exists());
    let own = OWN_XFS.to_string();
    let got = hints(&v);
    assert_eq!(
        got[0],
        (
            "/persist".into(),
            None,
            "/dev/vdb3".into(),
            own.clone(),
            Some("bko-holt xfs-mount /dev/vdb3 /persist".into())
        )
    );
    assert_eq!(got[1], ("/run/tinyhat/boot".into(), None, "/dev/vdb2".into(), own, None));
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
    // The plan is the clean dump's.
    let clean = offline_run(&offline_tree(true, "set tinyhat_arch=x86_64\n")).unwrap();
    let plan = |dump: &Value| {
        let built = plan_map(dump, &[], false, "vdb", "vdc");
        assert!(built.problems.is_empty(), "{:?}", built.problems);
        [crate::load::Stage::Format, crate::load::Stage::Mount, crate::load::Stage::Boot]
            .map(|st| stage_text(&built, st))
    };
    assert_eq!(plan(&v), plan(&clean));
}

/// Offline, THDATA's log dirty and no device-mapper here: refused
/// (`xfs_log`), with nothing of THDATA mounted, rather than read stale or
/// replayed into the source.  Not known whether clean (no xfs_logprint) is
/// handled as dirty.
#[test]
fn tinyhat_offline_dirty_without_dm_refused() {
    let t = offline_tree(true, "set tinyhat_arch=x86_64\n");
    for r in [
        replay_runner(offline_runner(true)).0.without("dmsetup"),
        replay_runner(offline_runner(false))
            .0
            .without("xfs_logprint")
            .without("losetup"),
    ] {
        let calls = r.calls.clone();
        let e = offline_run_with(&t, r).unwrap_err();
        assert!(
            e.contains("THDATA (/dev/vdb3)") && e.contains("no throwaway snapshot"),
            "{e}"
        );
        let calls = calls.borrow();
        assert!(
            !calls
                .iter()
                .any(|c| c.starts_with("mount") && (c.contains("/dev/vdb3") || c.contains("/dev/mapper/"))),
            "{calls:#?}"
        );
    }
}

/// Offline: the image as downloaded (never booted, no THDATA) is refused;
/// i686's arch.cfg is said but not refused (load restores it:
/// tinyhat_i686_offline_load_plan); aarch64's is refused.
#[test]
fn tinyhat_offline_refusals_and_i686() {
    let e = offline_run(&offline_tree(false, "set tinyhat_arch=x86_64\n")).unwrap_err();
    assert!(e.contains("has no THDATA partition"), "{e}");
    let v = offline_run(&offline_tree(true, "set tinyhat_arch=i686\n")).unwrap();
    assert_eq!(s(&v, &["os", "machine"]), "i686");
    assert!(
        codes(&v, "warning_codes")
            .iter()
            .any(|c| c == code::I686_OFFLINE)
    );
    let e = offline_run(&offline_tree(true, "set tinyhat_arch=aarch64\n")).unwrap_err();
    assert!(e.contains("tinyhat_arch=aarch64"), "{e}");
}

/// A Tiny Hat disk is told by its layout, and not by its labels alone.
#[test]
fn tinyhat_disk_is_told_by_its_layout() {
    let img = disk(true);
    let mut wrong_id = img.clone();
    wrong_id[440..444].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    for (i, want) in [(img, true), (wrong_id, false)] {
        let t = Tree::new("scn-tinyhat-id");
        t.file("/dev/vdb", &i);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let r =
            crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-07T00:00:00Z");
        // The wrong id: not Tiny Hat, so nothing dump --disk reads.
        assert_eq!(
            r.as_ref()
                .err()
                .is_some_and(|e| e.contains("nor Tiny Hat's TINYHAT")),
            !want,
            "{r:?}"
        );
    }
}

// ---- load (TH3) -------------------------------------------------------------

/// The dump's XFS of partition I of vda at tinyhat64's sizes (the
/// scenario's images are small): BLOCKS of 4 KiB, a LOG of as many.
fn xfs_sizes(v: &mut Value, i: usize, blocks: u64, log: u64) {
    let c = v
        .at_mut(&[
            "storage",
            "disks",
            "0",
            "partitions",
            &i.to_string(),
            "content",
        ])
        .expect("the partition's content");
    c.put("blocks", blocks);
    c.put("ag_blocks", blocks / 4);
    c.put("log_blocks", log);
}

/// tinyhat64's live dump, with its two XFS as tinyhat64's: TINYHAT 716 MiB
/// with a 4 MiB log, THDATA 7.3 GiB with a 16 MiB log.
fn guest_dump() -> Value {
    let mut v = live_run(&Th::default());
    xfs_sizes(&mut v, 1, 183_296, 1024);
    xfs_sizes(&mut v, 2, 1_918_720, 4096);
    v
}

/// load's plan of V onto vdb, with EXTRA; BIGGER: vdb is bigger than vda.
fn plan_of(v: &Value, extra: &[&str], bigger: bool) -> crate::load::commands::Built {
    plan_map(v, extra, bigger, "vda", "vdb")
}

/// plan_of, source disk FROM onto TO.
fn plan_map(
    v: &Value,
    extra: &[&str],
    bigger: bool,
    from: &str,
    to: &str,
) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["/run/x/l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![(from.into(), to.into())],
            bigger: if bigger { vec![from.into()] } else { vec![] },
            ..Mapping::default()
        },
    )
}

fn stage_text(b: &crate::load::commands::Built, st: crate::load::Stage) -> String {
    b.stage(st)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect()
}

/// tinyhat64 planned (docs/design/tinyhat.md, "load"): the image's MBR
/// table with its id; every label, UUID and the ESP's volume id kept, the
/// two small XFS made behind fstests' variables; the three roots mounted at
/// the backup's tree (the ESP with the automount's owner and modes), no `/`
/// and no fstab; a boot stage that regenerates nothing: the check, the boot
/// areas, the log on THDATA; no grub-install, no chroot, no efibootmgr.
#[test]
fn tinyhat_load_plan() {
    use crate::load::Stage;
    let v = guest_dump();
    let b = plan_of(&v, &[], false);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(
        crate::other::restored_marker(&v),
        "run/tinyhat/boot/tinyhat/root.sfs"
    );
    for n in [
        "Tiny Hat: boot the restored disk with the source's disk detached",
        "Tiny Hat: under Secure Boot a new machine needs the image's certificate",
        "Tiny Hat: the ESP, TINYHAT and THDATA are restored as they were",
    ] {
        assert!(
            b.notes.iter().any(|x| x.starts_with(n)),
            "{n}: {:?}",
            b.notes
        );
    }
    // Same size: no word of growing.
    assert!(
        !b.notes.iter().any(|x| x.contains("grows THDATA")),
        "{:?}",
        b.notes
    );
    let part = stage_text(&b, Stage::Partition);
    for l in [
        "label-id: 0x7417a700",
        "/dev/vdb1 : start=2048, size=32768, type=ef\n",
        "/dev/vdb2 : start=34816, size=256, type=83, bootable\n",
        "/dev/vdb3 : start=35072, size=256, type=83\n",
    ] {
        assert!(part.contains(l), "{l}: {part}");
    }
    let fmt = stage_text(&b, Stage::Format);
    let line = |end: &str| {
        fmt.lines()
            .find(|l| (l.starts_with("mk") || l.starts_with("env ")) && l.ends_with(end))
            .unwrap_or_else(|| panic!("{end}: {fmt}"))
            .to_string()
    };
    let esp = line(" /dev/vdb1");
    // 32768 sectors, no whole number of 63-sector tracks: -g, or a QEMU
    // disk's mkfs.fat makes it 32760 (TH6).
    assert!(
        esp.starts_with("mkfs.fat") && esp.contains("-i 1234ABCD") && esp.contains(" -g 2/32 "),
        "{esp}"
    );
    for (dev, label, uuid, d, l) in [
        (
            "/dev/vdb2",
            "TINYHAT",
            "7417a700-0000-4000-8000-000000007417",
            "-d size=750780416,",
            ",size=4194304",
        ),
        (
            "/dev/vdb3",
            "THDATA",
            "5e1f0da7-1122-4333-8444-5566778899aa",
            "-d size=7859077120,",
            ",size=16777216",
        ),
    ] {
        let x = line(&format!(" {dev}"));
        assert!(
            x.starts_with("env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs -f ")
                && x.contains(&format!("uuid={uuid}"))
                && x.contains(&format!("-L {label}"))
                && x.contains(d)
                && x.contains(l),
            "{x}"
        );
    }
    let m = stage_text(&b, Stage::Mount);
    for l in [
        "mount -t xfs -o nouuid /dev/vdb3 /mnt/bko-target/persist\n",
        "mount -t xfs -o nouuid /dev/vdb2 /mnt/bko-target/run/tinyhat/boot\n",
        "xfs_io -x -c 'resblks 0' /mnt/bko-target/run/tinyhat/boot\n",
        "mount -t vfat -o uid=1000,fmask=0022,dmask=0022",
    ] {
        assert!(m.contains(l), "{l}: {m}");
    }
    assert!(
        m.contains(" /dev/vdb1 /mnt/bko-target/run/tinyhat/esp\n"),
        "{m}"
    );
    // TINYHAT's reserve off right after its mount, and only there.
    let at = |x: &str| m.find(x).unwrap_or_else(|| panic!("{x}: {m}"));
    assert!(at("/dev/vdb2 /mnt/bko-target/run/tinyhat/boot") < at("resblks 0"));
    assert!(at("resblks 0") < at("mkdir -p /mnt/bko-target/run/tinyhat/esp"));
    assert_eq!(m.matches("resblks").count(), 1, "{m}");
    assert!(!m.contains("/mnt/bko-target\n"), "{m}");
    let bt = stage_text(&b, Stage::Boot);
    let run: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for no in [
        "chroot",
        "grub-install",
        "grub-mkconfig",
        "efibootmgr",
        "mkinitcpio",
        "dracut",
        "--rbind",
        "grub-editenv",
    ] {
        assert!(!run.contains(no), "{no}: {bt}");
    }
    // The atimes of run/tinyhat are listed and put back; the rest of run/
    // isn't.
    assert!(
        bt.contains(
            "! -path /mnt/bko-target/run/tinyhat ! -path '\\''/mnt/bko-target/run/tinyhat/*'\\''"
        ),
        "{bt}"
    );
    let pos = |x: &str| bt.find(x).unwrap_or_else(|| panic!("{x}: {bt}"));
    let check = pos(&format!(
        "size=4096; sha={}; root=root-1795643898;",
        crate::bytes::sha256_hex(&squashfs(4096))
    ));
    let areas = pos(" boot-areas /run/x/l.json vda /dev/vdb");
    let log = pos(" log-copy /mnt/bko-target/persist /mnt/bko-target/persist/state/bko-holt\n");
    let back = pos("atimes-back");
    assert!(check < areas && areas < log && log < back, "{bt}");
    // Close: nothing is mounted at the target itself.
    assert!(stage_text(&b, Stage::Close).contains(" umount-tree /mnt/bko-target"));
    // Onto a bigger disk: Tiny Hat grows THDATA itself.
    let b = plan_of(&v, &[], true);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|x| x.contains("Tiny Hat itself grows THDATA (p3)")),
        "{:?}",
        b.notes
    );
}

/// What load refuses on Tiny Hat: a refused dump, --new-uuids, p1 not at
/// sector 2048, a gap whose bytes aren't its hash's, p2 resized (a 64 MiB
/// THDATA leaves TINYHAT the largest, which --fit-largest would change),
/// and the i686 image dumped live (TH9: offline only).
#[test]
fn tinyhat_load_refusals() {
    let v = guest_dump();
    let problems = |v: &Value, extra: &[&str]| plan_of(v, extra, false).problems;
    let has = |p: &[String], want: &str| {
        assert!(p.iter().any(|x| x.contains(want)), "{want}: {p:?}");
    };
    has(
        &problems(&v, &["--new-uuids"]),
        "Tiny Hat with --new-uuids isn't restored",
    );
    // A dump that refused (aarch64's arch.cfg).
    let r = live_run(&Th {
        arch_cfg: Some("set tinyhat_arch=aarch64\n"),
        ..Th::default()
    });
    let p = problems(&r, &[]);
    has(
        &p,
        "the dump refused this system: Tiny Hat: arch.cfg says tinyhat_arch=aarch64",
    );
    has(
        &p,
        "load restores the x86_64 image, and the 32-bit (i686) one dumped offline, only",
    );
    // p1 not at 2048, in the dump's boot areas.
    let mut w = v.clone();
    w.at_mut(&["boot", "tinyhat", "boot_areas"])
        .unwrap()
        .put("first_partition_lba", 4096u64);
    has(
        &problems(&w, &[]),
        "the first partition of vda started at sector 4096 and would start at 2048, not at 2048",
    );
    // ...or on the table load writes.
    let mut w = v.clone();
    w.at_mut(&["storage", "disks", "0", "partitions", "0"])
        .unwrap()
        .put("start_lba", 4096u64);
    has(
        &problems(&w, &[]),
        "would start at 4096, not at 2048 as in Tiny Hat's image",
    );
    // A changed gap hash.
    let mut w = v.clone();
    w.at_mut(&["boot", "tinyhat", "boot_areas", "gap"])
        .unwrap()
        .put("sha256", "0".repeat(64));
    has(
        &problems(&w, &[]),
        "Tiny Hat: the gap's core.img in the dump isn't what its SHA-256 says",
    );
    // A gap that doesn't start at sector 1, or isn't whole sectors: the boot
    // stage would refuse it.
    let img = crate::bytes::unbase64(s(&v, &["boot", "tinyhat", "boot_areas", "gap", "image_b64"])).unwrap();
    for (first, len) in [(2u64, img.len()), (1, 700)] {
        let mut w = v.clone();
        let g = w.at_mut(&["boot", "tinyhat", "boot_areas", "gap"]).unwrap();
        g.put("first_sector", first);
        g.put("image_b64", crate::bytes::base64(&img[..len]));
        g.put("sha256", crate::bytes::sha256_hex(&img[..len]));
        has(
            &problems(&w, &[]),
            "Tiny Hat: the gap's core.img in the dump doesn't start at sector 1 in whole sectors",
        );
        assert!(crate::load::snapcore::boot_area_writes(&w, "vda").is_err());
    }
    // A 64 MiB THDATA: its mkfs.xfs behind the variables too; and TINYHAT
    // changed in size (as --fit-largest would change it, the largest) is
    // refused.
    let mut w = v.clone();
    xfs_sizes(&mut w, 2, 16_384, 4096);
    let b = plan_of(&w, &[], false);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let fmt = stage_text(&b, crate::load::Stage::Format);
    assert!(
        fmt.lines().any(
            |l| l.starts_with("env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs ")
                && l.contains("-d size=67108864,")
                && l.ends_with(" /dev/vdb3")
        ),
        "{fmt}"
    );
    w.at_mut(&["storage", "disks", "0", "partitions", "1"])
        .unwrap()
        .put("size_bytes", 100u64 << 20);
    has(
        &problems(&w, &[]),
        "Tiny Hat: TINYHAT (p2) (vda2) would be 104857600 bytes instead of the image's 131072: only THDATA (p3) may change size",
    );
    // The 32-bit image dumped live (which its 32-bit kernel can't run):
    // refused by the dump, and by load, which takes it offline only.
    let r = live_run(&Th {
        arch_cfg: Some("set tinyhat_arch=i686\n"),
        ..Th::default()
    });
    assert!(codes(&r, "refusal_codes").iter().any(|c| c == code::ARCH));
    let p = problems(&r, &[]);
    has(
        &p,
        &format!(
            "the dump refused this system: {}",
            crate::tinyhat::I686_LIVE
        ),
    );
    has(
        &p,
        "Tiny Hat i686 (the 32-bit image): this dump says it was made live, on the running system: load restores the 32-bit image only from an offline dump (`bko-holt dump --disk` from BackOtter's 64-bit rescue image)",
    );
    // The offline dump said to be live: the same; with no boot areas (the
    // only way it boots): unbootable.
    let o = offline_run(&offline_tree32()).unwrap();
    let mut w = o.clone();
    w.at_mut(&["boot", "tinyhat"]).unwrap().put("live", true);
    has(
        &plan_map(&w, &[], false, "vdb", "vdc").problems,
        "this dump says it was made live",
    );
    let mut w = o;
    w.at_mut(&["boot", "tinyhat"])
        .unwrap()
        .put("boot_areas", Value::Null);
    has(
        &plan_map(&w, &[], false, "vdb", "vdc").problems,
        "Tiny Hat i686 (the 32-bit image): the dump has neither the MBR's boot code nor GRUB's core.img in the gap after it, and the image boots by BIOS only (its kernel has no EFI): the restored disk wouldn't boot",
    );
}

/// A big XFS's mkfs.xfs gains no variables: the plans of the scenarios'
/// other XFS (here a 1 GiB one with a 64 MiB log, as the corpus's are) are
/// as before.
#[test]
fn tinyhat_big_xfs_plan_unchanged() {
    let mut v = guest_dump();
    xfs_sizes(&mut v, 2, 262_144, 16_384);
    let fmt = stage_text(&plan_of(&v, &[], false), crate::load::Stage::Format);
    let l = fmt
        .lines()
        .find(|l| l.ends_with(" /dev/vdb3"))
        .unwrap_or_else(|| panic!("{fmt}"));
    assert!(l.starts_with("mkfs.xfs -f ") && !l.contains("TEST_"), "{l}");
}

/// The disk dumped offline (`dump --disk`, the rescue system): the same
/// plan, the ESP mounted with no owner options (the backup read it through
/// a plain read-only mount, as the dump's sources say).
#[test]
fn tinyhat_offline_load_plan() {
    let t = offline_tree(true, "set tinyhat_arch=x86_64\n");
    let o = offline_run(&t).unwrap();
    let b = plan_map(&o, &[], false, "vdb", "vdc");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = stage_text(&b, crate::load::Stage::Mount);
    assert!(
        m.contains("mount -t vfat -o defaults /dev/vdc1 /mnt/bko-target/run/tinyhat/esp\n"),
        "{m}"
    );
    assert!(stage_text(&b, crate::load::Stage::Boot).contains(" boot-areas /run/x/l.json vdb /dev/vdc"));
}

/// Tiny Hat's 32-bit image (docs/design/tinyhat.md, TH9), its disk dumped
/// offline from the 64-bit rescue image: os.machine i686, booted by BIOS
/// (its ESP has GRUB's BOOTIA32.EFI only, and its kernel no EFI); load
/// takes it on the `x86_64` rescue image and plans it as tinyhat64's: the
/// table and id as the source's, both XFS behind the `env` line, `resblks
/// 0`, the boot areas written back, the check looking for BOOTIA32.EFI;
/// nothing regenerated and no x64 file named.
#[test]
fn tinyhat_i686_offline_load_plan() {
    use crate::load::Stage;
    let o = offline_run(&offline_tree32()).unwrap();
    assert_eq!(s(&o, &["os", "machine"]), "i686");
    assert_eq!(
        (
            s(&o, &["firmware", "mode"]),
            s(&o, &["boot", "loader", "firmware"])
        ),
        ("bios", "bios")
    );
    assert_eq!(
        arr(&o, &["firmware", "boots"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>(),
        ["bios"]
    );
    let t2 = th(&o);
    assert_eq!(t2.get("live"), Some(&Value::Bool(false)));
    assert_eq!(s(t2, &["boot", "arch_cfg", "arch"]), "i686");
    assert_eq!(
        (t2.at(&["esp", "bootx64"]), t2.at(&["esp", "bootia32"])),
        (Some(&Value::Bool(false)), Some(&Value::Bool(true)))
    );
    assert!(
        codes(&o, "warning_codes")
            .iter()
            .any(|c| c == code::I686_OFFLINE)
    );
    assert_eq!(codes(&o, "refusal_codes"), Vec::<String>::new());
    // Load takes it on the x86_64 rescue image.
    let r = Tree::new("scn-tinyhat-i686-rescue");
    r.file("/proc/sys/kernel/arch", "x86_64\n");
    let rescue = Sys::new(r.root(), Box::new(FakeRunner::default()), true);
    assert_eq!(crate::arch::check_load(&o, &rescue), Ok(()));
    // Redacted for a bug report, it plans the same (on x86_64).
    if let Err(e) = crate::bugreport::check_plan(&o.pretty()) {
        panic!("redaction: {e}");
    }
    // Its two XFS at tinyhat32's sizes (the scenario's images are 1 GiB):
    // TINYHAT 158208 blocks with a 4 MiB log, THDATA as tinyhat64's.
    let mut o = o;
    xfs_sizes(&mut o, 1, 158_208, 1024);
    xfs_sizes(&mut o, 2, 1_918_720, 4096);
    let b = plan_map(&o, &[], false, "vdb", "vdc");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    for n in [
        "Tiny Hat i686 (the 32-bit image): boots by BIOS only (its kernel has no EFI)",
        "Tiny Hat: boot the restored disk with the source's disk detached",
        "Tiny Hat: the ESP, TINYHAT and THDATA are restored as they were",
    ] {
        assert!(
            b.notes.iter().any(|x| x.starts_with(n)),
            "{n}: {:?}",
            b.notes
        );
    }
    assert!(
        !b.notes.iter().any(|x| x.contains("Secure Boot")),
        "{:?}",
        b.notes
    );
    let part = stage_text(&b, Stage::Partition);
    for l in [
        "label-id: 0x7417a700",
        "/dev/vdc1 : start=2048, size=32768, type=ef\n",
        "/dev/vdc2 : start=34816, size=256, type=83, bootable\n",
        "/dev/vdc3 : start=35072, size=256, type=83\n",
    ] {
        assert!(part.contains(l), "{l}: {part}");
    }
    let fmt = stage_text(&b, Stage::Format);
    let line = |end: &str| {
        fmt.lines()
            .find(|l| (l.starts_with("mk") || l.starts_with("env ")) && l.ends_with(end))
            .unwrap_or_else(|| panic!("{end}: {fmt}"))
            .to_string()
    };
    let esp = line(" /dev/vdc1");
    assert!(
        esp.starts_with("mkfs.fat") && esp.contains("-i 1234ABCD") && esp.contains(" -g 2/32 "),
        "{esp}"
    );
    for (dev, label) in [("/dev/vdc2", "TINYHAT"), ("/dev/vdc3", "THDATA")] {
        let x = line(&format!(" {dev}"));
        assert!(
            x.starts_with("env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs -f ")
                && x.contains(&format!("-L {label}")),
            "{x}"
        );
    }
    assert!(
        line(" /dev/vdc2").contains("uuid=7417a700-0000-4000-8000-000000007417"),
        "{fmt}"
    );
    let m = stage_text(&b, Stage::Mount);
    for l in [
        "mount -t xfs -o nouuid /dev/vdc3 /mnt/bko-target/persist\n",
        "mount -t xfs -o nouuid /dev/vdc2 /mnt/bko-target/run/tinyhat/boot\n",
        "xfs_io -x -c 'resblks 0' /mnt/bko-target/run/tinyhat/boot\n",
        "mount -t vfat -o defaults /dev/vdc1 /mnt/bko-target/run/tinyhat/esp\n",
    ] {
        assert!(m.contains(l), "{l}: {m}");
    }
    let bt = stage_text(&b, Stage::Boot);
    let run: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for no in [
        "chroot",
        "grub-install",
        "grub-mkconfig",
        "efibootmgr",
        "mkinitcpio",
        "--rbind",
    ] {
        assert!(!run.contains(no), "{no}: {bt}");
    }
    let pos = |x: &str| bt.find(x).unwrap_or_else(|| panic!("{x}: {bt}"));
    let check = pos(&format!(
        "size=4096; sha={}; root=root-1795643898;",
        crate::bytes::sha256_hex(&squashfs(4096))
    ));
    assert!(
        bt.contains("the ESP has no EFI/BOOT/BOOTIA32.EFI (GRUB'\\''s 32-bit UEFI loader; the image boots by BIOS)"),
        "{bt}"
    );
    let areas = pos(" boot-areas /run/x/l.json vdb /dev/vdc");
    assert!(check < areas, "{bt}");
    // No x64 file anywhere in the plan, its notes or problems.
    let all = Stage::ALL
        .iter()
        .map(|st| stage_text(&b, *st))
        .chain(b.notes.iter().cloned())
        .collect::<String>()
        .to_ascii_lowercase();
    for x64 in [
        "bootx64",
        "grubx64",
        "shimx64",
        "mmx64",
        "x86_64-efi",
        ".cer",
    ] {
        assert!(!all.contains(x64), "{x64}: {all}");
    }
    // --no-nvram and --removable: no UEFI entry, and BIOS named.
    let b = plan_map(&o, &["--no-nvram"], false, "vdb", "vdc");
    assert!(
        b.notes.iter().any(|x| x.contains(
            "the 32-bit image boots by BIOS, from the MBR's boot code and the gap; the ESP's EFI/BOOT/BOOTIA32.EFI is restored as a file"
        )),
        "{:?}",
        b.notes
    );
}

// ---- audit 2026-12-14 (niche) -----------------------------------------------

/// niche-1: a partition the user added to the Tiny Hat disk (p4, an ext4 not
/// mounted) isn't in the backup tree, so load must not make it again empty:
/// the dump or load refuses the layout (as Puppy's and EasyOS's check_layout
/// do), or p4 is restored too.  Live and offline.
#[test]
#[ignore = "niche-1: a Tiny Hat user partition is made again empty"]
fn audit_niche1_fourth_partition_is_not_made_again_empty() {
    use crate::load::Stage;
    const P4_UUID: &str = "0a1b2c3d-4444-4222-8333-444455556666";
    let mut img = disk(true);
    let p4 = (img.len() / 512) as u32;
    img.resize(img.len() + 2048 * 512, 0);
    mbr_entry(&mut img, 3, 0, 0x83, p4, 2048);
    put(
        &mut img,
        p4 as usize,
        &super::ext4_with("userdata", P4_UUID),
    );

    let t = live_tree(&Th::default());
    t.disk("vda", "254:0", &img, 512).partition(
        "vda",
        "vda4",
        "254:4",
        4,
        u64::from(p4),
        2048,
        &img,
    );
    let live = super::run(&t, true, runner("/dev/vda2", "/dev/vda3"));
    let t = offline_tree_of(img, true, "set tinyhat_arch=x86_64\n");
    let offline = offline_run(&t);

    let mut lost = Vec::new();
    for (how, dump, from, to) in [
        ("live", Ok(live), "vda", "vdb"),
        ("offline", offline, "vdb", "vdc"),
    ] {
        // Refused at dump: that is enough.
        let mut v = match dump {
            Ok(v) => v,
            Err(e) if e.contains(&format!("{from}4")) => continue,
            Err(e) => panic!("{how}: refused for another reason: {e}"),
        };
        xfs_sizes(&mut v, 1, 183_296, 1024);
        xfs_sizes(&mut v, 2, 1_918_720, 4096);
        assert_eq!(arr(&v, &["storage", "disks", "0", "partitions"]).len(), 4);
        let b = plan_map(&v, &[], false, from, to);
        let dev = format!("/dev/{to}4");
        let restored = [Stage::Mount, Stage::Restore, Stage::Boot]
            .iter()
            .any(|st| stage_text(&b, *st).contains(&dev));
        if crate::tinyhat::refusal(&v).is_none() && b.problems.is_empty() && !restored {
            let made: Vec<String> = stage_text(&b, Stage::Format)
                .lines()
                .filter(|l| l.starts_with("mk") && l.split(' ').any(|w| w == dev))
                .map(str::to_string)
                .collect();
            let said: Vec<&String> = b
                .notes
                .iter()
                .filter(|n| n.contains(&dev) || n.contains(&format!("{from}4")))
                .collect();
            lost.push(format!(
                "{how}: no refusal, no plan problem, {dev} never mounted or restored; format: {made:?}; notes naming it: {said:?}; dump warnings: {}",
                v.get("warnings").map(Value::compact).unwrap_or_default()
            ));
        }
    }
    assert!(lost.is_empty(), "p4 comes back empty:\n{}", lost.join("\n"));
}

/// niche-3: the dump read the ESP through the automount at /media/vda1
/// (`backup_sources`' `from`), mounted tz=UTC on a system whose `sys_tz` is
/// -60: the restore's mount of the ESP must keep the FAT stamps as UTC too.
#[test]
#[ignore = "niche-3: an ESP's file times shift on Tiny Hat/Puppy/EasyOS"]
fn audit_niche3_esp_keeps_the_tz_of_the_mount_it_was_read_through() {
    let t = live_tree(&Th::default());
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    let utc = mi.replace(
        "/dev/vda1 rw,uid=1000,fmask=0022,dmask=0022",
        "/dev/vda1 rw,uid=1000,fmask=0022,dmask=0022,tz=UTC",
    );
    assert_ne!(mi, utc);
    t.file("/proc/self/mountinfo", utc);
    let mut v = super::run_tz(&t, true, runner("/dev/vda2", "/dev/vda3"), Some(-60));
    xfs_sizes(&mut v, 1, 183_296, 1024);
    xfs_sizes(&mut v, 2, 1_918_720, 4096);
    let esp_from: Vec<Option<&str>> = arr(&v, &["storage", "backup_sources"])
        .iter()
        .filter(|b| s(b, &["path"]) == "/run/tinyhat/esp")
        .map(|b| b.get("from").and_then(Value::as_str))
        .collect();
    assert_eq!(esp_from, [Some("/media/vda1")]);
    let b = plan_of(&v, &[], false);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = stage_text(&b, crate::load::Stage::Mount);
    let esp = m
        .lines()
        .find(|l| {
            l.starts_with("mount ") && l.ends_with(" /dev/vdb1 /mnt/bko-target/run/tinyhat/esp")
        })
        .unwrap_or_else(|| panic!("{m}"));
    let opts: Vec<&str> = esp
        .split(' ')
        .nth(4)
        .unwrap_or_default()
        .split(',')
        .collect();
    assert!(
        opts.contains(&"tz=UTC") || opts.contains(&"time_offset=0"),
        "the source read the ESP's stamps as UTC (/media/vda1, tz=UTC); the restore writes them by sys_tz instead: {esp}"
    );
}

/// niche-4: the read of the gap (sectors 1-2047) stops after sector 95, part
/// way into GRUB's core.img (sectors 1-438), as `FileSource` stops at a bad
/// sector: the dump must say so (or keep no gap), not keep the part read as
/// the whole boot loader under its own SHA-256.  (The short read here is the
/// end of a cut image file: the test has no device that fails with EIO.)
#[test]
fn audit_niche4_gap_read_short_is_not_kept_as_whole() {
    let img = disk(true);
    let d = crate::json::parse(r#"{"name": "vda", "partitions": [{"start_lba": 2048}]}"#).unwrap();
    let areas = |len: usize| {
        let t = Tree::new("scn-tinyhat-short-gap");
        t.file("/dev/vda", &img[..len]);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        crate::tinyhat::boot_areas_of(&sys, &d)
    };
    // The whole disk: all of core.img.
    let a = areas(img.len()).unwrap();
    assert_eq!(u(&a, &["gap", "last_sector"]), 438);

    assert_eq!(
        areas(96 * 512),
        Err("reading stopped at byte 48640 of 1048064".to_string())
    );
    // The MBR's own sector.
    assert_eq!(
        areas(256),
        Err("the MBR's sector couldn't be read".to_string())
    );
}

/// The same through a whole dump of tinyhat64: no boot areas, why, and a
/// warning that says whether load refuses it.
#[test]
fn a_boot_gap_read_short_is_said_by_the_dump() {
    let t = live_tree(&Th::default());
    let img = std::fs::read(t.p("/dev/vda")).unwrap();
    t.file("/dev/vda", &img[..96 * 512]);
    let v = super::run(&t, true, runner("/dev/vda2", "/dev/vda3"));
    let th = v.at(&["boot", "tinyhat"]).unwrap();
    assert_eq!(th.get("boot_areas"), Some(&Value::Null));
    assert_eq!(
        s(th, &["boot_areas_error"]),
        "reading stopped at byte 48640 of 1048064"
    );
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|w| w.starts_with("Tiny Hat: the dump has no copy of vda's boot areas"))
        .collect();
    assert_eq!(w.len(), 1, "{:?}", v.get("warnings"));
}
