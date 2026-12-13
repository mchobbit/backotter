//! Gentoo with systemd-boot (docs/design/gentoo-finish.md GF5): the
//! `gentoo-sdboot` guest's shape, systemd, / ext4, the ESP at /efi,
//! systemd-boot by `bootctl install`, installkernel[dracut,systemd,
//! systemd-boot]'s bls layout (each kernel and dracut's initrd on the ESP
//! under the machine ID, a loader entry naming them).

use super::{ESP, LINUX, MIB, arr, efi_load_option, ext4_with, fat, gentoo_packages, put, run, s};
use crate::json::Value;
use crate::load::commands::{self, Built, Cmd, DRACUT_ONE_IMAGE};
use crate::load::{Parsed, Stage, layout::Layout, target::Mapping};
use crate::parttable::build::{GptSpec, write_gpt};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const KV: &str = "6.18.65-gentoo-dist";
const KV_OLD: &str = "6.12.60-gentoo-dist";
const MID: &str = "0123456789abcdef0123456789abcdef";
const ESP_UUID: &str = "4e5f6a7b-3333-4222-8333-944455556666";
const ROOT_UUID: &str = "1a2b3c4d-5e6f-4a1b-8c2d-3e4f5a6b7c8d";

/// gentoo-sdboot's disk and files: GPT with a 35 MiB ESP at /efi, swap, /
/// ext4; systemd-boot from sys-apps/systemd[boot] (`LoaderInfo`, its EFI
/// files and loader.conf); two kernels as kernel-install's bls layout puts
/// them (ESP/MID/K/linux and initrd, entries MID-K.conf) and install.conf's
/// layout=bls with dracut.
fn gentoo_sdboot() -> Tree {
    use crate::efi::{GLOBAL, LOADER};
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-gentoo-sdboot");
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
    gentoo_packages(&t, &pkgs);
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

/// GF5: gentoo-sdboot read back and planned.  The dump's boot.gentoo.bls
/// lists both kernels from their entries (ESP /efi, the machine ID as the
/// token, each initrd and its size); the plan remakes each initramfs with
/// dracut where the entry names it on the ESP (plain `DRACUT_ONE_IMAGE`:
/// vfat keeps no mode), then reinstalls systemd-boot and makes its NVRAM
/// entry; nothing GRUB's, nothing in /boot.
#[test]
fn gentoo_sdboot_bls() {
    let (v, b) = plan(&gentoo_sdboot(), |_| {});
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
    let bootctl = bt
        .find("chroot /mnt/bko-target bootctl install --no-variables\n")
        .expect(&bt);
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

/// GF5's refusals: an ESP directory that isn't the machine's (a reinstalled
/// ESP: /etc/machine-id changed, or an entry token that names another), no
/// machine ID at all, a kernel without modules (a note, its image kept),
/// a dump without boot.gentoo.bls, bls on GRUB, and an initrd path that
/// leaves the ESP.
#[test]
fn gentoo_sdboot_refusals() {
    let other = "fedcba9876543210fedcba9876543210";
    let (_, b) = plan(&gentoo_sdboot(), |v| {
        v.at_mut(&["boot", "gentoo", "bls"]).unwrap().put("machine_id", other);
    });
    assert_eq!(b.problems.len(), 2, "{:?}", b.problems);
    assert!(
        b.problems.iter().all(|p| p.contains(&format!("under /efi/{MID}/, but the source's /etc/machine-id is {other}"))
            && p.contains("refuses an ESP whose kernel directory isn't the machine's")),
        "{:?}",
        b.problems
    );
    assert!(!boot_stage(&b).contains(DRACUT_ONE_IMAGE), "no dracut when refused");
    // An entry token wins over the machine ID: the same directory is fine
    // when the token names it, refused when it names another.
    let (_, b) = plan(&gentoo_sdboot(), |v| {
        let bls = v.at_mut(&["boot", "gentoo", "bls"]).unwrap();
        bls.put("machine_id", other);
        bls.put("entry_token", MID);
    });
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (_, b) = plan(&gentoo_sdboot(), |v| {
        v.at_mut(&["boot", "gentoo", "bls"]).unwrap().put("entry_token", "gentoo");
    });
    assert!(b.problems.iter().any(|p| p.contains("the source's /etc/kernel/entry-token is gentoo")), "{:?}", b.problems);
    let (_, b) = plan(&gentoo_sdboot(), |v| {
        v.at_mut(&["boot", "gentoo", "bls"]).unwrap().put("machine_id", Value::Null);
    });
    assert!(b.problems.iter().any(|p| p.contains("has no /etc/machine-id")), "{:?}", b.problems);
    // The dump read in full: the machine ID file gone makes that refusal.
    let t = gentoo_sdboot();
    std::fs::remove_file(t.root().join("etc/machine-id")).unwrap();
    let (v, b) = plan(&t, |_| {});
    assert!(v.at(&["boot", "gentoo", "bls", "machine_id"]).is_some_and(Value::is_null));
    assert!(b.problems.iter().any(|p| p.contains("has no /etc/machine-id")), "{:?}", b.problems);
    // A kernel whose modules are gone keeps its image, with a note.
    let t = gentoo_sdboot();
    std::fs::remove_dir_all(t.root().join(format!("usr/lib/modules/{KV_OLD}"))).unwrap();
    let (_, b) = plan(&t, |_| {});
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.iter().any(|n| n.contains(&format!("kernel {KV_OLD} has no /lib/modules/{KV_OLD}"))), "{:?}", b.notes);
    assert_eq!(boot_stage(&b).matches(&crate::load::shell_quote(DRACUT_ONE_IMAGE)).count(), 1);
    // No boot.gentoo.bls (an older dump).
    let (_, b) = plan(&gentoo_sdboot(), |v| {
        if let Some(Value::Obj(g)) = v.at_mut(&["boot", "gentoo"]) {
            g.retain(|(k, _)| k != "bls");
        }
    });
    assert!(b.problems.iter().any(|p| p.contains("no boot.gentoo.bls")), "{:?}", b.problems);
    // bls with GRUB as the loader.
    let (_, b) = plan(&gentoo_sdboot(), |v| {
        v.at_mut(&["boot", "loader"]).unwrap().put("name", "grub");
    });
    assert!(b.problems.iter().any(|p| p.contains("layout=bls with boot loader grub")), "{:?}", b.problems);
    // An initrd path out of the ESP.
    let (_, b) = plan(&gentoo_sdboot(), |v| {
        let k = v.at_mut(&["boot", "gentoo", "bls", "kernels", "0"]).unwrap();
        let i = k.get("initrd").and_then(Value::as_str).unwrap().to_string();
        k.put("initrd", i.replace("/initrd", "/../../etc/x"));
    });
    assert!(b.problems.iter().any(|p| p.contains("not a plain path on the ESP")), "{:?}", b.problems);
    assert!(!boot_stage(&b).contains("/etc/x"));
    // ugrd with the bls layout: not remade there.
    let (_, b) = plan(&gentoo_sdboot(), |v| {
        v.at_mut(&["boot", "initramfs"]).unwrap().put("generator", "ugrd");
    });
    assert!(b.problems.iter().any(|p| p.contains("remakes only dracut's initramfs (or none), not ugrd's")), "{:?}", b.problems);
}

/// Only Gentoo's dump grows boot.gentoo.bls: the same ESP on another
/// distribution has none, and Gentoo without a /TOKEN/K/ entry none either.
#[test]
fn gentoo_bls_only_where_there_is_one() {
    let t = gentoo_sdboot();
    std::fs::write(t.root().join("etc/os-release"), "NAME=\"Arch Linux\"\nID=arch\n").unwrap();
    std::fs::remove_file(t.root().join("etc/gentoo-release")).unwrap();
    std::fs::remove_dir_all(t.root().join("var/db/pkg")).unwrap();
    let v = run(&t, true, FakeRunner::default());
    assert!(v.at(&["boot", "gentoo"]).is_none());
    let t = gentoo_sdboot();
    for k in [KV, KV_OLD] {
        let p = t.root().join(format!("efi/loader/entries/{MID}-{k}.conf"));
        let e = std::fs::read_to_string(&p).unwrap().replace(&format!("/{MID}/{k}/"), &format!("/vmlinuz-{k}-"));
        std::fs::write(&p, e).unwrap();
    }
    let v = run(&t, true, FakeRunner::default());
    assert!(v.at(&["boot", "gentoo", "bls"]).is_none(), "{:?}", v.at(&["boot", "gentoo"]));
}
