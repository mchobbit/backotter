//! `PikaOS` (docs/design/pikaos.md): `rEFInd` and booster.

use super::{LINUX, MIB, arr, efi_load_option, put, run, s, u};
use crate::json::Value;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const PIKA_KV: &str = "7.3.3-pikaos";

const PIKA_ESP: &str = "5a6b7c8d-1111-4222-8333-944455556666";

/// The root's XFS (`xfs::sample::image`'s UUID).
const PIKA_ROOT: &str = "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";

/// `PikaOS` 4 as its installer (pikainstall) lays it out, in small (the ESP
/// is 512 MiB there, /boot 1 GiB): GPT with a vfat ESP "EFI" at /boot/efi,
/// an ext4 /boot "`PikaBoot`" on an XBOOTLDR partition with no loader
/// entries, / XFS "`PikaRoot`"; rEFInd in EFI/refind and at the fallback
/// path with its theme and ext4 driver, `refind_linux.conf` in /boot;
/// booster's images (and a dpkg backup) beside kernel-pika's kernel,
/// initramfs-tools installed too; rEFInd booted from its NVRAM entry.
pub(super) fn pikaos() -> Tree {
    use crate::efi::GLOBAL;
    use crate::parttable::XBOOTLDR;
    let t = Tree::new("scn-pikaos");
    let k = PIKA_KV;
    let mut img = vec![0u8; 48 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "7a1c2c3d-0000-4000-8000-00000000eeee",
            parts: vec![
                (ESP, PIKA_ESP, 2048, 34815, 0, "ESP"),
                (
                    XBOOTLDR,
                    "5a6b7c8d-1111-4222-8333-944455557777",
                    34816,
                    67583,
                    0,
                    "boot",
                ),
                (
                    LINUX,
                    "5a6b7c8d-1111-4222-8333-944455558888",
                    67584,
                    96255,
                    0,
                    "root",
                ),
            ],
        },
    );
    put(
        &mut img,
        2048,
        &fat::sample::fat32(32768, 0x1234_abcd, "EFI"),
    );
    put(
        &mut img,
        34816,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "PikaBoot",
        ),
    );
    put(
        &mut img,
        67584,
        &crate::probe::xfs::sample::image("PikaRoot"),
    );
    let boot_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let refind = vec![3u8; 300];
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 32768, &img)
        .partition("vda", "vda2", "254:2", 2, 34816, 32768, &img)
        .partition("vda", "vda3", "254:3", 3, 67584, 28672, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{PIKA_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option("rEFInd Boot Manager", 1, 2048, 32768, PIKA_ESP, "\\EFI\\refind\\refind_x64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            "26 1 254:3 / / rw,relatime shared:1 - xfs /dev/vda3 rw,attr2,inode64\n27 26 254:2 / /boot rw,relatime shared:2 - ext4 /dev/vda2 rw\n28 27 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n",
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/zram0                              partition\t4096\t\t0\t\t100\n")
        .file("/etc/fstab", format!("UUID={PIKA_ROOT} / xfs defaults 0 1\nUUID={boot_uuid} /boot ext4 defaults 0 2\nUUID=1234-ABCD /boot/efi vfat umask=0077 0 2\n"))
        .file("/etc/os-release", "PRETTY_NAME=\"PikaOS 4\"\nNAME=\"PikaOS\"\nVERSION_ID=\"4\"\nVERSION=\"4\"\nVERSION_CODENAME=nest\nID=pika\nID_LIKE=debian\nDEBIAN_CODENAME=sid\n")
        .file("/etc/debian_version", "forky/sid\n")
        .symlink("/lib", "usr/lib")
        .file("/etc/booster.yaml", "# written by pikainstall\nvconsole: true\nextra_files: busybox\nenable_lvm: true\nmodules: usbhid,hid_generic\nmodules_force_load: usbhid,hid_generic\ncompression: lz4\nstrip: true\nenable_plymouth: true\n")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/booster.img-{k}"), "bi")
        .file(&format!("/boot/booster.img-{k}.dpkg-bak"), "old")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file(
            "/boot/refind_linux.conf",
            format!("\"Boot with standard options\"  \"nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} quiet splash ---\"\n\"Boot with logging\"          \"nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} ---\"\n\"Boot with safe graphics\"    \"nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} nomodeset ---\"\n"),
        )
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/boot/efi/EFI/refind/refind_x64.efi", &refind)
        .file("/boot/efi/EFI/refind/refind.conf", "timeout 5\ninclude refind-dark/refind-dark.conf\n")
        .file("/boot/efi/EFI/refind/drivers_x64/ext4_x64.efi", vec![4u8; 100])
        .file("/boot/efi/EFI/refind/refind-dark/refind-dark.conf", "banner refind-dark/background.png\n")
        .file("/boot/efi/EFI/BOOT/bootx64.efi", &refind)
        .file("/boot/efi/EFI/BOOT/refind.conf", "timeout 5\ninclude refind-dark/refind-dark.conf\n")
        .file("/boot/efi/EFI/BOOT/drivers_x64/ext4_x64.efi", vec![4u8; 100])
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "pika-pc\n")
        .file("/proc/cmdline", format!("initrd=\\booster.img-{k} nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} quiet splash ---\n"));
    let pkgs = [
        ("booster", "0.12.1-100pika1"),
        ("kernel-pika", "7.3.3-101pika1"),
        ("kernel-pika-runtime", "7.3.3-101pika1"),
        ("linux-image-7.3.3-pikaos", "7.3.3-101pika1"),
        ("linux-headers-7.3.3-pikaos", "7.3.3-101pika1"),
        ("refind", "0.14.2-100pika2"),
        ("pika-refind-theme", "1.0-100pika1"),
        ("refind-btrfs", "0.6.0-100pika1"),
        ("zram-tools", "0.3.5-1"),
        ("initramfs-tools", "0.148.3"),
        ("efibootmgr", "18-2"),
        ("xfsprogs", "6.17.0-1"),
        ("e2fsprogs", "1.47.3-1"),
        ("dosfstools", "4.2-1.2"),
    ];
    let status: String = pkgs
        .iter()
        .map(|(n, v)| {
            format!(
                "Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"
            )
        })
        .collect();
    t.file("/var/lib/dpkg/status", status);
    t
}

/// `PikaOS`'s plan from a tree, the source disk vda going to vdb.
fn pikaos_plan(t: &Tree) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let v = run(t, true, FakeRunner::default());
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// `PikaOS` read back and planned (docs/design/pikaos.md): booster over
/// initramfs-tools, with booster.yaml's keys; booster.img-K as K's image
/// and its .dpkg-bak apart; rEFInd from `BootCurrent`, and the XBOOTLDR /boot
/// not taken for systemd-boot's; `refind_linux.conf` recorded.  load remakes
/// booster's image for each kernel, installs no loader and runs neither
/// refind-install nor update-initramfs, and makes rEFInd's boot entry.
#[test]
fn pikaos_guest() {
    use crate::load::{Stage, commands::Cmd};
    let k = PIKA_KV;
    let (v, b) = pikaos_plan(&pikaos());
    assert_eq!(s(&v, &["os", "id"]), "pika");
    assert_eq!(s(&v, &["os", "pretty_name"]), "PikaOS 4");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    for (p, ver) in [
        ("booster", "0.12.1-100pika1"),
        ("kernel-pika", "7.3.3-101pika1"),
        ("kernel-pika-runtime", "7.3.3-101pika1"),
        ("pika-refind-theme", "1.0-100pika1"),
        ("refind-btrfs", "0.6.0-100pika1"),
        ("zram-tools", "0.3.5-1"),
        ("refind", "0.14.2-100pika2"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert!(
        v.at(&["boot", "packages", "linux-image-7.3.3-pikaos"])
            .is_none()
    );
    let i = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(i, &["generator"]), "booster");
    assert_eq!(
        i.get("booster").unwrap().compact(),
        r#"{"conf":"/etc/booster.yaml","universal":null,"enable_lvm":true,"modules":"usbhid,hid_generic","modules_force_load":"usbhid,hid_generic","compression":"lz4"}"#
    );
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(
        kernels.len(),
        1,
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    assert_eq!(s(&kernels[0], &["version"]), k);
    assert_eq!(u(&kernels[0], &["initrd_bytes"]), 2);
    assert_eq!(
        kernels[0].get("modules_installed"),
        Some(&Value::Bool(true))
    );
    let old: Vec<&str> = arr(&v, &["boot", "kernels", "old_copies"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(old, vec![format!("booster.img-{k}.dpkg-bak")]);
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "refind");
    assert_eq!(s(l, &["package"]), "refind");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    assert!(
        v.at(&["boot", "systemd_boot"]).unwrap().is_null(),
        "{}",
        v.at(&["boot", "systemd_boot"]).unwrap().compact()
    );
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/boot/efi");
    let rc = v.at(&["boot", "refind", "linux_conf"]).unwrap();
    assert_eq!(s(rc, &["path"]), "/boot/refind_linux.conf");
    let lines = arr(rc, &["lines"]);
    assert_eq!(lines.len(), 3);
    assert_eq!(s(&lines[0], &["title"]), "Boot with standard options");
    assert_eq!(
        s(&lines[0], &["options"]),
        format!("nowatchdog rootflags=rw,relatime root=UUID={PIKA_ROOT} quiet splash ---")
    );
    assert_eq!(s(&lines[2], &["title"]), "Boot with safe graphics");
    let labels: Vec<&str> = arr(&v, &["storage", "disks", "0", "partitions"])
        .iter()
        .map(|p| s(p, &["content", "label"]))
        .collect();
    assert_eq!(labels, vec!["EFI", "PikaBoot", "PikaRoot"]);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let booster: Vec<&str> = bt.lines().filter(|l| l.contains("booster build")).collect();
    assert_eq!(
        booster,
        vec![
            r#"chroot /mnt/bko-target sh -c 'n=0; for k in /lib/modules/*; do [ -d "$k/kernel" ] || continue; k=${k##*/}; booster build --force --kernel-version "$k" "/boot/booster.img-$k" || exit; n=$((n + 1)); done; [ "$n" -gt 0 ]'"#
        ],
        "{bt}"
    );
    assert!(
        !bt.contains("update-initramfs")
            && !bt.contains("refind-install")
            && !bt.contains("grub")
            && !bt.contains("bootctl"),
        "{bt}"
    );
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'rEFInd Boot Manager' --loader '\\EFI\\refind\\refind_x64.efi'\n").expect(&bt);
    assert!(bt.find("booster build").unwrap() < nvram, "{bt}");
    assert!(b.notes.iter().any(|n| n == "rEFInd: its EFI files, drivers, theme and refind.conf came back with the ESP, and refind_linux.conf with /boot; nothing to install"), "{:?}", b.notes);
    let mnt: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        mnt.find("/mnt/bko-target/boot\n").unwrap()
            < mnt.find("/mnt/bko-target/boot/efi\n").unwrap(),
        "{mnt}"
    );
}

/// `PikaOS` in "BOOTX64 mode" (or OVMF with blank variables): the firmware
/// booted the fallback path, which names no loader; the ESP's rEFInd files
/// say it's rEFInd.  The firmware's own entry is the one recreated.
#[test]
fn pikaos_fallback_boot() {
    use crate::efi::GLOBAL;
    use crate::load::{Stage, commands::Cmd};
    let t = pikaos();
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    std::fs::remove_file(t.p(&v_("Boot0001"))).unwrap();
    t.file(
        &v_("Boot0002"),
        efi_load_option(
            "UEFI Misc Device",
            1,
            2048,
            32768,
            PIKA_ESP,
            "\\EFI\\BOOT\\BOOTX64.EFI",
        ),
    )
    .file(&v_("BootOrder"), [7u8, 0, 0, 0, 2, 0])
    .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 2, 0]);
    let (v, b) = pikaos_plan(&t);
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "refind");
    let ev = l.get("evidence").unwrap().compact();
    assert!(
        ev.contains("that is the removable-media fallback path")
            && ev.contains("an ESP holds rEFInd's refind_x64.efi or refind.conf"),
        "{ev}"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("refind-install") && !bt.contains("refind_x64.efi"),
        "{bt}"
    );
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'UEFI Misc Device' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n"), "{bt}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("rEFInd: its EFI files")),
        "{:?}",
        b.notes
    );
    // Only the fallback copy (refind.conf beside bootx64.efi) is enough.
    for f in [
        "refind_x64.efi",
        "refind.conf",
        "drivers_x64/ext4_x64.efi",
        "refind-dark/refind-dark.conf",
    ] {
        std::fs::remove_file(t.p(&format!("/boot/efi/EFI/refind/{f}"))).unwrap();
    }
    let (v, _) = pikaos_plan(&t);
    assert_eq!(s(&v, &["boot", "loader", "name"]), "refind");
}
