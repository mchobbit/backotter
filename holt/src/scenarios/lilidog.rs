//! Lilidog (docs/design/lilidog.md) and its other editions, Beardog and
//! Waydog: Debian's own installer's guided encrypted LVM on a UEFI machine,
//! in small: GPT on an NVMe disk with p1 (vfat, /boot/efi), p2 (ext4 /boot)
//! and p3 (LUKS2, opened as `nvme0n1p3_crypt`), on it the VG `debian-vg`
//! with the LVs `root` (ext4 /) and `swap_1`.
//!
//! Read from the 26.12.08 images: os-release (each edition's own), the
//! versions of the kernel, initramfs-tools, cryptsetup, GRUB, shim and LVM,
//! that the installer is Debian's (d-i with live-installer), and that
//! /etc/default/grub is grub2-common's own, whose `GRUB_DISTRIBUTOR` runs
//! the shell for os-release's NAME.
//!
//! Expected only, as no installed Lilidog has been looked at yet: the
//! partitions, their order and the names of the VG and LVs (d-i's, by its
//! default hostname "debian"); fstab and crypttab as d-i writes them, the
//! latter with or without `x-initrd.attach`; that shim is installed; and
//! that GRUB is in EFI/lilidog, NAME's first word in lower case, under a
//! boot entry of that name, with nothing in EFI/BOOT.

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
const KV: &str = "6.12.121+deb13-amd64";
const ESP_PART: &str = "111d0600-0000-4000-8000-000000000001";
const ROOT: &str = "111d0611-1415-4617-8819-1a1b1c1d1e1f";
const BOOT: &str = "111d0622-1415-4617-8819-1a1b1c1d1e1f";
const LUKS_UUID: &str = "111d0633-1b2a-4c3d-8e4f-5a6b7c8d9e0f";
const CRYPT: &str = "nvme0n1p3_crypt";
/// The VG UUID (`lvm::sample::METADATA`'s), as device-mapper writes it.
const VG_UUID: &str = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
/// The /boot of the other system of `beside`, on another disk.
const GONE: &str = "0b0e7000-0000-4000-8000-00000000dead";
/// The editions, by the ID each ships.
const EDITIONS: [&str; 3] = ["Lilidog", "Beardog", "waydog"];

fn var(n: &str) -> String {
    format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL)
}

fn shim(dir: &str) -> String {
    format!("\\EFI\\{dir}\\shimx64.efi")
}

/// The edition ID as d-i lays it out on nvme0n1, in small.
fn installed(id: &str) -> Tree {
    let t = Tree::new(&format!("scn-lilidog-{id}"));
    let dir = id.to_lowercase();
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "111d0600-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PART, 2048, 34815, 0, ""),
                (LINUX, "111d0600-0000-4000-8000-000000000002", 34816, 67583, 0, ""),
                (LINUX, "111d0600-0000-4000-8000-000000000003", 67584, 204_766, 0, ""),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, 0x111d_0600, ""));
    put(&mut img, 34816, &ext4_with("", BOOT));
    put(&mut img, 67584, &luks::sample::luks2_plain(LUKS_UUID, ""));
    // The sample's LVs have d-i's names already.
    let metadata = lvm::sample::METADATA
        .replacen("vg0 {", "debian-vg {", 1)
        .replace("/dev/vda5", &format!("/dev/mapper/{CRYPT}"));
    let hex = LUKS_UUID.replace('-', "");
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 32768, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 34816, 32768, &img)
        .partition("nvme0n1", "nvme0n1p3", "259:3", 3, 67584, 137_183, &img)
        .file("/sys/block/nvme0n1/device/serial", "S4ELNX0N000000\n")
        .disk("dm-0", "253:0", &lvm::sample::pv_with(512, 1 << 20, &metadata), 512)
        .file("/sys/block/dm-0/dm/name", format!("{CRYPT}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS2-{hex}-{CRYPT}\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p3", "")
        .file("/sys/block/nvme0n1/nvme0n1p3/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{CRYPT}"), "../dm-0")
        .disk("dm-1", "253:1", &ext4_with("", ROOT), 512)
        .file("/sys/block/dm-1/dm/name", "debian--vg-root\n")
        .file("/sys/block/dm-1/dm/uuid", format!("LVM-{VG_UUID}r00t00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-1/slaves/dm-0", "")
        .file("/sys/block/dm-0/holders/dm-1", "")
        .symlink("/dev/mapper/debian--vg-root", "../dm-1")
        .disk("dm-2", "253:2", &misc::sample::swap(1024, ""), 512)
        .file("/sys/block/dm-2/dm/name", "debian--vg-swap_1\n")
        .file("/sys/block/dm-2/dm/uuid", format!("LVM-{VG_UUID}sw4p00aaaabbbbccccddddeeeeffffff\n"))
        .file("/sys/block/dm-2/slaves/dm-0", "")
        .file("/sys/block/dm-0/holders/dm-2", "")
        .symlink("/dev/mapper/debian--vg-swap_1", "../dm-2");
    let cmdline = "root=/dev/mapper/debian--vg-root ro quiet";
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0000"), efi_load_option(&dir, 1, 2048, 32768, ESP_PART, &shim(&dir)))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 0, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 253:1 / / rw,relatime shared:1 - ext4 /dev/mapper/debian--vg-root rw,errors=remount-ro\n27 26 259:2 / /boot rw,relatime shared:2 - ext4 /dev/nvme0n1p2 rw\n28 27 259:1 / /boot/efi rw,relatime shared:3 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/dm-2                               partition\t4096\t\t0\t\t-2\n")
        .file("/etc/fstab", format!("/dev/mapper/debian--vg-root /               ext4    errors=remount-ro 0       1\n# /boot was on /dev/nvme0n1p2 during installation\nUUID={BOOT} /boot           ext4    defaults        0       2\n# /boot/efi was on /dev/nvme0n1p1 during installation\nUUID=111D-0600  /boot/efi       vfat    umask=0077      0       1\n/dev/mapper/debian--vg-swap_1 none            swap    sw              0       0\n"))
        .file("/etc/crypttab", format!("{CRYPT} UUID={LUKS_UUID} none luks,discard,x-initrd.attach\n"))
        .file("/usr/lib/os-release", crate::osrel::tests::lilidog_edition(id))
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initrd.img-{KV}"), "initramfs-tools")
        .file("/boot/grub/grub.cfg", format!("### BEGIN /etc/grub.d/10_linux ###\ninsmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {BOOT}\nmenuentry '{id} GNU/Linux' --class {dir} --class gnu-linux --class gnu --class os {{\n\tlinux\t/vmlinuz-{KV} {cmdline}\n\tinitrd\t/initrd.img-{KV}\n}}\n### END /etc/grub.d/10_linux ###\n"))
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet\"\nGRUB_CMDLINE_LINUX=\"\"\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nBUSYBOX=auto\nKEYMAP=n\nCOMPRESS=zstd\n")
        .file("/etc/initramfs-tools/conf.d/resume", "RESUME=/dev/mapper/debian--vg-swap_1\n")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "debian\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/vmlinuz-{KV} {cmdline}\n"));
    loaders(&t, &dir, BOOT, 0);
    let pkgs = [
        ("shim-signed", "1.51~1+deb13u1+16.1-2~deb13u1"),
        ("grub-efi-amd64", "2.12-9+deb13u4"),
        ("grub-efi-amd64-bin", "2.12-9+deb13u4"),
        ("grub-efi-amd64-signed", "1+2.12+9+deb13u4"),
        ("grub-common", "2.12-9+deb13u4"),
        ("grub2-common", "2.12-9+deb13u4"),
        (&format!("linux-image-{KV}") as &str, "6.12.121-1"),
        ("initramfs-tools", "0.148.4"),
        ("cryptsetup", "2:2.7.5-2"),
        ("cryptsetup-initramfs", "2:2.7.5-2"),
        ("lvm2", "2.03.31-2"),
        ("efibootmgr", "18-2"),
        ("os-prober", "1.83"),
    ]
    .iter()
    .map(|(n, v)| format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"))
    .collect::<String>();
    t.file("/var/lib/dpkg/status", pkgs);
    t
}

/// Shim and GRUB in EFI/DIR on T's ESP as Debian's grub-install puts them,
/// for the menu on the filesystem MENU; SEED makes the files' bytes
/// another system's.
fn loaders(t: &Tree, dir: &str, menu: &str, seed: u8) {
    t.file(&format!("/boot/efi/EFI/{dir}/shimx64.efi"), vec![seed + 1; 300])
        .file(&format!("/boot/efi/EFI/{dir}/grubx64.efi"), vec![seed + 2; 400])
        .file(&format!("/boot/efi/EFI/{dir}/mmx64.efi"), vec![seed + 3; 200])
        .file(&format!("/boot/efi/EFI/{dir}/fbx64.efi"), vec![seed + 4; 100])
        .file(&format!("/boot/efi/EFI/{dir}/BOOTX64.CSV"), format!("shimx64.efi,{dir},,This is the boot entry for {dir}\n"))
        .file(&format!("/boot/efi/EFI/{dir}/grub.cfg"), format!("search.fs_uuid {menu} root \nset prefix=($root)'/grub'\nconfigfile $prefix/grub.cfg\n"));
}

/// A real Debian or Ubuntu (OTHER) on T's ESP too, its /boot on a disk that
/// isn't there, and its boot entry 0001; `BootOrder` and `BootCurrent` as
/// given.
fn beside(t: &Tree, other: &str, order: [u8; 2], current: u8) {
    loaders(t, other, GONE, 10);
    t.file(&var("Boot0001"), efi_load_option(other, 1, 2048, 32768, ESP_PART, &shim(other)))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, order[0], 0, order[1], 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, current, 0]);
}

fn dump(id: &str) -> Value {
    run(&installed(id), true, FakeRunner::default())
}

/// The installer's layout dumped (scenarios' `DUMPS`).
pub(super) fn lilidog_dump() -> Value {
    dump("Lilidog")
}

/// `v`'s plan onto nvme1n1 with `extra` options.
fn plan_of(v: &Value, extra: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json"].iter().chain(extra).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    let map = Mapping { pairs: vec![("nvme0n1".into(), "nvme1n1".into())], ..Mapping::default() };
    commands::build(&l, &o, &map)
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

/// V with os-release's ID as given.
fn as_id(v: &Value, id: &str) -> Value {
    let mut v = v.clone();
    set_at(&mut v, &["os", "id"], Value::Str(id.into()));
    v
}

fn install(dir: &str) -> String {
    format!("\nchroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={dir} --no-nvram\n")
}

/// Each edition's layout read back: by its own ID, spelled as shipped;
/// LUKS2 as `nvme0n1p3_crypt` with key `none`, `debian-vg` on it with
/// `root` and `swap_1`, ext4 /boot, GRUB through shim in the edition's own
/// directory, and initramfs-tools.
#[test]
fn lilidog_read_back() {
    for id in EDITIONS {
        let v = dump(id);
        let dir = id.to_lowercase();
        assert_eq!((s(&v, &["os", "id"]), s(&v, &["os", "version_id"])), (id, "13"));
        assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
        let l = v.at(&["boot", "loader"]).unwrap();
        assert_eq!((s(l, &["name"]), s(l, &["package"])), ("grub", "grub-efi-amd64-signed"));
        assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
        assert!(s(&v, &["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"]).contains("${NAME}"));
        assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "initramfs-tools");
        assert_eq!(s(&v, &["boot", "kernels", "installed", "0", "version"]), KV);
        let parts: Vec<&str> = arr(&v, &["storage", "disks", "0", "partitions"]).iter().map(|p| s(p, &["content", "type"])).collect();
        assert_eq!(parts, ["vfat", "ext4", "crypto_LUKS"]);
        let ct = v.at(&["storage", "crypttab", "0"]).unwrap();
        assert_eq!((s(ct, &["name"]), s(ct, &["resolves_to"])), (CRYPT, "nvme0n1p3"));
        assert_eq!(ct.at(&["key_file"]).and_then(Value::as_str), None);
        let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
        assert_eq!((s(vg, &["name"]), s(vg, &["physical_volumes", "0", "device"])), ("debian-vg", "dm-0"));
        let lvs: Vec<&str> = arr(vg, &["logical_volumes"]).iter().map(|l| s(l, &["name"])).collect();
        assert_eq!(lvs, ["root", "swap_1"]);
        for (file, on) in [("/", "dm-1"), ("none", "dm-2"), ("/boot", "nvme0n1p2"), ("/boot/efi", "nvme0n1p1")] {
            let e = arr(&v, &["storage", "fstab"]).iter().find(|e| s(e, &["file"]) == file).unwrap();
            assert_eq!(s(e, &["resolves_to"]), on, "{file}");
        }
        let e: Vec<(&str, &str)> = arr(&v, &["boot", "efi", "entries"]).iter().map(|e| (s(e, &["description"]), s(e, &["file"]))).collect();
        assert_eq!(e, [(dir.as_str(), shim(&dir).as_str())]);
        assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    }
}

/// Each edition planned: LUKS2 made again with its UUID and opened under
/// its own name, the VG restored on it; then update-initramfs, Debian's
/// grub-install into the edition's own directory with nothing at the
/// fallback path, update-grub, and the boot entry made again.  Word for
/// word the plan of the same dump read as Debian 13's, as an older Lilidog
/// says it is; the ID's other spelling and a crypttab without
/// `x-initrd.attach` change nothing.
#[test]
fn lilidog_plans_as_debian13() {
    for id in EDITIONS {
        let v = dump(id);
        let dir = id.to_lowercase();
        let b = plan_of(&v, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm = text(&b, Stage::Assemble);
        let mut at = 0;
        for l in [
            format!(" --uuid={LUKS_UUID} /dev/nvme1n1p3\n"),
            format!("cryptsetup open /dev/nvme1n1p3 {CRYPT}\n"),
            "pvcreate ".to_string(),
            "vgcfgrestore ".to_string(),
            "--activate y debian-vg\n".to_string(),
        ] {
            at += asm[at..].find(&l).unwrap_or_else(|| panic!("{l} not after {at}: {asm}")) + l.len();
        }
        let f = text(&b, Stage::Format);
        for l in ["/dev/mapper/debian--vg-root\n", "/dev/mapper/debian--vg-swap_1\n", "mkfs.fat ", "mkswap ", ROOT, BOOT] {
            assert!(f.contains(l), "{l} not in {f}");
        }
        let bt = text(&b, Stage::Boot);
        let find = |l: &str| bt.find(l).unwrap_or_else(|| panic!("{l}: {bt}"));
        let steps = [
            find("update-initramfs -u -k all"),
            find(&install(&dir)),
            find("chroot /mnt/bko-target env LANG=C update-grub\n"),
            find(&format!("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label {dir} --loader '{}'\n", shim(&dir))),
        ];
        assert!(steps.is_sorted(), "{steps:?}: {bt}");
        assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
        assert!(!bt.contains("grub-mkconfig") && !bt.contains("removable") && !bt.contains("EFI/debian"), "{bt}");
        let plain = v.compact().replace(r#","x-initrd.attach""#, "").replace(",x-initrd.attach", "");
        assert_ne!(plain, v.compact());
        let plain = crate::json::parse(&plain).unwrap();
        for extra in [&[][..], &["--removable"], &["--no-nvram"], &["--reformat", "/=btrfs"]] {
            let want = all(&plan_of(&v, extra));
            for other in [as_id(&v, "debian"), as_id(&v, &dir), plain.clone()] {
                assert_eq!(all(&plan_of(&other, extra)), want, "{id} {extra:?}");
            }
        }
    }
}

/// A real Debian's or Ubuntu's directory beside the edition's own, on one
/// ESP: GRUB goes to the edition's own and nothing is written to the
/// other's, whichever entry started the source, and with no entry at all.
/// The entries are made again; before a Debian's, whose menu isn't in the
/// backup, the edition's own.
#[test]
fn lilidog_beside_debian_or_ubuntu() {
    for (id, other) in EDITIONS.iter().flat_map(|i| [(*i, "debian"), (*i, "ubuntu")]) {
        let dir = id.to_lowercase();
        for (order, current) in [([0, 1], 0), ([1, 0], 0), ([1, 0], 1)] {
            let what = format!("{id} {other} {order:?} {current}");
            let t = installed(id);
            beside(&t, other, order, current);
            let v = run(&t, true, FakeRunner::default());
            let b = plan_of(&v, &[]);
            assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
            let bt = text(&b, Stage::Boot);
            assert!(bt.contains(&install(&dir)), "{what}: {bt}");
            assert_eq!(bt.matches("grub-install").count(), 1, "{what}: {bt}");
            let writes = |l: &str| !l.starts_with('#') && (l.contains(&format!("EFI/{other}")) || l.contains("EFI/BOOT"));
            assert!(!bt.lines().any(writes), "{what}: {bt}");
            // Made in reverse: the first in BootOrder last.
            let at = |d: &str| bt.find(&format!("--loader '{}'\n", shim(d))).unwrap_or_else(|| panic!("{what}, {d}: {bt}"));
            if other == "debian" || order == [0, 1] {
                assert!(at(other) < at(&dir), "{what}: {bt}");
            }
            let mut v = v;
            set_at(&mut v, &["boot", "efi", "entries"], Value::Arr(vec![]));
            let bt = text(&plan_of(&v, &[]), Stage::Boot);
            assert!(bt.contains(&install(&dir)) && !bt.lines().any(writes), "{what}: {bt}");
        }
    }
}
