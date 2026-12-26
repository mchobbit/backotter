//! `BigLinux` (docs/design/biglinux.md).

use super::{LINUX, MIB, arr, efi_load_option, put, run, s};
use crate::load::RUN_DIR;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const BIGLINUX_ESP: &str = "b16b16b1-0000-4000-8000-000000000001";

/// `BigLinux` as its Calamares installs it (docs/design/biglinux.md): UEFI,
/// GPT with a 35 MiB ESP at /boot/efi and a btrfs whose @ and @home are /
/// and /home, mounted noatime,compress-force=zstd; GRUB as `BigLinux` from
/// NVRAM (EFI/BigLinux/grubx64.efi, the fallback EFI/boot/bootx64.efi);
/// mkinitcpio with faster-mkinitcpio's one preset; Timeshift with two
/// snapshots of @ in the top level's timeshift-btrfs/snapshots.
pub(super) fn biglinux() -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-biglinux");
    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000b16b",
            parts: vec![
                (ESP, BIGLINUX_ESP, 2048, 73727, 0, ""),
                (
                    LINUX,
                    "b16b16b1-0000-4000-8000-000000000002",
                    73728,
                    196_574,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x0b16_0b16, ""));
    put(
        &mut img,
        73728,
        &btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let opts = "rw,noatime,compress-force=zstd:3,discard=async,space_cache=v2";
    let pkg = |n: &str, ver: &str| {
        (
            format!("/var/lib/pacman/local/{n}-{ver}/desc"),
            format!("%NAME%\n{n}\n\n%VERSION%\n{ver}\n\n%ARCH%\nx86_64\n"),
        )
    };
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 122_847, &img)
        .symlink(&format!("/dev/disk/by-partuuid/{BIGLINUX_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("BigLinux", 1, 2048, 71680, BIGLINUX_ESP, "\\EFI\\BigLinux\\grubx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            format!("26 1 0:25 /@ / {opts} shared:1 - btrfs /dev/vda2 rw,subvolid=256,subvol=/@\n27 26 0:25 /@home /home {opts} shared:2 - btrfs /dev/vda2 rw,subvolid=257,subvol=/@home\n28 26 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n"),
        )
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition 3984380 0 100\n")
        .file(
            "/etc/fstab",
            format!("UUID={root_uuid} / btrfs subvol=/@,defaults,noatime,compress-force=zstd,discard=async 0 0\nUUID={root_uuid} /home btrfs subvol=/@home,defaults,noatime,compress-force=zstd,discard=async 0 0\nUUID=0B16-0B16 /boot/efi vfat defaults,umask=0077 0 2\n"),
        )
        .file("/etc/os-release", "NAME=\"BigLinux based on Manjaro Linux\"\nPRETTY_NAME=\"BigLinux based on Manjaro Linux\"\nID=\"biglinux\"\nID_LIKE=arch\nBUILD_ID=rolling\n")
        .file("/etc/mkinitcpio.conf", "HOOKS=\"base systemd autodetect kms modconf plymouth block filesystems fsck\"\nCOMPRESSION=\"zstd\"\n")
        .file("/etc/mkinitcpio.d/linux618.preset", "ALL_kver=\"/boot/vmlinuz-6.18-x86_64\"\nPRESETS=('default')\ndefault_image=\"/boot/initramfs-6.18-x86_64.img\"\n")
        .file("/etc/default/grub", "GRUB_DISTRIBUTOR=\"BigLinux\"\nGRUB_DEFAULT=saved\nGRUB_DISABLE_OS_PROBER=false\n")
        .file("/etc/timeshift/timeshift.json", "{\"btrfs_mode\": \"true\", \"schedule_daily\": \"true\", \"btrfs_use_qgroup\": \"false\"}\n")
        .file("/boot/vmlinuz-6.18-x86_64", "k")
        .file("/boot/initramfs-6.18-x86_64.img", "i")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/grub/grub.cfg", format!("insmod part_gpt\ninsmod btrfs\nmenuentry 'BigLinux' {{\n\tlinux\t/@/boot/vmlinuz-6.18-x86_64 root=UUID={root_uuid} rw rootflags=subvol=@\n\tinitrd\t/@/boot/initramfs-6.18-x86_64.img\n}}\n"))
        .file("/boot/efi/EFI/BigLinux/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/boot/bootx64.efi", vec![2u8; 400])
        .dir("/usr/share/grub/themes/biglinux")
        .dir("/usr/lib/modules/6.18.49-1-MANJARO/kernel")
        .file("/proc/sys/kernel/osrelease", "6.18.49-1-MANJARO\n")
        .file("/proc/sys/kernel/hostname", "bigpc\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@/boot/vmlinuz-6.18-x86_64 root=UUID={root_uuid} rw rootflags=subvol=@ quiet splash\n"));
    for (n, ver) in [
        ("grub", "2:2.14-1"),
        ("install-grub", "2.14-1"),
        ("update-grub", "2:2.14-1"),
        ("grub-btrfs", "4.14-1"),
        ("timeshift", "25.12-1"),
        ("grub-btrfs-timeshift", "1.0-1"),
        ("mkinitcpio", "41-1"),
        ("faster-mkinitcpio", "1.0-1"),
        ("plymouth", "24.004.60-12"),
        ("linux618", "6.18.49-1"),
        ("btrfs-progs", "6.17-1"),
        ("dosfstools", "4.2-5"),
        ("efibootmgr", "18-3"),
        ("biglinux-keyring", "2026.10-1"),
    ] {
        let (path, desc) = pkg(n, ver);
        t.file(&path, desc);
    }
    t
}

/// What btrfs answers on `BigLinux`: @ and @home, and two Timeshift snapshots
/// of @ (parent @), mounted nowhere.
pub(super) fn biglinux_runner() -> FakeRunner {
    let u = |n: u32| format!("6c8a1b2c-0000-4000-8000-000000000{n}");
    FakeRunner::default()
        .with(
            "btrfs subvolume list -a -p -u -q /",
            &format!(
                "ID 256 gen 900 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/@\nID 257 gen 880 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/@home\nID 258 gen 610 parent 5 top level 5 parent_uuid {} uuid {} path <FS_TREE>/timeshift-btrfs/snapshots/2026-11-14_10-00-01/@\nID 259 gen 870 parent 5 top level 5 parent_uuid {} uuid {} path <FS_TREE>/timeshift-btrfs/snapshots/2026-11-15_10-00-01/@\n",
                u(256),
                u(257),
                u(256),
                u(258),
                u(256),
                u(259)
            ),
        )
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "")
        .with("btrfs property get -t s /", "ro=false\n")
        .with("btrfs property get -t i /", "")
        .with("btrfs property get -t s /home", "ro=false\n")
        .with("btrfs property get -t i /home", "")
}

/// `BigLinux` read back and planned: supported by its ID, its pacman
/// packages, GRUB as `BigLinux` (the source's spelling), mkinitcpio, the
/// Timeshift snapshots listed in the dump but left out by load with a note,
/// and /boot and /usr/share/grub defragmented uncompressed at the end.
#[test]
fn biglinux_guest() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let v = run(&biglinux(), true, biglinux_runner());
    assert_eq!(s(&v, &["os", "id"]), "biglinux");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitcpio");
    for (n, ver) in [
        ("grub-btrfs", "4.14-1"),
        ("grub-btrfs-timeshift", "1.0-1"),
        ("faster-mkinitcpio", "1.0-1"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", n]), ver);
    }
    // Names other guests have too stay out, so their fingerprints don't change.
    for n in [
        "biglinux-keyring",
        "timeshift",
        "plymouth",
        "install-grub",
        "update-grub",
    ] {
        assert!(v.at(&["boot", "packages", n]).is_none(), "{n}");
    }
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/boot/efi");
    let subs: Vec<&str> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    assert_eq!(
        subs,
        vec![
            "<FS_TREE>/@",
            "<FS_TREE>/@home",
            "<FS_TREE>/timeshift-btrfs/snapshots/2026-11-14_10-00-01/@",
            "<FS_TREE>/timeshift-btrfs/snapshots/2026-11-15_10-00-01/@"
        ]
    );

    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&[
        "l.json".to_string(),
        "--repo".into(),
        "/srv/repo".into(),
        "--password-file".into(),
        "/run/pw".into(),
    ]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Restore,
        Stage::Boot,
        Stage::Close,
    ]
    .iter()
    .flat_map(|st| b.stage(*st))
    .map(commands::Cmd::shell)
    .collect();
    let f: String = b
        .stage(Stage::Format)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    let top = format!("{RUN_DIR}/btrfs/{}", "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf");
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@\n"))
            && f.contains(&format!("btrfs subvolume create {top}/@home\n")),
        "{f}"
    );
    assert!(!all.contains("timeshift-btrfs"), "{all}");
    assert!(
        !all.lines().any(|l| l.contains("subvolume snapshot")),
        "{all}"
    );
    assert!(b.notes.iter().any(|n| n == "btrfs b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf: 2 Timeshift snapshots (2026-11-14_10-00-01, 2026-11-15_10-00-01) are not in the backup; not made"), "{:?}", b.notes);
    let m: String = b
        .stage(Stage::Mount)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(
        m.contains("compress-force=zstd") && m.contains("/mnt/bko-target/boot/efi\n"),
        "{m}"
    );
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    let mk = bt
        .find("chroot /mnt/bko-target mkinitcpio -P\n")
        .expect(&bt);
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=BigLinux --no-nvram\n").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    let d1 = bt
        .find("btrfs filesystem defragment --nocomp -r /mnt/bko-target/boot\n")
        .expect(&bt);
    let d2 = bt
        .find("btrfs filesystem defragment --nocomp -r /mnt/bko-target/usr/share/grub\n")
        .expect(&bt);
    let nvram = bt
        .find("--label BigLinux --loader '\\EFI\\BigLinux\\grubx64.efi'\n")
        .expect(&bt);
    assert!(
        mk < install && install < cfg && cfg < d1 && d1 < d2 && d2 < nvram,
        "{bt}"
    );
}
