//! Linux Mint Debian Edition 7 "gigi" (docs/design/lmde.md):
//! live-installer's automated encrypted install on a UEFI machine, as
//! /usr/lib/live-installer/{installer,partitioning}.py of its ISO's
//! squashfs make it, in small: GPT on an NVMe disk with p1 (vfat FAT32, no
//! label, /boot/efi), p2 (ext4 /boot) and p3 (LUKS2 by `cryptsetup
//! luksFormat -c aes-xts-plain64 -h sha256 -s 512`, opened as `lvmlmde`),
//! each named "primary" (parted's `mkpart primary` on GPT), p3 starting off
//! every alignment (sector 2593750, `GEOM`); on it the VG `lvmlmde` with the
//! LVs `root` (ext4 /) and `swap` (as big as the RAM) and about 1 GiB free
//! (`lvextend -l 100%FREE` has no `+`).  fstab by UUID with
//! each line's `# DEVICE` comment, crypttab `lvmlmde   UUID=…   none
//! luks,discard,tries=3`.
//!
//! Debian 13 underneath: initramfs-tools (cryptroot), Debian's GRUB 2.12
//! and shim from the ISO's pool, `GRUB_DISTRIBUTOR="Debian"`
//! (grub.d/50_lmde.cfg, as the signed GRUB looks in EFI/debian only), so
//! EFI/debian and the NVRAM entry "debian".  What Debian's grub-install
//! writes there, and that it writes no EFI/BOOT, is as seen on an LMDE 7
//! installed on a virtual disk (rehearsal run 2, before its first boot).
//! os-release has Mint's ID, so load must tell it from the Ubuntu-based
//! Mint, whose directory is EFI/ubuntu (`osrel::is_lmde`).
//! grub.d/61_live-installer.cfg puts `cryptdevice=`, `root=` and `resume=`
//! on the command line.  `BackShot1`'s bs1-adopt (family D) appends its
//! keyscript to the crypttab line and adds its initramfs-tools hook.

use super::{arr, efi_load_option, ext4_with, put, run, s, set_at};
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{fat, luks, lvm, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
/// The ISO's kernel (linux-image-6.12.48+deb13-amd64 6.12.48-1).
const KV: &str = "6.12.48+deb13-amd64";
const ESP_PART: &str = "1a7de700-0000-4000-8000-000000000001";
const ESP_ID: &str = "1A7D-E700";
const ROOT: &str = "1a7de711-1415-4617-8819-1a1b1c1d1e1f";
const BOOT: &str = "1a7de722-1415-4617-8819-1a1b1c1d1e1f";
/// `misc::sample::swap`'s.
const SWAP: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
const LUKS_UUID: &str = "1a7de733-1b2a-4c3d-8e4f-5a6b7c8d9e0f";
/// live-installer's name for the LUKS mapping and for the VG in it.
const CRYPT: &str = "lvmlmde";
/// The VG UUID (`lvm::sample::METADATA`'s), as device-mapper writes it.
const VG_UUID: &str = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
/// `BackShot1`'s family D keyscript (testvm/realworld/backshot1/bs1-luks).
const KEYSCRIPT: &str = "/usr/local/lib/backshot1/unlock-key";
/// LMDE 7's /usr/lib/os-release, the ISO's.
const OS_RELEASE: &str = crate::osrel::tests::LMDE7;
/// The loaders the boot entries name.
const OWN: &str = "\\EFI\\debian\\shimx64.efi";
const UBUNTUS: &str = "\\EFI\\ubuntu\\shimx64.efi";
/// The /boot of the real Ubuntu of `beside_ubuntu`, on another disk.
const GONE: &str = "0b0e7000-0000-4000-8000-00000000dead";

/// The partitions' starts and sizes in sectors as the installer's parted
/// makes them on a 40 GiB disk (docs/design/lmde.md: tried on a file).  p3's
/// start isn't a multiple of 4 KiB; the scenario's own small disk has it as
/// far off a MiB (982 sectors).
const GEOM: [(u64, u64); 3] = [(4096, 585_728), (591_872, 2_000_896), (2_593_750, 81_292_297)];
const DISK_SECTORS: u64 = 40 << 21;
const P3: usize = 69632 + 982;

/// What the scenario's crypttab holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// The installer's.
    Stock,
    /// After bs1-adopt (family D): the keyscript on the crypttab line, its
    /// initramfs-tools hook, its record and the keyscript itself.
    Bs1,
}

fn var(n: &str) -> String {
    format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL)
}

/// The VG `lvmlmde` as LVM writes it after the installer's `lvcreate -n root
/// -L 1GB`, `lvcreate -n swap -L <RAM>MB` (4 GiB here) and `lvextend -l
/// 100%FREE`: root's second segment after the swap, up to the size of what
/// was free then, so 256 extents (1 GiB) stay free.
fn metadata() -> String {
    let segment = |n: u32, start: u32, count: u32, at: u32| {
        format!("segment{n} {{\nstart_extent = {start}\nextent_count = {count}\n\ntype = \"striped\"\nstripe_count = 1\n\nstripes = [\n\"pv0\", {at}\n]\n}}\n")
    };
    let m = lvm::sample::METADATA
        .replacen("vg0 {", "lvmlmde {", 1)
        .replace("/dev/vda5", &format!("/dev/mapper/{CRYPT}"));
    // The sample's two LVs, each up to its segments.
    let (head, lvs) = m.split_once("segment_count = 1\n").unwrap();
    let (_, swap) = lvs.split_once("\nswap_1 {").unwrap();
    let (swap, rest) = swap.split_once("segment_count = 2\n").unwrap();
    let (_, tail) = rest.split_once("\n}\n\n}\n# Generated").unwrap();
    format!(
        "{head}segment_count = 2\n\n{}{}}}\n\nswap {{{swap}segment_count = 1\n\n{}}}\n}}\n\n}}\n# Generated{tail}",
        segment(1, 0, 256, 0),
        segment(2, 256, 2303, 1280),
        segment(1, 0, 1024, 256),
    )
}

/// LMDE 7 as live-installer lays it out on nvme0n1, in small.
fn lmde7(kind: Kind) -> Tree {
    let t = Tree::new(&format!("scn-lmde7-{kind:?}"));
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "1a7de700-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PART, 4096, 36863, 0, "primary"),
                (LINUX, "1a7de700-0000-4000-8000-000000000002", 36864, 69631, 0, "primary"),
                (LINUX, "1a7de700-0000-4000-8000-000000000003", P3 as u64, 204_766, 0, "primary"),
            ],
        },
    );
    put(&mut img, 4096, &fat::sample::fat32(32768, 0x1a7d_e700, ""));
    put(&mut img, 36864, &ext4_with("", BOOT));
    // cryptsetup 2.7.5's luksFormat with no --type: LUKS2, no label, no
    // persistent flags.
    put(&mut img, P3, &luks::sample::luks2_plain(LUKS_UUID, ""));
    let metadata = metadata();
    let pv = lvm::sample::pv_with(512, 1 << 20, &metadata);
    let hex = LUKS_UUID.replace('-', "");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 4096, 32768, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 36864, 32768, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, P3 as u64, 204_767 - P3 as u64, &img)
        .file("/sys/block/nvme0n1/device/model", "SAMSUNG MZVLB256HBHQ-000L7\n")
        .file("/sys/block/nvme0n1/device/serial", "S4ELNX0N000000\n")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../nvme0n1p1")
        .disk("dm-0", "253:0", &pv, 512)
        .file("/sys/block/dm-0/size", super::PV_SECTORS)
        .file("/sys/block/dm-0/dm/name", format!("{CRYPT}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{hex}-{CRYPT}\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{CRYPT}"), "../dm-0")
        .disk("dm-1", "253:1", &ext4_with("", ROOT), 512)
        .file("/sys/block/dm-1/dm/name", "lvmlmde-root\n")
        .file("/sys/block/dm-1/dm/uuid", format!("LVM-{VG_UUID}r00t00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-1/slaves/dm-0", "")
        .file("/sys/block/dm-0/holders/dm-1", "")
        .symlink("/dev/mapper/lvmlmde-root", "../dm-1")
        .disk("dm-2", "253:2", &misc::sample::swap(1024, ""), 512)
        .file("/sys/block/dm-2/dm/name", "lvmlmde-swap\n")
        .file("/sys/block/dm-2/dm/uuid", format!("LVM-{VG_UUID}sw4p00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-2/slaves/dm-0", "")
        .file("/sys/block/dm-0/holders/dm-2", "")
        .symlink("/dev/mapper/lvmlmde-swap", "../dm-2");
    // write_crypttab's echo, appended to Debian's header.
    let opts = if kind == Kind::Bs1 {
        format!("luks,discard,tries=3,keyscript={KEYSCRIPT}")
    } else {
        "luks,discard,tries=3".to_string()
    };
    let crypttab = format!(
        "# <target name>\t<source device>\t\t<key file>\t<options>\n{CRYPT}   UUID={LUKS_UUID}   none   {opts}\n"
    );
    let linux = format!(
        "cryptdevice=UUID={LUKS_UUID}:{CRYPT} root=/dev/mapper/lvmlmde-root resume=/dev/mapper/lvmlmde-swap"
    );
    let cmdline = format!("root=/dev/mapper/lvmlmde-root ro {linux} quiet splash");
    // update-grub's menu, after LMDE's adjust-grub-title (GRUB_TITLE from
    // /etc/linuxmint/info, --class linuxmint).
    let cfg = format!(
        "### BEGIN /etc/grub.d/10_linux ###\ninsmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {BOOT}\nmenuentry 'LMDE 7 Gigi' --class linuxmint --class gnu-linux --class gnu --class os {{\n\tlinux\t/vmlinuz-{KV} {cmdline}\n\tinitrd\t/initrd.img-{KV}\n}}\n### END /etc/grub.d/10_linux ###\n"
    );
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0000"), efi_load_option("debian", 1, 4096, 32768, ESP_PART, OWN))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 0, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 0, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 253:1 / / rw,relatime shared:1 - ext4 /dev/mapper/lvmlmde-root rw\n27 26 259:2 / /boot rw,relatime shared:2 - ext4 /dev/nvme0n1p2 rw\n28 27 259:1 / /boot/efi rw,relatime shared:3 - vfat /dev/nvme0n1p1 rw,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/dm-2                               partition\t4096\t\t0\t\t-2\n")
        // write_fstab, word for word.
        .file("/etc/fstab", format!("#### Static Filesystem Table File\nproc\t/proc\tproc\tdefaults\t0\t0\n# /dev/mapper/lvmlmde-root\nUUID={ROOT} /  ext4 defaults 0 1\n# /dev/mapper/lvmlmde-swap\nUUID={SWAP} none   swap sw 0 0\n# /dev/nvme0n1p2\nUUID={BOOT} /boot  ext4 defaults 0 1\n# /dev/nvme0n1p1\nUUID={ESP_ID} /boot/efi  vfat defaults 0 1\n"))
        .file("/etc/crypttab", crypttab)
        .file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "13.0\n")
        .file("/etc/linuxmint/info", "RELEASE=7\nCODENAME=gigi\nEDITION=\"Cinnamon\"\nDESCRIPTION=\"LMDE 7 Gigi\"\nGRUB_TITLE=LMDE 7 Gigi\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initrd.img-{KV}"), "initramfs-tools")
        .file(&format!("/boot/config-{KV}"), "")
        .file(&format!("/boot/System.map-{KV}"), "")
        .file("/boot/grub/grub.cfg", &cfg)
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet\"\nGRUB_CMDLINE_LINUX=\"\"\n")
        .file("/etc/default/grub.d/50_lmde.cfg", "#! /bin/sh\nset -e\n\nGRUB_DISTRIBUTOR=\"Debian\"\n\nGRUB_DISABLE_OS_PROBER=false\n\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\n")
        .file("/etc/default/grub.d/60_mint-theme.cfg", "#! /bin/sh\nset -e\n\nGRUB_FONT=\"/boot/grub/fonts/UbuntuMono16.pf2\"\nGRUB_THEME=\"/boot/grub/themes/linuxmint/theme.txt\"\n")
        .file("/etc/default/grub.d/61_live-installer.cfg", format!("#! /bin/sh\nset -e\n\nGRUB_CMDLINE_LINUX=\"{linux}\"\n"))
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nKEYMAP=n\nCOMPRESS=zstd\nDEVICE=\nNFSROOT=auto\nRUNSIZE=10%\nFSTYPE=auto\n")
        .file("/etc/initramfs-tools/conf.d/cryptsetup", "# /etc/initramfs-tools/conf.d/cryptsetup\n\nCRYPTSETUP=yes\nexport CRYPTSETUP\n")
        .file("/etc/initramfs-tools/modules", "aes-i586\naes_x86_64\ndm-crypt\ndm-mod\nxts\n")
        .file("/etc/sysfs.d/local.conf", "power/disk = shutdown\n")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        // Debian's grub-install with shim-signed: no EFI/BOOT.
        .file("/boot/efi/EFI/debian/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/debian/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/debian/mmx64.efi", vec![3u8; 200])
        .file("/boot/efi/EFI/debian/fbx64.efi", vec![4u8; 100])
        .file("/boot/efi/EFI/debian/BOOTX64.CSV", "shimx64.efi,debian,,This is the boot entry for debian\n")
        .file("/boot/efi/EFI/debian/grub.cfg", format!("search.fs_uuid {BOOT} root \nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n"))
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "lmde7\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-{KV} {cmdline}\n"));
    if kind == Kind::Bs1 {
        t.file(KEYSCRIPT, "#!/bin/sh\n")
            .file("/etc/initramfs-tools/hooks/backshot1", "#!/bin/sh\n")
            .file("/etc/backshot1/luks-unlock", format!("{CRYPT} D\n"));
    }
    // The squashfs's dpkg status, with the pool's GRUB and shim that the
    // installer puts in place of grub-pc on a machine with an ESP.
    let pkgs = [
        ("shim-signed", "1.47+15.8-1"),
        ("grub-efi", "2.12-9"),
        ("grub-efi-amd64", "2.12-9"),
        ("grub-efi-amd64-bin", "2.12-9"),
        ("grub-efi-amd64-signed", "1+2.12+9"),
        ("grub-common", "2.12-9"),
        ("grub2-common", "2.12-9"),
        ("mokutil", "0.7.2-1"),
        (&format!("linux-image-{KV}") as &str, "6.12.48-1"),
        ("initramfs-tools", "0.148.3"),
        ("cryptsetup", "2:2.7.5-2"),
        ("cryptsetup-bin", "2:2.7.5-2"),
        ("cryptsetup-initramfs", "2:2.7.5-2"),
        ("lvm2", "2.03.31-2"),
        ("efibootmgr", "18-2"),
        ("os-prober", "1.83"),
        ("e2fsprogs", "1.47.2-3+b3"),
        ("dosfstools", "4.2-1.2"),
        ("btrfs-progs", "6.14-1"),
        ("xfsprogs", "6.13.0-2+b1"),
    ]
    .iter()
    .map(|(n, v)| format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"))
    .collect::<String>();
    t.file("/var/lib/dpkg/status", pkgs);
    t
}

/// A real Ubuntu on T's ESP too: its own shim and GRUB in EFI/ubuntu, the
/// fallback a copy of its shim (Ubuntu's grub-install writes it), and its
/// boot entry 0001; `BootOrder` and `BootCurrent` as given.
fn beside_ubuntu(t: &Tree, order: [u8; 2], current: u8) {
    t.file(&var("Boot0001"), efi_load_option("ubuntu", 1, 4096, 32768, ESP_PART, UBUNTUS))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, order[0], 0, order[1], 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, current, 0])
        .file("/boot/efi/EFI/ubuntu/shimx64.efi", vec![7u8; 300])
        .file("/boot/efi/EFI/ubuntu/grubx64.efi", vec![8u8; 400])
        .file("/boot/efi/EFI/ubuntu/grub.cfg", format!("search.fs_uuid {GONE} root \nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n"))
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![7u8; 300]);
}

fn dump(kind: Kind) -> Value {
    run(&lmde7(kind), true, FakeRunner::default())
}

/// The installer's layout dumped (scenarios' `DUMPS`).
pub(super) fn lmde7_dump() -> Value {
    dump(Kind::Stock)
}

/// `v`'s plan onto nvme1n1 with `extra` options, or why load refuses it.
fn plan_of(v: &Value, extra: &[&str]) -> Result<Built, String> {
    let l = Layout::from_json(v.clone())?;
    let args: Vec<String> = ["l.json"].iter().chain(extra).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    Ok(commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("nvme0n1".into(), "nvme1n1".into())],
            ..Mapping::default()
        },
    ))
}

fn text(b: &Built, st: Stage) -> String {
    b.stage(st).iter().map(Cmd::shell).collect()
}

/// Everything B says and does: every stage's commands, the notes and the
/// problems.
fn all(b: &Built) -> String {
    let stages: String = [Stage::Partition, Stage::Assemble, Stage::Format, Stage::Boot].iter().map(|st| text(b, *st)).collect();
    format!("{stages}\n{}\n{:?}", b.notes.join("\n"), b.problems)
}

/// V with os-release's ID and `VERSION_ID` as given.
fn as_os(v: &Value, id: &str, ver: &str) -> Value {
    let mut v = v.clone();
    set_at(&mut v, &["os", "id"], Value::Str(id.into()));
    set_at(&mut v, &["os", "version_id"], Value::Str(ver.into()));
    v
}

/// V's plan with EXTRA, checked to be, word for word, the one of the same
/// dump read as Debian 13's, with no problem.
fn plan_as_debian(v: &Value, extra: &[&str]) -> Built {
    let b = plan_of(v, extra).unwrap();
    let d = plan_of(&as_os(v, "debian", "13"), extra).unwrap();
    assert_eq!(all(&b), all(&d), "{extra:?}");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b
}

const INSTALL: &str = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram";

/// The installer's layout read back: supported by its own row (ID
/// linuxmint, `VERSION_ID` 7); LUKS2 as `lvmlmde` with
/// `luks,discard,tries=3` and key `none`, the VG `lvmlmde` on it with
/// `root` and `swap`, ext4 /boot, the ESP's EFI/debian, GRUB through shim
/// from `BootCurrent`, `GRUB_DISTRIBUTOR` from 50_lmde.cfg, and
/// initramfs-tools.
#[test]
fn lmde7_read_back() {
    let v = dump(Kind::Stock);
    assert_eq!(s(&v, &["os", "id"]), "linuxmint");
    assert_eq!(s(&v, &["os", "version_id"]), "7");
    assert_eq!(s(&v, &["os", "version_codename"]), "gigi");
    assert_eq!(s(&v, &["os", "pretty_name"]), "LMDE 7 (gigi)");
    assert_eq!(s(&v, &["os", "debian_version"]), "13.0");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["package"]), "grub-efi-amd64-signed");
    assert_eq!(s(&v, &["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"]), "Debian");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "initramfs-tools");
    assert_eq!(s(&v, &["boot", "kernels", "installed", "0", "version"]), KV);
    let d = v.at(&["storage", "disks", "0"]).unwrap();
    let got: Vec<(&str, &str)> = arr(d, &["partitions"]).iter().map(|p| (s(p, &["partlabel"]), s(p, &["content", "type"]))).collect();
    assert_eq!(got, [("primary", "vfat"), ("primary", "ext4"), ("primary", "crypto_LUKS")], "{}", d.compact());
    let ct = v.at(&["storage", "crypttab", "0"]).unwrap();
    assert_eq!(s(ct, &["name"]), CRYPT);
    assert_eq!(ct.at(&["key_file"]).and_then(Value::as_str), None, "{}", ct.compact());
    assert_eq!(s(ct, &["resolves_to"]), "nvme0n1p3");
    let opts: Vec<&str> = arr(ct, &["options"]).iter().filter_map(Value::as_str).collect();
    assert_eq!(opts, ["luks", "discard", "tries=3"]);
    let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
    assert_eq!(s(vg, &["name"]), "lvmlmde");
    assert_eq!(s(vg, &["physical_volumes", "0", "device"]), "dm-0");
    let lvs: Vec<&str> = arr(vg, &["logical_volumes"]).iter().map(|l| s(l, &["name"])).collect();
    assert_eq!(lvs, ["root", "swap"]);
    // 256 of the PV's 3839 extents free, root in two pieces round the swap.
    let sizes: Vec<Option<u64>> = arr(vg, &["logical_volumes"]).iter().map(|l| l.at(&["size_bytes"]).and_then(Value::as_u64).map(|n| n >> 22)).collect();
    assert_eq!(sizes, [Some(3839 - 1024 - 256), Some(1024)]);
    assert_eq!(arr(vg, &["logical_volumes", "0", "segments"]).len(), 2);
    let fstab = arr(&v, &["storage", "fstab"]);
    for (file, on) in [("/", "dm-1"), ("none", "dm-2"), ("/boot", "nvme0n1p2"), ("/boot/efi", "nvme0n1p1")] {
        let e = fstab.iter().find(|e| s(e, &["file"]) == file).unwrap();
        assert_eq!(s(e, &["resolves_to"]), on, "{file}");
    }
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let e: Vec<(&str, &str)> = arr(&v, &["boot", "efi", "entries"]).iter().map(|e| (s(e, &["description"]), s(e, &["file"]))).collect();
    assert_eq!(e, [("debian", OWN)]);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// The installer's layout planned: LUKS2 made again with its UUID and
/// opened under its own name, the VG restored on it; ext4 / and /boot, the
/// swap and the ESP; then update-initramfs, Debian's grub-install into
/// EFI/debian with no NVRAM write and nothing at the fallback path,
/// update-grub, and the "debian" entry made again.
#[test]
fn lmde7_plan() {
    let b = plan_of(&dump(Kind::Stock), &[]).unwrap();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = text(&b, Stage::Assemble);
    let lvm = |rest: &str| format!("--devicesfile '' --devices /dev/mapper/{CRYPT} {rest}\n");
    let run_dir = crate::load::RUN_DIR;
    let order = [
        format!(" --uuid={LUKS_UUID} /dev/nvme1n1p3\n"),
        format!("cryptsetup open /dev/nvme1n1p3 {CRYPT}\n"),
        format!("pvcreate {}", lvm(&format!("--uuid Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff --restorefile {run_dir}/lvm/lvmlmde.vg /dev/mapper/{CRYPT}"))),
        format!("vgcfgrestore {}", lvm(&format!("--file {run_dir}/lvm/lvmlmde.vg lvmlmde"))),
        format!("vgchange {}", lvm("--activate y lvmlmde")),
    ];
    let mut at = 0;
    for l in &order {
        at += asm[at..].find(l.as_str()).unwrap_or_else(|| panic!("{l} not after {at}: {asm}")) + l.len();
    }
    // The mapping has the group's name, so LVM takes it for an active LV:
    // vgcfgrestore is told to go on over it, and over nothing else
    // (load/vgname.rs).
    let hex = LUKS_UUID.replace('-', "");
    let c = b.stage(Stage::Assemble).iter().find(|c| c.shell().contains("vgcfgrestore --")).unwrap();
    assert_eq!(c.argv[..2], ["sh", "-c"]);
    assert_eq!(c.argv[3..8], ["sh", CRYPT, CRYPT, &format!("{CRYPT}/CRYPT-LUKS1-{hex}-"), &format!("{CRYPT}/CRYPT-LUKS2-{hex}-")]);
    assert_eq!(c.argv[8..10], ["--run", "vgcfgrestore"]);
    assert!(c.shell().contains("takes the LUKS mapping lvmlmde, opened above, for an active logical volume of lvmlmde"), "{}", c.shell());
    assert_eq!(asm.matches("--yes").count(), 2, "{asm}");
    assert!(asm.contains("cryptsetup luksFormat ") && asm.contains(" --type=luks2 "), "{asm}");
    assert!(!asm.contains("--persistent") && !asm.contains("--allow-discards"), "{asm}");
    let f = text(&b, Stage::Format);
    for l in ["/dev/mapper/lvmlmde-root\n", "/dev/mapper/lvmlmde-swap\n", "mkfs.fat ", "mkswap ", ROOT, BOOT, SWAP] {
        assert!(f.contains(l), "{l} not in {f}");
    }
    let bt = text(&b, Stage::Boot);
    let i = bt.find("update-initramfs -u -k all").expect(&bt);
    let g = bt.find(&format!("\n{INSTALL}\n")).expect(&bt);
    let cfg = bt.find("chroot /mnt/bko-target env LANG=C update-grub\n").expect(&bt);
    let nvram = bt
        .find(&format!("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label debian --loader '{OWN}'\n"))
        .expect(&bt);
    assert!(i < g && g < cfg && cfg < nvram, "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig") && !bt.contains("removable") && !bt.contains("EFI/ubuntu") && !bt.contains("dracut"),
        "{bt}"
    );
}

/// The partition table is made again as it was: every start and size to the
/// sector, p3's unaligned one too, and the name "primary" three times.  On
/// the scenario's small disk, and with the installer's own numbers on a
/// 40 GiB one.
#[test]
fn lmde7_partitions_to_the_sector() {
    assert_eq!((GEOM[2].0 % 2048, P3 % 2048, GEOM[2].0 % 8), (982, 982, 6));
    let small = dump(Kind::Stock);
    let int = |n: u64| Value::UInt(n);
    let mut real = small.clone();
    let Some(Value::Arr(disks)) = real.at(&["storage", "disks"]).cloned() else { panic!() };
    let mut d = disks[0].clone();
    set_at(&mut d, &["size_bytes"], int(DISK_SECTORS * 512));
    set_at(&mut d, &["partition_table", "last_usable_lba"], int(DISK_SECTORS - 34));
    set_at(&mut d, &["partition_table", "backup_lba"], int(DISK_SECTORS - 1));
    let mut parts = arr(&d, &["partitions"]).to_vec();
    for (p, (start, n)) in parts.iter_mut().zip(GEOM) {
        for (k, x) in [("start_lba", start), ("end_lba", start + n - 1), ("sectors", n), ("start_bytes", start * 512), ("size_bytes", n * 512)] {
            set_at(p, &[k], int(x));
        }
    }
    set_at(&mut d, &["partitions"], Value::Arr(parts));
    set_at(&mut real, &["storage", "disks"], Value::Arr(vec![d]));
    let p3 = P3 as u64;
    for (v, geom) in [(small, [(4096, 32768), (36864, 32768), (p3, 204_767 - p3)]), (real, GEOM)] {
        let part = text(&plan_as_debian(&v, &[]), Stage::Partition);
        for (i, (start, n)) in geom.iter().enumerate() {
            let line = format!("/dev/nvme1n1p{} : start={start}, size={n}, type=", i + 1);
            let at = part.find(&line).unwrap_or_else(|| panic!("{line}: {part}"));
            let line = part[at..].lines().next().unwrap();
            assert!(line.contains(", name=\"primary\""), "{line}");
        }
    }
}

/// LMDE 7 is planned exactly as Debian 13 is, whose tools these are: the
/// same dump read as Debian 13's plans the same, word for word, notes too;
/// also with --removable (Debian's --force-extra-removable), --no-nvram
/// and --reformat, and with no version of GRUB's package in the dump.  On
/// the installer's ESP that holds even for a load that takes LMDE for the
/// Ubuntu-based Mint; on one shared with a real Ubuntu, whose entry started
/// the source, only for one that knows it.
#[test]
fn lmde7_plans_as_debian13() {
    let shared = lmde7(Kind::Stock);
    beside_ubuntu(&shared, [1, 0], 1);
    for v in [dump(Kind::Stock), run(&shared, true, FakeRunner::default())] {
        for extra in [&[][..], &["--removable"], &["--no-nvram"], &["--reformat", "/=btrfs"]] {
            for v in [&v, &no_grub_version(&v)] {
                let bt = text(&plan_as_debian(v, extra), Stage::Boot);
                assert!(bt.contains("--bootloader-id=debian") && !bt.contains("--bootloader-id=ubuntu"), "{extra:?}: {bt}");
            }
        }
    }
}

/// V with no version of GRUB's package.
fn no_grub_version(v: &Value) -> Value {
    let j = v.compact().replace(r#""grub2-common":"#, r#""x-grub2-common":"#).replace(r#""grub-common":"#, r#""x-grub-common":"#);
    assert_ne!(j, v.compact());
    crate::json::parse(&j).unwrap()
}

/// After `BackShot1`'s bs1-adopt (family D): the keyscript on the crypttab
/// line is read as an option and changes nothing in the plan; with
/// `BackShot1`'s --key-file (its typed passphrase), LUKS is made and opened
/// with it and keeps that keyslot.  The keyscript, its hook and record come
/// back with /, and update-initramfs puts the keyscript in the image as
/// cryptroot's hook does on the source.
#[test]
fn lmde7_backshot1_keyscript() {
    let v = dump(Kind::Bs1);
    let opts: Vec<&str> = arr(&v, &["storage", "crypttab", "0", "options"]).iter().filter_map(Value::as_str).collect();
    assert_eq!(opts, ["luks", "discard", "tries=3", &format!("keyscript={KEYSCRIPT}")]);
    assert_eq!(v.at(&["storage", "crypttab", "0", "key_file"]).and_then(Value::as_str), None);
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let b = plan_as_debian(&v, &[]);
    let stock = plan_of(&dump(Kind::Stock), &[]).unwrap();
    for st in [Stage::Assemble, Stage::Boot] {
        assert_eq!(text(&b, st), text(&stock, st), "{st:?}");
    }
    let b = plan_as_debian(&v, &["--key-file", &format!("{CRYPT}=/root/disk-passphrase")]);
    let asm = text(&b, Stage::Assemble);
    assert!(
        asm.contains(" --key-file=/root/disk-passphrase /dev/nvme1n1p3\n")
            && asm.contains(&format!("cryptsetup open --key-file=/root/disk-passphrase /dev/nvme1n1p3 {CRYPT}\n")),
        "{asm}"
    );
    let bt = text(&b, Stage::Boot);
    assert!(!bt.contains("luksAddKey") && !bt.contains("luksRemoveKey") && !bt.contains(KEYSCRIPT), "{bt}");
}

/// A real Ubuntu's EFI/ubuntu beside EFI/debian, and the fallback Ubuntu's:
/// it is another system's, though the Ubuntu-based Mint's own is there.
/// GRUB goes to EFI/debian and nothing is written to Ubuntu's files or the
/// fallback, whichever entry started the source, with no entry at all, and
/// with no GRUB version in the dump; both entries are made again, in the
/// source's order.
#[test]
fn lmde7_beside_ubuntu() {
    const PASSED_OVER: &str = "GRUB is written to EFI/debian, this system's own directory: the boot entry that started the source names EFI/ubuntu, another system's, whose loader is left as restored";
    for (order, current) in [([0, 1], 0), ([1, 0], 0), ([1, 0], 1)] {
        let t = lmde7(Kind::Stock);
        beside_ubuntu(&t, order, current);
        let v = run(&t, true, FakeRunner::default());
        for v in [no_grub_version(&v), v] {
            let b = plan_as_debian(&v, &[]);
            let bt = text(&b, Stage::Boot);
            assert!(bt.contains(&format!("\n{INSTALL}\n")), "{bt}");
            assert!(!bt.lines().any(|l| !l.starts_with('#') && (l.contains("EFI/ubuntu") || l.contains("EFI/BOOT"))), "{bt}");
            let at = |l: &str| bt.find(&format!("--loader '{l}'\n")).expect(&bt);
            // Made in reverse: the first in BootOrder last.
            assert_eq!(at(UBUNTUS) < at(OWN), order == [0, 1], "{order:?} {current}: {bt}");
            let n = b.notes.join("\n");
            assert_eq!(n.contains(PASSED_OVER), current == 1, "{n}");
        }
        // No boot entry: EFI/debian by 50_lmde.cfg's GRUB_DISTRIBUTOR, and
        // without that file too, though the fallback is Ubuntu's.
        for distributor in ["Debian", "`( . /etc/os-release && echo ${NAME} )`"] {
            let mut v = v_without_entries(&t);
            set_at(&mut v, &["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"], Value::Str(distributor.into()));
            let b = plan_as_debian(&v, &[]);
            assert!(text(&b, Stage::Boot).contains(&format!("\n{INSTALL}\n")), "{distributor}");
            let n = b.notes.join("\n");
            assert!(n.contains("is a copy of EFI/ubuntu's loader, not renewed: GRUB is written to EFI/debian"), "{n}");
        }
    }
}

/// GRUB is written to EFI/debian also when Ubuntu's entry started the
/// source and 50_lmde.cfg is gone, so that nothing but `osrel::is_lmde`
/// names the directory; and a stale EFI/linuxmint, by the os-release ID,
/// never goes before it: with no boot entry, or with Ubuntu's alone.  A
/// boot entry that names EFI/linuxmint is followed.
#[test]
fn lmde7_own_directory_is_debians() {
    const SHELL: &str = "`( . /etc/os-release && echo ${NAME} )`";
    let written = |v: &Value| -> String {
        let bt = text(&plan_of(v, &[]).unwrap(), Stage::Boot);
        let id = bt.split("--bootloader-id=").nth(1).expect(&bt);
        id.split_whitespace().next().unwrap().to_string()
    };
    let without_50_lmde = |v: &Value| {
        let mut v = v.clone();
        set_at(&mut v, &["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"], Value::Str(SHELL.into()));
        v
    };
    for stale in [false, true] {
        let t = lmde7(Kind::Stock);
        beside_ubuntu(&t, [1, 0], 1);
        if stale {
            t.file("/boot/efi/EFI/linuxmint/shimx64.efi", vec![5u8; 300])
                .file("/boot/efi/EFI/linuxmint/grubx64.efi", vec![6u8; 400]);
        }
        let v = run(&t, true, FakeRunner::default());
        // Ubuntu's entry only: LMDE's own is gone from NVRAM.
        let mut ubuntus = v.clone();
        let entries: Vec<Value> = arr(&v, &["boot", "efi", "entries"]).iter().filter(|e| s(e, &["file"]) == UBUNTUS).cloned().collect();
        assert_eq!(entries.len(), 1);
        set_at(&mut ubuntus, &["boot", "efi", "entries"], Value::Arr(entries));
        for (what, v) in [("both", v), ("Ubuntu's", ubuntus), ("none", v_without_entries(&t))] {
            assert_eq!(written(&v), "debian", "entries: {what}, stale: {stale}");
            assert_eq!(written(&without_50_lmde(&v)), "debian", "no 50_lmde.cfg, entries: {what}, stale: {stale}");
        }
    }
    let t = lmde7(Kind::Stock);
    t.file(&var("Boot0000"), efi_load_option("mint", 1, 4096, 32768, ESP_PART, "\\EFI\\linuxmint\\shimx64.efi"))
        .file("/boot/efi/EFI/linuxmint/shimx64.efi", vec![5u8; 300])
        .file("/boot/efi/EFI/linuxmint/grubx64.efi", vec![6u8; 400]);
    assert_eq!(written(&run(&t, true, FakeRunner::default())), "linuxmint");
}

/// T's dump with no boot entry.
fn v_without_entries(t: &Tree) -> Value {
    let mut v = run(t, true, FakeRunner::default());
    set_at(&mut v, &["boot", "efi", "entries"], Value::Arr(vec![]));
    v
}

/// The Ubuntu-based Mints by the same ID keep Ubuntu's ways: the same
/// machine read as Mint 22 or 27 takes EFI/ubuntu for its own.
#[test]
fn lmde7_is_not_ubuntus_mint() {
    let t = lmde7(Kind::Stock);
    beside_ubuntu(&t, [1, 0], 1);
    let v = no_grub_version(&run(&t, true, FakeRunner::default()));
    for ver in ["22.3", "27"] {
        let b = plan_of(&as_os(&v, "linuxmint", ver), &[]).unwrap();
        let bt = text(&b, Stage::Boot);
        assert!(bt.contains("--bootloader-id=ubuntu ") && !bt.contains("--bootloader-id=debian "), "{ver}: {bt}");
    }
}

/// Refused: LMDE 6 (Debian 12 underneath) and an LMDE 8, at dump and at
/// load, and another system that is like it.
#[test]
fn lmde7_refusals() {
    let v = dump(Kind::Stock);
    for ver in ["6", "8"] {
        let o = crate::osrel::parse(&OS_RELEASE.replace("VERSION_ID=\"7\"", &format!("VERSION_ID=\"{ver}\"")));
        let e = crate::osrel::check_supported(Some(&o)).unwrap_err();
        assert!(e.contains(&format!("(ID=linuxmint, VERSION_ID={ver})")), "{e}");
        let e = plan_of(&as_os(&v, "linuxmint", ver), &[]).err().expect("refused");
        assert!(e.contains(&format!("the source system is linuxmint {ver}; bko-holt load supports only")), "{e}");
    }
    let o = crate::osrel::parse(&OS_RELEASE.replace("ID=linuxmint", "ID=lmde-remix"));
    assert!(crate::osrel::check_supported(Some(&o)).is_err());
}
