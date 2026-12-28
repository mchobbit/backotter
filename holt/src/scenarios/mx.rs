//! MX Linux 25.4 (docs/design/mx.md) and antiX 26.1 (docs/design/antix.md)
//! on UEFI, and what load does where another system shares their ESP.
//!
//! Both have Debian 13's os-release verbatim, and say what they are only in
//! /etc/lsb-release, which their /etc/default/grub takes GRUB's name from.
//! Their installer, gazelle-installer, runs Debian's grub-install with
//! --bootloader-id=MX (antiX), copies EFI/MX/grub.cfg into EFI/debian, which
//! is where Debian's signed GRUB looks for it, and makes a boot entry for
//! EFI/MX's shim (its bootman.cpp).  So a lone MX has an EFI/debian too, with
//! nothing but that grub.cfg.
//!
//! The ESP's files, the packages, `GRUB_DISTRIBUTOR` and the menu's names are
//! those of the guest mx254luks's dump (MX) and of the ISO (antiX); the disk
//! is simpler: the ESP and an ext4 / with /boot in it.  No antiX was seen
//! installed on UEFI.

use super::vitruvian::{
    commands, entries_made, firmwares_own_entry, plan_of, stage, uuid_bytes, warnings,
};
use super::{LINUX, MIB, efi_load_option, plan_text, put, run, s, set_at};
use crate::json::Value;
use crate::load::Stage;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const KV: &str = "6.12.122+deb13-amd64";
const DISK_GUID: &str = "3275ccd8-e9a3-4c8f-838b-6680d249b43e";
const PARTUUIDS: [&str; 2] = [
    "8aa04359-c52a-4927-9097-e10308059c07",
    "b4d2d65d-a12a-42dd-9ab4-f344c707a771",
];
const ROOT: &str = "c7e0167e-045d-4460-8ff8-afa22f901778";
/// The other Debian's /boot, on no disk of the backup.
const GONE: &str = "11112222-3333-4444-5555-666677778888";
/// Each partition's start and size in sectors.
const GEOM: [(u64, u64); 2] = [(2048, 71680), (73728, 65536)];
const DISK_SECTORS: u64 = 73728 + 65536 + 2048;
const OS_RELEASE: &str = "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=trixie\nDEBIAN_VERSION_FULL=13.8\nID=debian\n";
/// Debian 13's own `GRUB_DISTRIBUTOR` line.
const DEBIANS_NAME: &str = "GRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\n";
const PACKAGES: &[(&str, &str)] = &[
    ("e2fsprogs", "1.47.2-3+b12"),
    ("dosfstools", "4.2-1.2"),
    ("efibootmgr", "18-2"),
    ("grub-common", "2.12-9+deb13u4"),
    ("grub-efi-amd64-bin", "2.12-9+deb13u4"),
    ("grub-efi-amd64-signed", "1+2.12+9+deb13u4"),
    ("grub2-common", "2.12-9+deb13u4"),
    ("initramfs-tools", "0.148.4"),
    ("os-prober", "1.83"),
    ("shim-signed", "1.51~1+deb13u1+16.1-2~deb13u1"),
];

const DEBIANS: &str = "\\EFI\\debian\\shimx64.efi";
/// A loader of the user's own making, which no installer puts there.
const CUSTOM: &str = "\\EFI\\mine\\grubx64.efi";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Os {
    Mx,
    Antix,
}
use Os::{Antix, Mx};

impl Os {
    /// Its directory under EFI/ and its `DISTRIB_ID`.
    fn id(self) -> &'static str {
        match self {
            Mx => "MX",
            Antix => "antiX",
        }
    }

    /// lsb-release's `PRETTY_NAME`, which GRUB's menu names it by.
    fn pretty(self) -> &'static str {
        match self {
            Mx => "MX 25.4 Infinity",
            Antix => "antiX-26.1 Stephen Kapos",
        }
    }

    /// The boot entry's label: installer.conf's Name.
    fn label(self) -> &'static str {
        match self {
            Mx => "MX Linux",
            Antix => "antiX",
        }
    }

    /// The lines of its /etc/default/grub that name it.
    fn distributor(self) -> &'static str {
        match self {
            Mx => {
                "GRUB_DISTRIBUTOR=$(unset PRETTY_NAME; (. /etc/lsb-release; echo ${PRETTY_NAME:?}) 2>/dev/null || echo Debian)\n"
            }
            Antix => {
                "GRUB_DISTRIBUTOR=`( . /etc/os-release && echo ${NAME} )`\nif [ -f /etc/lsb-release ]; then\n\tGRUB_DISTRIBUTOR=`grep PRETTY_NAME /etc/lsb-release | cut -d= -f2 | cut -d\\\" -f2 2> /dev/null || echo Debian`\nfi\n"
            }
        }
    }

    fn loader(self) -> String {
        format!("\\EFI\\{}\\shimx64.efi", self.id())
    }

    fn grub_install(self) -> String {
        grub_install(self.id())
    }
}

fn grub_install(id: &str) -> String {
    format!(
        "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={id} --no-nvram\n"
    )
}

/// Debian's shim, signed GRUB, `MokManager` and fallback program, those of
/// the packages above, in EFI/DIR, with a grub.cfg that names the file
/// system MENU.  N tells one version of the packages from another.
fn debians_loaders(t: &Tree, dir: &str, menu: &str, n: u8) {
    let at = |f: &str| format!("/boot/efi/EFI/{dir}/{f}");
    t.file(&at("shimx64.efi"), vec![n; 300])
        .file(&at("grubx64.efi"), vec![n + 1; 400])
        .file(&at("mmx64.efi"), vec![n + 2; 200])
        .file(&at("fbx64.efi"), vec![n + 3; 100])
        .file(&at("BOOTX64.CSV"), "shimx64.efi")
        .file(&at("grub.cfg"), stub(menu));
}

fn stub(menu: &str) -> String {
    format!(
        "search.fs_uuid {menu} root \nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"
    )
}

/// Sets /etc/default/grub's name lines to DISTRIBUTOR and grub.cfg's menu to
/// TITLES.
fn named(t: &Tree, distributor: &str, titles: &[&str]) {
    let entry = |name: &&str| {
        format!(
            "menuentry '{name}' {{\n\tlinux\t/boot/vmlinuz-{KV} root=UUID={ROOT} ro quiet\n\tinitrd\t/boot/initrd.img-{KV}\n}}\n"
        )
    };
    let menu: String = titles.iter().map(entry).collect();
    t.file(
        "/etc/default/grub",
        format!("GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\n{distributor}GRUB_CMDLINE_LINUX_DEFAULT=\"quiet\"\nGRUB_CMDLINE_LINUX=\"\"\n"),
    )
    .file(
        "/boot/grub/grub.cfg",
        format!("insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {ROOT}\n{menu}"),
    );
}

/// The machine OS's installer leaves, alone on its disk and running: the
/// fallback path has copies of its loaders, EFI/debian its grub.cfg alone.
fn machine(os: Os) -> Tree {
    let t = Tree::new(&format!("scn-mx-{os:?}"));
    let mut img = vec![0u8; DISK_SECTORS as usize * 512];
    assert_eq!(img.len(), 69 * MIB);
    let part = |i: usize, ty| {
        let (start, n) = GEOM[i];
        (ty, PARTUUIDS[i], start, start + n - 1, 0, "")
    };
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: DISK_GUID,
            parts: vec![part(0, ESP), part(1, LINUX)],
        },
    );
    let esp = fat::sample::fat32(GEOM[0].1 as u32, 0xfddd_6866, "EFI-SYSTEM");
    put(&mut img, GEOM[0].0 as usize, &esp);
    let mut root = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20,
        0x2 | 0x40 | 0x80 | 0x200,
        0x1 | 0x2 | 0x8 | 0x20 | 0x40 | 0x400,
        "rootMX",
    );
    root[1024 + 104..1024 + 120].copy_from_slice(&uuid_bytes(ROOT));
    put(&mut img, GEOM[1].0 as usize, &root);
    t.disk("vda", "253:0", &img, 512);
    for (i, (start, n)) in GEOM.iter().enumerate() {
        let i = i as u32 + 1;
        let (name, dev) = (format!("vda{i}"), format!("253:{i}"));
        t.partition("vda", &name, &dev, i, *start, *n, &img);
    }
    t.symlink(&format!("/dev/disk/by-partuuid/{}", PARTUUIDS[0]), "../../vda1")
        .file("/proc/self/mountinfo", "26 1 253:2 / / rw,noatime shared:1 - ext4 /dev/vda2 rw\n28 26 253:1 / /boot/efi rw,noatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{KV} root=UUID={ROOT} ro quiet\n"))
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "mxtest\n")
        .file("/usr/lib/os-release", OS_RELEASE)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "13.8\n")
        .file("/etc/lsb-release", format!("PRETTY_NAME=\"{}\"\nDISTRIB_ID={}\n", os.pretty(), os.id()))
        .file("/etc/fstab", format!("UUID={ROOT} / ext4 noatime 1 1\nUUID=FDDD-6866 /boot/efi vfat noatime,dmask=0077,fmask=0077 0 0\n"))
        .file("/etc/crypttab", "")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initrd.img-{KV}"), "i")
        .file(&format!("/boot/config-{KV}"), "CONFIG_EXT4_FS=m\n")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/grub/x86_64-efi/core.efi", "x");
    let advanced = format!("{}, with Linux {KV}", os.pretty());
    named(&t, os.distributor(), &[os.pretty(), &advanced]);
    let status = |(n, v): &(&str, &str)| {
        format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n")
    };
    let status: String = PACKAGES.iter().map(status).collect();
    t.file("/var/lib/dpkg/status", status);
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    t.file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0002"), firmwares_own_entry())
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0]);
    debians_loaders(&t, os.id(), ROOT, 2);
    t.file("/boot/efi/EFI/debian/grub.cfg", stub(ROOT))
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![2u8; 300])
        .file("/boot/efi/EFI/BOOT/grubx64.efi", vec![3u8; 400])
        .file("/boot/efi/EFI/BOOT/mmx64.efi", vec![4u8; 200])
        .file("/boot/efi/EFI/BOOT/fbx64.efi", vec![5u8; 100]);
    with_entries(&t, os, &[3, 2], 3);
    t
}

/// T with boot entries: 0002 the firmware's own, 0001 Debian's, 0003 OS's
/// and 0004 `CUSTOM`'s, each there where ORDER or CURRENT names it.
fn with_entries(t: &Tree, os: Os, order: &[u8], current: u8) {
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    for (n, label, file) in [
        (1, "debian", DEBIANS),
        (3, os.label(), &*os.loader()),
        (4, "mine", CUSTOM),
    ] {
        let at = var(&format!("Boot000{n}"));
        if order.contains(&n) || current == n {
            let (start, size) = GEOM[0];
            let opt = efi_load_option(label, 1, start, size, PARTUUIDS[0], file);
            t.file(&at, opt);
        } else {
            // (There from the call before, or not.)
            let _ = std::fs::remove_file(t.p(&at));
        }
    }
    let mut o = vec![7u8, 0, 0, 0];
    o.extend(order.iter().flat_map(|n| [*n, 0]));
    t.file(&var("BootOrder"), o)
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, current, 0]);
}

/// The other Debian's packages, beside OS's: the same version, so byte for
/// byte the same shim and GRUB, or another.
const SAME: u8 = 2;
const OTHER: u8 = 12;

/// OS's machine with a real Debian 13 on the ESP too.  MENU: the file system
/// EFI/debian/grub.cfg names, which is the last installed system's.
fn beside_debian(os: Os, packages: u8, menu: &str) -> Tree {
    let t = machine(os);
    debians_loaders(&t, "debian", menu, packages);
    t
}

/// T dumped.
fn dump(t: &Tree) -> Value {
    run(t, true, FakeRunner::default())
}

/// V as an older bko-holt would have dumped it, with no `os.distrib_id`.
fn older(v: &Value) -> Value {
    let mut v = v.clone();
    if let Some(Value::Obj(os)) = v.at_mut(&["os"]) {
        os.retain(|(k, _)| k != "distrib_id");
    }
    v
}

/// Both dumps of T, the new one and an older bko-holt's.
fn dumps(t: &Tree) -> [Value; 2] {
    let v = dump(t);
    assert!(v.at(&["os", "distrib_id"]).is_some());
    [older(&v), v]
}

/// V's plan with EXTRA, which must have no problem: its boot stage's
/// commands and its notes.
fn planned(v: &Value, extra: &[&str]) -> (String, Vec<String>) {
    let b = plan_of(v, extra);
    assert!(b.problems.is_empty(), "{extra:?}: {:?}", b.problems);
    (commands(&stage(&b, Stage::Boot)), b.notes)
}

/// The boot orders and the entries that started the source, tried below:
/// none that names a loader; Debian's started it, comes first, comes last,
/// is there alone; both, in either order, started by either.
const ENTRIES: [(&[u8], u8); 8] = [
    (&[2], 2),
    (&[1, 2], 1),
    (&[1, 2], 2),
    (&[2, 1], 2),
    (&[1, 3], 1),
    (&[1, 3], 3),
    (&[3, 1], 1),
    (&[3, 1], 3),
];

const OPTIONS: [&[&str]; 4] = [
    &[],
    &["--no-nvram"],
    &["--removable"],
    &["--reformat", "/=xfs"],
];

/// What the dump has of the two: Debian's os-release, `DISTRIB_ID`, their
/// menu's name, and the ESP with an EFI/debian that has no loader.
#[test]
fn mx_and_antix_say_what_they_are() {
    for os in [Mx, Antix] {
        let v = dump(&machine(os));
        assert_eq!(s(&v, &["os", "id"]), "debian");
        assert_eq!(s(&v, &["os", "distrib_id"]), os.id());
        assert_eq!(
            s(&v, &["boot", "grub", "grub_cfg", "entries", "0"]),
            os.pretty()
        );
        let d = s(&v, &["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"]);
        assert!(d.contains("/etc/lsb-release"), "{d}");
        let loader = v.at(&["boot", "loader"]).unwrap();
        assert_eq!(s(loader, &["package"]), "grub-efi-amd64-signed");
        assert_eq!(loader.get("via_shim"), Some(&Value::Bool(true)));
        let files = v.at(&["boot", "esps", "0", "contents", "files"]).unwrap();
        let debians: Vec<&str> = files
            .as_array()
            .unwrap()
            .iter()
            .map(|f| s(f, &["path"]))
            .filter(|p| p.starts_with("EFI/debian/"))
            .collect();
        assert_eq!(debians, ["EFI/debian/grub.cfg"]);
    }
    // No file, or no DISTRIB_ID in it: no field, as in an older dump.
    let t = machine(Mx);
    for f in [Some("DISTRIB_RELEASE=25.4\n"), Some("DISTRIB_ID=\n"), None] {
        match f {
            Some(f) => {
                t.file("/etc/lsb-release", f);
            }
            None => std::fs::remove_file(t.p("/etc/lsb-release")).unwrap(),
        }
        assert_eq!(dump(&t).at(&["os", "distrib_id"]), None, "{f:?}");
    }
}

/// Beside a real Debian their GRUB goes to their own directory and nowhere
/// else: with no entry that names a loader, and where Debian's entry started
/// the source or comes first; by an older dump too, and also where
/// EFI/debian has byte copies of their own shim and GRUB, as the same
/// version of Debian's packages makes them.  Nothing touches EFI/debian or
/// the fallback, and every entry of the source's order is made again.
#[test]
fn mx_and_antix_beside_debian_keep_to_their_own_directory() {
    for os in [Mx, Antix] {
        for packages in [SAME, OTHER] {
            let t = beside_debian(os, packages, ROOT);
            for (order, current) in ENTRIES {
                with_entries(&t, os, order, current);
                for v in dumps(&t) {
                    let (bt, notes) = planned(&v, &[]);
                    let what = format!("{os:?} {packages} {order:?} {current}: {bt}\n{notes:?}");
                    assert!(bt.contains(&os.grub_install()), "{what}");
                    assert_eq!(bt.matches("grub-install").count(), 1, "{what}");
                    assert!(!bt.contains("EFI/debian"), "{what}");
                    assert!(!bt.contains("EFI/BOOT"), "{what}");
                    let want: Vec<(String, String)> = order
                        .iter()
                        .filter_map(|n| match n {
                            1 => Some(("debian".into(), DEBIANS.into())),
                            3 => Some((os.label().into(), os.loader())),
                            _ => None,
                        })
                        .collect();
                    assert_eq!(entries_made(&bt), want, "{what}");
                    let over = format!(
                        "GRUB is written to EFI/{}, this system's own directory: ",
                        os.id()
                    );
                    let said = notes.iter().any(|n| {
                        n.starts_with(&over) && n.contains("names EFI/debian, another system's")
                    });
                    let debians = current == 1 || (current != 3 && order.contains(&1));
                    assert_eq!(said, debians, "{what}");
                    assert!(warnings(&notes).is_empty(), "{what}");
                }
            }
        }
    }
}

/// The options change nothing of where it goes.  --removable writes the
/// fallback path, which the user asks for, and still not EFI/debian.
#[test]
fn mx_and_antix_beside_debian_with_options() {
    for os in [Mx, Antix] {
        let t = beside_debian(os, OTHER, ROOT);
        // The fallback is Debian's shim: Debian was there first.
        t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![OTHER; 300]);
        for (order, current) in ENTRIES {
            with_entries(&t, os, order, current);
            for v in dumps(&t) {
                for extra in OPTIONS {
                    let (bt, notes) = planned(&v, extra);
                    let what = format!("{os:?} {order:?} {current} {extra:?}: {bt}\n{notes:?}");
                    let id = format!("--bootloader-id={} ", os.id());
                    assert!(bt.contains(&id), "{what}");
                    assert!(!bt.contains("--bootloader-id=debian"), "{what}");
                    assert!(!bt.contains("EFI/debian"), "{what}");
                    if extra.is_empty() {
                        assert!(!bt.contains("EFI/BOOT"), "{what}");
                    }
                    let none = extra == ["--no-nvram"];
                    assert_eq!(entries_made(&bt).is_empty(), none || order == [2], "{what}");
                    assert!(warnings(&notes).is_empty(), "{what}");
                }
            }
        }
    }
}

/// Alone on the ESP nothing is told apart: the plan and its notes are those
/// of the same machine as a plain Debian, by its lsb-release, GRUB's name and
/// menu, whatever the entries and the options.  (Debian's entry names a
/// loader that isn't there then.)  Nor does a directory of the user's own
/// make it shared.
#[test]
fn a_lone_mx_or_antix_is_planned_as_a_debian() {
    for os in [Mx, Antix] {
        for mine in [false, true] {
            let t = machine(os);
            if mine {
                t.file("/boot/efi/EFI/mine/grubx64.efi", vec![9u8; 400]);
            }
            for (order, current) in ENTRIES.into_iter().chain([(&[4, 3][..], 4), (&[3, 4], 3)]) {
                with_entries(&t, os, order, current);
                let its = dumps(&t);
                named(&t, DEBIANS_NAME, &["Debian GNU/Linux"]);
                let plain = older(&dump(&t));
                named(&t, os.distributor(), &[os.pretty()]);
                for v in its {
                    for extra in OPTIONS {
                        let what = format!("{os:?} {mine} {order:?} {current} {extra:?}");
                        let (a, b) = (plan_of(&v, extra), plan_of(&plain, extra));
                        assert_eq!(plan_text(&a), plan_text(&b), "{what}");
                        assert_eq!(a.notes, b.notes, "{what}");
                        assert_eq!(a.problems, b.problems, "{what}");
                    }
                }
            }
        }
    }
}

/// A real Debian beside MX or antiX, which its os-prober has in its menu too:
/// its own directory as before, and no word of MX.
#[test]
fn a_real_debian_beside_mx_keeps_efi_debian() {
    for os in [Mx, Antix] {
        let t = beside_debian(os, OTHER, ROOT);
        std::fs::remove_file(t.p("/etc/lsb-release")).unwrap();
        let probed = format!("{} (13) (on /dev/vda9)", os.pretty());
        for name in [
            DEBIANS_NAME,
            "GRUB_DISTRIBUTOR=`lsb_release -i -s 2> /dev/null || echo Debian`\n",
            "GRUB_DISTRIBUTOR=\"Debian\"\n",
        ] {
            named(&t, name, &["Debian GNU/Linux", &probed]);
            for (order, current) in [(&[2u8][..], 2), (&[1, 2], 1), (&[1, 3], 3)] {
                with_entries(&t, os, order, current);
                let (bt, notes) = planned(&dump(&t), &[]);
                // (An entry of MX's that started it is followed, as before.)
                let id = if current == 3 { os.id() } else { "debian" };
                assert!(bt.contains(&grub_install(id)), "{order:?}: {bt}");
                assert!(warnings(&notes).is_empty(), "{notes:?}");
            }
        }
        // Not by an os-prober's entry in first place either.
        named(&t, os.distributor(), &[&probed, "Debian GNU/Linux"]);
        with_entries(&t, os, &[1, 2], 1);
        let (bt, _) = planned(&dump(&t), &[]);
        assert!(bt.contains(&grub_install("debian")), "{bt}");
    }
}

/// A directory of the user's own that a boot entry names is followed, beside
/// a Debian too.
#[test]
fn mx_started_from_a_directory_of_its_users() {
    for os in [Mx, Antix] {
        let t = beside_debian(os, OTHER, GONE);
        t.file("/boot/efi/EFI/mine/grubx64.efi", vec![9u8; 400]);
        with_entries(&t, os, &[4, 1, 3], 4);
        for v in dumps(&t) {
            for extra in OPTIONS {
                let (bt, _) = planned(&v, extra);
                assert!(bt.contains("--bootloader-id=mine "), "{extra:?}: {bt}");
                assert!(!bt.contains("EFI/debian"), "{extra:?}: {bt}");
            }
        }
    }
}

/// Any other installer's directory gives way as EFI/debian does: Ubuntu's,
/// Windows's, and those of the other two that say they are Debian.
#[test]
fn mx_beside_another_installers_system() {
    let file = |dir: &str| match dir {
        "Microsoft" => "EFI/Microsoft/Boot/bootmgfw.efi".to_string(),
        _ => format!("EFI/{dir}/shimx64.efi"),
    };
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    for (os, others) in [
        (Mx, ["ubuntu", "Microsoft", "antiX", "Vitruvian"]),
        (Antix, ["ubuntu", "Microsoft", "MX", "Vitruvian"]),
    ] {
        for other in others {
            let t = machine(os);
            t.file(&format!("/boot/efi/{}", file(other)), vec![OTHER; 300]);
            with_entries(&t, os, &[1, 2], 1);
            let path = format!("\\{}", file(other).replace('/', "\\"));
            let (start, size) = GEOM[0];
            t.file(
                &var("Boot0001"),
                efi_load_option(other, 1, start, size, PARTUUIDS[0], &path),
            );
            for v in dumps(&t) {
                let (bt, notes) = planned(&v, &[]);
                assert!(bt.contains(&os.grub_install()), "{other}: {bt}");
                assert!(
                    notes
                        .iter()
                        .any(|n| n.contains(&format!("names EFI/{other}, another system's"))),
                    "{other}: {notes:?}"
                );
                assert_eq!(entries_made(&bt), [(other.to_string(), path.clone())]);
            }
        }
        // With no entry, and the fallback a copy of Ubuntu's shim.
        let t = machine(os);
        t.file("/boot/efi/EFI/ubuntu/shimx64.efi", vec![OTHER; 300])
            .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![OTHER; 300]);
        with_entries(&t, os, &[2], 2);
        for v in dumps(&t) {
            let (bt, notes) = planned(&v, &[]);
            assert!(bt.contains(&os.grub_install()), "{bt}");
            assert!(!bt.contains("EFI/BOOT"), "{bt}");
            assert!(
                notes
                    .iter()
                    .any(|n| n.contains("is a copy of EFI/ubuntu's loader, not renewed")),
                "{notes:?}"
            );
        }
    }
}

/// FAT has no case: EFI/mx is MX's own, spelled as the ESP spells it
/// (grub-install run with no --bootloader-id makes it so).
#[test]
fn mx_in_lower_case() {
    let t = beside_debian(Mx, OTHER, ROOT);
    std::fs::rename(t.p("/boot/efi/EFI/MX"), t.p("/boot/efi/EFI/mx")).unwrap();
    for (order, current) in [(&[2u8][..], 2), (&[1, 2], 1)] {
        with_entries(&t, Mx, order, current);
        for v in dumps(&t) {
            let (bt, _) = planned(&v, &[]);
            assert!(bt.contains(&grub_install("mx")), "{bt}");
        }
    }
}

/// No loader of theirs in their own directory, and one in EFI/debian: whose
/// it is can't be told.  The commands stay, with a WARNING.
#[test]
fn mx_with_no_loader_of_its_own_is_warned() {
    for os in [Mx, Antix] {
        let t = beside_debian(os, OTHER, ROOT);
        std::fs::remove_dir_all(t.p(&format!("/boot/efi/EFI/{}", os.id()))).unwrap();
        for (order, current) in [(&[2u8][..], 2), (&[1, 2], 1)] {
            with_entries(&t, os, order, current);
            for v in dumps(&t) {
                let (bt, notes) = planned(&v, &[]);
                assert!(bt.contains(&grub_install("debian")), "{bt}");
                let w = warnings(&notes);
                assert_eq!(w.len(), 1, "{notes:?}");
                let has = format!(
                    "whose the one in EFI/debian is can't be told. If it is another system's, run grub-install --bootloader-id={} on the source",
                    os.id()
                );
                assert!(w[0].contains(&has), "{w:?}");
            }
        }
        // Theirs again, by an entry that names it: nothing is written over.
        with_entries(&t, os, &[3], 3);
        for v in dumps(&t) {
            let (bt, notes) = planned(&v, &[]);
            assert!(bt.contains(&os.grub_install()), "{bt}");
            assert!(warnings(&notes).is_empty(), "{notes:?}");
        }
    }
}

/// How the two are told, beside a Debian: by `DISTRIB_ID`, unless GRUB has
/// another system's name; without it by the menu's first name and
/// `GRUB_DISTRIBUTOR` together.  In doubt the commands are Debian's, and a
/// WARNING says so.
#[test]
fn mx_is_told_by_what_the_dump_has() {
    let t = beside_debian(Mx, OTHER, ROOT);
    with_entries(&t, Mx, &[1, 2], 1);
    let its = Mx.distributor();
    // DISTRIB_ID, the name lines, the menu's first entry; whether GRUB goes
    // to EFI/MX, and whether there is a WARNING.
    #[rustfmt::skip]
    let cases = [
        (Some("MX"), its, "MX 25.4 Infinity", true, false),
        (Some("mx"), its, "MX 25.4 Infinity", true, false),
        // A name of the user's, or Debian's /etc/default/grub again.
        (Some("MX"), "GRUB_DISTRIBUTOR=\"My PC\"\n", "My PC GNU/Linux", true, false),
        (Some("MX"), DEBIANS_NAME, "Debian GNU/Linux", true, false),
        (Some("MX"), "", "", true, false),
        // Something says that it is another.
        (Some("MX"), "GRUB_DISTRIBUTOR=\"Debian\"\n", "Debian GNU/Linux", false, true),
        (Some("MX"), its, "antiX-26.1 Stephen Kapos", false, true),
        (Some("MX"), "GRUB_DISTRIBUTOR=antiX\n", "My PC", false, true),
        (Some("Debian"), its, "MX 25.4 Infinity", false, true),
        (Some("Debian"), "GRUB_DISTRIBUTOR=\"My PC\"\n", "My PC GNU/Linux", false, false),
        (Some("Debian"), DEBIANS_NAME, "Debian GNU/Linux", false, false),
        (Some("MXLinux"), DEBIANS_NAME, "Debian GNU/Linux", false, false),
        // An older dump, or no /etc/lsb-release.
        (None, its, "MX 25.4 Infinity", true, false),
        (None, "GRUB_DISTRIBUTOR=\"MX\"\n", "MX GNU/Linux", true, false),
        (None, "GRUB_DISTRIBUTOR='MX 25'\n", "MX 25 GNU/Linux", true, false),
        (None, its, "MXLinux 25", false, true),
        (None, its, "", false, true),
        (None, DEBIANS_NAME, "MX 25.4 Infinity", false, true),
        (None, "GRUB_DISTRIBUTOR=\"My PC\"\n", "My PC GNU/Linux", false, true),
        (None, DEBIANS_NAME, "Debian GNU/Linux", false, false),
        (None, "GRUB_DISTRIBUTOR=Debian\n", "Debian GNU/Linux", false, false),
        (None, "", "Debian GNU/Linux", false, false),
    ];
    for (id, name, title, own, warned) in cases {
        let what = format!("{id:?} {name:?} {title:?}");
        match id {
            Some(id) => {
                t.file("/etc/lsb-release", format!("DISTRIB_ID={id}\n"));
            }
            None => {
                let _ = std::fs::remove_file(t.p("/etc/lsb-release"));
            }
        }
        named(&t, name, &[title][usize::from(title.is_empty())..]);
        let v = dump(&t);
        let (bt, notes) = planned(&v, &[]);
        let dir = if own { "MX" } else { "debian" };
        assert!(bt.contains(&grub_install(dir)), "{what}: {bt}");
        let w = warnings(&notes);
        assert_eq!(w.len(), usize::from(warned), "{what}: {notes:?}");
        assert!(
            w.iter().all(|w| w.starts_with(
                "WARNING: GRUB is written to EFI/debian, but this system may be MX Linux"
            )),
            "{what}: {w:?}"
        );
        // Another ID is never MX.
        for (id, version) in [("devuan", "6"), ("ubuntu", "24.04")] {
            let mut v = v.clone();
            set_at(&mut v, &["os", "id"], Value::Str(id.into()));
            set_at(&mut v, &["os", "version_id"], Value::Str(version.into()));
            let notes = plan_of(&v, &[]).notes;
            assert!(!notes.iter().any(|n| n.contains("MX Linux")), "{notes:?}");
        }
    }
    // Where EFI/MX has no loader, or GRUB goes there, nothing is in doubt.
    let _ = std::fs::remove_file(t.p("/etc/lsb-release"));
    named(&t, "GRUB_DISTRIBUTOR=\"My PC\"\n", &["My PC GNU/Linux"]);
    with_entries(&t, Mx, &[3, 1], 3);
    assert!(warnings(&planned(&dump(&t), &[]).1).is_empty());
    with_entries(&t, Mx, &[1, 2], 1);
    std::fs::remove_dir_all(t.p("/boot/efi/EFI/MX")).unwrap();
    assert!(warnings(&planned(&dump(&t), &[]).1).is_empty());
}

/// The other Debian's menu isn't in the backup, by EFI/debian/grub.cfg: the
/// system's own entry goes first, a new one where it had none, as for any
/// system beside another.  Its signed GRUB reads that same file, left as
/// restored, so a WARNING says how to give it its own menu.  Not where the
/// file names its own menu, as its installer leaves it, nor for a GRUB of its
/// own making (no shim), which has its menu's place in itself.
#[test]
fn mx_beside_a_debian_that_is_not_in_the_backup() {
    let debians = ("debian".to_string(), DEBIANS.to_string());
    for os in [Mx, Antix] {
        let t = beside_debian(os, OTHER, GONE);
        let says = format!(
            "copy EFI/{}/grub.cfg over EFI/debian/grub.cfg on the restored ESP",
            os.id()
        );
        for (order, current, label) in [
            (&[1u8, 2][..], 1, os.id()),
            (&[1, 3], 1, os.label()),
            (&[1, 3], 3, os.label()),
            (&[3, 1], 3, os.label()),
        ] {
            with_entries(&t, os, order, current);
            for v in dumps(&t) {
                let (bt, notes) = planned(&v, &[]);
                assert!(bt.contains(&os.grub_install()), "{bt}");
                assert!(!bt.contains("EFI/debian"), "{bt}");
                let own = (label.to_string(), os.loader());
                assert_eq!(entries_made(&bt), [own, debians.clone()], "{order:?}: {bt}");
                let w = warnings(&notes);
                assert_eq!(w.len(), 1, "{notes:?}");
                assert!(w[0].contains(&says) && w[0].contains(GONE), "{w:?}");
                let (bt, notes) = planned(&v, &["--no-nvram"]);
                assert!(entries_made(&bt).is_empty(), "{bt}");
                assert!(
                    warnings(&notes).iter().any(|w| w.contains(&says)),
                    "{notes:?}"
                );
            }
        }
        with_entries(&t, os, &[2], 2);
        assert_eq!(warnings(&planned(&dump(&t), &[]).1).len(), 1);
        std::fs::remove_file(t.p(&format!("/boot/efi/EFI/{}/shimx64.efi", os.id()))).unwrap();
        assert!(warnings(&planned(&dump(&t), &[]).1).is_empty());
    }
}
