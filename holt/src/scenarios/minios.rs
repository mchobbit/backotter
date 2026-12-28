//! `MiniOS` 6.0.5's native install (docs/design/minios-native.md), in small,
//! as its installer (minios-installer 3.11.0) lays it out: Debian 13's
//! os-release verbatim and /etc/minios-release beside it, dracut-core with
//! minios-native-dracut and neither `dracut` nor initramfs-tools.
//!
//! - V1, UEFI with an ESP of its own: shim and GRUB in EFI/boot, no boot
//!   entry, grub-common and efibootmgr of Debian's packages.
//! - V2, the same made offline: no GRUB package, a grub.cfg of one entry.
//! - V3, UEFI beside Windows: shim and GRUB in EFI/minios, with an entry.
//! - V4, BIOS on an MBR disk of its own: grub-pc, as any Debian.
//!
//! - V7, V4 on a disk partitioned by hand: GRUB's tools without grub-pc.
//!
//! And what dump refuses: a session from the modules, EXTLINUX (V5), another
//! system's GRUB (V6), another version.

use super::{LINUX, MIB, arr, efi_load_option, mbr_entry, plan_text, put, run, s};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::{Built, Cmd};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

const KV: &str = "6.12.121+deb13-amd64";
const ESP_PARTUUID: &str = "3a1f0c52-7b1e-4e0f-9f43-2d1c5b7a9e01";
const ROOT_PARTUUID: &str = "8d5e2b90-44c7-4d0b-8a26-71f0e3c6d502";
const ROOT: &str = "5b0f9c1e-2d7a-4c38-9e64-0a1b2c3d4e5f";
/// A file system that isn't in the dump.
const GONE: &str = "11112222-3333-4444-5555-666677778888";
/// The ESP of another disk (`second_esp`).
const SECOND_PARTUUID: &str = "e2d4c6b8-0a1c-4e3f-8b5d-7f9e1c3a5b60";
/// The ESP's and the root's start and size in sectors; on BIOS the root is
/// the only partition, at the same place.
const GEOM: [(u64, u64); 2] = [(2048, 71680), (73728, 65536)];
const DISK_SECTORS: u64 = 73728 + 65536 + 2048;
/// /usr/lib/os-release, which /etc/os-release links to.
const OS_RELEASE: &str = "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=trixie\nDEBIAN_VERSION_FULL=13.8\nID=debian\nHOME_URL=\"https://www.debian.org/\"\nSUPPORT_URL=\"https://www.debian.org/support\"\nBUG_REPORT_URL=\"https://bugs.debian.org/\"\n";
const MINIOS_RELEASE: &str = "NAME=\"MiniOS Linux\"\nVERSION=\"6.0.5\"\nEDITION=\"standard\"\n";
const ENTRY_FILE: &str = "\\EFI\\minios\\bootx64.efi";

const MKCONFIG: &str = "chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n";
const DRACUT: &str = "dracut --force --kver ";
const KEPT_LOADER: &str = "MiniOS: the ESP's shim and GRUB are the restored ones";
const KEPT_CFG: &str = "MiniOS: grub.cfg is the restored one";

/// The installer's variants, by the specification's numbers.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Install {
    V1,
    V2,
    V3,
    V4,
}
use Install::{V1, V2, V3, V4};

/// The small grub.cfg the installer writes on the ESP.
fn small_cfg(uuid: &str) -> String {
    format!(
        "search --no-floppy --fs-uuid --set=root {uuid}\nset prefix=($root)/boot/grub\nconfigfile $prefix/grub.cfg\n"
    )
}

fn efivar(n: &str) -> String {
    format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL)
}

/// A boot entry for FILE on the ESP.
fn boot_entry(label: &str, file: &str) -> Vec<u8> {
    efi_load_option(label, 1, GEOM[0].0, GEOM[0].1, ESP_PARTUUID, file)
}

fn packages(t: &Tree, own: &[&str]) {
    let status: String = [
        "dosfstools",
        "dracut-core",
        "e2fsprogs",
        "linux-image-amd64",
        "minios-native-dracut",
        "systemd",
    ]
    .iter()
    .chain(own)
    .map(|n| {
        format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.0\n\n")
    })
    .collect();
    t.file("/var/lib/dpkg/status", status);
}

/// The disk: V4's an MBR one with GRUB in it, the others' GPT.
fn image(i: Install) -> Vec<u8> {
    let mut img = vec![0u8; DISK_SECTORS as usize * 512];
    if i == V4 {
        img[..512].copy_from_slice(&grub::grub2_boot_img(1));
        img[440..444].copy_from_slice(&0x6d69_6e69_u32.to_le_bytes());
        put(&mut img, 1, &grub::grub2_diskboot_img());
        let (start, n) = GEOM[1];
        mbr_entry(&mut img[..512], 0, 0x80, 0x83, start as u32, n as u32);
    } else {
        let part = |ty, uuid, (start, n): (u64, u64)| (ty, uuid, start, start + n - 1, 0, "");
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "c4e1a7d0-90b3-4f6e-8a55-1b2c3d4e5f60",
                parts: vec![
                    part(ESP, ESP_PARTUUID, GEOM[0]),
                    part(LINUX, ROOT_PARTUUID, GEOM[1]),
                ],
            },
        );
        let esp = fat::sample::fat32(GEOM[0].1 as u32, 0x4d31_6e05, "");
        put(&mut img, GEOM[0].0 as usize, &esp);
    }
    let mut root = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20,
        0x2 | 0x4 | 0x40 | 0x80 | 0x200,
        0x1 | 0x2 | 0x8 | 0x20 | 0x40 | 0x400,
        "",
    );
    let hex = ROOT.replace('-', "");
    for (i, b) in root[1024 + 104..1024 + 120].iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
    put(&mut img, GEOM[1].0 as usize, &root);
    img
}

/// The machine the installer leaves, running.
fn minios(i: Install) -> Tree {
    let t = Tree::new(&format!("scn-minios-{i:?}"));
    let img = image(i);
    assert_eq!(img.len(), 69 * MIB);
    t.disk("sda", "8:0", &img, 512);
    let root = if i == V4 { 1 } else { 2 };
    if i != V4 {
        t.partition("sda", "sda1", "8:1", 1, GEOM[0].0, GEOM[0].1, &img);
    }
    t.partition(
        "sda",
        &format!("sda{root}"),
        &format!("8:{root}"),
        root,
        GEOM[1].0,
        GEOM[1].1,
        &img,
    );
    let mut mounts = format!("26 1 8:{root} / / rw,noatime shared:1 - ext4 /dev/sda{root} rw\n");
    let mut fstab = format!("UUID={ROOT} / ext4 defaults,noatime 0 1\n");
    let mut cfg = format!(
        "set default=0\nset timeout=3\n\nmenuentry \"MiniOS\" {{\n    linux /boot/vmlinuz-{KV} root=UUID={ROOT} rw quiet\n    initrd /boot/initrd.img-{KV}\n}}\n"
    );
    if i != V4 {
        mounts += "27 26 8:1 / /boot/efi rw,relatime shared:2 - vfat /dev/sda1 rw,fmask=0077,dmask=0077\n";
        fstab += "UUID=4D31-6E05 /boot/efi vfat umask=0077 0 2\n";
    }
    if i != V2 {
        cfg = format!("insmod ext2\nsearch --no-floppy --fs-uuid --set=root {ROOT}\n{cfg}");
        t.file(
            "/etc/default/grub.d/minios-native.cfg",
            "GRUB_CMDLINE_LINUX=\"rw\"\n",
        );
    }
    t.file("/proc/self/mountinfo", mounts)
        .file("/etc/fstab", fstab)
        .file("/boot/grub/grub.cfg", cfg)
        .file(
            "/proc/cmdline",
            format!("BOOT_IMAGE=/boot/vmlinuz-{KV} root=UUID={ROOT} rw quiet\n"),
        )
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "minios\n")
        .file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "13.8\n")
        .file("/etc/minios-release", MINIOS_RELEASE)
        .file("/var/lib/minios-native-dracut/enabled", "")
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initrd.img-{KV}"), "i")
        .symlink("/vmlinuz", &format!("boot/vmlinuz-{KV}"))
        .symlink("/initrd.img", &format!("boot/initrd.img-{KV}"))
        .symlink("/lib", "usr/lib")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"));
    let loaders = |dir: &str| {
        for (n, (f, b)) in [
            ("bootx64", 1u8),
            ("bootia32", 2),
            ("grubx64", 3),
            ("grubia32", 4),
        ]
        .iter()
        .enumerate()
        {
            t.file(&format!("/boot/efi/EFI/{dir}/{f}.efi"), vec![*b; 300 + n]);
        }
    };
    if i != V4 {
        t.file("/sys/firmware/efi/fw_platform_size", "64\n")
            .file(&efivar("SecureBoot"), [6u8, 0, 0, 0, 1]);
    }
    match i {
        V1 | V2 => {
            loaders("boot");
            for d in ["boot", "debian", "ubuntu", "minios"] {
                t.file(&format!("/boot/efi/EFI/{d}/grub.cfg"), small_cfg(ROOT));
            }
            let own: &[&str] = if i == V1 {
                &["efibootmgr", "grub-common"]
            } else {
                &[]
            };
            packages(&t, own);
        }
        V3 => {
            loaders("minios");
            t.file("/boot/efi/EFI/minios/grub.cfg", small_cfg(ROOT))
                .file(
                    "/boot/efi/EFI/debian/grub.cfg",
                    "configfile ($root)/EFI/minios/grub.cfg\n",
                )
                .file("/boot/efi/EFI/Microsoft/Boot/bootmgfw.efi", vec![8u8; 500])
                .file(
                    &efivar("Boot0000"),
                    boot_entry(
                        "Windows Boot Manager",
                        "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
                    ),
                )
                .file(&efivar("Boot0001"), boot_entry("MiniOS", ENTRY_FILE))
                .file(&efivar("BootOrder"), [7u8, 0, 0, 0, 0, 0, 1, 0])
                .file(&efivar("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
            packages(&t, &["efibootmgr", "grub-common", "os-prober"]);
        }
        V4 => {
            t.file("/boot/grub/i386-pc/normal.mod", "x")
                .file("/boot/grub/i386-pc/core.img", "x");
            packages(
                &t,
                &["grub-common", "grub-pc", "grub-pc-bin", "grub2-common"],
            );
        }
    }
    t
}

fn dump(t: &Tree) -> Value {
    run(t, true, FakeRunner::default())
}

/// V1 dumped (scenarios' `DUMPS`).
pub(super) fn minios_dump() -> Value {
    dump(&minios(V1))
}

/// V3 dumped (scenarios' `DUMPS`).
pub(super) fn minios_beside_dump() -> Value {
    dump(&minios(V3))
}

/// V4 dumped (scenarios' `DUMPS`).
pub(super) fn minios_bios_dump() -> Value {
    dump(&minios(V4))
}

/// V's plan with EXTRA options, the disk mapped onto itself.
fn plan_of(v: &Value, extra: &[&str]) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json"]
        .iter()
        .chain(extra)
        .map(ToString::to_string)
        .collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("sda".into(), "sda".into())],
            ..Mapping::default()
        },
    )
}

/// B's boot stage, which must have no problem.
fn boot_stage(b: &Built) -> String {
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    b.stage(Stage::Boot).iter().map(Cmd::shell).collect()
}

fn notes(b: &Built, start: &str) -> usize {
    b.notes.iter().filter(|n| n.starts_with(start)).count()
}

/// Why `bko-holt dump` refuses T.
fn refused(t: &Tree) -> String {
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    crate::dump(&sys).expect_err("dumped")
}

/// The dump says what tells `MiniOS` from the Debian 13 its os-release says
/// it is, and its generator; its GRUB is found with a boot entry (V3) and
/// without one.
#[test]
fn minios_dumps() {
    for i in [V1, V2, V3, V4] {
        let v = dump(&minios(i));
        assert!(
            arr(&v, &["warnings"]).is_empty(),
            "{i:?} {:?}",
            v.get("warnings")
        );
        assert_eq!(
            (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
            ("debian", "13")
        );
        assert_eq!(s(&v, &["os", "minios", "version"]), "6.0.5");
        assert_eq!(s(&v, &["os", "minios", "edition"]), "standard");
        assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
        assert!(
            v.at(&["boot", "packages", "minios-native-dracut"])
                .is_some()
        );
        assert_eq!(s(&v, &["boot", "loader", "name"]), "grub", "{i:?}");
        let mode = if i == V4 { "bios" } else { "uefi" };
        assert_eq!(s(&v, &["firmware", "mode"]), mode, "{i:?}");
        if i != V4 {
            let stub = |k| v.at(&["boot", "esps", "0", "contents", k]).unwrap();
            assert_eq!(s(stub("minios_grub_stub"), &["search_uuids", "0"]), ROOT);
            if i == V3 {
                let c = s(stub("debian_grub_stub"), &["configfile"]);
                assert_eq!(c, "($root)/EFI/minios/grub.cfg");
            }
        }
    }
    let v = dump(&minios(V3));
    let loader = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(loader.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(
        s(loader, &["evidence", "1"]),
        "an ESP holds MiniOS's shim and GRUB (EFI/minios/grubx64.efi)"
    );
}

/// On UEFI the ESP is left as it was restored: dracut, then grub.cfg by
/// grub-mkconfig where it is there (never update-grub, which isn't), and a
/// boot entry only where the source had one.
#[test]
fn minios_uefi_boot_stage() {
    for i in [V1, V2, V3] {
        let v = dump(&minios(i));
        let b = plan_of(&v, &[]);
        let bt = boot_stage(&b);
        let dracut = bt.find(DRACUT).expect(&bt);
        if i == V2 {
            assert!(
                !bt.contains("grub-mkconfig") && !bt.contains("os-prober"),
                "{bt}"
            );
        } else {
            assert!(dracut < bt.find(MKCONFIG).expect(&bt), "{bt}");
            assert!(bt.contains("os-prober off"), "{bt}");
        }
        assert_eq!(notes(&b, KEPT_CFG), usize::from(i == V2), "{:?}", b.notes);
        assert_eq!(notes(&b, KEPT_LOADER), 1, "{:?}", b.notes);
        let p = plan_text(&b);
        for never in [
            "grub-install",
            "update-grub",
            "update-initramfs",
            "/EFI/BOOT/",
        ] {
            assert!(!p.contains(never), "{i:?} {never}\n{p}");
        }
        assert!(!p.contains("i386-pc"), "{i:?}\n{p}");
        let made = "efibootmgr --quiet --create --disk /dev/sda --part 1 --label ";
        let own = format!("{made}MiniOS --loader '{ENTRY_FILE}'\n");
        if i == V3 {
            assert!(bt.contains(&own), "{bt}");
            assert_eq!(bt.matches(made).count(), 2, "{bt}");
        } else {
            assert!(!bt.contains("efibootmgr"), "{i:?} {bt}");
        }
    }
}

/// On BIOS it has grub-pc, or GRUB's tools without that package (V7), and
/// Debian's steps are its own but for dracut.
#[test]
fn minios_bios_boot_stage() {
    let t = minios(V4);
    let v4 = boot_stage(&plan_of(&dump(&t), &[]));
    packages(
        &t,
        &["grub-common", "grub-pc-bin", "grub2-common", "os-prober"],
    );
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let v7 = crate::dump(&sys).unwrap();
    assert_eq!(s(&v7, &["boot", "loader", "name"]), "grub");
    assert_eq!(boot_stage(&plan_of(&v7, &[])), v4);
    let b = plan_of(&dump(&minios(V4)), &[]);
    let bt = boot_stage(&b);
    let mut at = 0;
    for step in [
        DRACUT,
        "chroot /mnt/bko-target grub-install --target=i386-pc /dev/sda\n",
        "chroot /mnt/bko-target env LANG=C update-grub\n",
    ] {
        at += bt[at..]
            .find(step)
            .unwrap_or_else(|| panic!("no {step}: {bt}"))
            + step.len();
    }
    assert!(
        !bt.contains("grub-mkconfig") && !bt.contains("efibootmgr"),
        "{bt}"
    );
    assert_eq!(notes(&b, "MiniOS"), 0, "{:?}", b.notes);
}

/// The ESP is what starts the restored machine, so a chain that doesn't end
/// at this system is a problem: another file system named, by the first
/// file or by the one it hands over to; no GRUB of `MiniOS`'s; another
/// loader.
#[test]
fn minios_with_an_esp_that_does_not_start_it() {
    let problem = |t: &Tree, has: &str| {
        let b = plan_of(&dump(t), &[]);
        assert_eq!(b.problems.len(), 1, "{has}: {:?}", b.problems);
        assert!(b.problems[0].contains(has), "{has}: {:?}", b.problems);
        let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
        assert!(!bt.contains("grub-mkconfig"), "{bt}");
    };
    for i in [V1, V2] {
        let t = minios(i);
        t.file("/boot/efi/EFI/debian/grub.cfg", small_cfg(GONE));
        problem(&t, "EFI/debian/grub.cfg, which it reads");
    }
    let t = minios(V3);
    t.file("/boot/efi/EFI/minios/grub.cfg", small_cfg(GONE));
    problem(&t, "EFI/minios/grub.cfg, which it reads");
    // Another Debian's, installed after MiniOS.
    let t = minios(V3);
    t.file("/boot/efi/EFI/debian/grub.cfg", small_cfg(GONE));
    problem(&t, "EFI/debian/grub.cfg, which it reads");
    std::fs::remove_file(t.p("/boot/efi/EFI/debian/grub.cfg")).unwrap();
    problem(&t, "EFI/debian/grub.cfg, which it reads");
    let t = minios(V1);
    t.file("/boot/efi/EFI/ubuntu/grubx64.efi", vec![7u8; 100]);
    std::fs::remove_file(t.p("/boot/efi/EFI/boot/grubx64.efi")).unwrap();
    problem(&t, "the ESP has no grubx64.efi in EFI/BOOT or EFI/minios");
    std::fs::remove_dir_all(t.p("/boot/efi/EFI")).unwrap();
    t.file("/boot/efi/EFI/systemd/systemd-bootx64.efi", vec![7u8; 100]);
    problem(
        &t,
        "its loader on UEFI is GRUB, and the dump found systemd-boot",
    );
    // Another system's GRUB in EFI/BOOT isn't MiniOS's.
    let t = minios(V3);
    t.file("/boot/efi/EFI/BOOT/grubx64.efi", vec![7u8; 100]);
    std::fs::remove_file(t.p("/boot/efi/EFI/minios/grubx64.efi")).unwrap();
    problem(&t, "the ESP has no grubx64.efi in EFI/minios.");
}

/// The ESP wasn't mounted when the dump was made: nothing is broken.
#[test]
fn minios_with_its_esp_unmounted() {
    let t = minios(V1);
    let m = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file("/proc/self/mountinfo", m.lines().next().unwrap());
    std::fs::remove_dir_all(t.p("/boot/efi/EFI")).unwrap();
    let b = plan_of(&dump(&t), &[]);
    assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
    assert!(
        b.problems[0].contains("Mount /boot/efi on the source"),
        "{:?}",
        b.problems
    );
}

/// The other loaders whose menu may start `MiniOS`, and their `LoaderInfo`.
const MENUS: [(&str, &str); 3] = [
    ("\\EFI\\refind\\refind_x64.efi", ""),
    (
        "\\EFI\\systemd\\systemd-bootx64.efi",
        "systemd-boot 257.9-1~deb13u1",
    ),
    ("\\EFI\\limine\\limine_x64.efi", "Limine 12.9.6"),
];

/// T started by entry Boot0002, OTHER, first in the boot order; INFO is its
/// `LoaderInfo`.
fn started_by(t: &Tree, i: Install, other: Vec<u8>, info: &str) {
    let mut order = vec![7u8, 0, 0, 0, 2, 0];
    if i == V3 {
        order.extend([0, 0, 1, 0]);
    }
    t.file(&efivar("Boot0002"), other)
        .file(&efivar("BootOrder"), order)
        .file(&efivar("BootCurrent"), [6u8, 0, 0, 0, 2, 0]);
    if !info.is_empty() {
        let mut b = vec![6u8, 0, 0, 0];
        b.extend(info.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        t.file(
            &format!(
                "/sys/firmware/efi/efivars/LoaderInfo-{}",
                crate::efi::LOADER
            ),
            b,
        );
    }
}

/// Another disk in T, its ESP mounted at /mnt/esp.
fn second_esp(t: &Tree) {
    let (start, n) = GEOM[0];
    let mut img = vec![0u8; (start + n + 2048) as usize * 512];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "7a90c3f1-1d24-4b8e-9c07-5e6f7a8b9c0d",
            parts: vec![(ESP, SECOND_PARTUUID, start, start + n - 1, 0, "")],
        },
    );
    let esp = fat::sample::fat32(n as u32, 0x5ec0_0002, "");
    put(&mut img, start as usize, &esp);
    t.disk("sdb", "8:16", &img, 512)
        .partition("sdb", "sdb1", "8:17", 1, start, n, &img);
    let m = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        format!("{m}28 26 8:17 / /mnt/esp rw,relatime shared:3 - vfat /dev/sdb1 rw\n"),
    );
}

/// What a plan says and does.
fn whole(b: &Built) -> (String, Vec<String>, Vec<String>) {
    (plan_text(b), b.notes.clone(), b.problems.clone())
}

/// It is `MiniOS`'s GRUB whatever menu started it, or comes first in NVRAM.
/// Another disk's menu changes nothing in the plan, for V3 without
/// minios-native-dracut neither; one on the same ESP keeps its entry.
#[test]
fn minios_started_from_another_menu() {
    let initramfs_tools = |t: &Tree| {
        let f = "/var/lib/dpkg/status";
        let own = std::fs::read_to_string(t.p(f)).unwrap();
        assert!(own.contains("minios-native-dracut"));
        t.file(f, own.replace("minios-native-dracut", "initramfs-tools"));
    };
    for (i, debians) in [(V1, false), (V2, false), (V3, false), (V3, true)] {
        let tree = || {
            let t = minios(i);
            if debians {
                initramfs_tools(&t);
            }
            t
        };
        let xfs =
            |v: &Value| crate::load::reformat::work_out(v, &[("/".into(), "xfs".into())]).problems;
        let own = dump(&tree());
        let plan = whole(&plan_of(&own, &[]));
        assert!(plan.2.is_empty(), "{i:?} {:?}", plan.2);
        if debians {
            assert!(plan.0.contains("update-initramfs"), "{}", plan.0);
        }
        for (file, info) in MENUS {
            let t = tree();
            let (start, n) = GEOM[0];
            let other = efi_load_option("Other", 1, start, n, GONE, file);
            started_by(&t, i, other, info);
            let v = dump(&t);
            for k in ["name", "via_shim", "package"] {
                let of = |v: &Value| v.at(&["boot", "loader", k]).cloned();
                assert_eq!(of(&v), of(&own), "{i:?} {file} {k}");
            }
            assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
            assert_eq!(whole(&plan_of(&v, &[])), plan, "{i:?} {file}");
            assert_eq!(xfs(&v), xfs(&own), "{i:?} {file}");

            // That disk's ESP is mounted too, its fallback loader a copy of
            // the menu's or not: the same plan.
            let beside = |fallback: u8| {
                let t = tree();
                second_esp(&t);
                t.file(
                    &file.replace('\\', "/").replace("/EFI", "/mnt/esp/EFI"),
                    vec![9u8; 400],
                )
                .file("/mnt/esp/EFI/BOOT/BOOTX64.EFI", vec![fallback; 400]);
                let other = efi_load_option("Other", 1, start, n, SECOND_PARTUUID, file);
                started_by(&t, i, other, info);
                dump(&t)
            };
            let (v, plain) = (beside(9), beside(10));
            let esps = arr(&v, &["boot", "esps"]);
            assert_eq!(esps.len(), 2);
            assert!(
                arr(&esps[1], &["contents", "files"])
                    .iter()
                    .any(|f| f.get("same_as").is_some())
            );
            assert_eq!(s(&v, &["boot", "loader", "name"]), "grub", "{i:?} {file}");
            let b = plan_of(&v, &[]);
            assert!(
                !b.problems.iter().any(|p| p.starts_with("MiniOS")),
                "{i:?} {file} {:?}",
                b.problems
            );
            assert_eq!(whole(&b), whole(&plan_of(&plain, &[])), "{i:?} {file}");

            let t = tree();
            t.file(
                &file.replace('\\', "/").replace("/EFI", "/boot/efi/EFI"),
                "l",
            );
            started_by(&t, i, boot_entry("Other", file), info);
            let v = dump(&t);
            assert_eq!(s(&v, &["boot", "loader", "name"]), "grub", "{file}");
            let bt = boot_stage(&plan_of(&v, &[]));
            assert!(bt.contains(&format!("Other --loader '{file}'")), "{bt}");
            let own = bt.contains(&format!("MiniOS --loader '{ENTRY_FILE}'"));
            assert_eq!(own, i == V3, "{bt}");
        }
    }
}

/// Another loader took shim's place in EFI/BOOT: nothing starts V1's GRUB
/// there, so it isn't its loader, and load refuses it.  A copy of shim is
/// still shim.
#[test]
fn minios_whose_fallback_loader_is_another() {
    // Limine under the fallback loader's name in its own directory too.
    let menus = MENUS
        .into_iter()
        .chain([("\\EFI\\limine\\BOOTX64.EFI", "Limine 12.9.6")]);
    for ((file, info), name) in menus.zip(["refind", "systemd-boot", "limine", "limine"]) {
        let t = minios(V1);
        t.file(
            &file.replace('\\', "/").replace("/EFI", "/boot/efi/EFI"),
            vec![9u8; 400],
        )
        .file("/boot/efi/EFI/boot/bootx64.efi", vec![9u8; 400]);
        started_by(&t, V1, boot_entry("Other", file), info);
        let v = dump(&t);
        assert_eq!(s(&v, &["boot", "loader", "name"]), name);
        let b = plan_of(&v, &[]);
        assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
        assert!(
            b.problems[0].contains(&format!("the dump found {name}")),
            "{:?}",
            b.problems
        );
    }
    // Started by another disk's menu, so that only shim's copy names GRUB:
    // with no boot entry, any grubx64.efi on the ESP would.
    let (start, n) = GEOM[0];
    for shim in ["minios/bootx64.efi", "ubuntu/shimx64.efi"] {
        for (file, info) in MENUS {
            let t = minios(V1);
            t.file(&format!("/boot/efi/EFI/{shim}"), vec![1u8; 300]);
            let other = efi_load_option("Other", 1, start, n, GONE, file);
            started_by(&t, V1, other, info);
            let v = dump(&t);
            let files = arr(&v, &["boot", "esps", "0", "contents", "files"]);
            let copy = files.iter().any(|f| f.get("same_as").is_some());
            assert!(copy, "{shim} {file}");
            let name = s(&v, &["boot", "loader", "name"]);
            assert_eq!(name, "grub", "{shim} {file}");
            boot_stage(&plan_of(&v, &[]));
        }
    }
}

/// The options that change what starts it: V1, at the fallback path, takes
/// --removable and --no-nvram as they are; V3 has no loader there, so one is
/// refused and the other warned of.
#[test]
fn minios_with_boot_options() {
    let v = dump(&minios(V1));
    for o in ["--removable", "--no-nvram"] {
        let b = plan_of(&v, &[o]);
        assert!(boot_stage(&b).contains(MKCONFIG));
        assert_eq!(notes(&b, "WARNING"), 0, "{o} {:?}", b.notes);
    }
    let v = dump(&minios(V3));
    let b = plan_of(&v, &["--removable"]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("MiniOS: --removable isn't supported here")),
        "{:?}",
        b.problems
    );
    let b = plan_of(&v, &["--no-nvram"]);
    assert!(!boot_stage(&b).contains("efibootmgr --quiet --create"));
    assert_eq!(notes(&b, "WARNING: --no-nvram"), 1, "{:?}", b.notes);
    // V2's grub.cfg, which nothing remakes, needs nothing remade: no option
    // gives the root another UUID, and under GRUB it can only become ext4.
    let v = dump(&minios(V2));
    let b = plan_of(&v, &["--new-uuids"]);
    assert!(
        b.problems.iter().any(|p| p.contains("--new-uuids")),
        "{:?}",
        b.problems
    );
    let r = crate::load::reformat::work_out(&v, &[("/".into(), "xfs".into())]);
    assert!(
        r.problems.iter().any(|p| p.contains("makes ext4 only")),
        "{:?}",
        r.problems
    );
}

/// Another system's GRUB at the fallback path changes neither.
#[test]
fn minios_beside_a_system_with_grub_in_efi_boot() {
    let t = minios(V3);
    t.file("/boot/efi/EFI/BOOT/bootx64.efi", "b")
        .file("/boot/efi/EFI/BOOT/grubx64.efi", "g");
    let v = dump(&t);
    assert_eq!(plan_of(&v, &["--removable"]).problems.len(), 1);
    assert_eq!(
        notes(&plan_of(&v, &["--no-nvram"]), "WARNING: --no-nvram"),
        1
    );
}

/// The source's NVRAM may have no entry in its boot order that starts V3:
/// said, as load then makes none.
#[test]
fn minios_without_its_boot_entry() {
    let t = minios(V3);
    let warned = "WARNING: the dump has no boot entry for MiniOS";
    assert_eq!(notes(&plan_of(&dump(&t), &[]), warned), 0);
    t.file(&efivar("BootOrder"), [7u8, 0, 0, 0, 0, 0]);
    let b = plan_of(&dump(&t), &[]);
    assert!(!boot_stage(&b).contains("--label MiniOS"));
    assert_eq!(notes(&b, warned), 1, "{:?}", b.notes);
}

/// 32-bit firmware starts the other file.
#[test]
fn minios_on_32_bit_firmware() {
    let t = minios(V3);
    t.file("/sys/firmware/efi/fw_platform_size", "32\n").file(
        &efivar("Boot0001"),
        boot_entry("MiniOS", "\\EFI\\minios\\bootia32.efi"),
    );
    let v = dump(&t);
    assert_eq!(notes(&plan_of(&v, &[]), "WARNING"), 0);
    let b = plan_of(&v, &["--no-nvram"]);
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("an entry for \\EFI\\minios\\bootia32.efi is made")),
        "{:?}",
        b.notes
    );
}

/// What dump refuses, each with its own way out, and what it takes: every
/// variant load restores, and a real Debian 13.
#[test]
fn minios_refusals() {
    for i in [V1, V2, V3, V4] {
        let t = minios(i);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert!(crate::dump(&sys).is_ok(), "{i:?}");
    }
    // A session from the modules, whatever its version.
    let t = minios(V1);
    for (fs, source) in [("overlay", "overlay"), ("aufs", "aufs")] {
        t.file("/proc/self/mountinfo", format!("22 1 0:20 / / rw,relatime shared:1 - {fs} {source} rw\n23 22 8:2 / /run/initramfs/memory/data rw - ext4 /dev/sda2 rw\n"));
        let e = refused(&t);
        assert!(e.starts_with("MiniOS started from its modules"), "{e}");
    }
    // Another version, or a file that doesn't say.
    let t = minios(V1);
    for r in [
        "NAME=\"MiniOS Linux\"\nVERSION=\"5.1.1\"\nEDITION=\"standard\"\n",
        "NAME=\"MiniOS Linux\"\nVERSION=\"60\"\n",
        "NAME=\"Another\"\nVERSION=\"6.0.5\"\n",
        "",
    ] {
        t.file("/etc/minios-release", r);
        let e = refused(&t);
        assert!(e.contains("bko-holt supports MiniOS 6 only"), "{r}: {e}");
    }
    // The same machine without MiniOS's file and package is a Debian 13 as
    // any other.
    let t = minios(V4);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    std::fs::remove_file(t.p("/etc/minios-release")).unwrap();
    t.file("/var/lib/dpkg/status", "Package: grub-pc\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.12-9\n\nPackage: initramfs-tools\nStatus: install ok installed\nArchitecture: all\nVersion: 0.148.3\n");
    let v = crate::dump(&sys).unwrap();
    assert_eq!(v.at(&["os", "minios"]), None);
    assert!(boot_stage(&plan_of(&v, &[])).contains("update-initramfs -u -k all"));
}

/// Started by BIOS without GRUB of its own; the way out is every step, not
/// the package alone.
#[test]
fn minios_refused_on_bios() {
    // V6: GRUB's tools, and GRUB in the MBR, but another system's.
    let t = minios(V4);
    let core = t.p("/boot/grub/i386-pc/core.img");
    std::fs::remove_file(&core).unwrap();
    packages(&t, &["grub-common", "grub-pc-bin", "grub2-common"]);
    let e = refused(&t);
    assert!(e.contains("another system's loader starts it"), "{e}");
    // V5: EXTLINUX's file, and syslinux's code in the MBR.
    let mut img = image(V4);
    img[..440].fill(0);
    put(&mut img, 0, b"\x33\xc0Missing operating system.\r\n");
    t.disk("sda", "8:0", &img, 512);
    t.file("/boot/extlinux/extlinux.conf", "DEFAULT minios\n");
    packages(&t, &[]);
    let e = refused(&t);
    assert!(e.starts_with("MiniOS started by EXTLINUX"), "{e}");
    for step in [
        "apt-get install -y grub-pc",
        "grub-install /dev/DISK",
        "update-grub",
    ] {
        assert!(e.contains(step), "{e}");
    }
    // The package alone writes no boot code, nor does core.img alone.
    packages(&t, &["grub-common", "grub-pc", "grub2-common"]);
    assert_eq!(refused(&t), e);
    std::fs::write(&core, "x").unwrap();
    assert_eq!(refused(&t), e);
    // All of its way out.
    t.disk("sda", "8:0", &image(V4), 512);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    assert!(crate::dump(&sys).is_ok());
}

/// V1's tree by itself, mounted by hand: nothing says how it starts.
#[test]
fn minios_tree_that_is_not_running() {
    let v1 = minios(V1);
    std::fs::remove_dir_all(v1.p("/sys/firmware")).unwrap();
    assert!(refused(&v1).contains("bko-holt source open"));
    // A stick's, which has no fstab either.
    std::fs::remove_dir_all(v1.p("/proc/self")).unwrap();
    std::fs::remove_file(v1.p("/etc/fstab")).unwrap();
    assert!(refused(&v1).contains("bko-holt source open"));
}

/// V1 in a source opened from a rescue system: another disk's BIOS boot code
/// hides how it starts where the rescue system started by BIOS, and the way
/// out, a rescue system started by UEFI, works.
#[test]
fn minios_opened_beside_a_disk_with_boot_code() {
    let tree = || {
        let t = minios(V1);
        t.disk("sdb", "8:16", &image(V4), 512);
        t
    };
    let opened = |t: &Tree| {
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true).with_source(Some(
            crate::sys::SourceChroot {
                altroot: "/mnt/bko-src".into(),
                ..Default::default()
            },
        ));
        crate::dump(&sys)
    };
    let by_bios = tree();
    std::fs::remove_dir_all(by_bios.p("/sys/firmware")).unwrap();
    let e = opened(&by_bios).expect_err("dumped");
    assert!(
        e.starts_with("the disks don't show whether this MiniOS starts by UEFI or BIOS"),
        "{e}"
    );
    assert!(e.contains("start the rescue system by UEFI too"), "{e}");
    let v = opened(&tree()).unwrap();
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    // Without that disk the ESP says it.
    let alone = minios(V1);
    std::fs::remove_dir_all(alone.p("/sys/firmware")).unwrap();
    let v = opened(&alone).unwrap();
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    // Its ESP not mounted: starting by UEFI wouldn't help, and isn't said.
    for t in [&by_bios, &tree()] {
        let m = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        t.file("/proc/self/mountinfo", m.lines().next().unwrap());
        let e = opened(t).expect_err("dumped");
        assert!(e.contains("Connect the disk that has it"), "{e}");
    }
}

/// `MiniOS` without its file isn't taken for a Debian 13.
#[test]
fn minios_without_its_release_file() {
    let v1 = minios(V1);
    std::fs::remove_file(v1.p("/etc/minios-release")).unwrap();
    let e = refused(&v1);
    assert!(e.contains("put that file back"), "{e}");
}
