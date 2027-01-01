//! Gentoo with systemd-boot (docs/design/gentoo-finish.md GF5 and GF8):
//! the `gentoo-sdboot` guest's shape, systemd, / ext4, the ESP at /efi,
//! systemd-boot by `bootctl install`, installkernel[dracut,systemd,
//! systemd-boot]'s bls layout (each kernel and dracut's initrd on the ESP
//! under the machine ID, a loader entry naming them); and the `gentoo-uki`
//! guest's, the same with gentoo-kernel-bin[generic-uki]'s prebuilt UKI
//! in the ESP's EFI/Linux through installkernel[uki].

use super::{ESP, LINUX, MIB, arr, efi_load_option, ext4_with, fat, gentoo_packages, put, run, s};
use crate::json::Value;
use crate::load::commands::{self, Built, Cmd, DRACUT_ONE_IMAGE};
use crate::load::gentoo_bls::BOOTCTL_KEEP_ETC;
use crate::load::{Parsed, Stage, layout::Layout, target::Mapping};
use crate::parttable::XBOOTLDR;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const KV: &str = "6.18.65-gentoo-dist";
const KV_OLD: &str = "6.12.60-gentoo-dist";
const MID: &str = "0123456789abcdef0123456789abcdef";
const ESP_UUID: &str = "4e5f6a7b-3333-4222-8333-944455556666";
const ROOT_UUID: &str = "1a2b3c4d-5e6f-4a1b-8c2d-3e4f5a6b7c8d";

/// gentoo-sdboot's disk and files, `uki` for gentoo-uki's: GPT with a 35
/// MiB ESP at /efi, swap, / ext4; systemd-boot from sys-apps/systemd[boot]
/// (`LoaderInfo`, its EFI files and loader.conf); with `uki` false, two
/// kernels as kernel-install's bls layout puts them (ESP/MID/K/linux and
/// initrd, entries MID-K.conf) and install.conf's layout=bls with dracut;
/// with `uki`, one prebuilt UKI at EFI/Linux/MID-K.efi, layout=uki and no
/// initrd generator, gentoo-kernel-bin built with USE=generic-uki, whose
/// install left the UKI and the initramfs taken out of it in
/// /usr/src/linux-K, linked from /lib/modules/K (kernel-install.eclass).
fn gentoo_sdboot(uki: bool) -> Tree {
    use crate::efi::{GLOBAL, LOADER};
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new(if uki { "scn-gentoo-uki" } else { "scn-gentoo-sdboot" });
    let mut img = vec![0u8; 112 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000fffd",
            parts: vec![
                (ESP, ESP_UUID, 2048, 73727, 0, ""),
                (SWAP, "4e5f6a7b-3333-4222-8333-944455557777", 73728, 81919, 0, ""),
                (LINUX, "4e5f6a7b-3333-4222-8333-944455558888", 81920, 204_766, 0, ""),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x5678_abce, ""));
    put(&mut img, 73728, &crate::probe::misc::sample::swap(1024, ""));
    put(&mut img, 81920, &ext4_with("", ROOT_UUID));
    let mut loader_info = vec![6u8, 0, 0, 0];
    for c in "systemd-boot 258.3".encode_utf16().chain([0]) {
        loader_info.extend(c.to_le_bytes());
    }
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let cmdline = format!("root=UUID={ROOT_UUID} ro console=tty0 console=ttyS0,115200n8");
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 8192, &img)
        .partition("vda", "vda3", "254:3", 3, 81920, 122_847, &img)
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_UUID}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&format!("/sys/firmware/efi/efivars/LoaderInfo-{LOADER}"), loader_info)
        .file(
            &v_("Boot0001"),
            efi_load_option("Linux Boot Manager", 1, 2048, 71680, ESP_UUID, "\\EFI\\systemd\\systemd-bootx64.efi"),
        )
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file(
            "/proc/self/mountinfo",
            "26 1 254:3 / / rw,noatime shared:1 - ext4 /dev/vda3 rw\n27 26 254:1 / /efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0077,dmask=0077\n",
        )
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/vda2                               partition\t4096\t\t0\t\t-2\n")
        .file(
            "/etc/fstab",
            format!("UUID=5678-ABCE  /efi   vfat  umask=0077          0 2\nUUID={ROOT_UUID}  /      ext4  defaults,noatime    0 1\n"),
        )
        .file("/etc/os-release", "NAME='Gentoo'\nID='gentoo'\nPRETTY_NAME='Gentoo Linux'\nVERSION='2.18'\nVERSION_ID='2.18'\n")
        .file("/etc/gentoo-release", "Gentoo Base System release 2.18\n")
        .file("/etc/machine-id", format!("{MID}\n"))
        .file("/etc/kernel/cmdline", format!("{cmdline}\n"))
        .symlink("/lib", "usr/lib")
        .symlink("/bin", "usr/bin")
        .file("/efi/EFI/systemd/systemd-bootx64.efi", vec![1u8; 300])
        .file("/efi/EFI/BOOT/BOOTX64.EFI", vec![1u8; 300])
        .file("/efi/loader/loader.conf", "timeout 3\n")
        .file("/efi/loader/entries.srel", "type1\n")
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "sdbox\n");
    let mut pkgs = vec![
        ("sys-apps", "systemd-258.3", "boot cryptsetup kmod"),
        ("sys-boot", "efibootmgr-18-r2", ""),
        ("sys-fs", "dosfstools-4.2", ""),
        ("sys-fs", "e2fsprogs-1.47.4", ""),
    ];
    if uki {
        t.file(
            "/usr/lib/kernel/install.conf",
            "# This file is managed by sys-kernel/installkernel\nlayout=uki\ninitrd_generator=none\nuki_generator=none\n",
        )
        .file(&format!("/efi/EFI/Linux/{MID}-{KV}.efi"), vec![9u8; 4096])
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file(&format!("/usr/src/linux-{KV}/arch/x86/boot/uki.efi"), vec![9u8; 4096])
        .file(&format!("/usr/src/linux-{KV}/arch/x86/boot/initrd"), vec![5u8; 2048])
        .symlink(&format!("/usr/lib/modules/{KV}/uki.efi"), &format!("../../../src/linux-{KV}/arch/x86/boot/uki.efi"))
        .symlink(&format!("/usr/lib/modules/{KV}/initrd"), &format!("../../../src/linux-{KV}/arch/x86/boot/initrd"))
        .file("/proc/cmdline", format!("initrd=\\EFI\\Linux\\{MID}-{KV}.efi\n"));
        pkgs.push(("sys-kernel", "gentoo-kernel-bin-6.18.65", "abi_x86_64 amd64 generic-uki kernel_linux"));
        pkgs.push(("sys-kernel", "installkernel-70-r1", "systemd systemd-boot uki"));
    } else {
        t.file(
            "/usr/lib/kernel/install.conf",
            "# This file is managed by sys-kernel/installkernel\nlayout=bls\ninitrd_generator=dracut\nuki_generator=none\n",
        )
        .file("/proc/cmdline", format!("{cmdline}\n"));
        for (k, i) in [(KV, 2048usize), (KV_OLD, 1536)] {
            t.file(&format!("/efi/{MID}/{k}/linux"), "k")
                .file(&format!("/efi/{MID}/{k}/initrd"), vec![5u8; i])
                .file(
                    &format!("/efi/loader/entries/{MID}-{k}.conf"),
                    format!("title      Gentoo Linux\nversion    {k}\nmachine-id {MID}\nsort-key   gentoo\noptions    {cmdline}\nlinux      /{MID}/{k}/linux\ninitrd     /{MID}/{k}/initrd\n"),
                )
                .dir(&format!("/usr/lib/modules/{k}/kernel"));
        }
        pkgs.push(("sys-kernel", "dracut-112", ""));
        pkgs.push(("sys-kernel", "gentoo-kernel-bin-6.18.65", "abi_x86_64 amd64 initramfs kernel_linux"));
        pkgs.push(("sys-kernel", "gentoo-kernel-bin-6.12.60", "abi_x86_64 amd64 initramfs kernel_linux"));
        pkgs.push(("sys-kernel", "installkernel-70-r1", "dracut systemd systemd-boot"));
    }
    gentoo_packages(&t, &pkgs);
    t
}

/// gentoo-sdboot with an XBOOTLDR at /boot: a fourth partition of type `kind`
/// (XBOOTLDR's), a 10 MiB FAT, with the kernels and the entries; the ESP at
/// /efi keeps systemd-boot and its loader.conf, as `bootctl install` leaves it.
fn gentoo_xbootldr(kind: &'static str) -> Tree {
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = gentoo_sdboot(false);
    let mut img = std::fs::read(t.p("/dev/vda")).unwrap();
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000fffd",
            parts: vec![
                (ESP, ESP_UUID, 2048, 73727, 0, ""),
                (SWAP, "4e5f6a7b-3333-4222-8333-944455557777", 73728, 81919, 0, ""),
                (LINUX, "4e5f6a7b-3333-4222-8333-944455558888", 81920, 204_766, 0, ""),
                (kind, "4e5f6a7b-3333-4222-8333-944455559999", 204_800, 225_279, 0, ""),
            ],
        },
    );
    put(&mut img, 204_800, &fat::sample::fat16(20480, 0x1234_abcd, ""));
    let add = |path: &str, line: &str| {
        let text = std::fs::read_to_string(t.p(path)).unwrap();
        std::fs::write(t.p(path), format!("{text}{line}\n")).unwrap();
    };
    add("/proc/self/mountinfo", "28 26 254:4 / /boot rw,relatime shared:3 - vfat /dev/vda4 rw,fmask=0077,dmask=0077");
    add("/etc/fstab", "UUID=1234-ABCD  /boot  vfat  umask=0077          0 2");
    t.disk("vda", "254:0", &img, 512).partition("vda", "vda4", "254:4", 4, 204_800, 20480, &img).dir("/boot/loader");
    for moved in [MID, "loader/entries", "loader/entries.srel"] {
        std::fs::rename(t.p(&format!("/efi/{moved}")), t.p(&format!("/boot/{moved}"))).unwrap();
    }
    t
}

/// The dump of TREE (as `change` leaves it) and its plan, the disk on vdb.
fn plan(t: &Tree, change: impl Fn(&mut Value)) -> (Value, Built) {
    let mut v = run(t, true, FakeRunner::default());
    change(&mut v);
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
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
    (v, b)
}

fn boot_stage(b: &Built) -> String {
    b.stage(Stage::Boot).iter().map(Cmd::shell).collect()
}

/// The boot stage's bootctl install as Gentoo's bls and uki layouts plan
/// it: in `BOOTCTL_KEEP_ETC`, on the target.
fn keep_etc_bootctl() -> String {
    format!("sh -c {} sh /mnt/bko-target\n", crate::load::shell_quote(BOOTCTL_KEEP_ETC))
}

/// GF5: gentoo-sdboot read back and planned.  The dump's boot.gentoo.bls
/// lists both kernels from their entries (ESP /efi, the machine ID as the
/// token, each initrd and its size); the plan remakes each initramfs with
/// dracut where the entry names it on the ESP (plain `DRACUT_ONE_IMAGE`:
/// vfat keeps no mode), then reinstalls systemd-boot and makes its NVRAM
/// entry; nothing GRUB's, nothing in /boot.
#[test]
fn gentoo_sdboot_bls() {
    let (v, b) = plan(&gentoo_sdboot(false), |_| {});
    assert_eq!(s(&v, &["os", "id"]), "gentoo");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "systemd-boot");
    assert_eq!(s(&v, &["boot", "esps", "0", "mounted_at"]), "/efi");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    assert_eq!(s(&v, &["boot", "initramfs", "installkernel", "layout"]), "bls");
    let bls = v.at(&["boot", "gentoo", "bls"]).expect("boot.gentoo.bls");
    assert_eq!(s(bls, &["esp"]), "/efi");
    assert_eq!(s(bls, &["machine_id"]), MID);
    assert!(bls.get("entry_token").is_some_and(Value::is_null));
    let ks = arr(bls, &["kernels"]);
    assert_eq!(ks.len(), 2, "{ks:?}");
    let k0 = ks.iter().find(|k| s(k, &["version"]) == KV).expect("the newest");
    assert_eq!(s(k0, &["token"]), MID);
    assert_eq!(s(k0, &["entry"]), format!("{MID}-{KV}.conf"));
    assert_eq!(s(k0, &["linux"]), format!("/{MID}/{KV}/linux"));
    assert_eq!(s(k0, &["initrd"]), format!("/{MID}/{KV}/initrd"));
    assert_eq!(k0.at(&["initrd_bytes"]).and_then(Value::as_u64), Some(2048));
    assert_eq!(k0.get("modules_installed"), Some(&Value::Bool(true)));
    assert!(v.at(&["boot", "gentoo", "generic_uki"]).is_none());
    assert!(arr(&v, &["boot", "kernels", "installed"]).is_empty());

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    let q = crate::load::shell_quote(DRACUT_ONE_IMAGE);
    let d_new = bt
        .find(&format!("chroot /mnt/bko-target sh -c {q} sh {KV} /efi/{MID}/{KV}/initrd\n"))
        .expect(&bt);
    let d_old = bt
        .find(&format!("chroot /mnt/bko-target sh -c {q} sh {KV_OLD} /efi/{MID}/{KV_OLD}/initrd\n"))
        .expect(&bt);
    let bootctl = bt.find(&keep_etc_bootctl()).expect(&bt);
    assert!(!bt.contains("chroot /mnt/bko-target bootctl install"), "{bt}");
    let nvram = bt
        .find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Linux Boot Manager' --loader '\\EFI\\systemd\\systemd-bootx64.efi'\n")
        .expect(&bt);
    assert!(d_new.max(d_old) < bootctl && bootctl < nvram, "{bt}");
    assert_eq!(bt.matches(&q).count(), 2, "{bt}");
    assert!(
        !bt.contains("grub") && !bt.contains("/boot/initramfs") && !bt.contains(&commands::DRACUT_ONE_IMAGE_KEEP_MODE.to_string()),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n.contains("installkernel's bls layout")), "{:?}", b.notes);
}

/// The entries and kernels on an XBOOTLDR /boot, loader.conf alone on the
/// ESP: each initramfs is remade on /boot, where a file can have a mode of
/// its own, and nothing says that it is on the ESP.
#[test]
fn gentoo_sdboot_xbootldr() {
    use crate::load::commands::DRACUT_ONE_IMAGE_KEEP_MODE;
    let (v, b) = plan(&gentoo_xbootldr(XBOOTLDR), |_| {});
    assert_eq!(super::refusals(&v), []);
    let esps = arr(&v, &["boot", "esps"]);
    assert_eq!((esps.len(), s(&esps[0], &["mounted_at"])), (1, "/efi"));
    assert_eq!(s(&v, &["boot", "systemd_boot", "loader_conf", "timeout"]), "3");
    assert_eq!(arr(&v, &["boot", "systemd_boot", "entries"]).len(), 2);
    let bls = v.at(&["boot", "gentoo", "bls"]).expect("boot.gentoo.bls");
    assert_eq!(s(bls, &["esp"]), "/boot");
    let sizes: Vec<_> = arr(bls, &["kernels"]).iter().map(|k| k.get_u64("initrd_bytes")).collect();
    assert_eq!(sizes, [Some(1536), Some(2048)]);

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    let q = crate::load::shell_quote(DRACUT_ONE_IMAGE_KEEP_MODE);
    let dracut = |k: &str| bt.find(&format!("chroot /mnt/bko-target sh -c {q} sh {k} /boot/{MID}/{k}/initrd\n")).expect(&bt);
    let bootctl = bt.find(&keep_etc_bootctl()).expect(&bt);
    let nvram = bt
        .find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Linux Boot Manager' --loader '\\EFI\\systemd\\systemd-bootx64.efi'\n")
        .expect(&bt);
    assert!(dracut(KV).max(dracut(KV_OLD)) < bootctl && bootctl < nvram, "{bt}");
    let remade = format!("the kernels and their entries on /boot (/boot/{MID}/) came back as they were");
    assert!(b.notes.iter().any(|n| n.contains(&remade)), "{:?}", b.notes);
    let whys = b.stage(Stage::Boot).iter().filter_map(|c| c.why.as_deref());
    let whys: Vec<&str> = whys.filter(|w| w.contains("bls layout")).collect();
    assert_eq!(whys.len(), 2, "{whys:?}");
    assert!(whys.iter().all(|w| w.contains("initramfs on /boot, where") && w.contains("mode and owner")), "{whys:?}");
}

/// Entries in a /boot that systemd-boot doesn't read: the directory under an
/// XBOOTLDR that isn't mounted, or a partition of another type.  They aren't
/// taken for the machine's: the dump warns, and load refuses.
#[test]
fn gentoo_sdboot_no_xbootldr() {
    let unmounted = gentoo_xbootldr(XBOOTLDR);
    let mounts = unmounted.p("/proc/self/mountinfo");
    let text = std::fs::read_to_string(&mounts).unwrap();
    std::fs::write(&mounts, text.lines().filter(|l| !l.contains(" /boot ")).map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    for (t, why) in [(unmounted, "/boot"), (gentoo_xbootldr(LINUX), "an XBOOTLDR partition at /boot")] {
        let (v, b) = plan(&t, |_| {});
        assert_eq!(arr(&v, &["boot", "systemd_boot", "entries"]).len(), 0, "{why}");
        let refused = super::refusals(&v);
        assert!(refused.iter().any(|(text, _)| text.contains(why)), "{refused:?}");
        assert!(b.problems.iter().any(|p| p.contains("no boot.gentoo.bls")), "{:?}", b.problems);
    }
}

/// An entry whose `version` line is text of the owner's: the kernel is still
/// its directory's, in the dump and for dracut.
#[test]
fn gentoo_sdboot_entry_with_its_own_version() {
    let t = gentoo_sdboot(false);
    let entry = t.p(&format!("/efi/loader/entries/{MID}-{KV}.conf"));
    let text = std::fs::read_to_string(&entry).unwrap();
    let line = format!("version    {KV}\n");
    assert!(text.contains(&line), "{text}");
    std::fs::write(&entry, text.replace(&line, "version    My kernel\n")).unwrap();
    let (v, b) = plan(&t, |_| {});
    let kernels = arr(&v, &["boot", "gentoo", "bls", "kernels"]);
    assert!(kernels.iter().any(|k| s(k, &["version"]) == KV), "{kernels:?}");
    let (_, plain) = plan(&gentoo_sdboot(false), |_| {});
    assert_eq!(boot_stage(&b), boot_stage(&plain));
    assert_eq!((b.problems, b.notes), (plain.problems, plain.notes));
}

/// A kernel in a directory made by hand, whose entry says the version that
/// /lib/modules has: dracut runs for that.
#[test]
fn gentoo_sdboot_directory_by_hand() {
    let t = gentoo_sdboot(false);
    let entry = t.p(&format!("/efi/loader/entries/{MID}-{KV}.conf"));
    let text = std::fs::read_to_string(&entry).unwrap();
    let (made, by_hand) = (format!("/{MID}/{KV}"), format!("/{MID}/stable"));
    std::fs::write(&entry, text.replace(&format!("{made}/"), &format!("{by_hand}/"))).unwrap();
    std::fs::rename(t.p(&format!("/efi{made}")), t.p(&format!("/efi{by_hand}"))).unwrap();
    let (v, b) = plan(&t, |_| {});
    let kernels = arr(&v, &["boot", "gentoo", "bls", "kernels"]);
    let by_entry = |k: &&Value| k.get("version_by_entry") == Some(&Value::Bool(true));
    let by_entry: Vec<&Value> = kernels.iter().filter(by_entry).collect();
    let versions: Vec<&str> = by_entry.iter().map(|k| s(k, &["version"])).collect();
    assert_eq!(versions, [KV], "{kernels:?}");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let q = crate::load::shell_quote(DRACUT_ONE_IMAGE);
    let remade = format!("chroot /mnt/bko-target sh -c {q} sh {KV} /efi{by_hand}/initrd\n");
    assert!(boot_stage(&b).contains(&remade), "{}", boot_stage(&b));
}

/// A source with a crypttab: the same commands with `DRACUT_ONE_IMAGE_TAB`,
/// which keeps the restored images' crypttab lines (docs/design/centos.md);
/// not its `_KEEP_MODE_TAB` (vfat).  Nothing else of the boot stage changes.
#[test]
fn gentoo_sdboot_crypttab() {
    use crate::load::commands::{DRACUT_ONE_IMAGE_KEEP_MODE_TAB, DRACUT_ONE_IMAGE_TAB};
    let (_, without) = plan(&gentoo_sdboot(false), |_| {});
    let t = gentoo_sdboot(false);
    t.file("/etc/crypttab", "swap UUID=5d1b8bd0-6d6c-4d0e-9a4e-0c5f5d1d7a11 none luks,discard\n");
    let (v, b) = plan(&t, |_| {});
    assert_eq!(arr(&v, &["storage", "crypttab"]).len(), 1);
    let q = crate::load::shell_quote;
    let bt = boot_stage(&b);
    for k in [KV, KV_OLD] {
        let c = format!("chroot /mnt/bko-target sh -c {} sh {k} /efi/{MID}/{k}/initrd\n", q(DRACUT_ONE_IMAGE_TAB));
        assert!(bt.contains(&c), "{bt}");
    }
    assert!(!bt.contains(&q(DRACUT_ONE_IMAGE_KEEP_MODE_TAB)), "{bt}");
    assert_eq!(bt.replace(&q(DRACUT_ONE_IMAGE_TAB), &q(DRACUT_ONE_IMAGE)), boot_stage(&without));
    assert_eq!(super::dracut_warns(&b), [true, true]);
    assert_eq!(super::dracut_warns(&without), [false, false]);
}

/// GF5's refusals: an ESP directory that isn't the machine's (a reinstalled
/// ESP: /etc/machine-id changed, or an entry token that names another), no
/// machine ID at all, a kernel without modules (a note, its image kept),
/// a dump without boot.gentoo.bls, bls on GRUB, and an initrd path that
/// leaves the ESP.
#[test]
fn gentoo_sdboot_refusals() {
    let other = "fedcba9876543210fedcba9876543210";
    let (_, b) = plan(&gentoo_sdboot(false), |v| {
        v.at_mut(&["boot", "gentoo", "bls"]).unwrap().put("machine_id", other);
    });
    assert_eq!(b.problems.len(), 1, "{:?}", b.problems);
    assert!(
        b.problems.iter().all(|p| p.contains(&format!("no systemd-boot entry keeps a kernel under /efi/{other}/, the directory the source's /etc/machine-id ({other}) names; the entries' kernels are under /efi/{MID}/:"))
            && p.contains("refuses a source whose kernel directory isn't the machine's")),
        "{:?}",
        b.problems
    );
    // As planned (shell-quoted); gentoo_sdboot_bls finds it there twice.
    assert!(!boot_stage(&b).contains(&crate::load::shell_quote(DRACUT_ONE_IMAGE)), "no dracut when refused");
    // An entry token wins over the machine ID: the same directory is fine
    // when the token names it, refused when it names another.
    let (_, b) = plan(&gentoo_sdboot(false), |v| {
        let bls = v.at_mut(&["boot", "gentoo", "bls"]).unwrap();
        bls.put("machine_id", other);
        bls.put("entry_token", MID);
    });
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (_, b) = plan(&gentoo_sdboot(false), |v| {
        v.at_mut(&["boot", "gentoo", "bls"]).unwrap().put("entry_token", "gentoo");
    });
    assert!(b.problems.iter().any(|p| p.contains("the directory the source's entry token (gentoo) names")), "{:?}", b.problems);
    let (_, b) = plan(&gentoo_sdboot(false), |v| {
        v.at_mut(&["boot", "gentoo", "bls"]).unwrap().put("machine_id", Value::Null);
    });
    assert!(b.problems.iter().any(|p| p.contains("has no /etc/machine-id")), "{:?}", b.problems);
    // The dump read in full: the machine ID file gone makes that refusal.
    let t = gentoo_sdboot(false);
    std::fs::remove_file(t.root().join("etc/machine-id")).unwrap();
    let (v, b) = plan(&t, |_| {});
    assert!(v.at(&["boot", "gentoo", "bls", "machine_id"]).is_some_and(Value::is_null));
    assert!(b.problems.iter().any(|p| p.contains("has no /etc/machine-id")), "{:?}", b.problems);
    // A kernel whose modules are gone keeps its image, with a note.
    let t = gentoo_sdboot(false);
    std::fs::remove_dir_all(t.root().join(format!("usr/lib/modules/{KV_OLD}"))).unwrap();
    let (_, b) = plan(&t, |_| {});
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.iter().any(|n| n.contains(&format!("kernel {KV_OLD} has no /lib/modules/{KV_OLD}"))), "{:?}", b.notes);
    assert_eq!(boot_stage(&b).matches(&crate::load::shell_quote(DRACUT_ONE_IMAGE)).count(), 1);
    // No boot.gentoo.bls (an older dump).
    let (_, b) = plan(&gentoo_sdboot(false), |v| {
        if let Some(Value::Obj(g)) = v.at_mut(&["boot", "gentoo"]) {
            g.retain(|(k, _)| k != "bls");
        }
    });
    assert!(b.problems.iter().any(|p| p.contains("no boot.gentoo.bls")), "{:?}", b.problems);
    // bls with GRUB as the loader.
    let (_, b) = plan(&gentoo_sdboot(false), |v| {
        v.at_mut(&["boot", "loader"]).unwrap().put("name", "grub");
    });
    assert!(b.problems.iter().any(|p| p.contains("layout=bls with boot loader grub")), "{:?}", b.problems);
    // An initrd path out of the ESP.
    let (_, b) = plan(&gentoo_sdboot(false), |v| {
        let k = v.at_mut(&["boot", "gentoo", "bls", "kernels", "0"]).unwrap();
        let i = k.get("initrd").and_then(Value::as_str).unwrap().to_string();
        k.put("initrd", i.replace("/initrd", "/../../etc/x"));
    });
    assert!(b.problems.iter().any(|p| p.contains("not a plain path on the ESP")), "{:?}", b.problems);
    assert!(!boot_stage(&b).contains("/etc/x"));
    // ugrd with the bls layout: not remade there.
    let (_, b) = plan(&gentoo_sdboot(false), |v| {
        v.at_mut(&["boot", "initramfs"]).unwrap().put("generator", "ugrd");
    });
    assert!(b.problems.iter().any(|p| p.contains("remakes only dracut's initramfs (or none), not ugrd's")), "{:?}", b.problems);
}

/// GF5 on a shared ESP: another system's kernel-install entry (Arch's,
/// /OTHER-MID/KVER/linux) and a hand-written one (/EFI/gentoo/vmlinuz) are
/// in the dump but not this machine's: they come back with the ESP as they
/// were (a note each), and only the two Gentoo kernels' images are remade.
/// The entry token is read from /usr/lib/kernel too, as systemd does.
#[test]
fn gentoo_sdboot_shared_esp() {
    const OTHER: &str = "fedcba9876543210fedcba9876543210";
    const ARCH_KV: &str = "6.17.9-arch1-1";
    let t = gentoo_sdboot(false);
    t.file(&format!("/efi/{OTHER}/{ARCH_KV}/linux"), "k")
        .file(&format!("/efi/{OTHER}/{ARCH_KV}/initrd"), vec![5u8; 1024])
        .file(
            &format!("/efi/loader/entries/{OTHER}-{ARCH_KV}.conf"),
            format!("title Arch Linux\nversion {ARCH_KV}\nmachine-id {OTHER}\nlinux /{OTHER}/{ARCH_KV}/linux\ninitrd /{OTHER}/{ARCH_KV}/initrd\n"),
        )
        .file("/efi/EFI/gentoo/vmlinuz", "k")
        .file("/efi/EFI/gentoo/initramfs.img", vec![5u8; 512])
        .file(
            "/efi/loader/entries/gentoo-manual.conf",
            "title Gentoo (by hand)\nlinux /EFI/gentoo/vmlinuz\ninitrd /EFI/gentoo/initramfs.img\n",
        );
    let (v, b) = plan(&t, |_| {});
    assert_eq!(arr(&v, &["boot", "gentoo", "bls", "kernels"]).len(), 4, "{:?}", v.at(&["boot", "gentoo", "bls"]));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = boot_stage(&b);
    assert_eq!(bt.matches(&crate::load::shell_quote(DRACUT_ONE_IMAGE)).count(), 2, "{bt}");
    assert!(!bt.contains(OTHER) && !bt.contains("EFI/gentoo"), "{bt}");
    for e in [format!("{OTHER}-{ARCH_KV}.conf (linux /{OTHER}/{ARCH_KV}/linux)"), "gentoo-manual.conf (linux /EFI/gentoo/vmlinuz)".into()] {
        assert!(
            b.notes.iter().any(|n| n.contains(&format!("entry {e} isn't under this machine's /efi/{MID}/"))),
            "{e}: {:?}",
            b.notes
        );
    }
    // Only the other system's and the hand-written entry: a reinstalled ESP.
    let t = gentoo_sdboot(false);
    for k in [KV, KV_OLD] {
        std::fs::remove_file(t.root().join(format!("efi/loader/entries/{MID}-{k}.conf"))).unwrap();
    }
    t.file(
        "/efi/loader/entries/gentoo-manual.conf",
        "title Gentoo (by hand)\nlinux /EFI/gentoo/vmlinuz\ninitrd /EFI/gentoo/initramfs.img\n",
    );
    let (_, b) = plan(&t, |_| {});
    assert!(
        b.problems.iter().any(|p| p.contains(&format!("no systemd-boot entry keeps a kernel under /efi/{MID}/")) && p.contains("/efi/EFI/")),
        "{:?}",
        b.problems
    );
    // /usr/lib/kernel/entry-token names the directory when /etc/kernel has none.
    let t = gentoo_sdboot(false);
    t.file("/etc/machine-id", format!("{OTHER}\n")).file("/usr/lib/kernel/entry-token", format!("{MID}\n"));
    let (v, b) = plan(&t, |_| {});
    assert_eq!(s(&v, &["boot", "gentoo", "bls", "entry_token"]), MID);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// `BOOTCTL_KEEP_ETC` run against a target with a stub `chroot` that does
/// what bootctl install does to /etc/kernel (bootctl-install.c's
/// install_entry_token: an atomic write of the token): a source without
/// /etc/kernel/entry-token has none after, with /etc/kernel's mtime; one
/// with it keeps its own inode and contents; one without /etc/kernel gets
/// none; bootctl's failure is the step's.
#[test]
fn bootctl_keep_etc_undoes_entry_token() {
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("bko-keep-etc-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let stub = bin.join("chroot");
    std::fs::write(
        &stub,
        "#!/bin/sh\nt=$1; mkdir -p \"$t/etc/kernel\" && printf 'tok\\n' >\"$t/etc/kernel/.tmp\" && mv -f \"$t/etc/kernel/.tmp\" \"$t/etc/kernel/entry-token\"; exit ${BKO_STUB_RC:-0}\n",
    )
    .unwrap();
    crate::testutil::executable(&stub);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let go = |t: &std::path::Path, rc: &str| {
        Command::new("sh")
            .args(["-c", BOOTCTL_KEEP_ETC, "sh"])
            .arg(t)
            .env("PATH", &path)
            .env("BKO_STUB_RC", rc)
            .status()
            .unwrap()
            .code()
    };
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
    let set_mtime = |p: &std::path::Path| {
        std::fs::File::open(p).unwrap().set_modified(old).unwrap();
    };
    // No entry-token on the source.
    let t = base.join("a");
    std::fs::create_dir_all(t.join("etc/kernel")).unwrap();
    std::fs::write(t.join("etc/kernel/cmdline"), "x\n").unwrap();
    set_mtime(&t.join("etc/kernel"));
    assert_eq!(go(&t, "0"), Some(0));
    assert!(std::fs::symlink_metadata(t.join("etc/kernel/entry-token")).is_err());
    assert_eq!(std::fs::read_dir(t.join("etc/kernel")).unwrap().count(), 1);
    assert_eq!(std::fs::metadata(t.join("etc/kernel")).unwrap().modified().unwrap(), old);
    // The source's own: its inode and contents stay.
    let t = base.join("b");
    std::fs::create_dir_all(t.join("etc/kernel")).unwrap();
    std::fs::write(t.join("etc/kernel/entry-token"), "mine\n").unwrap();
    let ino = std::fs::metadata(t.join("etc/kernel/entry-token")).unwrap().ino();
    assert_eq!(go(&t, "0"), Some(0));
    let m = std::fs::metadata(t.join("etc/kernel/entry-token")).unwrap();
    assert_eq!((m.ino(), m.nlink()), (ino, 1));
    assert_eq!(std::fs::read_to_string(t.join("etc/kernel/entry-token")).unwrap(), "mine\n");
    assert_eq!(std::fs::read_dir(t.join("etc/kernel")).unwrap().count(), 1);
    // No /etc/kernel at all, and bootctl failing.
    let t = base.join("c");
    std::fs::create_dir_all(t.join("etc")).unwrap();
    set_mtime(&t.join("etc"));
    assert_eq!(go(&t, "3"), Some(3));
    assert!(!t.join("etc/kernel").exists());
    assert_eq!(std::fs::metadata(t.join("etc")).unwrap().modified().unwrap(), old);
    std::fs::remove_dir_all(&base).unwrap();
}

/// Only Gentoo's dump grows boot.gentoo.bls: the same ESP on another
/// distribution has none, and Gentoo without a /TOKEN/K/ entry none either.
#[test]
fn gentoo_bls_only_where_there_is_one() {
    let t = gentoo_sdboot(false);
    std::fs::write(t.root().join("etc/os-release"), "NAME=\"Arch Linux\"\nID=arch\n").unwrap();
    std::fs::remove_file(t.root().join("etc/gentoo-release")).unwrap();
    std::fs::remove_dir_all(t.root().join("var/db/pkg")).unwrap();
    let v = run(&t, true, FakeRunner::default());
    assert!(v.at(&["boot", "gentoo"]).is_none());
    let t = gentoo_sdboot(false);
    for k in [KV, KV_OLD] {
        let p = t.root().join(format!("efi/loader/entries/{MID}-{k}.conf"));
        let e = std::fs::read_to_string(&p).unwrap().replace(&format!("/{MID}/{k}/"), &format!("/vmlinuz-{k}-"));
        std::fs::write(&p, e).unwrap();
    }
    let v = run(&t, true, FakeRunner::default());
    assert!(v.at(&["boot", "gentoo", "bls"]).is_none(), "{:?}", v.at(&["boot", "gentoo"]));
}

/// The bls and uki layouts keep the kernels on the ESP: with it unmounted
/// load refuses either, and the dump marks its warning so.  Not with the
/// entries on /boot, which the dump finds without the ESP.
#[test]
fn gentoo_sd_layouts_unmounted_esp_is_marked() {
    let unmount = |t: &Tree| {
        let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
        let rest: String = mi
            .lines()
            .filter(|l| !l.contains(" /efi "))
            .map(|l| format!("{l}\n"))
            .collect();
        std::fs::write(t.p("/proc/self/mountinfo"), rest).unwrap();
        std::fs::remove_dir_all(t.p("/boot")).ok();
        std::fs::rename(t.p("/efi"), t.p("/boot")).unwrap();
        std::fs::create_dir(t.p("/efi")).unwrap();
    };
    for uki in [false, true] {
        assert_eq!(
            super::refusals(&run(&gentoo_sdboot(uki), true, FakeRunner::default())),
            []
        );
        let t = gentoo_sdboot(uki);
        unmount(&t);
        std::fs::remove_dir_all(t.p("/boot/loader")).unwrap();
        let (v, b) = plan(&t, |_| {});
        let why = if uki {
            "Gentoo: installkernel's uki layout, but the dump found no UKI"
        } else {
            "Gentoo: installkernel's layout=bls"
        };
        assert!(
            b.problems.iter().any(|p| p.starts_with(why)),
            "{:?}",
            b.problems
        );
        let r = super::refusals(&v);
        assert!(
            r.len() == 1
                && r[0].0.starts_with(
                    "fstab mounts a vfat /efi (UUID=5678-ABCE), but nothing is mounted there"
                )
                && r[0].1.is_none(),
            "{uki}: {r:?}"
        );
        // With no fstab line for it, or another ESP mounted, which has none
        // of the kernels: marked too, naming no line.
        for other in [false, true] {
            let t = gentoo_sdboot(uki);
            unmount(&t);
            std::fs::remove_dir_all(t.p("/boot/loader")).unwrap();
            let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
            let fstab: String = fstab
                .lines()
                .filter(|l| !l.contains(" /efi "))
                .map(|l| format!("{l}\n"))
                .collect();
            std::fs::write(t.p("/etc/fstab"), fstab).unwrap();
            if other {
                let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
                std::fs::write(
                    t.p("/proc/self/mountinfo"),
                    format!(
                        "{mi}27 26 254:1 / /mnt/win rw,relatime shared:2 - vfat /dev/vda1 rw\n"
                    ),
                )
                .unwrap();
                t.file("/mnt/win/EFI/Microsoft/Boot/bootmgfw.efi", "w")
                    .file("/mnt/win/EFI/Linux/old.efi.extra.d/a.addon.efi", "a");
            }
            let (v, b) = plan(&t, |_| {});
            assert_eq!(arr(&v, &["boot", "esps"]).len(), usize::from(other));
            assert!(
                b.problems.iter().any(|p| p.starts_with(why)),
                "{:?}",
                b.problems
            );
            let r = super::refusals(&v);
            let layout = if uki { "uki" } else { "bls" };
            assert!(
                r.len() == 1
                    && r[0].0.starts_with(&format!(
                        "Gentoo: installkernel's layout={layout} keeps the kernels on the ESP"
                    ))
                    && r[0].1.is_none(),
                "{uki} {other}: {r:?}"
            );
        }
    }
    let t = gentoo_sdboot(false);
    unmount(&t);
    let (v, b) = plan(&t, |_| {});
    assert_eq!(s(&v, &["boot", "gentoo", "bls", "esp"]), "/boot");
    assert!(
        !b.problems
            .iter()
            .any(|p| p.starts_with("Gentoo: installkernel's layout=bls")),
        "{:?}",
        b.problems
    );
    assert_eq!(super::refusals(&v), []);
}

/// GF8: gentoo-uki read back and planned.  The dump says generic_uki; the
/// plan keeps the restored EFI/Linux UKI (a size check, a note),
/// runs no dracut, ukify or grub-install, and reinstalls systemd-boot (the
/// source's loader) and its NVRAM entry.
#[test]
fn gentoo_uki_kept() {
    let (v, b) = plan(&gentoo_sdboot(true), |_| {});
    assert_eq!(s(&v, &["boot", "loader", "name"]), "systemd-boot");
    assert_eq!(s(&v, &["boot", "initramfs", "installkernel", "layout"]), "uki");
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "none");
    assert_eq!(v.at(&["boot", "gentoo", "generic_uki"]), Some(&Value::Bool(true)));
    assert!(v.at(&["boot", "gentoo", "bls"]).is_none());
    assert_eq!(lib_modules_initrd(&v), [KV]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(|n| n.starts_with(&format!("Gentoo: kernel {KV}'s initramfs at /lib/modules/{KV}/initrd is what Gentoo's kernel install puts there"))),
        "{:?}",
        b.notes
    );
    let cmds = b.stage(Stage::Boot);
    let check = cmds
        .iter()
        .position(|c| c.argv.iter().any(|a| a == crate::load::gentoo_bls::UKI_SIZES))
        .expect("the UKI check");
    assert_eq!(
        cmds[check].argv[4..],
        [format!("/mnt/bko-target/efi/EFI/Linux/{MID}-{KV}.efi"), "4096".into()]
    );
    let bootctl_at = cmds
        .iter()
        .position(|c| c.argv.iter().any(|a| a == BOOTCTL_KEEP_ETC))
        .expect("bootctl");
    assert!(check < bootctl_at);
    let bt = boot_stage(&b);
    assert!(bt.contains(&keep_etc_bootctl()), "{bt}");
    assert!(!bt.contains("dracut -") && !bt.contains("DRACUT") && !bt.contains("ukify") && !bt.contains("grub"), "{bt}");
    assert!(
        b.notes.iter().any(|n| n.contains(&format!("prebuilt generic UKI (/efi/EFI/Linux/{MID}-{KV}.efi) came back with the ESP"))),
        "{:?}",
        b.notes
    );
    assert!(!b.notes.iter().any(|n| n.contains("can't tell what made them")), "{:?}", b.notes);
}

fn lib_modules_initrd(v: &Value) -> Vec<&str> {
    arr(v, &["boot", "initramfs", "lib_modules_initrd"]).iter().filter_map(Value::as_str).collect()
}

/// The refusal of an initramfs at /lib/modules/K/initrd.
fn initrd_refusal(k: &str) -> String {
    format!("Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, where bko-holt load doesn't make one")
}

/// The generic UKI's initramfs at /lib/modules/K/initrd is let through
/// under the names kernel-install gives K's UKI and the versions the
/// package's revision and patch level give K.
#[test]
fn gentoo_uki_initrd_kept_names() {
    let problems = |uki: &str, pf: &str, k: &str| {
        let t = gentoo_sdboot(true);
        let mv = |from: &str, to: &str| {
            if from != to {
                std::fs::rename(t.p(from), t.p(to)).unwrap();
            }
        };
        mv(&format!("/efi/EFI/Linux/{MID}-{KV}.efi"), &format!("/efi/EFI/Linux/{uki}"));
        mv("/var/db/pkg/sys-kernel/gentoo-kernel-bin-6.18.65", &format!("/var/db/pkg/sys-kernel/{pf}"));
        // The links still lead to /usr/src/linux-KV: the dump follows them.
        mv(&format!("/usr/lib/modules/{KV}"), &format!("/usr/lib/modules/{k}"));
        let (v, b) = plan(&t, |_| {});
        assert_eq!(lib_modules_initrd(&v), [k]);
        b.problems
    };
    let pf = "gentoo-kernel-bin-6.18.65";
    let bin = "6.18.65-gentoo-dist-bin";
    let patched = "6.18.65-p1-gentoo-dist-bin";
    for (uki, pf, k) in [
        (format!("{MID}-{bin}.efi"), pf, bin),
        (format!("{MID}-{KV}+3.efi"), pf, KV),
        (format!("{MID}-{KV}+2-1.efi"), pf, KV),
        (format!("gentoo-{KV}.EFI"), pf, KV),
        (format!("{MID}-{KV}.efi"), "gentoo-kernel-6.18.65-r2", KV),
        (format!("{MID}-{patched}.efi"), "gentoo-kernel-bin-6.18.65_p1", patched),
    ] {
        assert_eq!(problems(&uki, pf, k), Vec::<String>::new(), "{uki} {pf} {k}");
    }
    for (uki, pf, k) in [
        // Another kernel's UKI, or one whose name only looks like K's.
        (format!("{MID}-{KV_OLD}.efi"), pf, KV),
        (format!("{MID}-{KV}-bin.efi"), pf, KV),
        (format!("{MID}-{KV}+old.efi"), pf, KV),
        (format!("{MID}-{KV}+3-.efi"), pf, KV),
        // K isn't the installed package's kernel.
        (format!("{MID}-{KV}.efi"), "gentoo-kernel-bin-6.18.6", KV),
        (format!("{MID}-{KV}.efi"), "gentoo-kernel-bin-6.18.65_p1", KV),
        (format!("{MID}-6.18.65-gentoo.efi"), pf, "6.18.65-gentoo"),
    ] {
        assert_eq!(problems(&uki, pf, k), [initrd_refusal(k)], "{uki} {pf} {k}");
    }
}

/// An initramfs at /lib/modules/K/initrd stays refused wherever the kept
/// generic UKI doesn't account for it: another layout, loader or generator,
/// no generic-uki, a second kernel the dump can't tie to its own generic UKI.
#[test]
fn gentoo_uki_initrd_refusals() {
    let refused = |change: &dyn Fn(&mut Value)| {
        let p = plan(&gentoo_sdboot(true), change).1.problems;
        assert!(p.contains(&initrd_refusal(KV)), "{p:?}");
        p
    };
    let ik = |key: &'static str, to: &'static str| {
        move |v: &mut Value| v.at_mut(&["boot", "initramfs", "installkernel"]).unwrap().put(key, to)
    };
    for layout in ["bls", "grub", "compat", "efistub"] {
        refused(&ik("layout", layout));
    }
    refused(&ik("uki_generator", "ukify"));
    refused(&|v| v.at_mut(&["boot", "initramfs"]).unwrap().put("generator", "dracut"));
    refused(&|v| v.at_mut(&["boot", "loader"]).unwrap().put("name", "grub"));
    refused(&|v| v.at_mut(&["boot", "gentoo"]).unwrap().put("generic_uki", false));
    // A dump that doesn't say which distribution kernels are installed.
    assert_eq!(refused(&|v| v.at_mut(&["boot", "initramfs"]).unwrap().put("evidence", Value::Null)), [initrd_refusal(KV)]);
    // No UKI on the ESP.
    let t = gentoo_sdboot(true);
    std::fs::remove_file(t.p(&format!("/efi/EFI/Linux/{MID}-{KV}.efi"))).unwrap();
    assert!(plan(&t, |_| {}).1.problems.contains(&initrd_refusal(KV)));
    // The bls layout's own tree, dracut's images on the ESP.
    let t = gentoo_sdboot(false);
    t.file(&format!("/usr/lib/modules/{KV}/initrd"), "i");
    assert_eq!(plan(&t, |_| {}).1.problems, [initrd_refusal(KV)]);

    // A second kernel with an initramfs there, made on the machine, with
    // or without a UKI of its own: only the generic UKI's is let through.
    for uki in [false, true] {
        let t = gentoo_sdboot(true);
        t.file(&format!("/usr/lib/modules/{KV_OLD}/initrd"), "i");
        if uki {
            t.file(&format!("/efi/EFI/Linux/{MID}-{KV_OLD}.efi"), vec![8u8; 512]);
        }
        assert_eq!(plan(&t, |_| {}).1.problems, [initrd_refusal(KV_OLD)], "{uki}");
    }
    // Two distribution kernels: generic_uki doesn't say whose it is, so
    // neither is let through.
    let t = gentoo_sdboot(true);
    gentoo_packages(&t, &[("sys-kernel", "gentoo-kernel-bin-6.12.60", "abi_x86_64 amd64 kernel_linux")]);
    t.file(&format!("/usr/lib/modules/{KV_OLD}/initrd"), "i")
        .file(&format!("/efi/EFI/Linux/{MID}-{KV_OLD}.efi"), vec![8u8; 512]);
    // Nor a hand-made kernel's, which keeps the plain refusal.
    t.file("/usr/lib/modules/6.1.9-mine/initrd", "i")
        .file(&format!("/efi/EFI/Linux/{MID}-6.1.9-mine.efi"), vec![8u8; 512]);
    let b = plan(&t, |_| {}).1;
    let mut p = b.problems;
    p.sort();
    let unclear = |k: &str| {
        format!("Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, and 2 distribution kernels are installed (gentoo-kernel-bin-6.12.60, gentoo-kernel-bin-6.18.65): the dump doesn't say which of them has the prebuilt generic UKI, so bko-holt load can't tell whether that initramfs belongs to it; remove the older kernel on the source (emerge --depclean) and dump again, or dump again with a bko-holt whose dump tells them apart (this one's doesn't)")
    };
    assert_eq!(p, [initrd_refusal("6.1.9-mine"), unclear(KV_OLD), unclear(KV)]);
    // Nor is any of their UKIs called the generic one.
    assert!(!b.notes.iter().any(|n| n.contains("the prebuilt generic UKI (")), "{:?}", b.notes);
    // Another reason to refuse as well: the plain refusal.
    let p = plan(&t, |v| v.at_mut(&["boot", "loader"]).unwrap().put("name", "grub")).1.problems;
    assert!(p.contains(&initrd_refusal(KV)) && p.contains(&initrd_refusal(KV_OLD)), "{p:?}");
}

/// The evidence's other wording: the package built with USE=initramfs too.
#[test]
fn gentoo_uki_with_use_initramfs() {
    let t = gentoo_sdboot(true);
    gentoo_packages(&t, &[("sys-kernel", "gentoo-kernel-bin-6.18.65", "abi_x86_64 amd64 generic-uki initramfs kernel_linux")]);
    let (v, b) = plan(&t, |_| {});
    let line = "gentoo-kernel-bin-6.18.65 is built with USE=initramfs";
    assert!(arr(&v, &["boot", "initramfs", "evidence"]).iter().any(|e| e.as_str() == Some(line)));
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(b.notes.iter().any(|n| n.contains("the prebuilt generic UKI (")), "{:?}", b.notes);
}

/// What else the ESP holds is kept and size-checked as before, but not
/// called generic: a second kernel's hand-made UKI (no initramfs of it in
/// /lib/modules), a second UKI named for the package's kernel, and a kernel
/// an earlier bls layout left.
#[test]
fn gentoo_uki_other_kernels_noted() {
    let unknown = "came back with the ESP as they were, and nothing is remade; bko-holt can't tell what made them, and one made on the source machine may hold only that machine's drivers, so it may not boot on other hardware";
    let own = format!("/efi/EFI/Linux/{MID}-{KV}.efi");
    let generic = format!("Gentoo: the prebuilt generic UKI ({own}) came back with the ESP as it was; nothing is remade, and systemd-boot finds it in EFI/Linux");
    let hand = "/efi/EFI/Linux/custom-6.1.9-mine.efi";
    let t = gentoo_sdboot(true);
    t.file(hand, vec![8u8; 512]);
    let (v, b) = plan(&t, |_| {});
    assert_eq!(lib_modules_initrd(&v), [KV]);
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(b.notes.contains(&generic), "{:?}", b.notes);
    assert!(b.notes.contains(&format!("Gentoo: the other UKIs in EFI/Linux ({hand}) {unknown}")), "{:?}", b.notes);
    let bt = boot_stage(&b);
    assert!(bt.contains(&format!("/mnt/bko-target{own} 4096")) && bt.contains(&format!("/mnt/bko-target{hand} 512")), "{bt}");

    let t = gentoo_sdboot(true);
    let second = format!("/efi/EFI/Linux/custom-{KV}.efi");
    t.file(&second, vec![8u8; 512]);
    let b = plan(&t, |_| {}).1;
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(!b.notes.iter().any(|n| n.contains("the prebuilt generic UKI (")), "{:?}", b.notes);
    let n = b.notes.iter().find(|n| n.starts_with("Gentoo: the UKIs in EFI/Linux (")).expect("the note");
    assert!(n.contains(&own) && n.contains(&second) && n.ends_with(unknown), "{n}");

    let t = gentoo_sdboot(true);
    t.file(&format!("/efi/{MID}/{KV_OLD}/linux"), "k")
        .file(&format!("/efi/{MID}/{KV_OLD}/initrd"), "i")
        .file(
            &format!("/efi/loader/entries/{MID}-{KV_OLD}.conf"),
            format!("title Gentoo Linux\nversion {KV_OLD}\nlinux /{MID}/{KV_OLD}/linux\ninitrd /{MID}/{KV_OLD}/initrd\n"),
        );
    let b = plan(&t, |_| {}).1;
    assert_eq!(b.problems, Vec::<String>::new());
    assert!(b.notes.contains(&generic), "{:?}", b.notes);
    assert!(
        b.notes.contains(&format!("Gentoo: the kernels systemd-boot's own entries name (/efi/{MID}/{KV_OLD}/linux), with any initramfs of theirs, {unknown}")),
        "{:?}",
        b.notes
    );
}

/// GF8's refusals: dracut's and ukify's UKIs (host-only), a kernel not
/// built generic-uki, an initrd generator, no UKI on the ESP, another loader.
#[test]
fn gentoo_uki_refusals() {
    let with = |change: &dyn Fn(&mut Value)| plan(&gentoo_sdboot(true), change).1.problems;
    let p = with(&|v| {
        v.at_mut(&["boot", "initramfs", "installkernel"]).unwrap().put("uki_generator", "ukify");
    });
    assert!(p.iter().any(|p| p.contains("says uki_generator=ukify; bko-holt load doesn't make unified kernel images")), "{p:?}");
    let p = with(&|v| {
        v.at_mut(&["boot", "initramfs", "installkernel"]).unwrap().put("uki_generator", "dracut");
        v.at_mut(&["boot", "initramfs"]).unwrap().put("generator", "dracut");
    });
    assert!(p.iter().any(|p| p.contains("uki_generator=dracut")), "{p:?}");
    assert!(p.iter().any(|p| p.contains("uki layout with initrd_generator=dracut")), "{p:?}");
    let p = with(&|v| {
        if let Some(Value::Obj(g)) = v.at_mut(&["boot", "gentoo"]) {
            g.retain(|(k, _)| k != "generic_uki");
        }
    });
    assert!(p.iter().any(|p| p.contains("no distribution kernel is built with USE=generic-uki")), "{p:?}");
    let p = with(&|v| {
        for e in v.at_mut(&["boot", "esps"]).and_then(Value::as_array_mut).unwrap() {
            if let Some(f) = e.at_mut(&["contents", "files"]).and_then(Value::as_array_mut) {
                f.retain(|f| !f.get("path").and_then(Value::as_str).is_some_and(|p| p.starts_with("EFI/Linux/")));
            }
        }
    });
    assert!(p.iter().any(|p| p.contains("found no UKI in an ESP's EFI/Linux")), "{p:?}");
    let p = with(&|v| {
        v.at_mut(&["boot", "loader"]).unwrap().put("name", "grub");
    });
    assert!(p.iter().any(|p| p.contains("layout=uki with boot loader grub")), "{p:?}");
}

/// Audit mut-8: `BOOTCTL_KEEP_ETC` stopped after bootctl wrote the token and
/// before it put the source's back, then run again: the rerun removes the
/// link it had kept the source's file by (`rm -f "$k"`) and keeps bootctl's
/// file instead.  A source with no entry-token gains one.
#[test]
fn bootctl_keep_etc_stopped_keeps_the_sources_token() {
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;
    let base = std::env::temp_dir().join(format!("bko-keep-etc-stopped-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let bin = base.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    // bootctl writes the token it finds (or its own choice) as a new file.
    let stub = bin.join("chroot");
    std::fs::write(
        &stub,
        "#!/bin/sh\nt=$1; f=$t/etc/kernel/entry-token; mkdir -p \"$t/etc/kernel\"; tok=$(head -n 1 \"$f\" 2>/dev/null); printf '%s\\n' \"${tok:-0123456789abcdef0123456789abcdef}\" >\"$f.tmp\" && mv -f \"$f.tmp\" \"$f\"; [ -z \"$BKO_STUB_STOP\" ] || kill -TERM $PPID\n",
    )
    .unwrap();
    crate::testutil::executable(&stub);
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
    let go = |t: &std::path::Path, stop: &str| {
        Command::new("sh")
            .args(["-c", BOOTCTL_KEEP_ETC, "sh"])
            .arg(t)
            .env("PATH", &path)
            .env("BKO_STUB_STOP", stop)
            .status()
            .unwrap()
            .success()
    };
    let mut wrong = Vec::new();
    // The source's own token file.
    let t = base.join("own");
    std::fs::create_dir_all(t.join("etc/kernel")).unwrap();
    let f = t.join("etc/kernel/entry-token");
    std::fs::write(&f, "mine\n").unwrap();
    let ino = std::fs::metadata(&f).unwrap().ino();
    // Run to its end, the step keeps it.
    assert!(go(&t, ""));
    assert_eq!(std::fs::metadata(&f).unwrap().ino(), ino);
    assert!(!go(&t, "1"));
    assert!(go(&t, ""));
    if std::fs::metadata(&f).unwrap().ino() != ino {
        wrong.push("the source's entry-token is replaced by bootctl's new file".to_string());
    }
    // A source without one.
    let t = base.join("none");
    std::fs::create_dir_all(t.join("etc/kernel")).unwrap();
    assert!(!go(&t, "1"));
    assert!(go(&t, ""));
    if t.join("etc/kernel/entry-token").exists() {
        wrong.push("a source without entry-token has one".to_string());
    }
    std::fs::remove_dir_all(&base).unwrap();
    assert!(wrong.is_empty(), "{wrong:#?}");
}
