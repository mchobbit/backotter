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
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    let entry = |label: &str, file: &str| {
        efi_load_option(label, 1, GEOM[0].0, GEOM[0].1, ESP_PARTUUID, file)
    };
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
            .file(&var("SecureBoot"), [6u8, 0, 0, 0, 1]);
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
                    &var("Boot0000"),
                    entry(
                        "Windows Boot Manager",
                        "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
                    ),
                )
                .file(&var("Boot0001"), entry("MiniOS", ENTRY_FILE))
                .file(&var("BootOrder"), [7u8, 0, 0, 0, 0, 0, 1, 0])
                .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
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
        "that is MiniOS's shim, which loads GRUB"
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
            assert!(!p.contains(&format!("{never} ")), "{i:?} {never}\n{p}");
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

/// On BIOS it has grub-pc, and Debian's steps are its own but for dracut.
#[test]
fn minios_bios_boot_stage() {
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
    // V6: grub-pc's modules without grub-pc; V5: EXTLINUX's file too.
    let t = minios(V4);
    packages(&t, &["grub-common", "grub-pc-bin", "grub2-common"]);
    let e = refused(&t);
    assert!(e.contains("another system's GRUB starts it"), "{e}");
    packages(&t, &[]);
    t.file("/boot/extlinux/extlinux.conf", "DEFAULT minios\n");
    let e = refused(&t);
    assert!(e.starts_with("MiniOS started by EXTLINUX"), "{e}");
    assert!(e.contains("apt-get install grub-pc"), "{e}");
    // Its way out.
    packages(&t, &["grub-pc"]);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    assert!(crate::dump(&sys).is_ok());
    // The same machine without MiniOS's file is a Debian 13 as any other.
    std::fs::remove_file(t.p("/etc/minios-release")).unwrap();
    t.file("/var/lib/dpkg/status", "Package: grub-pc\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.12-9\n\nPackage: initramfs-tools\nStatus: install ok installed\nArchitecture: all\nVersion: 0.148.3\n");
    let v = crate::dump(&sys).unwrap();
    assert_eq!(v.at(&["os", "minios"]), None);
    assert!(boot_stage(&plan_of(&v, &[])).contains("update-initramfs -u -k all"));
}
