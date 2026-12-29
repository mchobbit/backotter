//! MX Linux 25.4 (docs/design/mx.md) and antiX 26.1 (docs/design/antix.md)
//! on UEFI, and what load does where another system shares their ESP.
//!
//! Both have Debian 13's os-release verbatim, and say what they are only in
//! /etc/lsb-release, which their /etc/default/grub takes GRUB's name from.
//! Their installer, gazelle-installer, runs Debian's grub-install with
//! --bootloader-id=MX (antiX), copies EFI/MX/grub.cfg into EFI/debian, where
//! Debian's signed GRUB looks for one when its own directory has none, as
//! EFI/BOOT, and makes a boot entry for EFI/MX's shim (its bootman.cpp).  So a lone MX has an EFI/debian too, with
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
use crate::load::commands::tests::fakes;
use crate::load::commands::{Cmd, GRUB_DEBIAN_STUB};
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
const THIRD_PARTUUID: &str = "0c1f2f5e-6c05-4c3c-9a6d-2f3e0f1a7b11";
const ROOT: &str = "c7e0167e-045d-4460-8ff8-afa22f901778";
/// The other Debian's /boot, on no disk of the backup.
const GONE: &str = "11112222-3333-4444-5555-666677778888";
/// The same as a ZFS pool's UUID in a grub.cfg, which load doesn't look for.
const GONE_POOL: &str = "1122334455667788";
/// Each partition's start and size in sectors.
const GEOM: [(u64, u64); 2] = [(2048, 71680), (73728, 65536)];
const DISK_SECTORS: u64 = 73728 + 65536 + 2048;
/// The other Debian's /boot on the same disk (`with_debians_boot`), after
/// `GEOM`'s partitions.
const DEBIANS_BOOT: (u64, u64) = (73728 + 65536, 65536);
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
    machine_on(os, None)
}

/// `machine`, with an ext4 of UUID THIRD on `DEBIANS_BOOT`, mounted nowhere.
fn machine_on(os: Os, third: Option<&str>) -> Tree {
    let t = Tree::new(&format!("scn-mx-{os:?}"));
    let more = third.map_or(0, |_| DEBIANS_BOOT.1);
    let mut img = vec![0u8; (DISK_SECTORS + more) as usize * 512];
    assert_eq!(img.len(), (69 + more as usize / 2048) * MIB);
    let part = |i: usize, ty| {
        let (start, n) = GEOM[i];
        (ty, PARTUUIDS[i], start, start + n - 1, 0, "")
    };
    let mut parts = vec![part(0, ESP), part(1, LINUX)];
    let (start, n) = DEBIANS_BOOT;
    if third.is_some() {
        parts.push((LINUX, THIRD_PARTUUID, start, start + n - 1, 0, ""));
    }
    let spec = GptSpec {
        disk_guid: DISK_GUID,
        parts,
    };
    write_gpt(&mut img, 512, &spec);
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
    if let Some(uuid) = third {
        root[1024 + 104..1024 + 120].copy_from_slice(&uuid_bytes(uuid));
        put(&mut img, DEBIANS_BOOT.0 as usize, &root);
    }
    t.disk("vda", "253:0", &img, 512);
    let all = GEOM.iter().chain(third.map(|_| &DEBIANS_BOOT));
    for (i, (start, n)) in all.enumerate() {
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

fn is_stub_step(c: &Cmd) -> bool {
    c.argv.iter().any(|a| a == GRUB_DEBIAN_STUB)
}

/// V's plan with EXTRA, which must have no problem: its boot stage's
/// commands, but for the step that may correct EFI/debian/grub.cfg
/// (`stub_args`), and its notes.
fn planned(v: &Value, extra: &[&str]) -> (String, Vec<String>) {
    let b = plan_of(v, extra);
    assert!(b.problems.is_empty(), "{extra:?}: {:?}", b.problems);
    let steps = b.stage(Stage::Boot).iter().filter(|c| !is_stub_step(c));
    (
        commands(&steps.map(Cmd::shell).collect::<String>()),
        b.notes,
    )
}

/// The arguments of the step that may correct EFI/debian/grub.cfg in V's plan
/// with EXTRA: at most one, after the last that installs GRUB.
fn stub_args(v: &Value, extra: &[&str]) -> Option<Vec<String>> {
    let b = plan_of(v, extra);
    let steps = b.stage(Stage::Boot);
    let at = steps.iter().position(is_stub_step)?;
    assert_eq!(steps.iter().filter(|c| is_stub_step(c)).count(), 1);
    let grub = |c: &Cmd| c.shell().contains("--bootloader-id=");
    assert!(steps[..at].iter().any(grub) && !steps[at + 1..].iter().any(grub));
    assert_eq!(steps[at].argv[..4], ["sh", "-c", GRUB_DEBIAN_STUB, "sh"]);
    assert!(steps[at].warns);
    Some(steps[at].argv[4..].to_vec())
}

const ESP_HERE: &str = "/mnt/bko-target/boot/efi";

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
                        // (EFI/debian/grub.cfg names their own menu.)
                        n.starts_with(&over)
                            && n.contains("names EFI/debian, which may be another system's")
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

/// Both of T's plans with EXTRA: the boot stage's commands and the notes.
fn both(t: &Tree, extra: &[&str]) -> [(String, Vec<String>); 2] {
    dumps(t).map(|v| planned(&v, extra))
}

/// The other Debian's menu isn't in the backup, by EFI/debian/grub.cfg: the
/// system's own entry goes first, a new one where it had none, as for any
/// system beside another.  That is enough: a GRUB 2.12 started from EFI/MX
/// reads the grub.cfg that grub-install writes there.  So for a directory of
/// the user's own, where nothing touches EFI/debian.
#[test]
fn an_entry_for_their_own_directory_needs_no_debian() {
    let debians = ("debian".to_string(), DEBIANS.to_string());
    let quiet = |notes: &[String]| {
        assert!(warnings(notes).is_empty(), "{notes:?}");
    };
    for os in [Mx, Antix] {
        let t = beside_debian(os, OTHER, GONE);
        for (order, current, label) in [
            (&[1u8, 2][..], 1, os.id()),
            (&[1, 3], 1, os.label()),
            (&[1, 3], 3, os.label()),
            (&[3, 1], 3, os.label()),
        ] {
            with_entries(&t, os, order, current);
            for extra in [&[][..], &["--reformat", "/=xfs"]] {
                for (bt, notes) in both(&t, extra) {
                    assert!(bt.contains(&os.grub_install()), "{bt}");
                    assert!(!bt.contains("EFI/debian"), "{bt}");
                    let own = (label.to_string(), os.loader());
                    assert_eq!(entries_made(&bt), [own, debians.clone()], "{order:?}: {bt}");
                    quiet(&notes);
                }
            }
        }
        t.file("/boot/efi/EFI/mine/shimx64.efi", vec![2u8; 300])
            .file("/boot/efi/EFI/mine/grubx64.efi", vec![3u8; 400]);
        with_entries(&t, os, &[1, 4], 4);
        for (bt, notes) in both(&t, &[]) {
            assert!(bt.contains(&grub_install("mine")), "{bt}");
            quiet(&notes);
            assert!(!notes.iter().any(|n| n.contains("grub.cfg")), "{notes:?}");
        }
    }
}

/// Where the fallback starts the machine, its signed GRUB, their own, finds no
/// grub.cfg in EFI/BOOT and reads EFI/debian's, whose menu isn't in the backup,
/// and which load can't correct, not knowing what it names: a WARNING, with the command for the entry that needs no EFI/debian.  With no
/// entry, with none made (--no-nvram), and with one for EFI/BOOT.  With
/// shim's fallback program there, it is that which may start EFI/debian's.
#[test]
fn their_own_fallback_that_reads_debians_file_is_warned() {
    let reads = "with no grub.cfg in EFI/BOOT it reads EFI/debian/grub.cfg, left as restored, and its menu is on the filesystem";
    let picks = "starts EFI/BOOT/fbx64.efi, which makes a boot entry for each directory that has a BOOTX64.CSV";
    for os in [Mx, Antix] {
        let t = beside_debian(os, OTHER, GONE_POOL);
        let nvram: &[&str] = &["--no-nvram"];
        let removable: &[&str] = &["--removable"];
        let one = |extra: &[&str], says: &[&str]| {
            for (_, notes) in both(&t, extra) {
                let w = warnings(&notes);
                assert_eq!(w.len(), 1, "{extra:?}: {notes:?}");
                assert!(says.iter().all(|x| w[0].contains(x)), "{says:?}: {w:?}");
            }
        };
        let none = |extra: &[&str]| {
            for (_, notes) in both(&t, extra) {
                assert!(warnings(&notes).is_empty(), "{extra:?}: {notes:?}");
            }
        };
        let make = format!("--label {} --loader '{}'", os.id(), os.loader());
        for says in [picks, reads] {
            for (order, extra) in [
                (&[2u8][..], &[][..]),
                (&[2], removable),
                (&[3, 1], nvram),
                (&[1, 3], nvram),
            ] {
                with_entries(&t, os, order, order[0]);
                one(extra, &[says, GONE_POOL, &make]);
            }
            // (An entry for EFI/BOOT.)
            with_entries(&t, os, &[4, 3], 3);
            own_entry(&t, 4, "disk", "\\EFI\\BOOT\\BOOTX64.EFI");
            one(
                &[],
                &[
                    says,
                    GONE_POOL,
                    "starts anything is for EFI/BOOT",
                    "put it first",
                ],
            );
            with_entries(&t, os, &[3, 1], 3);
            none(&[]);
            let _ = std::fs::remove_file(t.p("/boot/efi/EFI/BOOT/fbx64.efi"));
        }
        // Not with a grub.cfg in EFI/BOOT, nor where EFI/debian's is good.
        with_entries(&t, os, &[2], 2);
        t.file("/boot/efi/EFI/BOOT/grub.cfg", stub(ROOT));
        none(&[]);
        std::fs::remove_file(t.p("/boot/efi/EFI/BOOT/grub.cfg")).unwrap();
        t.file("/boot/efi/EFI/debian/grub.cfg", stub(ROOT));
        none(&[]);
        // Nor for an unsigned GRUB, which has its menu's place in itself.
        t.file("/boot/efi/EFI/debian/grub.cfg", stub(GONE_POOL))
            .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![3u8; 400]);
        std::fs::remove_file(t.p(&format!("/boot/efi/EFI/{}/shimx64.efi", os.id()))).unwrap();
        one(&[], &[reads]);
        let kept: String = PACKAGES
            .iter()
            .filter(|(n, _)| !n.ends_with("-signed"))
            .map(|(n, v)| format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"))
            .collect();
        t.file("/var/lib/dpkg/status", kept);
        none(&[]);
    }
}

/// No entry names a loader, so the firmware starts the fallback, which is
/// Debian's shim, and Debian's menu isn't in the backup, nor can load correct
/// EFI/debian/grub.cfg: nothing starts the system.  One WARNING, with the command, whether its own GRUB has a shim or
/// not.
#[test]
fn mx_that_only_debians_fallback_starts_is_warned() {
    for os in [Mx, Antix] {
        let own = os.id();
        let t = beside_debian(os, OTHER, GONE_POOL);
        t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![OTHER; 300]);
        with_entries(&t, os, &[2], 2);
        let makes = format!("--label {own} --loader '{}'", os.loader());
        for (_, notes) in both(&t, &[]) {
            let w = warnings(&notes);
            assert!(w.len() == 1 && w[0].contains(&makes), "{notes:?}");
        }
        std::fs::remove_file(t.p(&format!("/boot/efi/EFI/{own}/shimx64.efi"))).unwrap();
        let says = format!("--label {own} --loader '\\EFI\\{own}\\grubx64.efi'");
        for (order, extra) in [
            (&[2u8][..], &[][..]),
            (&[2], &["--no-nvram"]),
            (&[3], &["--no-nvram"]),
        ] {
            with_entries(&t, os, order, order[0]);
            if order == [3] {
                // Its entry is for its GRUB, and isn't made.
                own_entry(&t, 3, own, &format!("\\EFI\\{own}\\grubx64.efi"));
            }
            for (bt, notes) in both(&t, extra) {
                assert!(bt.contains(&os.grub_install()), "{bt}");
                let w = warnings(&notes);
                assert_eq!(w.len(), 1, "{order:?} {extra:?}: {notes:?}");
                assert!(
                    w[0].starts_with("WARNING: this system may not start by itself")
                        && w[0].contains("a copy of EFI/debian's loader, another system's")
                        && w[0].contains(GONE_POOL)
                        && w[0].contains(&says),
                    "{w:?}"
                );
            }
        }
        // Not where an entry of its own is made, or where Debian's menu comes
        // back.
        with_entries(&t, os, &[3], 3);
        own_entry(&t, 3, own, &format!("\\EFI\\{own}\\grubx64.efi"));
        for (_, notes) in both(&t, &[]) {
            assert!(warnings(&notes).is_empty(), "{notes:?}");
        }
        with_entries(&t, os, &[2], 2);
        t.file("/boot/efi/EFI/debian/grub.cfg", stub(ROOT));
        for (_, notes) in both(&t, &[]) {
            assert!(warnings(&notes).is_empty(), "{notes:?}");
        }
    }
}

/// Boot entry N, there already, made LABEL's for FILE.
fn own_entry(t: &Tree, n: u8, label: &str, file: &str) {
    let (start, size) = GEOM[0];
    let var = format!(
        "/sys/firmware/efi/efivars/Boot000{n}-{}",
        crate::efi::GLOBAL
    );
    t.file(
        &var,
        efi_load_option(label, 1, start, size, PARTUUIDS[0], file),
    );
}

/// Alone on the ESP, with Debian's /etc/default/grub and the GRUB that a plain
/// grub-install then put in EFI/debian, which started it.  The dump can't tell
/// it from a Debian's, so GRUB goes to EFI/MX; the note says only that
/// EFI/debian may be another system's, and with a --reformat, after which an
/// old GRUB can't read /boot, a WARNING says what to do.
#[test]
fn a_lone_mx_with_its_own_grub_in_efi_debian() {
    let old = |notes: &[String]| {
        let is = "WARNING: --reformat: the first entry in the boot order that starts anything starts \\EFI\\debian\\grubx64.efi";
        notes.iter().filter(|n| n.starts_with(is)).count()
    };
    for os in [Mx, Antix] {
        let t = machine(os);
        named(&t, DEBIANS_NAME, &["Debian GNU/Linux"]);
        t.file("/boot/efi/EFI/debian/grubx64.efi", vec![9u8; 400]);
        // The source's current entry: Debian's directory's, or its own.
        for current in [1, 3] {
            with_entries(&t, os, &[1, 3], current);
            own_entry(&t, 1, "debian", "\\EFI\\debian\\grubx64.efi");
            let v = dump(&t);
            let (bt, notes) = planned(&v, &[]);
            assert!(bt.contains(&os.grub_install()), "{bt}");
            assert!(warnings(&notes).is_empty(), "{notes:?}");
            let may = notes
                .iter()
                .any(|n| n.contains("names EFI/debian, which may be another system's"));
            assert_eq!(may, current == 1, "{notes:?}");
            assert!(
                !notes
                    .iter()
                    .any(|n| n.contains("names EFI/debian, another")),
                "{notes:?}"
            );
            let (_, notes) = planned(&v, &["--reformat", "/=xfs"]);
            assert_eq!(old(&notes), 1, "{notes:?}");
            assert_eq!(warnings(&notes).len(), 1, "{notes:?}");
        }
        // Not where its own entry goes first, nor through a shim, whose
        // signed GRUB reads any type.
        with_entries(&t, os, &[3, 1], 1);
        own_entry(&t, 1, "debian", "\\EFI\\debian\\grubx64.efi");
        assert_eq!(old(&planned(&dump(&t), &["--reformat", "/=xfs"]).1), 0);
        let t = beside_debian(os, OTHER, ROOT);
        with_entries(&t, os, &[1, 3], 1);
        assert_eq!(old(&planned(&dump(&t), &["--reformat", "/=xfs"]).1), 0);
        // Another's for certain, by the menu it names.
        t.file("/boot/efi/EFI/debian/grub.cfg", stub(GONE));
        own_entry(&t, 1, "debian", "\\EFI\\debian\\grubx64.efi");
        let (_, notes) = planned(&dump(&t), &["--reformat", "/=xfs"]);
        assert_eq!(old(&notes), 0);
        assert!(
            notes
                .iter()
                .any(|n| n.contains("names EFI/debian, another system's")),
            "{notes:?}"
        );
    }
}

/// What is surely MX isn't said to be VitruvianOS, whatever its user calls it
/// and whoever else is on the ESP.
#[test]
fn a_sure_mx_isnt_said_to_be_vitruvianos() {
    let t = beside_debian(Mx, OTHER, ROOT);
    t.file("/boot/efi/EFI/Vitruvian/grubx64.efi", vec![9u8; 400]);
    named(&t, "GRUB_DISTRIBUTOR=\"My PC\"\n", &["My PC GNU/Linux"]);
    with_entries(&t, Mx, &[1, 2], 1);
    let v = dump(&t);
    let (bt, notes) = planned(&v, &[]);
    assert!(bt.contains(&Mx.grub_install()), "{bt}");
    assert!(warnings(&notes).is_empty(), "{notes:?}");
    // In an older dump it may be either.
    let notes = planned(&older(&v), &[]).1;
    assert!(
        notes.iter().any(|n| n.contains("may be VitruvianOS")),
        "{notes:?}"
    );
}

/// Two limits (docs/design/mx.md).  MX's loader on a second ESP alone doesn't
/// count: GRUB goes over EFI/debian's on /boot/efi, with a WARNING.  And a real
/// Debian with a name of its user's own gets the "may be MX" WARNING, since a
/// new dump of it has no more to say than an older one.
#[test]
fn the_limits_that_only_a_warning_covers() {
    let t = beside_debian(Mx, OTHER, ROOT);
    with_entries(&t, Mx, &[1, 2], 1);
    let mut v = dump(&t);
    let mut second = v.at(&["boot", "esps", "0"]).unwrap().clone();
    let in_mx = |f: &Value, yes: bool| s(f, &["path"]).starts_with("EFI/MX/") == yes;
    for (esp, yes) in [
        (&mut second, true),
        (v.at_mut(&["boot", "esps", "0"]).unwrap(), false),
    ] {
        let Some(Value::Arr(files)) = esp.at_mut(&["contents", "files"]) else {
            panic!("no files")
        };
        files.retain(|f| in_mx(f, yes));
        assert!(!files.is_empty());
    }
    set_at(
        &mut second,
        &["mounted_at"],
        Value::Str("/boot/efi2".into()),
    );
    set_at(&mut second, &["device"], Value::Str("vdb1".into()));
    if let Some(Value::Arr(esps)) = v.at_mut(&["boot", "esps"]) {
        esps.push(second);
    }
    let b = plan_of(&v, &[]);
    let bt = commands(&stage(&b, Stage::Boot));
    assert!(bt.contains(&grub_install("debian")), "{bt}");
    let w = warnings(&b.notes);
    assert!(
        w.iter()
            .any(|w| w.contains("GRUB is written to EFI/debian, over the loader that is there")),
        "{w:?}"
    );

    std::fs::remove_file(t.p("/etc/lsb-release")).unwrap();
    named(&t, "GRUB_DISTRIBUTOR=\"My PC\"\n", &["My PC GNU/Linux"]);
    let (bt, notes) = planned(&dump(&t), &[]);
    assert!(bt.contains(&grub_install("debian")), "{bt}");
    let w = warnings(&notes);
    assert!(w.len() == 1 && w[0].contains("may be MX Linux"), "{w:?}");
}

/// Every plan for MX and antiX beside another system has the step that may
/// correct EFI/debian/grub.cfg, with the ESP and their directory as the ESP
/// spells it, whatever the entries and the options: the script decides.
/// No plan has it for one alone, for a directory of the user's own, nor for a
/// real Debian.
#[test]
fn only_a_shared_mx_or_antix_may_correct_debians_file() {
    for os in [Mx, Antix] {
        let want = Some(vec![ESP_HERE.to_string(), os.id().to_string()]);
        for menu in [ROOT, GONE, GONE_POOL] {
            let t = beside_debian(os, OTHER, menu);
            for (order, current) in ENTRIES.into_iter().step_by(3) {
                with_entries(&t, os, order, current);
                for v in dumps(&t) {
                    for extra in OPTIONS {
                        assert_eq!(stub_args(&v, extra), want, "{menu} {order:?} {extra:?}");
                    }
                }
            }
        }
        let t = beside_debian(os, OTHER, GONE);
        let lower = os.id().to_lowercase();
        let dir = |d: &str| t.p(&format!("/boot/efi/EFI/{d}"));
        std::fs::rename(dir(os.id()), dir(&lower)).unwrap();
        with_entries(&t, os, &[1, 2], 1);
        assert_eq!(stub_args(&dump(&t), &[]).unwrap()[1], lower);

        // The user's own directory; a real Debian; a system in doubt.
        let t = beside_debian(os, OTHER, GONE);
        t.file("/boot/efi/EFI/mine/grubx64.efi", vec![9u8; 400]);
        with_entries(&t, os, &[4, 1, 3], 4);
        assert_eq!(stub_args(&dump(&t), &[]), None);
        with_entries(&t, os, &[1, 2], 1);
        assert!(stub_args(&dump(&t), &[]).is_some());
        named(&t, DEBIANS_NAME, &["Debian GNU/Linux"]);
        assert_eq!(stub_args(&older(&dump(&t)), &[]), None);
        // Alone, with an EFI/debian/grub.cfg that leads anywhere.
        for menu in [ROOT, GONE] {
            let t = machine(os);
            t.file("/boot/efi/EFI/debian/grub.cfg", stub(menu));
            for (order, current) in ENTRIES.into_iter().step_by(3) {
                with_entries(&t, os, order, current);
                for v in dumps(&t) {
                    for extra in OPTIONS {
                        assert_eq!(stub_args(&v, extra), None);
                    }
                }
            }
        }
    }
}

/// What the plan says where EFI/debian/grub.cfg leads to a filesystem that
/// isn't restored: a note, no WARNING, however the machine starts, since every
/// signed GRUB then starts this system.  Nothing where it leads to one that is.
#[test]
fn a_file_that_load_corrects_needs_no_warning() {
    for os in [Mx, Antix] {
        let own = os.id();
        let says = format!(
            "EFI/debian/grub.cfg: its menu is on the filesystem {GONE}, which load doesn't make. After grub-install it gets the content of EFI/{own}/grub.cfg"
        );
        let noted = |notes: &[String]| notes.iter().filter(|n| n.starts_with(&says)).count();
        for debians_fallback in [false, true] {
            let t = beside_debian(os, OTHER, GONE);
            if debians_fallback {
                t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![OTHER; 300]);
            }
            for (order, current) in ENTRIES.into_iter().step_by(2) {
                with_entries(&t, os, order, current);
                for extra in OPTIONS {
                    for (_, notes) in both(&t, extra) {
                        let what = format!("{order:?} {extra:?}: {notes:?}");
                        assert!(warnings(&notes).is_empty(), "{what}");
                        assert_eq!(noted(&notes), 1, "{what}");
                        let first = notes.iter().find(|n| n.contains("is made first"));
                        assert!(
                            first.is_none_or(|n| n.ends_with(
                                "EFI/debian's files left as they are, but for its grub.cfg"
                            )),
                            "{what}"
                        );
                    }
                }
            }
            t.file("/boot/efi/EFI/debian/grub.cfg", stub(ROOT));
            for (_, notes) in both(&t, &[]) {
                assert_eq!(noted(&notes), 0, "{notes:?}");
            }
        }
        // Debian's GRUB without its shim may not be the signed one, which has
        // its menu's place in itself: the WARNING stays.
        let t = beside_debian(os, OTHER, GONE);
        t.file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![OTHER + 1; 400]);
        with_entries(&t, os, &[2], 2);
        for (_, notes) in both(&t, &[]) {
            assert_eq!((warnings(&notes).len(), noted(&notes)), (1, 1), "{notes:?}");
        }
    }
}

/// The usual dual boot: the other Debian's /boot is on the same disk and was
/// mounted nowhere, so load makes it empty, with its UUID.  The step gets both,
/// so that it doesn't take that one for Debian's.  One that was mounted is in
/// the backup, and isn't given.
#[test]
fn a_debian_that_load_makes_empty_isnt_restored() {
    for os in [Mx, Antix] {
        let t = machine_on(os, Some(GONE));
        debians_loaders(&t, "debian", GONE, OTHER);
        with_entries(&t, os, &[1, 2], 1);
        let both_args = [ESP_HERE, os.id()].map(String::from);
        let mut made = both_args.to_vec();
        made.extend([GONE.to_string(), "/dev/vda3".to_string()]);
        for v in dumps(&t) {
            assert_eq!(stub_args(&v, &[]), Some(made.clone()));
            let (_, notes) = planned(&v, &[]);
            assert!(warnings(&notes).is_empty(), "{notes:?}");
            assert!(
                notes.iter().any(|n| n
                    .starts_with("EFI/debian/grub.cfg: its menu was on vda3 (ext4), made empty")),
                "{notes:?}"
            );
        }
        let info = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        t.file(
            "/proc/self/mountinfo",
            info + "30 26 253:3 / /mnt/debian rw,noatime shared:4 - ext4 /dev/vda3 rw\n",
        );
        for v in dumps(&t) {
            assert_eq!(stub_args(&v, &[]), Some(both_args.to_vec()));
            let (_, notes) = planned(&v, &[]);
            assert!(!notes.iter().any(|n| n.starts_with("EFI/debian/grub.cfg")));
        }
    }
}

/// Debian 12's signed GRUB, 2.06, reads EFI/debian/grub.cfg alone, whatever
/// started it (MX 23, antiX 23): their own entry isn't enough then.  Where load
/// corrects the file there is no WARNING; where it can't, there is one, with
/// the copy to make, and for a version that the dump doesn't have too.
#[test]
fn an_older_grub_needs_debians_file_from_anywhere() {
    let status = |version: Option<&str>| -> String {
        PACKAGES
            .iter()
            .filter_map(|(n, v)| match (*n, version) {
                ("grub-efi-amd64-signed", None) => None,
                ("grub-efi-amd64-signed", Some(v)) => Some((*n, v)),
                _ => Some((*n, *v)),
            })
            .map(|(n, v)| format!("Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"))
            .collect()
    };
    for os in [Mx, Antix] {
        for (version, old) in [
            (Some("1+2.06+13+deb12u1"), true),
            (None, true),
            (Some("1+2.12+9"), false),
            (Some("1+2.12+9+deb13u4"), false),
            (Some("1+2.14+1"), false),
        ] {
            for menu in [GONE, GONE_POOL, ROOT] {
                let t = beside_debian(os, OTHER, menu);
                t.file("/var/lib/dpkg/status", status(version));
                for order in [[3u8, 1], [1, 2]] {
                    with_entries(&t, os, &order, order[0]);
                    let (_, notes) = planned(&dump(&t), &[]);
                    let what = format!("{version:?} {menu} {order:?}: {notes:?}");
                    let w = warnings(&notes);
                    assert_eq!(w.len(), usize::from(old && menu == GONE_POOL), "{what}");
                    let copy = format!("copy EFI/{}/grub.cfg over it", os.id());
                    assert!(
                        w.iter()
                            .all(|w| w.contains(&copy) && w.contains("only EFI/debian/grub.cfg")),
                        "{what}"
                    );
                }
            }
        }
    }
}

/// `GRUB_DEBIAN_STUB` run by sh as the plan has it, on an ESP in a scratch
/// directory whose path needs quoting, with a blkid and a sysfs that show DISKS
/// (UUID, device, type, whether something is open on it).
struct Esp {
    dir: crate::testutil::TempDir,
    argv: Vec<String>,
    disks: Vec<(&'static str, &'static str, &'static str, bool)>,
    /// Other programs than `run`'s: a sysfs or an LVM that says otherwise.
    more: Vec<(&'static str, &'static str)>,
}

/// A LUKS container that the other Debian's /boot is in.
const LUKS: &str = "aaaabbbb-cccc-dddd-eeee-ffff00001111";
/// A sysfs where every device is active: `cat`'s part of it.
const SYSFS: &str = "case \"$1\" in */size) echo 2048 ;; */md0/md/array_state) echo active ;; */dm-*/dm/suspended) echo 0 ;; *) exit 1 ;; esac";
/// More of the fakes: MV and CP replace those programs.
#[derive(Default)]
struct With<'a> {
    mv: Option<&'a str>,
    cp: Option<&'a str>,
    blkid: Option<&'a str>,
}

impl Esp {
    /// EFI/debian/grub.cfg being FILE; MADE: what load made empty.
    fn new(file: &str, made: &[&str]) -> Self {
        let dir = crate::testutil::TempDir::new("mxstub");
        let esp = dir.path().join("it's a \"$HOME\" `esp` *");
        let mut argv = ["sh", "-c", GRUB_DEBIAN_STUB, "sh"]
            .map(String::from)
            .to_vec();
        argv.extend([esp.to_str().unwrap().to_string(), "MX".to_string()]);
        argv.extend(made.iter().map(ToString::to_string));
        for d in ["debian", "MX", "BOOT"] {
            std::fs::create_dir_all(esp.join("EFI").join(d)).unwrap();
        }
        let e = Self {
            dir,
            argv,
            disks: vec![(ROOT, "/dev/vda2", "ext4", false)],
            more: Vec::new(),
        };
        e.write("debian/grub.cfg", file);
        for f in [
            "debian/shimx64.efi",
            "debian/grubx64.efi",
            "BOOT/grubx64.efi",
        ] {
            e.write(f, f);
        }
        e.write("MX/grub.cfg", &stub(ROOT));
        e
    }

    fn at(&self, f: &str) -> std::path::PathBuf {
        std::path::Path::new(&self.argv[4]).join("EFI").join(f)
    }

    fn write(&self, f: &str, text: &str) {
        std::fs::write(self.at(f), text).unwrap();
    }

    fn debians(&self) -> String {
        std::fs::read_to_string(self.at("debian/grub.cfg")).unwrap()
    }

    /// Every file below EFI/ but EFI/debian/grub.cfg, with its content.
    fn rest(&self) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        for d in std::fs::read_dir(self.at("")).unwrap().flatten() {
            for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() {
                let p = f.path();
                if p != self.at("debian/grub.cfg") {
                    let text = std::fs::read(&p).unwrap_or_default();
                    out.push((p.to_str().unwrap().to_string(), text));
                }
            }
        }
        out.sort();
        out
    }

    /// Runs the step: its exit status, standard output and standard error.
    fn run(&self, with: &With<'_>) -> (Option<i32>, String, String) {
        let table: String = self
            .disks
            .iter()
            .map(|(u, d, ty, _)| format!("{u} {d} {ty}\n"))
            .collect();
        let open: String = self
            .disks
            .iter()
            .filter(|(.., open)| *open)
            .map(|(_, d, ty, _)| {
                let holder = match *ty {
                    "linux_raid_member" => "md0",
                    "bcache" => "bcache0",
                    _ => "dm-0",
                };
                let name = d.rsplit('/').next().unwrap();
                format!("/sys/class/block/{name}/holders) echo {holder} ;; ")
            })
            .collect();
        let blkid = format!(
            "t='{table}'\n[ \"$1 $2\" = '-c /dev/null' ] || exit 4\ncase \"$3 $4 $5\" in '-o device -t') r=$(printf %s \"$t\" | awk -v u=\"${{6#UUID=}}\" '$1 == u {{ print $2 }}'); [ -n \"$r\" ] || exit 2; echo \"$r\" ;; '-s TYPE ') printf %s \"$t\" | awk '{{ print $2 \": TYPE=\\\"\" $3 \"\\\"\" }}' ;; *) exit 4 ;; esac"
        );
        let mut all = vec![
            ("blkid", with.blkid.map_or(blkid, String::from)),
            (
                "ls",
                format!("[ \"$1\" = -A ] || exit 2; case \"$2\" in {open}*) exit 2 ;; esac"),
            ),
            ("cat", SYSFS.into()),
            ("dd", "exit 0".into()),
            ("pvs", "echo '  vg0'".into()),
            ("lvs", "printf '  root active\\n  boot active\\n'".into()),
        ];
        all.extend(self.more.iter().map(|(p, x)| (*p, (*x).to_string())));
        all.extend(with.mv.map(|x| ("mv", x.to_string())));
        all.extend(with.cp.map(|x| ("cp", x.to_string())));
        let bin = fakes(self.dir.path(), &all);
        let o = std::process::Command::new("/bin/sh")
            .args(&self.argv[1..])
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .output()
            .unwrap();
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        (o.status.code(), text(&o.stdout), text(&o.stderr))
    }

    /// Runs it, and it leaves every file as it was: SAYS is in its warning, or
    /// with QUIET in what goes to the log alone.
    fn leaves_all(&self, quiet: bool, says: &str) {
        let (file, rest) = (self.debians(), self.rest());
        let (st, out, err) = self.run(&With::default());
        assert_eq!(st, Some(0), "{out}{err}");
        assert_eq!(err.is_empty(), quiet, "{says}: {out}{err}");
        assert!(
            quiet || err.starts_with("warning: ") && err.lines().count() == 1,
            "{err}"
        );
        assert!([out, err].concat().contains(says), "{says}");
        assert_eq!((self.debians(), self.rest()), (file, rest), "{says}");
    }

    /// Runs it, and EFI/debian/grub.cfg alone changes, to EFI/MX's.
    fn corrects(&self) {
        let rest = self.rest();
        let (st, out, err) = self.run(&With::default());
        assert_eq!(st, Some(0), "{out}{err}");
        assert!(
            err.contains("it now has the content of EFI/MX/grub.cfg"),
            "{out}{err}"
        );
        assert_eq!((self.debians(), self.rest()), (stub(ROOT), rest));
        // Again: nothing to do.
        self.leaves_all(true, "is the same as EFI/MX/grub.cfg");
    }
}

/// The step on each kind of file and disks: what it replaces and what it
/// leaves byte for byte.
#[test]
fn debians_file_is_corrected_only_where_its_debian_is_gone() {
    // On no disk; in upper case; as other GRUBs write it; behind a LUKS
    // container that is on no disk either.
    let luks = LUKS.replace('-', "");
    for file in [
        stub(GONE),
        stub(&GONE.replace('1', "A")),
        stub(GONE).replace(" root ", " root hd0,gpt2 "),
        stub(GONE).replace('\n', "\r\n"),
        format!(
            "# by hand\n\nsearch --no-floppy --fs-uuid --set=root --hint-bios=hd0,gpt3 {GONE}\nset prefix=($root)/grub\nconfigfile $prefix/grub.cfg\n"
        ),
        format!("cryptomount -u {luks}\n{}", stub(GONE)),
    ] {
        Esp::new(&file, &[]).corrects();
    }
    // Load made it with nothing in it.
    let mut e = Esp::new(&stub(GONE), &[LUKS, "-", GONE, "/dev/vda3"]);
    e.disks.push((GONE, "/dev/vda3", "ext4", false));
    e.corrects();
    // A container that was closed is gone with its partition's start.
    let locked = format!("cryptomount -u {luks}\n{}", stub(GONE));
    Esp::new(&locked, &[LUKS, "-"]).corrects();
    // Volumes and arrays that are open hide nothing.
    let mut e = Esp::new(&stub(GONE), &[]);
    e.disks.extend([
        ("a", "/dev/vda5", "LVM2_member", true),
        ("b", "/dev/vda6", "linux_raid_member", true),
        ("c", "/dev/vda7", "zfs_member", false),
    ]);
    e.corrects();

    // Its filesystem is there: restored, this system's own, or on another disk
    // of the machine, also beside an empty one that load made.
    Esp::new(&(stub(ROOT) + "\n"), &[]).leaves_all(true, "which is on /dev/vda2: left as restored");
    let mut e = Esp::new(&stub(GONE), &[GONE, "/dev/vda3"]);
    e.disks.push((GONE, "/dev/sdb2", "ext4", false));
    let mut other = Esp::new(&stub(GONE), &[LUKS, "-"]);
    other.disks.clone_from(&e.disks);
    other.leaves_all(true, "which is on /dev/sdb2: left as restored");
    // (The source's old disk, still attached: said, with the command, since
    // that disk may go.)
    let copy = "run in the ESP's directory: cp EFI/MX/grub.cfg EFI/debian/grub.cfg";
    for new_too in [false, true] {
        if new_too {
            e.disks.push((GONE, "/dev/vda3", "ext4", false));
        }
        let (_, _, err) = e.run(&With::default());
        assert!(err.contains(copy), "{err}");
        e.leaves_all(
            false,
            "which is on /dev/sdb2, and not only in what load made empty",
        );
    }
    // So is the container that it is in, locked.
    let mut e = Esp::new(&locked, &[]);
    e.disks.push((LUKS, "/dev/sdb3", "crypto_LUKS", false));
    e.leaves_all(true, "which is on /dev/sdb3: left as restored");

    // It can't be told.
    for (ty, at) in [
        ("LVM2_member", "/dev/sdb4"),
        ("linux_raid_member", "/dev/sdb5"),
        ("bcache", "/dev/sdb6"),
    ] {
        let mut e = Esp::new(&stub(GONE), &[]);
        e.disks.push(("a", at, ty, false));
        e.leaves_all(false, &format!("the array on {at}, which aren't all open"));
    }
    let half = stub(GONE);
    for file in [
        "",
        "\n",
        "set timeout=5\n",
        // Half a file, a pool's UUID, two filesystems, one of them unknown, a
        // menu of the user's, and a partition by its number.
        &half[..half.len() - 20],
        &half[..30],
        &stub(GONE_POOL),
        &format!("search.fs_uuid ABCD-1234 root\n{half}"),
        &format!("{half}menuentry 'mine' {{\n}}\n"),
        "set root=(hd0,gpt2)\nset prefix=($root)/grub\nconfigfile $prefix/grub.cfg\n",
        "set prefix=($root)/grub\nconfigfile $prefix/grub.cfg\n",
    ] {
        Esp::new(file, &[]).leaves_all(false, "isn't as grub-install writes it");
    }
}

/// An array that is assembled and gives nothing (a degraded RAID1 that isn't
/// started), and a volume group with a volume that isn't active, have holders
/// in sysfs all the same: Debian's filesystem may be there, unseen.  Nor is
/// one enough whose holder can't be read.
#[test]
fn an_array_or_volume_that_isnt_active_may_hold_the_debian() {
    let raid = ("b", "/dev/sdb1", "linux_raid_member", true);
    let pv = ("a", "/dev/sdb2", "LVM2_member", true);
    let bcache = ("c", "/dev/sdb3", "bcache", true);
    let inactive =
        "case \"$1\" in */size) echo 2048 ;; */array_state) echo inactive ;; *) exit 1 ;; esac";
    let empty = "case \"$1\" in */size) echo 0 ;; */array_state) echo clean ;; *) exit 1 ;; esac";
    let suspended = "case \"$1\" in */size) echo 2048 ;; */suspended) echo 1 ;; *) exit 1 ;; esac";
    for (disk, more) in [
        (raid, ("cat", inactive)),
        (raid, ("cat", empty)),
        (raid, ("cat", "exit 1")),
        (raid, ("dd", "exit 1")),
        (bcache, ("cat", empty)),
        (pv, ("cat", suspended)),
        (pv, ("dd", "exit 1")),
        (pv, ("lvs", "printf '  root active\\n  boot \\n'")),
        (pv, ("lvs", "printf '  root active\\n  boot unknown\\n'")),
        (pv, ("lvs", "exit 5")),
        (pv, ("pvs", "exit 5")),
    ] {
        let mut e = Esp::new(&stub(GONE), &[]);
        e.disks.push(disk);
        e.more.push(more);
        let says = format!("the array on {}, which aren't all open", disk.1);
        e.leaves_all(false, &says);
        // All active and readable, they hide nothing.
        e.more.clear();
        e.corrects();
    }
}

/// Debian's /boot in a LUKS container that was open when the dump was made and
/// had it mounted nowhere: load makes the container, open, and the filesystem
/// in it empty.  The step gets the filesystem's device, and the plan says that
/// the file is corrected, and what may prevent it.
#[test]
fn a_debian_in_an_open_luks_container_is_planned() {
    let file = in_luks();
    for os in [Mx, Antix] {
        let t = machine_on(os, Some(GONE));
        debians_loaders(&t, "debian", GONE, OTHER);
        t.file("/boot/efi/EFI/debian/grub.cfg", file.as_str());
        with_entries(&t, os, &[1, 2], 1);
        let mut v = dump(&t);
        let at = ["storage", "disks", "0", "partitions", "2", "content"];
        let ext4 = v.at(&at).unwrap().clone();
        let luks = format!(
            r#"{{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{LUKS}", "label": null, "version": "2", "segments": {{"0": {{"offset": "16777216", "size": "dynamic"}}}}}}"#
        );
        *v.at_mut(&at).unwrap() = crate::json::parse(&luks).unwrap();
        let dm = format!(
            r#"{{"name": "dm-0", "kind": "dm", "size_bytes": 16777216, "slaves": ["vda3"], "content": {}, "dm": {{"dm_name": "debboot", "mapper_path": "/dev/mapper/debboot", "target": "crypt", "crypt_type": "LUKS2"}}}}"#,
            ext4.compact()
        );
        let dms = Value::Arr(vec![crate::json::parse(&dm).unwrap()]);
        set_at(&mut v, &["storage", "dm_devices"], dms);
        let args = stub_args(&v, &[]).unwrap();
        assert_eq!(args[2..], [GONE, "/dev/mapper/debboot"]);
        let notes = plan_of(&v, &[]).notes;
        assert!(
            notes.iter().any(|n| n
                .starts_with("EFI/debian/grub.cfg: its menu was on dm-0 (ext4), made empty")
                && n.contains("such as the source's old disk, still attached")
                && n.contains("a warning gives the command")),
            "{notes:?}"
        );
    }
}

/// EFI/debian/grub.cfg for a /boot in the container `LUKS`.
fn in_luks() -> String {
    format!("cryptomount -u {}\n{}", LUKS.replace('-', ""), stub(GONE))
}

/// Of that Debian the step corrects the file: the container is open, so it
/// hides nothing.  A closed one holds the file back, and beside an empty
/// filesystem that load made, that is said.
#[test]
fn an_open_luks_container_holds_nothing_back() {
    let mut e = Esp::new(&in_luks(), &[GONE, "/dev/mapper/debboot"]);
    e.disks.extend([
        (LUKS, "/dev/vda3", "crypto_LUKS", true),
        (GONE, "/dev/mapper/debboot", "ext4", false),
    ]);
    e.corrects();
    e.write("debian/grub.cfg", &in_luks());
    // The source's old disk, its container closed.
    e.disks.push((LUKS, "/dev/sdb3", "crypto_LUKS", false));
    e.leaves_all(
        false,
        "which is on /dev/sdb3, and not only in what load made empty",
    );
}

/// Debian's /boot in a container that was closed: load makes nothing in it, so
/// the step isn't told that it is empty.  On a partition the restore erases its
/// header, and the file is corrected.  On an array, as on an LVM volume, a
/// restore onto the source's own disk can leave it whole, with that Debian: the
/// file stays then, and the plan says so.
#[test]
fn a_debian_in_a_closed_luks_container_may_still_be_there() {
    let luks = format!(
        r#"{{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{LUKS}", "label": null, "version": "2", "segments": {{"0": {{"offset": "16777216", "size": "dynamic"}}}}}}"#
    );
    let json = |x: &str| crate::json::parse(x).unwrap();
    for os in [Mx, Antix] {
        let t = machine_on(os, Some(GONE));
        debians_loaders(&t, "debian", GONE, OTHER);
        t.file("/boot/efi/EFI/debian/grub.cfg", in_luks());
        with_entries(&t, os, &[1, 2], 1);
        let mut v = dump(&t);
        let at = ["storage", "disks", "0", "partitions", "2", "content"];
        for on_array in [false, true] {
            if on_array {
                *v.at_mut(&at).unwrap() = json(
                    r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "bc000000-0000-4000-8000-000000000003", "label": "mx:0", "version": "1.2", "metadata": "1.2", "level": "raid1", "raid_disks": 1, "device_number": 0}"#,
                );
                let md = format!(
                    r#"[{{"name": "md0", "kind": "md", "size_bytes": 15728640, "slaves": ["vda3"], "partitions": [], "content": {luks}, "md": {{"level": "raid1", "raid_disks": 1, "metadata_version": "1.2", "chunk_size": 0, "layout": "0", "uuid": "bc000000:00004000:80000000:00000003", "name": "mx:0", "devname": "0", "members": [{{"device": "vda3", "slot": "0", "state": "in_sync"}}]}}}}]"#
                );
                set_at(&mut v, &["storage", "md_arrays"], json(&md));
            } else {
                *v.at_mut(&at).unwrap() = json(&luks);
            }
            assert_eq!(stub_args(&v, &[]).unwrap()[2..], [LUKS, "-"], "{on_array}");
            let notes = plan_of(&v, &[]).notes;
            let note = notes
                .iter()
                .find(|n| n.starts_with("EFI/debian/grub.cfg: "));
            let says = "still on its volume or array here";
            assert_eq!(note.unwrap().contains(says), on_array, "{notes:?}");
        }
    }
    let mut e = Esp::new(&in_luks(), &[LUKS, "-"]);
    e.corrects();
    for at in ["/dev/md0", "/dev/dm-1", "/dev/vda3"] {
        let mut e = Esp::new(&in_luks(), &[LUKS, "-"]);
        e.disks.push((LUKS, at, "crypto_LUKS", false));
        e.leaves_all(false, "an old container that the restore didn't clear?");
    }
    // Open, it hides nothing.
    e.write("debian/grub.cfg", &in_luks());
    e.disks.push((LUKS, "/dev/md0", "crypto_LUKS", true));
    e.corrects();
}

/// The step where a file isn't what it should be, or a tool isn't there: it
/// writes nothing, and never makes EFI/debian or its grub.cfg.
#[test]
fn debians_file_is_never_made_nor_a_link_followed() {
    use std::os::unix::fs::symlink;
    let quiet = "none is made";
    let e = Esp::new(&stub(GONE), &[]);
    std::fs::remove_file(e.at("debian/grub.cfg")).unwrap();
    let rest = e.rest();
    let (st, out, err) = e.run(&With::default());
    assert!(
        st == Some(0) && out.contains(quiet) && err.is_empty(),
        "{out}{err}"
    );
    assert!(!e.at("debian/grub.cfg").exists() && e.rest() == rest);
    std::fs::remove_dir_all(e.at("debian")).unwrap();
    let (st, out, _) = e.run(&With::default());
    assert!(st == Some(0) && out.contains(quiet) && !e.at("debian").exists());

    // Links: the file (also to nothing), each directory, the new content.
    for (link, inside) in [
        ("debian/grub.cfg", ""),
        ("debian", "/grub.cfg"),
        ("MX", "/grub.cfg"),
        ("MX/grub.cfg", ""),
    ] {
        let e = Esp::new(&stub(GONE), &[]);
        let real = e.dir.path().join("elsewhere");
        std::fs::rename(e.at(link), &real).unwrap();
        symlink(&real, e.at(link)).unwrap();
        e.leaves_all(false, "is a symbolic link");
        assert!(e.at(link).is_symlink(), "{link}{inside}");
    }
    let e = Esp::new(&stub(GONE), &[]);
    std::fs::remove_file(e.at("debian/grub.cfg")).unwrap();
    symlink("/nowhere/at/all", e.at("debian/grub.cfg")).unwrap();
    let (_, _, err) = e.run(&With::default());
    assert!(err.contains("is a symbolic link"), "{err}");
    let e = Esp::new(&stub(GONE), &[]);
    std::fs::remove_file(e.at("debian/grub.cfg")).unwrap();
    std::fs::create_dir(e.at("debian/grub.cfg")).unwrap();
    let (_, _, err) = e.run(&With::default());
    assert!(err.contains("no ordinary file"), "{err}");

    // EFI/MX/grub.cfg: none, half of one, one that leads nowhere.
    let e = Esp::new(&stub(GONE), &[]);
    std::fs::remove_file(e.at("MX/grub.cfg")).unwrap();
    e.leaves_all(false, "there is no EFI/MX/grub.cfg");
    // (An unsigned GRUB's directory has none, and that is no fault.)
    e.write("debian/grub.cfg", &(stub(ROOT) + "\n"));
    e.leaves_all(true, "which is on /dev/vda2: left as restored");
    for own in ["", "search.fs_uuid ", &*stub(GONE_POOL), &*stub(LUKS)] {
        let e = Esp::new(&stub(GONE), &[]);
        e.write("MX/grub.cfg", own);
        e.leaves_all(
            false,
            "doesn't find the filesystem that EFI/MX/grub.cfg leads to",
        );
    }
    // A blkid that finds nothing at all, or fails.
    let e = Esp::new(&stub(GONE), &[]);
    let fails = format!("case \"$6\" in UUID={ROOT}) echo /dev/vda2 ;; *) exit 8 ;; esac");
    for (blkid, says) in [
        ("exit 2", "blkid doesn't find"),
        (&fails, "blkid can't say"),
    ] {
        let with = With {
            blkid: Some(blkid),
            ..With::default()
        };
        let (st, _, err) = e.run(&with);
        assert!(st == Some(0) && err.contains(says), "{err}");
        assert_eq!(e.debians(), stub(GONE));
    }
}

/// Stopped at any point and run again, the step ends as if it hadn't been:
/// EFI/debian/grub.cfg is the old one or the new one, never a part, and the
/// file it is made in, half written or whole, goes.  A write that fails leaves
/// the old one, and the boot stage goes on.
#[test]
fn debians_file_after_a_killed_or_failed_run() {
    let old = stub(GONE);
    let half = "head -c 20 \"$1\" > \"$2\"";
    let kill = "kill -9 $PPID";
    for (cp, mv, after) in [
        (Some(format!("{half}; {kill}")), None, false),
        (None, Some(kill.to_string()), false),
        (None, Some(format!("/bin/mv \"$@\"; {kill}")), true),
    ] {
        let e = Esp::new(&old, &[]);
        let rest = e.rest();
        let with = With {
            cp: cp.as_deref(),
            mv: mv.as_deref(),
            blkid: None,
        };
        let (st, ..) = e.run(&with);
        assert_eq!(st, None, "killed");
        assert_eq!(e.debians(), if after { stub(ROOT) } else { old.clone() });
        let names = std::fs::read_dir(e.at("debian")).unwrap().count();
        assert_eq!(names, 3, "nothing else in EFI/debian");
        // (grub-install writes EFI/MX/grub.cfg again first.)
        e.write("MX/grub.cfg", &stub(ROOT));
        let (st, out, err) = e.run(&With::default());
        assert_eq!(st, Some(0), "{out}{err}");
        assert_eq!((e.debians(), e.rest()), (stub(ROOT), rest));
    }
    for (cp, mv) in [
        (Some(format!("{half}; exit 1")), None),
        (Some(half.to_string()), None),
        (None, Some("exit 1")),
    ] {
        let e = Esp::new(&old, &[]);
        let rest = e.rest();
        let with = With {
            cp: cp.as_deref(),
            mv,
            blkid: None,
        };
        let (st, _, err) = e.run(&with);
        assert!(
            st == Some(0) && err.contains("couldn't be written"),
            "{err}"
        );
        assert_eq!((e.debians(), e.rest()), (old.clone(), rest));
    }
}
