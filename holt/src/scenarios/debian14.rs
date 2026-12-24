//! Debian 14 forky (docs/design/debian14.md): the installer's layout in
//! small, as debian14-bootstrap.sh replays d-i's manual partitioning
//! (section "The installer's layout"): GPT on an `NVMe` disk with p1 the ESP
//! (FAT32, /boot/efi, `umask=0077`), p2 a plain ext4 /boot, p3 LUKS2
//! `nvme0n1p3_crypt` holding the XFS root, p4 LUKS2 `nvme0n1p4_crypt`
//! holding a btrfs /home, and a swap partition.  The ZFS data pool's LUKS2
//! volume (p5 there) is left out, and the swap is p5 here.  fstab by UUID
//! with d-i's comments; crypttab the root's line with key `none`, /home's
//! with its key file in /etc/cryptsetup-keys.d (the bootstrap's second key
//! slot).  initramfs-tools (cryptroot, `RESUME=UUID=` in conf.d/resume),
//! Debian's shim and signed GRUB in EFI/debian, the NVRAM entry `debian`
//! to shimx64.efi, no EFI/BOOT, Secure Boot off.  Its os-release is
//! testing's: no `VERSION_ID`, `VERSION_CODENAME=forky` (sid's too in
//! forky's cycle, so sid is read as Debian 14 alike).  Package versions
//! are shaped like forky's, not recorded.  `BackShot1`'s bs1-adopt (family
//! D) appends its keyscript to the root's crypttab line.

use super::{LINUX, MIB, arr, efi_load_option, plan_text, put, run, s, set_at};
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, ext, fat, luks, misc, xfs};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// A kernel shaped like forky's.
const KV: &str = "6.19.11+deb14-amd64";
const ESP_PART: &str = "d14e0000-0000-4000-8000-000000000001";
/// The ESP's vfat volume ID; /boot's ext4, the root's XFS, /home's btrfs
/// and the swap's UUIDs (their samples').
const ESP_ID: &str = "1234-ABCD";
const BOOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
const ROOT: &str = "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";
const HOME: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
const SWAP: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
const LUKS_ROOT: &str = "d14e0003-1b2a-4c3d-8e4f-5a6b7c8d9e0f";
const LUKS_HOME: &str = "d14e0004-1b2a-4c3d-8e4f-5a6b7c8d9e0f";
/// partman-crypto's mapping names.
const CRYPT_ROOT: &str = "nvme0n1p3_crypt";
const CRYPT_HOME: &str = "nvme0n1p4_crypt";
/// /home's key file, the bootstrap's (on the encrypted root).
const HOME_KEY: &str = "/etc/cryptsetup-keys.d/nvme0n1p4_crypt.key";
/// `BackShot1`'s family D keyscript (testvm/realworld/backshot1/bs1-luks).
const KEYSCRIPT: &str = "/usr/local/lib/backshot1/unlock-key";

/// What crypttab holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// The installer's (and the bootstrap's key file for /home).
    Stock,
    /// After bs1-adopt (family D): the keyscript on the root's line, its
    /// initramfs-tools hook, its record and the keyscript itself.
    Bs1,
}

/// Debian 14 forky as the bootstrap lays it out on nvme0n1, in small.
fn forky(kind: Kind) -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new(&format!("scn-debian14-{kind:?}"));
    let mut img = vec![0u8; 130 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "d14e0000-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PART, 2048, 73727, 0, ""),
                (LINUX, "d14e0000-0000-4000-8000-000000000002", 73728, 90111, 0, ""),
                (LINUX, "d14e0000-0000-4000-8000-000000000003", 90112, 172_031, 0, ""),
                (LINUX, "d14e0000-0000-4000-8000-000000000004", 172_032, 253_951, 0, ""),
                (LINUX, "d14e0000-0000-4000-8000-000000000005", 253_952, 262_143, 0, ""),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abcd, ""));
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x8 | 0x10 | 0x20 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x2 | 0x400, ""),
    );
    // cryptsetup's LUKS2 defaults, as partman-crypto leaves them.
    put(&mut img, 90112, &luks::sample::luks2_plain(LUKS_ROOT, ""));
    put(&mut img, 172_032, &luks::sample::luks2_plain(LUKS_HOME, ""));
    put(&mut img, 253_952, &misc::sample::swap(1024, ""));
    let hex = |u: &str| u.replace('-', "");
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 71680, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 73728, 16384, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 90112, 81920, &img)
        .partition("nvme0n1", "nvme0n1p4", "259:4", 4, 172_032, 81920, &img)
        .partition("nvme0n1", "nvme0n1p5", "259:5", 5, 253_952, 8192, &img)
        .file("/sys/block/nvme0n1/device/model", "Samsung SSD 990 PRO 1TB\n")
        .file("/sys/block/nvme0n1/device/serial", "BKODEB14TEST\n")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../nvme0n1p1")
        .disk("dm-0", "253:0", &xfs::sample::image(""), 512)
        .file("/sys/block/dm-0/dm/name", format!("{CRYPT_ROOT}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{}-{CRYPT_ROOT}\n", hex(LUKS_ROOT)))
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{CRYPT_ROOT}"), "../dm-0")
        .disk("dm-1", "253:1", &btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200), 512)
        .file("/sys/block/dm-1/dm/name", format!("{CRYPT_HOME}\n"))
        .file("/sys/block/dm-1/dm/uuid", format!("CRYPT-LUKS2-{}-{CRYPT_HOME}\n", hex(LUKS_HOME)))
        .file("/sys/block/dm-1/slaves/nvme0n1p4", "")
        .file("/sys/block/nvme0n1/nvme0n1p4/holders/dm-1", "")
        .symlink(&format!("/dev/mapper/{CRYPT_HOME}"), "../dm-1");
    let root_line = if kind == Kind::Bs1 {
        format!("{CRYPT_ROOT} UUID={LUKS_ROOT} none luks,discard,keyscript={KEYSCRIPT}\n")
    } else {
        format!("{CRYPT_ROOT} UUID={LUKS_ROOT} none luks,discard\n")
    };
    let crypttab = format!("{root_line}{CRYPT_HOME} UUID={LUKS_HOME} {HOME_KEY} luks,discard\n");
    let (shim, grub, mm, fb) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200], vec![4u8; 100]);
    let cfg = format!(
        "insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {BOOT}\nmenuentry 'Debian GNU/Linux' {{\n\tlinux\t/vmlinuz-{KV} root=/dev/mapper/{CRYPT_ROOT} ro quiet\n\tinitrd\t/initrd.img-{KV}\n}}\n"
    );
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("debian", 1, 2048, 71680, ESP_PART, "\\EFI\\debian\\shimx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", format!("26 1 253:0 / / rw,relatime shared:1 - xfs /dev/mapper/{CRYPT_ROOT} rw,attr2,inode64,logbufs=8,logbsize=32k,noquota\n27 26 259:2 / /boot rw,relatime shared:2 - ext4 /dev/nvme0n1p2 rw\n28 27 259:1 / /boot/efi rw,relatime shared:3 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077\n29 26 0:30 / /home rw,relatime shared:4 - btrfs /dev/mapper/{CRYPT_HOME} rw,space_cache=v2,subvolid=5,subvol=/\n"))
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/nvme0n1p5                          partition\t4096\t\t0\t\t-2\n")
        // d-i's fstab: by UUID, with its "was on" comments.
        .file("/etc/fstab", format!("# /etc/fstab: static file system information.\n#\n# <file system> <mount point>   <type>  <options>       <dump>  <pass>\n# / was on /dev/mapper/{CRYPT_ROOT} during installation\nUUID={ROOT} /               xfs     defaults        0       0\n# /boot was on /dev/nvme0n1p2 during installation\nUUID={BOOT} /boot           ext4    defaults        0       2\n# /boot/efi was on /dev/nvme0n1p1 during installation\nUUID={ESP_ID}  /boot/efi       vfat    umask=0077      0       1\n# /home was on /dev/mapper/{CRYPT_HOME} during installation\nUUID={HOME} /home           btrfs   defaults        0       0\n# swap was on /dev/nvme0n1p5 during installation\nUUID={SWAP} none            swap    sw              0       0\n"))
        .file("/etc/crypttab", crypttab)
        .file(HOME_KEY, vec![7u8; 512])
        .file("/usr/lib/os-release", crate::osrel::tests::FORKY)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "forky/sid\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initrd.img-{KV}"), "initramfs-tools")
        .file(&format!("/boot/config-{KV}"), "")
        .file(&format!("/boot/System.map-{KV}"), "")
        .file("/boot/grub/grub.cfg", &cfg)
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet\"\nGRUB_CMDLINE_LINUX=\"\"\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nCOMPRESS=zstd\nDEVICE=\nNFSROOT=auto\nRUNSIZE=10%\nFSTYPE=auto\n")
        .file("/etc/initramfs-tools/conf.d/resume", format!("RESUME=UUID={SWAP}\n"))
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        // Debian's grub-install with shim-signed: shim, the signed GRUB,
        // MokManager, the fallback and its CSV, the stub; no EFI/BOOT.
        .file("/boot/efi/EFI/debian/shimx64.efi", &shim)
        .file("/boot/efi/EFI/debian/grubx64.efi", &grub)
        .file("/boot/efi/EFI/debian/mmx64.efi", &mm)
        .file("/boot/efi/EFI/debian/fbx64.efi", &fb)
        .file("/boot/efi/EFI/debian/BOOTX64.CSV", "shimx64.efi,debian,,This is the boot entry for debian\n")
        .file("/boot/efi/EFI/debian/grub.cfg", format!("search.fs_uuid {BOOT} root \nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n"))
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "deb14test\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-{KV} root=/dev/mapper/{CRYPT_ROOT} ro quiet\n"));
    if kind == Kind::Bs1 {
        t.file(KEYSCRIPT, "#!/bin/sh\n")
            .file("/etc/initramfs-tools/hooks/backshot1", "#!/bin/sh\n")
            .file("/etc/backshot1/luks-unlock", format!("{CRYPT_ROOT} D\n"));
    }
    let pkgs = [
        ("shim-signed", "1.47+16.1-1"),
        ("grub-efi-amd64-signed", "1+2.14+2"),
        ("grub-efi-amd64", "2.14-2"),
        ("grub-efi-amd64-bin", "2.14-2"),
        ("grub-common", "2.14-2"),
        ("grub2-common", "2.14-2"),
        (&format!("linux-image-{KV}") as &str, "6.19.11-1"),
        ("initramfs-tools", "0.150"),
        ("cryptsetup", "2:2.8.4-1"),
        ("cryptsetup-initramfs", "2:2.8.4-1"),
        ("xfsprogs", "6.19.0-1"),
        ("btrfs-progs", "6.19-1"),
        ("efibootmgr", "18-2"),
        ("e2fsprogs", "1.47.3-1"),
        ("dosfstools", "4.2-1.2"),
    ]
    .iter()
    .map(|(n, v)| format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"))
    .collect::<String>();
    t.file("/var/lib/dpkg/status", pkgs);
    t
}

/// What the btrfs tools answer for /home (its top level, no subvolumes).
fn runner() -> FakeRunner {
    FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /home", "")
        .with("btrfs subvolume get-default /home", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /home", "")
        .with("btrfs property get -t s /home", "ro=false\n")
        .with("btrfs property get -t i /home", "")
}

fn dump(kind: Kind) -> Value {
    run(&forky(kind), true, runner())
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

const INSTALL: &str = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram";

/// The installer's layout read back: supported by its codename (no
/// `VERSION_ID`); both LUKS2 volumes in crypttab, the root's key `none`
/// and /home's its key file; XFS /, btrfs /home, ext4 /boot, the ESP's
/// EFI/debian, GRUB through shim from `BootCurrent`.
#[test]
fn debian14_read_back() {
    let v = dump(Kind::Stock);
    assert_eq!(s(&v, &["os", "id"]), "debian");
    assert_eq!(v.at(&["os", "version_id"]).and_then(Value::as_str), None);
    assert_eq!(s(&v, &["os", "version_codename"]), "forky");
    assert_eq!(s(&v, &["os", "debian_version"]), "forky/sid");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["package"]), "grub-efi-amd64-signed");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "initramfs-tools");
    let ct = arr(&v, &["storage", "crypttab"]);
    assert_eq!(ct.len(), 2, "{ct:?}");
    assert_eq!(s(&ct[0], &["name"]), CRYPT_ROOT);
    assert_eq!(s(&ct[0], &["resolves_to"]), "nvme0n1p3");
    assert_eq!(ct[0].at(&["key_file"]).and_then(Value::as_str), None, "{}", ct[0].compact());
    assert_eq!(s(&ct[1], &["name"]), CRYPT_HOME);
    assert_eq!(s(&ct[1], &["resolves_to"]), "nvme0n1p4");
    assert_eq!(s(&ct[1], &["key_file"]), HOME_KEY);
    let fstab = arr(&v, &["storage", "fstab"]);
    let at = |f: &str| fstab.iter().find(|e| s(e, &["file"]) == f).unwrap();
    assert_eq!(s(at("/"), &["resolves_to"]), "dm-0");
    assert_eq!(s(at("/"), &["type"]), "xfs");
    assert_eq!(s(at("/home"), &["resolves_to"]), "dm-1");
    assert_eq!(s(at("/home"), &["type"]), "btrfs");
    assert_eq!(s(at("/boot"), &["resolves_to"]), "nvme0n1p2");
    assert_eq!(s(at("/boot/efi"), &["resolves_to"]), "nvme0n1p1");
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    let files: Vec<&str> = arr(esp, &["contents", "files"]).iter().map(|f| s(f, &["path"])).collect();
    for f in ["EFI/debian/shimx64.efi", "EFI/debian/grubx64.efi", "EFI/debian/grub.cfg"] {
        assert!(files.contains(&f), "{f} not in {files:?}");
    }
    assert!(!files.iter().any(|f| f.starts_with("EFI/BOOT/")), "{files:?}");
    let e: Vec<(&str, &str)> = arr(&v, &["boot", "efi", "entries"]).iter().map(|e| (s(e, &["description"]), s(e, &["file"]))).collect();
    assert_eq!(e, [("debian", "\\EFI\\debian\\shimx64.efi")]);
    assert_eq!(s(&v, &["boot", "efi", "boot_current"]), "0001");
}

/// The installer's layout planned, as Debian 13's would be: both LUKS2
/// volumes made again with their UUIDs and opened under their own names,
/// /home's with a temporary key that the boot stage swaps for the
/// restored key file's keyslot; then update-initramfs, Debian's
/// grub-install into EFI/debian with no NVRAM write, update-grub (not
/// grub-mkconfig), and the boot entry `debian` to shimx64.efi.
#[test]
fn debian14_plan() {
    let v = dump(Kind::Stock);
    let b = plan_of(&v, &[]).unwrap();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = text(&b, Stage::Assemble);
    for l in [
        format!(" --uuid={LUKS_ROOT} "),
        format!(" --uuid={LUKS_HOME} "),
        format!(" /dev/nvme1n1p3 {CRYPT_ROOT}\n"),
        format!(" /dev/nvme1n1p4 {CRYPT_HOME}\n"),
    ] {
        assert!(asm.contains(&l), "{l} not in {asm}");
    }
    let f = text(&b, Stage::Format);
    assert!(f.contains("mkfs.xfs ") && f.contains("mkfs.btrfs ") && f.contains("mkfs.fat "), "{f}");
    let bt = text(&b, Stage::Boot);
    let key = bt.find(&format!("key-path /mnt/bko-target {HOME_KEY})")).expect(&bt);
    let i = bt.find("update-initramfs -u -k all").expect(&bt);
    let g = bt.find(&format!("\n{INSTALL}\n")).expect(&bt);
    let cfg = bt.find("chroot /mnt/bko-target env LANG=C update-grub\n").expect(&bt);
    let nvram = bt
        .find("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label debian --loader '\\EFI\\debian\\shimx64.efi'\n")
        .expect(&bt);
    assert!(key < i && i < g && g < cfg && cfg < nvram, "{bt}");
    assert!(bt.contains("luksAddKey"), "{bt}");
    assert_eq!(bt.matches("grub-install --target").count(), 1, "{bt}");
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig") && !bt.contains("--removable") && !bt.contains("dracut"),
        "{bt}"
    );
}

/// Debian 14 is planned exactly as Debian 13 is: the same dump read as
/// trixie (`VERSION_ID` 13) and as a released forky (`VERSION_ID` 14) plans
/// word for word what testing's forky does (sid in forky's cycle dumps the
/// same os-release and plans the same).  With no codename, or a later
/// testing's (duke), load refuses it.
#[test]
fn debian14_plans_as_debian13() {
    let v = dump(Kind::Stock);
    let forky = plan_text(&plan_of(&v, &[]).unwrap());
    for (ver, code) in [("13", "trixie"), ("14", "forky")] {
        let mut o = v.clone();
        set_at(&mut o, &["os", "version_id"], Value::Str(ver.into()));
        set_at(&mut o, &["os", "version_codename"], Value::Str(code.into()));
        let b = plan_of(&o, &[]).unwrap();
        assert!(b.problems.is_empty(), "{ver}: {:?}", b.problems);
        assert_eq!(plan_text(&b), forky, "{ver}");
    }
    for code in [Value::Null, Value::Str("duke".into())] {
        let mut o = v.clone();
        set_at(&mut o, &["os", "version_codename"], code);
        let e = plan_of(&o, &[]).map(|_| ()).unwrap_err();
        assert!(e.contains("Debian 14"), "{e}");
    }
}

/// After `BackShot1`'s bs1-adopt (family D): the keyscript on the root's
/// crypttab line is read as an option and changes nothing in the plan;
/// /home's own key file is left as it was.
#[test]
fn debian14_backshot1_keyscript() {
    let v = dump(Kind::Bs1);
    let opts: Vec<&str> = arr(&v, &["storage", "crypttab", "0", "options"]).iter().filter_map(Value::as_str).collect();
    assert_eq!(opts, ["luks", "discard", &format!("keyscript={KEYSCRIPT}")]);
    assert_eq!(s(&v, &["storage", "crypttab", "1", "key_file"]), HOME_KEY);
    let b = plan_of(&v, &[]).unwrap();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let stock = plan_of(&dump(Kind::Stock), &[]).unwrap();
    for st in [Stage::Assemble, Stage::Boot] {
        assert_eq!(text(&b, st), text(&stock, st), "{st:?}");
    }
}
