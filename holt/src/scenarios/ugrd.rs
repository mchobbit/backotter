//! Gentoo with ugrd (docs/design/gentoo-finish.md GF7, D6): the
//! `gentoo-ugrd` guest's shape, OpenRC, LUKS2 holding a btrfs whose @ is /
//! and @home /home, the ESP at /efi, installkernel[ugrd,grub], and ugrd's
//! config.toml opening the container as `root` with a key file it puts in
//! the image.

use super::{
    ESP, GENTOO_BTRFS_ESP, GENTOO_BTRFS_KV, GENTOO_BTRFS_ROOT, LINUX, MIB, btrfs, efi_load_option,
    fat, gentoo_btrfs_runner, gentoo_packages, luks, misc, plan_text_of, put, run, s,
};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::testutil::Tree;

const LUKS_UUID: &str = "9a8b7c6d-1111-4222-8333-944455550001";

/// gentoo_btrfs's disk with its btrfs inside LUKS2 (opened as `root`, the
/// name ugrd's `[cryptsetup.root]` gives it), installkernel[ugrd,grub] and
/// ugrd 2.2.0 instead of dracut; CONFIG as /etc/ugrd/config.toml, the key
/// file /etc/keys/root.key there when KEY.
fn gentoo_ugrd(config: &str, key: bool, ugrd_installed: bool) -> Tree {
    use crate::efi::GLOBAL;
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-gentoo-ugrd");
    let k = GENTOO_BTRFS_KV;
    let root = GENTOO_BTRFS_ROOT;
    let mut img = vec![0u8; 112 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000fffe",
            parts: vec![
                (ESP, GENTOO_BTRFS_ESP, 2048, 73727, 0, ""),
                (SWAP, "4e5f6a7b-2222-4222-8333-944455557777", 73728, 81919, 0, ""),
                (LINUX, "4e5f6a7b-2222-4222-8333-944455558888", 81920, 204_766, 0, ""),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x5678_abcd, ""));
    put(&mut img, 73728, &misc::sample::swap(1024, ""));
    put(&mut img, 81920, &luks::sample::luks2(LUKS_UUID, ""));
    let hex = LUKS_UUID.replace('-', "");
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let opts = "rw,noatime,ssd,discard=async,space_cache=v2";
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 71680, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 73728, 8192, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 81920, 122_847, &img)
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .disk("dm-0", "253:0", &btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200), 512)
        .file("/sys/block/dm-0/dm/name", "root\n")
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{hex}-root\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .symlink("/dev/mapper/root", "../dm-0")
        .symlink(&format!("/dev/disk/by-partuuid/{GENTOO_BTRFS_ESP}"), "../../nvme0n1p1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option("gentoo", 1, 2048, 71680, GENTOO_BTRFS_ESP, "\\EFI\\gentoo\\grubx64.efi"))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            format!("26 1 0:25 /@ / {opts} shared:1 - btrfs /dev/mapper/root rw,ssd,discard=async,space_cache=v2,subvolid=256,subvol=/@\n27 26 0:25 /@home /home {opts} shared:2 - btrfs /dev/mapper/root rw,ssd,discard=async,space_cache=v2,subvolid=257,subvol=/@home\n28 26 259:1 / /efi rw,relatime shared:3 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077\n"),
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
        .file("/usr/lib/kernel/install.conf", "# This file is managed by sys-kernel/installkernel\nlayout=grub\ninitrd_generator=ugrd\nuki_generator=none\n")
        .file("/etc/ugrd/config.toml", config)
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initramfs-{k}.img"), "i")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/grub/x86_64-efi/btrfs.mod", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod cryptodisk\ninsmod luks2\ninsmod btrfs\nmenuentry 'Gentoo GNU/Linux' {{\n\tlinux\t/@/boot/vmlinuz-{k} root=UUID={root} ro rootflags=subvol=@ \n\tinitrd\t/@/boot/initramfs-{k}.img\n}}\n"),
        )
        .file("/etc/default/grub", "GRUB_DISTRIBUTOR=\"Gentoo\"\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel/fs/btrfs"))
        .file("/efi/EFI/gentoo/grubx64.efi", vec![2u8; 400])
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "otter\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@/boot/vmlinuz-{k} root=UUID={root} ro rootflags=subvol=@\n"));
    if key {
        t.file("/etc/keys/root.key", "0123456789abcdef");
    }
    let mut pkgs = vec![
        ("sys-boot", "grub-2.16-r2", "device-mapper fonts nls"),
        ("sys-boot", "efibootmgr-18-r2", ""),
        ("sys-kernel", "gentoo-kernel-bin-6.18.65", "abi_x86_64 amd64 elibc_glibc initramfs kernel_linux"),
        ("sys-kernel", "installkernel-70-r1", "grub ugrd"),
        ("sys-fs", "cryptsetup-2.8.1", ""),
        ("sys-fs", "btrfs-progs-6.17", ""),
        ("sys-fs", "dosfstools-4.2", ""),
        ("sys-apps", "systemd-utils-258.3", "udev"),
        ("sys-apps", "openrc-0.63", ""),
    ];
    if ugrd_installed {
        pkgs.push(("sys-kernel", "ugrd-2.2.0", ""));
    }
    gentoo_packages(&t, &pkgs);
    t
}

const CONFIG: &str = "modules = [\n  \"ugrd.crypto.cryptsetup\",\n  \"ugrd.fs.btrfs\",\n]\n\n[cryptsetup.root]\nkey_file = \"/etc/keys/root.key\"\ninclude_key = true\n";

/// The dump, and the plan's problems (coded ones too), notes, assemble
/// and boot stages.
fn plan(t: &Tree, extra: &[&str]) -> (Value, Vec<String>, Vec<String>, String, String) {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let v = run(t, true, gentoo_btrfs_runner());
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json"].iter().chain(extra).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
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
    let mut problems = b.problems.clone();
    problems.extend(b.codes.iter().map(|c| c.text.clone()));
    let asm = plan_text_of(b.stage(Stage::Assemble));
    let bt = plan_text_of(b.stage(Stage::Boot));
    (v, problems, b.notes.clone(), asm, bt)
}

/// GF7: the dump reads ugrd's container `root` and its key file; the plan
/// makes the LUKS2 with a temporary key, gives the restored key file its
/// keyslot (and drops the temporary one), then remakes the image with
/// ugrd in the chroot (`UGRD_ONE_IMAGE`: --no-rotate, --kver, no option
/// over the restored config.toml), before GRUB and grub-mkconfig; no
/// dracut; a note says it is untested on a booted restore.
#[test]
fn gentoo_ugrd_luks_btrfs() {
    use crate::load::ugrd::UGRD_ONE_IMAGE;
    let k = GENTOO_BTRFS_KV;
    let (v, problems, notes, asm, bt) = plan(&gentoo_ugrd(CONFIG, true, true), &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "ugrd");
    assert_eq!(s(&v, &["boot", "initramfs", "ugrd", "cryptsetup", "0", "name"]), "root");
    assert_eq!(
        s(&v, &["boot", "initramfs", "ugrd", "cryptsetup", "0", "key_file"]),
        "/etc/keys/root.key"
    );
    assert_eq!(
        v.at(&["boot", "initramfs", "ugrd", "cryptsetup", "0", "key_present"]).and_then(Value::as_bool),
        Some(true)
    );
    assert!(problems.is_empty(), "{problems:?}");
    assert!(
        asm.contains(&format!("dd if=/dev/urandom of={RUN_DIR}/keys/root bs=64 count=1 status=none\n")),
        "{asm}"
    );
    let key = bt
        .find("# root: the restored key file /etc/keys/root.key, unless it opens /dev/vda3 already\n")
        .expect(&bt);
    let ugrd = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {} sh {k} /boot/initramfs-{k}.img\n",
            crate::load::shell_quote(UGRD_ONE_IMAGE)
        ))
        .expect(&bt);
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/efi --bootloader-id=gentoo --no-nvram\n").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    assert!(key < ugrd && ugrd < install && install < cfg, "{bt}");
    assert!(!bt.contains("dracut") && !bt.contains("--no-hostonly") && !bt.contains("--no-validate"), "{bt}");
    assert_eq!(bt.matches("ugrd --no-rotate").count(), 1, "{bt}");
    assert!(notes.iter().any(|n| n.contains("untested on a booted restore")), "{notes:?}");
}

/// What the ugrd arm refuses: ugrd not installed, a key file the dump
/// didn't find; a key file ugrd doesn't put in the image is no keyslot's
/// bytes, so --key-file is asked for.
#[test]
fn gentoo_ugrd_refusals() {
    let (_, problems, _, _, bt) = plan(&gentoo_ugrd(CONFIG, true, false), &[]);
    assert!(
        problems.iter().any(|p| p.contains("sys-kernel/ugrd isn't installed")),
        "{problems:?}"
    );
    assert!(!bt.contains("ugrd --no-rotate"), "{bt}");
    let (_, problems, _, _, _) = plan(&gentoo_ugrd(CONFIG, false, true), &[]);
    assert!(
        problems.iter().any(|p| p.starts_with("Gentoo: ugrd's config.toml puts the key file /etc/keys/root.key for root in the initramfs, but it wasn't there")),
        "{problems:?}"
    );
    let outside = CONFIG.replace("include_key = true\n", "");
    let (v, problems, _, _, _) = plan(&gentoo_ugrd(&outside, true, true), &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "ugrd", "cryptsetup", "0", "key_file"]),
        "/etc/keys/root.key:ugrd-not-in-image"
    );
    assert!(problems.iter().any(|p| p.contains("--key-file root=FILE")), "{problems:?}");
}

/// config.toml's top-level `cryptsetup_key_type = "gpg"` is the key_type
/// of a container that sets none (ugrd's cryptsetup.py): the included
/// key file is gpg-encrypted, its bytes no keyslot's.  Without --key-file
/// the plan refuses, saying why; with it the container is made with that
/// key and nothing is added from the file.  A container's own empty
/// key_type is none.
#[test]
fn gentoo_ugrd_default_gpg_key_type() {
    let gpg = format!("cryptsetup_key_type = \"gpg\"\n{CONFIG}");
    let (v, problems, _, _, bt) = plan(&gentoo_ugrd(&gpg, true, true), &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "ugrd", "cryptsetup", "0", "key_type"]), "gpg");
    assert_eq!(
        s(&v, &["boot", "initramfs", "ugrd", "cryptsetup", "0", "key_file"]),
        "/etc/keys/root.key:ugrd-key-type"
    );
    assert!(
        problems.iter().any(|p| p == "Gentoo: ugrd's initramfs decrypts /etc/keys/root.key with gpg at boot (key_type gpg) to open root: bko-holt can't make a keyslot of that key from the file, so the remade image couldn't unlock root: give --key-file root=FILE with the key itself"),
        "{problems:?}"
    );
    assert!(!bt.contains("luksAddKey"), "{bt}");
    let (_, problems, notes, _, bt) = plan(&gentoo_ugrd(&gpg, true, true), &["--key-file", "root=/root/k"]);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(notes.iter().any(|n| n.starts_with("Gentoo: ugrd's initramfs decrypts /etc/keys/root.key with gpg at boot: root is made with --key-file's key")), "{notes:?}");
    assert!(!bt.contains("luksAddKey"), "{bt}");
    let own_none = gpg.replace("include_key = true\n", "include_key = true\nkey_type = \"\"\n");
    let (v, problems, _, _, _) = plan(&gentoo_ugrd(&own_none, true, true), &[]);
    assert!(v.at(&["boot", "initramfs", "ugrd", "cryptsetup", "0", "key_type"]).is_some_and(Value::is_null));
    assert!(problems.is_empty(), "{problems:?}");
}
