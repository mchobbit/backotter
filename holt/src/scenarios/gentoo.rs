//! Gentoo: the Thinkpad's, its btrfs layout, dracut and the initramfs generator, its ESP.

use super::{
    GENTOO_BTRFS_ESP, GENTOO_BTRFS_KV, GENTOO_BTRFS_ROOT, LINUX, MIB, arr, crypttab_swap,
    dracut_warns, efi_load_option, gentoo_btrfs_runner, gentoo_packages, put, run, s, set_at, u,
};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::probe::{btrfs, ext, fat, lvm, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const GENTOO_KV: &str = "6.18.63-gentoo-dist-bin";

const GENTOO_ESP: &str = "4e5f6a7b-1111-4222-8333-944455556666";

/// The Thinkpad's Gentoo in small, as the gentoo guest copies it: UEFI,
/// GPT with a 1 GiB ESP at /efi (here 35 MiB), a swap partition and an LVM
/// PV holding vg0 (root ext4, home XFS); `OpenRC`, merged /usr, Portage's
/// database, gentoo-kernel-bin installed by installkernel[dracut,grub]
/// (its install.conf, the .old copies `emerge --config` left), GRUB as
/// `gentoo` from NVRAM.
pub(super) fn gentoo_thinkpad() -> Tree {
    use crate::efi::GLOBAL;
    const LVM_PV: &str = "e6d6d379-f507-44c2-a23c-238f2a3df928";
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-gentoo");
    let k = GENTOO_KV;
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000eeee",
            parts: vec![
                (ESP, GENTOO_ESP, 2048, 73727, 0, ""),
                (
                    SWAP,
                    "4e5f6a7b-1111-4222-8333-944455557777",
                    73728,
                    81919,
                    0,
                    "",
                ),
                (
                    LVM_PV,
                    "4e5f6a7b-1111-4222-8333-944455558888",
                    81920,
                    204_766,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abcd, ""));
    put(&mut img, 73728, &misc::sample::swap(1024, ""));
    let meta = lvm::sample::METADATA
        .replace("swap_1 {", "home {")
        .replace("sw4p00-", "h0me00-")
        .replace("\"debian\"", "\"thinkpad\"")
        // As many extents as nvme0n1p3 holds.
        .replace("pe_count = 3839", "pe_count = 14");
    put(&mut img, 81920, &lvm::sample::pv_with(512, 1 << 20, &meta));
    let vgid = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
    let root_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let home_uuid = "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 71680, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 73728, 8192, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 81920, 122_847, &img)
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-1", "")
        .disk("dm-0", "253:0", &ext::sample::image(0x4 | 0x8 | 0x10 | 0x20, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x2 | 0x400, ""), 512)
        .file("/sys/block/dm-0/dm/name", "vg0-root\n")
        .file("/sys/block/dm-0/dm/uuid", format!("LVM-{vgid}r00t00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .disk("dm-1", "253:1", &crate::probe::xfs::sample::image(""), 512)
        .file("/sys/block/dm-1/dm/name", "vg0-home\n")
        .file("/sys/block/dm-1/dm/uuid", format!("LVM-{vgid}h0me00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-1/slaves/nvme0n1p3", "")
        .symlink("/dev/mapper/vg0-root", "../dm-0")
        .symlink("/dev/mapper/vg0-home", "../dm-1")
        .symlink(&format!("/dev/disk/by-partuuid/{GENTOO_ESP}"), "../../nvme0n1p1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option("gentoo", 1, 2048, 71680, GENTOO_ESP, "\\EFI\\gentoo\\grubx64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            "26 1 253:0 / / rw,noatime shared:1 - ext4 /dev/mapper/vg0-root rw\n27 26 259:1 / /efi rw,relatime shared:2 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077\n28 26 253:1 / /home rw,noatime shared:3 - xfs /dev/mapper/vg0-home rw,attr2,inode64\n",
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/nvme0n1p2                          partition\t4096\t\t0\t\t-2\n")
        .file(
            "/etc/fstab",
            format!("UUID={root_uuid}  /      ext4  defaults,noatime  0 1\nUUID={home_uuid}  /home  xfs   defaults,noatime  0 2\nUUID=1234-ABCD  /efi   vfat  umask=0077        0 2\nUUID={swap_uuid}  none   swap  sw                0 0\n"),
        )
        .file("/etc/os-release", "NAME='Gentoo'\nID='gentoo'\nPRETTY_NAME='Gentoo Linux'\nVERSION='2.18'\nVERSION_ID='2.18'\nHOME_URL='https://www.gentoo.org/'\n")
        .file("/etc/gentoo-release", "Gentoo Base System release 2.18\n")
        .symlink("/lib", "usr/lib")
        .file("/usr/lib/kernel/install.conf", "# This file is managed by sys-kernel/installkernel\nlayout=grub\ninitrd_generator=dracut\nuki_generator=none\n")
        .dir("/etc/kernel/postinst.d")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initramfs-{k}.img"), "i")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file(&format!("/boot/vmlinuz-{k}.old"), "k")
        .file(&format!("/boot/initramfs-{k}.img.old"), "i")
        .file(&format!("/boot/config-{k}.old"), "")
        .file(&format!("/boot/System.map-{k}.old"), "")
        .file("/boot/amd-uc.img", "u")
        .file("/boot/intel-uc.img", "u")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod lvm\ninsmod ext2\nmenuentry 'Gentoo GNU/Linux' {{\n\tlinux\t/boot/vmlinuz-{k} root=UUID={root_uuid} ro\n\tinitrd\t/boot/intel-uc.img /boot/amd-uc.img /boot/initramfs-{k}.img\n}}\n"),
        )
        .file("/etc/default/grub", "GRUB_DISTRIBUTOR=\"Gentoo\"\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .symlink(&format!("/usr/lib/modules/{k}/vmlinuz"), &format!("../../../src/linux-{k}/arch/x86/boot/bzImage"))
        .file("/efi/EFI/gentoo/grubx64.efi", vec![2u8; 400])
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "thinkpad\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=UUID={root_uuid} ro\n"));
    gentoo_packages(
        &t,
        &[
            ("sys-boot", "grub-2.16-r1", "device-mapper fonts nls"),
            ("sys-boot", "grub-themes-gentoo-1.0-r2", ""),
            ("sys-boot", "efibootmgr-18-r2", ""),
            ("sys-kernel", "dracut-112", ""),
            (
                "sys-kernel",
                "gentoo-kernel-bin-6.18.63",
                "abi_x86_64 amd64 elibc_glibc initramfs kernel_linux",
            ),
            ("sys-kernel", "installkernel-70-r1", "dracut grub"),
            ("sys-kernel", "linux-firmware-20261019", ""),
            ("sys-fs", "lvm2-2.03.39", "lvm"),
            ("sys-fs", "xfsprogs-7.2.1", ""),
            ("sys-fs", "e2fsprogs-1.47.4", ""),
            ("sys-fs", "dosfstools-4.2", ""),
            ("sys-apps", "systemd-utils-258.3", "udev"),
            ("media-fonts", "font-adobe-100dpi-1.0.4", ""),
            ("acct-group", "avahi-0-r3", ""),
            ("net-dns", "avahi-0.8-r10", ""),
        ],
    );
    // A merge under way isn't installed.
    t.file(
        "/var/db/pkg/sys-kernel/-MERGING-gentoo-kernel-bin-6.18.64/PF",
        "gentoo-kernel-bin-6.18.64\n",
    );
    t
}

/// The Thinkpad's Gentoo read back and planned: Portage's packages by bare
/// name, dracut from installkernel's install.conf, the .old copies apart
/// from the kernels; load remakes the initramfs by its installkernel name,
/// installs GRUB in /efi as `gentoo` and notes the .old copies.
#[test]
fn gentoo_thinkpad_guest() {
    let k = GENTOO_KV;
    let v = run(&gentoo_thinkpad(), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "gentoo");
    assert_eq!(s(&v, &["os", "version_id"]), "2.18");
    assert_eq!(s(&v, &["os", "pretty_name"]), "Gentoo Linux");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "packages", "grub"]), "2.16-r1");
    assert_eq!(s(&v, &["boot", "packages", "dracut"]), "112");
    assert_eq!(s(&v, &["boot", "packages", "gentoo-kernel-bin"]), "6.18.63");
    assert_eq!(s(&v, &["boot", "packages", "installkernel"]), "70-r1");
    assert_eq!(s(&v, &["boot", "packages", "lvm2"]), "2.03.39");
    assert_eq!(s(&v, &["boot", "packages", "systemd-utils"]), "258.3");
    assert!(v.at(&["boot", "packages", "grub-themes-gentoo"]).is_none());
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    // Not in detect_loader's UEFI list, as on Arch: harmless.
    assert!(l.get("package").unwrap().is_null());
    assert!(
        l.get("evidence")
            .unwrap()
            .compact()
            .contains("\\\\EFI\\\\gentoo\\\\grubx64.efi"),
        "{}",
        l.compact()
    );
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/efi");
    assert_eq!(s(&v, &["boot", "esps", "0", "device"]), "nvme0n1p1");
    let i = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(i, &["generator"]), "dracut");
    assert_eq!(
        s(i, &["installkernel", "conf"]),
        "/usr/lib/kernel/install.conf"
    );
    assert_eq!(s(i, &["installkernel", "layout"]), "grub");
    assert_eq!(s(i, &["installkernel", "uki_generator"]), "none");
    let ev: Vec<&str> = arr(i, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        ev,
        vec![
            "/usr/lib/kernel/install.conf says initrd_generator=dracut",
            "gentoo-kernel-bin-6.18.63 is built with USE=initramfs"
        ]
    );
    assert!(arr(i, &["lib_modules_initrd"]).is_empty());
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(
        kernels.len(),
        1,
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    assert_eq!(s(&kernels[0], &["version"]), k);
    assert_eq!(u(&kernels[0], &["initrd_bytes"]), 1);
    assert_eq!(
        kernels[0].get("modules_installed"),
        Some(&Value::Bool(true))
    );
    let old: Vec<&str> = arr(&v, &["boot", "kernels", "old_copies"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        old,
        vec![
            format!("System.map-{k}.old"),
            format!("config-{k}.old"),
            format!("initramfs-{k}.img.old"),
            format!("vmlinuz-{k}.old")
        ]
    );
    let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    assert_eq!(s(vg, &["name"]), "vg0");
    assert_eq!(s(vg, &["logical_volumes", "1", "name"]), "home");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let plan = |v: Value| {
        let l = Layout::from_json(v).unwrap();
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
            unreachable!()
        };
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("nvme0n1".into(), "vda".into())],
                ..Mapping::default()
            },
        )
    };
    let b = plan(v.clone());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    // With the restored image's modules, resume, mode and owner
    // (DRACUT_ONE_IMAGE_KEEP_MODE).
    let dracut = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {} sh {k} /boot/initramfs-{k}.img\n",
            crate::load::shell_quote(commands::DRACUT_ONE_IMAGE_KEEP_MODE)
        ))
        .expect(&bt);
    // The image's mode and owner, read before dracut and put back after
    // (GF1: dracut's umask would leave it 0600).
    assert!(
        bt.contains("o=$(stat -c '\\''%a %u:%g'\\'' \"$i\")")
            && bt.contains("chown \"${o#* }\" \"$i\" && chmod \"${o%% *}\" \"$i\""),
        "{bt}"
    );
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/efi --bootloader-id=gentoo --no-nvram\n").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label gentoo --loader '\\EFI\\gentoo\\grubx64.efi'\n").expect(&bt);
    assert!(dracut < install && install < cfg && cfg < nvram, "{bt}");
    assert!(
        !bt.contains("update-initramfs")
            && !bt.contains("update-grub")
            && !bt.contains("dracut --force --kver")
            && !bt.contains(".old"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n == &format!("Gentoo: installkernel's .old copies in /boot (System.map-{k}.old, config-{k}.old, initramfs-{k}.img.old, vmlinuz-{k}.old) came back as they were: grub-mkconfig lists them, and this stage doesn't remake them")), "{:?}", b.notes);
    let mnt: String = b
        .stage(Stage::Mount)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(mnt.contains("/mnt/bko-target/efi\n"), "{mnt}");

    // With a crypttab, the script that keeps its lines in the image too, and
    // whose warnings reach the terminal (docs/design/centos.md).
    assert_eq!(dracut_warns(&b), [false]);
    let mut tab = v.clone();
    set_at(&mut tab, &["storage", "crypttab"], crypttab_swap());
    let tab = plan(tab);
    assert_eq!(dracut_warns(&tab), [true]);
    assert_eq!(
        tab.stage(Stage::Boot)
            .iter()
            .map(commands::Cmd::shell)
            .collect::<String>(),
        bt.replace(
            &crate::load::shell_quote(commands::DRACUT_ONE_IMAGE_KEEP_MODE),
            &crate::load::shell_quote(commands::DRACUT_ONE_IMAGE_KEEP_MODE_TAB)
        )
    );

    // Each refusal names what it refuses.
    let with = |path: &[&str], val: Value| {
        let mut w = v.clone();
        set_at(&mut w, path, val);
        plan(w).problems
    };
    let p = with(&["boot", "initramfs", "generator"], "genkernel".into());
    assert_eq!(
        p,
        vec!["Gentoo: the initramfs is genkernel's; bko-holt load remakes only dracut's (or none)"]
    );
    // ugrd is remade (scenarios/ugrd.rs), by the ugrd installed: here none is.
    assert!(with(&["boot", "initramfs", "generator"], "ugrd".into())[0].contains("sys-kernel/ugrd isn't installed"));
    assert!(
        with(&["boot", "initramfs", "generator"], "mkinitcpio".into())[0]
            .contains("initramfs generator mkinitcpio isn't one")
    );
    let p = with(
        &["boot", "initramfs", "installkernel", "uki_generator"],
        "ukify".into(),
    );
    assert_eq!(
        p,
        vec![
            "Gentoo: /usr/lib/kernel/install.conf says uki_generator=ukify; bko-holt load doesn't make unified kernel images"
        ]
    );
    let p = with(
        &["boot", "initramfs", "installkernel", "layout"],
        "bls".into(),
    );
    // bls on GRUB: systemd-boot's layout (scenarios/gentoo_bls.rs) with
    // another loader.
    assert!(p.len() == 1 && p[0].contains("layout=bls with boot loader grub: bko-holt load supports that layout only with systemd-boot"), "{p:?}");
    let p = with(
        &["boot", "initramfs", "installkernel", "layout"],
        "efistub".into(),
    );
    assert!(p.len() == 1 && p[0].contains("says layout=efistub; bko-holt load supports only installkernel's grub and compat layouts"), "{p:?}");
    assert!(
        with(
            &["boot", "initramfs", "installkernel", "layout"],
            "compat".into()
        )
        .is_empty()
    );
    assert!(
        with(
            &["boot", "initramfs", "installkernel", "layout"],
            Value::Null
        )[0]
        .contains("names no layout")
    );
    let p = with(&["boot", "initramfs", "lib_modules_initrd"], vec![k].into());
    assert_eq!(
        p,
        vec![format!(
            "Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, where bko-holt load doesn't make one"
        )]
    );
    let p = with(&["boot", "loader", "via_shim"], true.into());
    assert!(
        p.len() == 1 && p[0].starts_with("Gentoo through shim (Secure Boot, grub)"),
        "{p:?}"
    );
    // none: nothing made, said.
    let mut w = v.clone();
    set_at(&mut w, &["boot", "initramfs", "generator"], "none".into());
    let b = plan(w);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(!bt.contains("dracut"), "{bt}");
    // The kernel still has its image in /boot: the note says so (GF1),
    // not that it boots without one.
    assert!(
        b.notes.iter().any(|n| n == &format!("Gentoo: installkernel's initrd_generator=none, but /boot still has an initramfs for {k}: nothing is made, and the restored images stay as they were (grub-mkconfig still lists them)")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("boot without one")),
        "{:?}",
        b.notes
    );
    // With no image in /boot, they boot without one.
    let (_, b) = gentoo_plan(|t| {
        t.file(
            "/usr/lib/kernel/install.conf",
            "layout=grub\ninitrd_generator=none\nuki_generator=none\n",
        );
        for f in [
            format!("/boot/initramfs-{k}.img"),
            format!("/boot/initramfs-{k}.img.old"),
        ] {
            std::fs::remove_file(t.p(&f)).unwrap();
        }
    });
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Gentoo: no initramfs generator") && n.ends_with("the kernels boot without one, as on the source")),
        "{:?}",
        b.notes
    );
}

/// Gentoo's plan for a Thinkpad tree changed by `change`, and its dump.
fn gentoo_plan(change: impl Fn(&Tree)) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let t = gentoo_thinkpad();
    change(&t);
    let v = run(&t, true, FakeRunner::default());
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
                pairs: vec![("nvme0n1".into(), "vda".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// The A100's OpenRC Gentoo on btrfs in small (gentoo-finish.md GF2; run
/// `gentoo-2.18-20261201-140722`, `gentoo-bootstrap.sh --init openrc
/// --layout btrfs`, gentoo.sh's `efi-btrfs`): UEFI, GPT with the ESP at
/// /efi, a swap partition and one btrfs whose subvolume @ is / (/boot in
/// it, no /boot of its own) and @home /home, `defaults,noatime`, no
/// compression; gentoo-kernel-bin by installkernel[dracut,grub], whose
/// grub-mkconfig names the kernel /@/boot/... with rootflags=subvol=@;
/// lvm2 only for GRUB's device-mapper (no lvm service), btrfs-progs; GRUB
/// as `gentoo` from NVRAM.
fn gentoo_btrfs() -> Tree {
    use crate::efi::GLOBAL;
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-gentoo-btrfs");
    let k = GENTOO_BTRFS_KV;
    let root = GENTOO_BTRFS_ROOT;
    let mut img = vec![0u8; 112 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000ffff",
            parts: vec![
                (ESP, GENTOO_BTRFS_ESP, 2048, 73727, 0, ""),
                (
                    SWAP,
                    "4e5f6a7b-2222-4222-8333-944455557777",
                    73728,
                    81919,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "4e5f6a7b-2222-4222-8333-944455558888",
                    81920,
                    204_766,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x5678_abcd, ""));
    put(&mut img, 73728, &misc::sample::swap(1024, ""));
    put(
        &mut img,
        81920,
        &btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let opts = "rw,noatime,ssd,discard=async,space_cache=v2";
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 71680, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 73728, 8192, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 81920, 122_847, &img)
        .symlink(&format!("/dev/disk/by-partuuid/{GENTOO_BTRFS_ESP}"), "../../nvme0n1p1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option("gentoo", 1, 2048, 71680, GENTOO_BTRFS_ESP, "\\EFI\\gentoo\\grubx64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            format!("26 1 0:25 /@ / {opts} shared:1 - btrfs /dev/nvme0n1p3 rw,ssd,discard=async,space_cache=v2,subvolid=256,subvol=/@\n27 26 0:25 /@home /home {opts} shared:2 - btrfs /dev/nvme0n1p3 rw,ssd,discard=async,space_cache=v2,subvolid=257,subvol=/@home\n28 26 259:1 / /efi rw,relatime shared:3 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077\n"),
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/nvme0n1p2                          partition\t4096\t\t0\t\t-2\n")
        .file(
            "/etc/fstab",
            format!("UUID={root}  /      btrfs  defaults,noatime,subvol=@      0 0\nUUID={root}  /home  btrfs  defaults,noatime,subvol=@home  0 0\nUUID=5678-ABCD  /efi   vfat  umask=0077        0 2\nUUID={swap_uuid}  none   swap  sw                0 0\n"),
        )
        .file("/etc/os-release", "NAME='Gentoo'\nID='gentoo'\nPRETTY_NAME='Gentoo Linux'\nVERSION='2.18'\nVERSION_ID='2.18'\nHOME_URL='https://www.gentoo.org/'\n")
        .file("/etc/gentoo-release", "Gentoo Base System release 2.18\n")
        .symlink("/lib", "usr/lib")
        .symlink("/bin", "usr/bin")
        .file("/usr/lib/kernel/install.conf", "# This file is managed by sys-kernel/installkernel\nlayout=grub\ninitrd_generator=dracut\nuki_generator=none\n")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initramfs-{k}.img"), "i")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/grub/x86_64-efi/btrfs.mod", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod btrfs\nsearch --no-floppy --fs-uuid --set=root {root}\nmenuentry 'Gentoo GNU/Linux' {{\n\tlinux\t/@/boot/vmlinuz-{k} root=UUID={root} ro rootflags=subvol=@ \n\tinitrd\t/@/boot/initramfs-{k}.img\n}}\n"),
        )
        .file("/etc/default/grub", "GRUB_DISTRIBUTOR=\"Gentoo\"\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel/fs/btrfs"))
        .file("/efi/EFI/gentoo/grubx64.efi", vec![2u8; 400])
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "thinkpad\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@/boot/vmlinuz-{k} root=UUID={root} ro rootflags=subvol=@\n"));
    gentoo_packages(
        &t,
        &[
            ("sys-boot", "grub-2.16-r2", "device-mapper fonts nls"),
            ("sys-boot", "efibootmgr-18-r2", ""),
            ("sys-kernel", "dracut-112", ""),
            (
                "sys-kernel",
                "gentoo-kernel-bin-6.18.65",
                "abi_x86_64 amd64 elibc_glibc initramfs kernel_linux",
            ),
            ("sys-kernel", "installkernel-70-r1", "dracut grub"),
            ("sys-kernel", "linux-firmware-20261127", ""),
            ("sys-fs", "lvm2-2.03.39", ""),
            ("sys-fs", "btrfs-progs-6.17", ""),
            ("sys-fs", "e2fsprogs-1.47.4", ""),
            ("sys-fs", "dosfstools-4.2", ""),
            ("sys-apps", "systemd-utils-258.3", "udev"),
            ("sys-apps", "openrc-0.63", ""),
        ],
    );
    t
}

/// GF2: the A100's OpenRC Gentoo on btrfs, read back and planned.  The dump
/// has @ and @home, /boot inside @ (no mount of its own), rootflags=subvol=@
/// and dracut from installkernel.  The plan makes both subvolumes, mounts @
/// as the target's / and @home in it, and /efi; then, in the chroot over @,
/// remakes the initramfs by installkernel's name with the restored image's
/// kernel modules (btrfs among them; host-only dracut over a btrfs / takes
/// its `btrfs` module, gentoo.sh's root_module check), installs GRUB in /efi
/// as `gentoo`, and runs grub-mkconfig, which on @ names the kernel
/// /@/boot/... and puts rootflags=subvol=@ on its line (gentoo.sh checks
/// both after its own); then the NVRAM entry.  No LVM, no reformat rewrite
/// of rootflags, no defragment (no compression).
#[test]
fn gentoo_btrfs_subvolumes() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let k = GENTOO_BTRFS_KV;
    let root = GENTOO_BTRFS_ROOT;
    let v = run(&gentoo_btrfs(), true, gentoo_btrfs_runner());
    assert_eq!(s(&v, &["os", "id"]), "gentoo");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/efi");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    assert_eq!(s(&v, &["boot", "packages", "btrfs-progs"]), "6.17");
    // The last word of /proc/cmdline: cmdline_json trims the file's newline.
    assert_eq!(s(&v, &["boot", "cmdline", "storage", "rootflags"]), "subvol=@");
    let subs: Vec<&str> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    assert_eq!(subs, vec!["<FS_TREE>/@", "<FS_TREE>/@home"]);
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(kernels.len(), 1);
    assert_eq!(s(&kernels[0], &["version"]), k);
    assert!(v.at(&["storage", "lvm", "volume_groups", "0"]).is_none());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vda".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let sh = |st: Stage| -> String { b.stage(st).iter().map(commands::Cmd::shell).collect() };
    let (f, m, bt) = (sh(Stage::Format), sh(Stage::Mount), sh(Stage::Boot));
    let top = format!("{RUN_DIR}/btrfs/{root}");
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@\n"))
            && f.contains(&format!("btrfs subvolume create {top}/@home\n")),
        "{f}"
    );
    // @ is the target's /, /boot in it (no mount of its own), so the
    // chroot's grub-probe sees /boot at /@/boot on the btrfs.
    let at = m
        .find("mount -t btrfs -o noatime,subvol=@ /dev/vda3 /mnt/bko-target\n")
        .expect(&m);
    let efi = m
        .find("mount -t vfat -o umask=0077 /dev/vda1 /mnt/bko-target/efi\n")
        .expect(&m);
    let home = m
        .find("mount -t btrfs -o noatime,subvol=@home /dev/vda3 /mnt/bko-target/home\n")
        .expect(&m);
    assert!(at < efi && at < home, "{m}");
    assert!(!m.contains("/mnt/bko-target/boot"), "{m}");
    // The source's atime options on / before dracut, then dracut by
    // installkernel's name with the restored image's modules (btrfs's
    // among them) over the btrfs /, which host-only dracut gives its
    // `btrfs` module; GRUB into /efi; grub-mkconfig over @ (its /@/boot
    // paths and rootflags=subvol=@); the NVRAM entry.
    let remount = bt
        .find("mount -o remount,noatime /mnt/bko-target\n")
        .expect(&bt);
    let dracut = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {} sh {k} /boot/initramfs-{k}.img\n",
            crate::load::shell_quote(commands::DRACUT_ONE_IMAGE_KEEP_MODE)
        ))
        .expect(&bt);
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/efi --bootloader-id=gentoo --no-nvram\n").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label gentoo --loader '\\EFI\\gentoo\\grubx64.efi'\n").expect(&bt);
    assert!(
        remount < dracut && dracut < install && install < cfg && cfg < nvram,
        "{bt}"
    );
    assert_eq!(bt.matches(" dracut ").count(), 1, "{bt}");
    assert!(
        !bt.contains("defragment")
            && !bt.contains("vgchange")
            && !bt.contains("update-grub")
            && !bt.contains("/@/boot")
            && !bt.contains("rootflags=subvol"),
        "{bt}"
    );
    assert!(b.notes.is_empty(), "{:?}", b.notes);
}

/// One dracut command per kernel with an initramfs, in version order; a
/// kernel with an initramfs but no /lib/modules/K keeps its restored image,
/// with a note; only dracut with no initramfs at all is refused; an image
/// at /lib/modules/K/initrd (through merged /usr's /lib) is found and
/// refused.
#[test]
fn gentoo_dracut_per_kernel() {
    use crate::load::{Stage, commands::Cmd};
    let k = GENTOO_KV;
    let (k2, k3) = ("6.18.9-gentoo-dist-bin", "6.19.1-gentoo-dist-bin");
    let no_modules = |kv: &str| {
        format!(
            "Gentoo: kernel {kv} has no /lib/modules/{kv}, so dracut can't remake its initramfs; the restored one stays"
        )
    };
    let dracut = |b: &crate::load::commands::Built| {
        b.stage(Stage::Boot)
            .iter()
            .map(Cmd::shell)
            .collect::<String>()
            .lines()
            .filter(|l| l.contains(" dracut "))
            .map(|l| format!("{l}\n"))
            .collect::<Vec<_>>()
    };
    let line = |kv: &str| {
        format!(
            "chroot /mnt/bko-target sh -c {} sh {kv} /boot/initramfs-{kv}.img\n",
            crate::load::shell_quote(crate::load::commands::DRACUT_ONE_IMAGE_KEEP_MODE)
        )
    };

    // Three kernels: k2 and k with modules, k3 without.
    let (v, b) = gentoo_plan(|t| {
        t.file(&format!("/boot/vmlinuz-{k2}"), "k")
            .file(&format!("/boot/initramfs-{k2}.img"), "i")
            .dir(&format!("/usr/lib/modules/{k2}/kernel"));
        t.file(&format!("/boot/vmlinuz-{k3}"), "k")
            .file(&format!("/boot/initramfs-{k3}.img"), "i");
    });
    let kernels: Vec<String> = arr(&v, &["boot", "kernels", "installed"])
        .iter()
        .map(|x| s(x, &["version"]).to_string())
        .collect();
    assert_eq!(kernels, vec![k2, k, k3]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(dracut(&b), vec![line(k2), line(k)]);
    assert!(b.notes.contains(&no_modules(k3)), "{:?}", b.notes);

    // The only kernel has an initramfs but no modules: it keeps its image,
    // and that isn't a refusal.
    let (v, b) =
        gentoo_plan(|t| std::fs::remove_dir_all(t.p(&format!("/usr/lib/modules/{k}"))).unwrap());
    assert_eq!(
        arr(&v, &["boot", "kernels", "installed"])[0].get("modules_installed"),
        Some(&Value::Bool(false))
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(dracut(&b).is_empty());
    assert!(b.notes.contains(&no_modules(k)), "{:?}", b.notes);

    // install.conf says dracut, but no kernel has an initramfs.
    let (v, b) = gentoo_plan(|t| {
        for f in [
            format!("/boot/initramfs-{k}.img"),
            format!("/boot/initramfs-{k}.img.old"),
        ] {
            std::fs::remove_file(t.p(&f)).unwrap();
        }
    });
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    assert_eq!(
        b.problems,
        vec![
            "Gentoo: the initramfs generator is dracut, but no kernel in /boot has an initramfs to remake"
        ]
    );

    // systemd's kernel-install (installkernel[systemd], layout grub) names
    // the kernel kernel-K: the same kernel, its .old copy apart.
    let (v, b) = gentoo_plan(|t| {
        for (from, to) in [
            (format!("/boot/vmlinuz-{k}"), format!("/boot/kernel-{k}")),
            (
                format!("/boot/vmlinuz-{k}.old"),
                format!("/boot/kernel-{k}.old"),
            ),
        ] {
            std::fs::rename(t.p(&from), t.p(&to)).unwrap();
        }
    });
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(kernels.len(), 1);
    assert_eq!(u(&kernels[0], &["vmlinuz_bytes"]), 1);
    assert!(
        arr(&v, &["boot", "kernels", "old_copies"])
            .iter()
            .any(|x| x.as_str() == Some(format!("kernel-{k}.old").as_str()))
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(dracut(&b), vec![line(k)]);

    // /lib/modules/K/initrd, read through /lib -> usr/lib.
    let (v, b) = gentoo_plan(|t| {
        t.file(&format!("/usr/lib/modules/{k}/initrd"), "i");
    });
    let lmi: Vec<&str> = arr(&v, &["boot", "initramfs", "lib_modules_initrd"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(lmi, vec![k]);
    assert_eq!(
        b.problems,
        vec![format!(
            "Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, where bko-holt load doesn't make one"
        )]
    );
}

/// A Gentoo without installkernel's configuration: none when /boot has no
/// initramfs, genkernel when it's installed, else dracut; and a hand-built
/// kernel without an initramfs plans no initramfs step.
#[test]
fn gentoo_generator_without_installkernel() {
    let k = GENTOO_KV;
    let t = gentoo_thinkpad();
    std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
    let detect = |t: &Tree| {
        let v = run(t, true, FakeRunner::default());
        let i = v.at(&["boot", "initramfs"]).unwrap().clone();
        (
            s(&i, &["generator"]).to_string(),
            arr(&i, &["evidence"])
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect::<Vec<_>>(),
            i.get("installkernel").unwrap().is_null(),
            v,
        )
    };
    let (g, ev, no_ik, _) = detect(&t);
    assert_eq!(g, "dracut");
    assert!(no_ik);
    assert_eq!(
        ev[0],
        "no installkernel configuration (/etc/kernel/install.conf, /usr/lib/kernel/install.conf)"
    );
    assert_eq!(ev[1], "/boot has initramfs-* and genkernel isn't installed");
    // An install.conf that names no initrd_generator: the /boot rules
    // decide, and the file is kept as evidence.
    t.file("/usr/lib/kernel/install.conf", "layout=grub\n");
    let (g, ev, no_ik, v) = detect(&t);
    assert_eq!(g, "dracut");
    assert!(!no_ik);
    assert_eq!(
        s(&v, &["boot", "initramfs", "installkernel", "layout"]),
        "grub"
    );
    assert!(
        v.at(&["boot", "initramfs", "installkernel", "initrd_generator"])
            .unwrap()
            .is_null()
    );
    assert_eq!(
        ev[..2],
        [
            "/usr/lib/kernel/install.conf names no initrd_generator".to_string(),
            "/boot has initramfs-* and genkernel isn't installed".to_string()
        ]
    );
    std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
    t.file(
        "/var/db/pkg/sys-kernel/genkernel-4.3.17/PF",
        "genkernel-4.3.17\n",
    );
    assert_eq!(detect(&t).0, "genkernel");
    for f in [
        format!("/boot/initramfs-{k}.img"),
        format!("/boot/initramfs-{k}.img.old"),
    ] {
        std::fs::remove_file(t.p(&f)).unwrap();
    }
    std::fs::write(
        t.p("/var/db/pkg/sys-kernel/gentoo-kernel-bin-6.18.63/USE"),
        "abi_x86_64 amd64 elibc_glibc kernel_linux\n",
    )
    .unwrap();
    let (g, ev, _, v) = detect(&t);
    assert_eq!(g, "none");
    assert_eq!(
        ev[1..],
        [
            "/boot has no initramfs-*".to_string(),
            "gentoo-kernel-bin-6.18.63 is built without USE=initramfs".to_string()
        ]
    );
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vda".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b
        .stage(Stage::Boot)
        .iter()
        .map(commands::Cmd::shell)
        .collect();
    assert!(
        !bt.contains("dracut") && !bt.contains("update-initramfs") && bt.contains("grub-install"),
        "{bt}"
    );
    // installkernel's install.conf in /etc wins over /usr/lib's.
    t.file(
        "/etc/kernel/install.conf",
        "layout=compat\ninitrd_generator=ugrd\nuki_generator=none\n",
    );
    let (g, ev, _, _) = detect(&t);
    assert_eq!(g, "ugrd");
    assert_eq!(ev[0], "/etc/kernel/install.conf says initrd_generator=ugrd");
}

/// GF1 (g): genkernel 3's leftovers in /boot (kernel-genkernel-ARCH-K,
/// initramfs-genkernel-ARCH-K, System.map-genkernel-ARCH-K) aren't a
/// kernel named genkernel-ARCH-K: the kernels and the plan are as without
/// them.
#[test]
fn gentoo_genkernel_leftovers_are_no_kernel() {
    let k = GENTOO_KV;
    let (v, b) = gentoo_plan(|t| {
        for f in ["kernel", "initramfs", "System.map"] {
            t.file(&format!("/boot/{f}-genkernel-x86_64-6.6.13-gentoo"), "g");
        }
    });
    let kernels: Vec<&str> = arr(&v, &["boot", "kernels", "installed"])
        .iter()
        .map(|x| s(x, &["version"]))
        .collect();
    assert_eq!(kernels, vec![k]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        !b.notes.iter().any(|n| n.contains("genkernel")),
        "{:?}",
        b.notes
    );
}

/// GF1 (f), D4: what Gentoo's support leaves out is said at plan time.
/// The dump's boot.gentoo has the packages' CHOST and whether /usr is
/// split; load refuses split-usr and a ZFS root, and notes a musl CHOST as
/// untested.  A merged-usr glibc Gentoo on ext4 gets none of them.
#[test]
fn gentoo_out_of_scope_at_plan_time() {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let none_of_them = |b: &commands::Built| {
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            !b.notes.iter().any(|n| n.contains("musl")),
            "{:?}",
            b.notes
        );
    };
    let (v, b) = gentoo_plan(|_| {});
    assert_eq!(s(&v, &["boot", "gentoo", "chost"]), "x86_64-pc-linux-gnu");
    assert_eq!(
        v.at(&["boot", "gentoo", "split_usr"]),
        Some(&Value::Bool(false))
    );
    none_of_them(&b);
    // Merged-usr's /bin -> usr/bin.
    let (v, b) = gentoo_plan(|t| {
        t.symlink("/bin", "usr/bin").dir("/usr/bin");
    });
    assert_eq!(
        v.at(&["boot", "gentoo", "split_usr"]),
        Some(&Value::Bool(false))
    );
    none_of_them(&b);
    // split-usr: /bin a directory of its own.
    let (v, b) = gentoo_plan(|t| {
        t.dir("/bin");
    });
    assert_eq!(
        v.at(&["boot", "gentoo", "split_usr"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(
        b.problems,
        vec![
            "Gentoo with split /usr (/bin isn't a link into /usr) isn't supported by bko-holt load: only merged-usr, the 23.0 profiles' layout"
        ]
    );
    // musl: a note, not a refusal.
    let (v, b) = gentoo_plan(|t| {
        for cat in std::fs::read_dir(t.p("/var/db/pkg")).unwrap() {
            for pf in std::fs::read_dir(cat.unwrap().path()).unwrap() {
                let c = pf.unwrap().path().join("CHOST");
                if c.exists() {
                    std::fs::write(c, "x86_64-gentoo-linux-musl\n").unwrap();
                }
            }
        }
    });
    assert_eq!(
        s(&v, &["boot", "gentoo", "chost"]),
        "x86_64-gentoo-linux-musl"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.contains(
            &"Gentoo on musl (CHOST x86_64-gentoo-linux-musl): untested; bko-holt load plans it as it plans a glibc Gentoo".to_string()
        ),
        "{:?}",
        b.notes
    );
    // A ZFS root.
    let (v, _) = gentoo_plan(|_| {});
    let j = v.compact();
    let root = "\"target\":\"/\",\"source\":\"/dev/mapper/vg0-root\",\"fstype\":\"ext4\"";
    assert!(j.contains(root), "{j}");
    let z = crate::json::parse(&j.replacen(
        root,
        "\"target\":\"/\",\"source\":\"rpool/ROOT/gentoo\",\"fstype\":\"zfs\"",
        1,
    ))
    .unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &Layout::from_json(z).unwrap(),
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vda".into())],
            ..Mapping::default()
        },
    );
    assert!(
        b.problems.contains(
            &"Gentoo on a ZFS root isn't supported by bko-holt load (its plan would be dracut and the generic ZFS path, which no Gentoo has been tested on)".to_string()
        ),
        "{:?}",
        b.problems
    );
}

/// GF1 (c), D3: a Gentoo whose firmware has Secure Boot on and that boots
/// without shim (the owner's own keys) is refused, as through shim is;
/// with Secure Boot off it plans.
#[test]
fn gentoo_secure_boot_own_keys_refused() {
    use crate::efi::GLOBAL;
    let sb = format!("/sys/firmware/efi/efivars/SecureBoot-{GLOBAL}");
    let (v, b) = gentoo_plan(|t| {
        t.file(&sb, [6u8, 0, 0, 0, 1]);
    });
    assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(true)));
    assert_eq!(
        v.at(&["boot", "loader", "via_shim"]),
        Some(&Value::Bool(false))
    );
    assert_eq!(
        b.problems,
        vec![
            "Gentoo with Secure Boot on and no shim (grub signed with the owner's own keys, as sbctl or SECUREBOOT_SIGN_KEY do): bko-holt load would write an unsigned boot loader that the firmware won't start under Secure Boot, and doesn't support it"
        ]
    );
    let (v, b) = gentoo_plan(|_| {});
    assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(false)));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// GF1 (b): with no install.conf, initramfs images in /boot and no
/// genkernel, the generator is dracut only when dracut is installed;
/// without it, unknown, which load refuses by name instead of putting a
/// dracut image (or a failing dracut) in the place of another's.
#[test]
fn gentoo_generator_unknown_without_dracut() {
    let (v, b) = gentoo_plan(|t| {
        std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
    });
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    let ev = arr(&v, &["boot", "initramfs", "evidence"]);
    assert_eq!(ev[2].as_str(), Some("dracut is installed"));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (v, b) = gentoo_plan(|t| {
        std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
        std::fs::remove_dir_all(t.p("/var/db/pkg/sys-kernel/dracut-112")).unwrap();
    });
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "unknown");
    let ev: Vec<&str> = arr(&v, &["boot", "initramfs", "evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        ev[1..3],
        [
            "/boot has initramfs-* and genkernel isn't installed",
            "dracut isn't installed either"
        ]
    );
    assert_eq!(
        b.problems,
        vec![
            "Gentoo: /boot has initramfs images, but no installkernel install.conf names their generator and neither dracut nor genkernel is installed: bko-holt load can't tell what made them (a hand-made cpio, better-initramfs, ugrd without installkernel?) and remakes only dracut's (or none)"
        ]
    );
    let bt: String = b
        .stage(crate::load::Stage::Boot)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect();
    assert!(!bt.contains("dracut --force"), "{bt}");
}

/// fstab mounts the ESP at /efi, but this boot didn't: said, since the dump
/// then has no ESP and a backup none of its files.
#[test]
fn unmounted_esp_warns() {
    let t = gentoo_thinkpad();
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    std::fs::write(
        t.p("/proc/self/mountinfo"),
        mi.lines()
            .filter(|l| !l.contains(" /efi "))
            .map(|l| format!("{l}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let v = run(&t, true, FakeRunner::default());
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        w,
        vec![
            "fstab mounts a vfat /efi (UUID=1234-ABCD), but nothing is mounted there: this dump has no ESP and a backup would have none of its files; mount /efi and dump again"
        ]
    );
    assert!(arr(&v, &["boot", "esps"]).is_empty());
    // A /boot/efi too; a vfat mounted elsewhere, or not vfat, isn't one.
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", " /boot/efi ")).unwrap();
    let v = run(&t, true, FakeRunner::default());
    assert!(
        arr(&v, &["warnings"])[0]
            .as_str()
            .unwrap()
            .starts_with("fstab mounts a vfat /boot/efi (UUID=1234-ABCD)")
    );
    // A vfat /boot (gentoo-systemd's ESP) too (GF1).
    std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", " /boot ")).unwrap();
    let v = run(&t, true, FakeRunner::default());
    assert!(
        arr(&v, &["warnings"])[0]
            .as_str()
            .unwrap()
            .starts_with("fstab mounts a vfat /boot (UUID=1234-ABCD), but nothing is mounted there")
    );
    std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", " /mnt/stick ")).unwrap();
    assert!(arr(&run(&t, true, FakeRunner::default()), &["warnings"]).is_empty());
}

/// GF1 (d): a Gentoo whose fstab names an ESP (/efi, /boot/efi or a vfat
/// /boot) that the dump doesn't have is refused, not planned with
/// grub-install's --efi-directory=/boot/efi; with no ESP in fstab either,
/// the fallback stays.
#[test]
fn gentoo_missing_esp_refused() {
    let unmount = |t: &Tree, fstab_at: &str| {
        let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        std::fs::write(
            t.p("/proc/self/mountinfo"),
            mi.lines()
                .filter(|l| !l.contains(" /efi "))
                .map(|l| format!("{l}\n"))
                .collect::<String>(),
        )
        .unwrap();
        let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
        std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", &format!(" {fstab_at} "))).unwrap();
    };
    for at in ["/efi", "/boot/efi", "/boot"] {
        let (v, b) = gentoo_plan(|t| unmount(t, at));
        assert!(arr(&v, &["boot", "esps"]).is_empty());
        let r = super::refusals(&v);
        assert!(
            r.len() == 1
                && r[0].0.starts_with(&format!(
                    "fstab mounts a vfat {at} (UUID=1234-ABCD), but nothing"
                ))
                && r[0].1.is_none(),
            "{r:?}"
        );
        assert_eq!(
            b.problems,
            vec![format!(
                "Gentoo: fstab mounts a vfat {at} (UUID=1234-ABCD), but the dump has no ESP (nothing was mounted there): the backup has none of its files, and grub-install would go to the wrong place; mount {at}, dump and back up again"
            )]
        );
    }
    // The other states around it: the dump marks a refusal exactly when load
    // refuses.  At /run/bko-esp is a copy `source open` made, no ESP of the
    // plan's; a mounted vfat /boot of another partition type is no ESP to the
    // dump, and mounting it is no advice; /boot/grub2 is another arm's.
    let to = |t: &Tree, from: &str, to: &str, file: &str| {
        let x = std::fs::read_to_string(t.p(file)).unwrap();
        assert!(x.contains(from));
        std::fs::write(t.p(file), x.replace(from, to)).unwrap();
    };
    let mounted_boot = |t: &Tree| {
        to(t, " /efi ", " /boot ", "/proc/self/mountinfo");
        to(t, " /efi ", " /boot ", "/etc/fstab");
        let mut img = std::fs::read(t.p("/dev/nvme0n1")).unwrap();
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "6f1c2c3d-0000-4000-8000-00000000eeee",
                parts: vec![(LINUX, GENTOO_ESP, 2048, 73727, 0, "")],
            },
        );
        std::fs::write(t.p("/dev/nvme0n1"), img).unwrap();
    };
    let refused = |b: &crate::load::commands::Built| {
        b.problems
            .iter()
            .any(|p| p.contains("but the dump has no ESP"))
    };
    let copy = "/run/bko-esp/nvme0n1p1";
    let (v, b) = gentoo_plan(|t| to(t, " /efi ", &format!(" {copy} "), "/proc/self/mountinfo"));
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), copy);
    assert!(refused(&b), "{:?}", b.problems);
    assert_eq!(super::refusals(&v).len(), 1);
    let (v, b) = gentoo_plan(mounted_boot);
    assert!(refused(&b), "{:?}", b.problems);
    let r = super::refusals(&v);
    assert!(
        r.len() == 1
            && r[0]
                .0
                .contains("is mounted, but its partition isn't of the ESP type"),
        "{r:?}"
    );
    // An automount whose mount failed is no mount, and of two lines it is
    // the unmounted one's ESP that is missing.
    let autofs = |t: &Tree| {
        unmount(t, "/efi");
        let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        std::fs::write(t.p("/proc/self/mountinfo"), format!("{mi}99 26 0:40 / /efi rw,relatime shared:9 - autofs systemd-1 rw,fd=50,pgrp=1,timeout=120,minproto=5,maxproto=5,direct\n")).unwrap();
    };
    let two_lines = |t: &Tree| {
        mounted_boot(t);
        to(
            t,
            " /boot ",
            " /boot vfat defaults 0 2\nUUID=5678-ABCD /efi ",
            "/etc/fstab",
        );
    };
    for (change, spec) in [
        (&autofs as &dyn Fn(&Tree), "UUID=1234-ABCD"),
        (&two_lines, "UUID=5678-ABCD"),
    ] {
        let (v, b) = gentoo_plan(change);
        assert!(refused(&b), "{:?}", b.problems);
        let r = super::refusals(&v);
        assert!(
            r.len() == 1
                && r[0].0.starts_with(&format!(
                    "fstab mounts a vfat /efi ({spec}), but nothing is mounted there"
                )),
            "{r:?}"
        );
    }
    let (v, b) = gentoo_plan(|t| {
        unmount(t, "/efi");
        std::fs::rename(t.p("/boot/grub"), t.p("/boot/grub2")).unwrap();
    });
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert!(!refused(&b), "{:?}", b.problems);
    assert_eq!(super::refusals(&v), []);
    // No ESP in fstab either: the plan falls back to /boot/efi, as before.
    let (v, b) = gentoo_plan(|t| unmount(t, "/mnt/stick"));
    assert_eq!(super::refusals(&v), []);
    assert!(
        !b.problems.iter().any(|p| p.contains("but the dump has no ESP")),
        "{:?}",
        b.problems
    );
}

/// GF1 review: genkernel 3's leftovers are no kernel's image for the
/// generator either.  A Gentoo with a hand-built kernel and no initramfs,
/// no install.conf and initramfs-genkernel-* left in /boot: the generator
/// is none, not dracut (which would refuse it for want of an image).
#[test]
fn gentoo_genkernel_leftovers_make_no_generator() {
    let k = GENTOO_KV;
    let (v, b) = gentoo_plan(|t| {
        std::fs::remove_file(t.p("/usr/lib/kernel/install.conf")).unwrap();
        for f in [
            format!("/boot/initramfs-{k}.img"),
            format!("/boot/initramfs-{k}.img.old"),
        ] {
            std::fs::remove_file(t.p(&f)).unwrap();
        }
        std::fs::write(
            t.p("/var/db/pkg/sys-kernel/gentoo-kernel-bin-6.18.63/USE"),
            "abi_x86_64 amd64 elibc_glibc kernel_linux\n",
        )
        .unwrap();
        for f in ["kernel", "initramfs", "System.map"] {
            t.file(&format!("/boot/{f}-genkernel-x86_64-6.6.13-gentoo"), "g");
        }
    });
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "none");
    let ev = arr(&v, &["boot", "initramfs", "evidence"]);
    assert_eq!(ev[1].as_str(), Some("/boot has no initramfs-*"));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// GF1 review: a Gentoo dump without boot.initramfs.generator (one that
/// never recorded it) is refused for that, not with the "unknown"
/// message's claims about /boot, dracut and genkernel.
#[test]
fn gentoo_dump_without_generator_field() {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (mut v, _) = gentoo_plan(|_| {});
    let Some(Value::Obj(kv)) = v.at_mut(&["boot", "initramfs"]) else {
        unreachable!()
    };
    kv.retain(|(key, _)| key != "generator");
    let l = Layout::from_json(v).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "vda".into())],
            ..Mapping::default()
        },
    );
    assert_eq!(
        b.problems,
        vec![
            "Gentoo: the dump records no initramfs generator (no boot.initramfs.generator): bko-holt load can't tell whether the kernels have an initramfs or what made it, and remakes only dracut's (or none); dump the source again with this bko-holt"
        ]
    );
}

/// GF1 review: an unmounted vfat /boot in fstab that isn't an ESP by its
/// partition's type is taken for one only on Gentoo (gentoo-systemd's
/// layout); elsewhere (a BIOS machine's vfat /boot, say) it isn't warned
/// about.  /efi still is.
#[test]
fn unmounted_vfat_boot_warns_only_on_gentoo() {
    let t = gentoo_thinkpad();
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    std::fs::write(
        t.p("/proc/self/mountinfo"),
        mi.lines()
            .filter(|l| !l.contains(" /efi "))
            .map(|l| format!("{l}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    std::fs::write(t.p("/etc/fstab"), fstab.replace(" /efi ", " /boot ")).unwrap();
    std::fs::remove_file(t.p("/etc/gentoo-release")).unwrap();
    // A BIOS machine's disk: an MBR, and no ESP by its types.
    let mut img = std::fs::read(t.p("/dev/nvme0n1")).unwrap();
    let last = img.len() - 512;
    img[..1024].fill(0);
    img[last..].fill(0);
    let table = [
        (0x0c, 2048, 71680),
        (0x82, 73728, 8192),
        (0x8e, 81920, 8192),
    ];
    for (i, (ptype, start, sectors)) in table.into_iter().enumerate() {
        mbr_entry(&mut img[..512], i, 0, ptype, start, sectors);
    }
    t.file("/dev/nvme0n1", &img);
    // (load goes by os-release's ID, and so does the refusal's mark.)
    let os = std::fs::read_to_string(t.p("/etc/os-release")).unwrap();
    std::fs::write(
        t.p("/etc/os-release"),
        os.replace("ID='gentoo'", "ID='debian'")
            .replace("'2.18'", "'13'"),
    )
    .unwrap();
    let warned = |t: &Tree, at: &str| {
        arr(&run(t, true, FakeRunner::default()), &["warnings"])
            .iter()
            .filter_map(Value::as_str)
            .any(|w| w.starts_with(&format!("fstab mounts a vfat {at} ")))
    };
    assert!(!warned(&t, "/boot"));
    for on in ["/efi", "/efi/"] {
        std::fs::write(
            t.p("/etc/fstab"),
            fstab.replace(" /efi ", &format!(" {on} ")),
        )
        .unwrap();
        assert!(warned(&t, "/efi"), "{on}");
    }
}
