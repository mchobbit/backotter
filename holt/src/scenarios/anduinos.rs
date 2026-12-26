//! `AnduinOS` (docs/design/anduinos.md).

use super::{LINUX, MIB, arr, efi_load_option, put, run, s, u, unflag_exe};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::parttable::{BIOS_BOOT, ESP};
use crate::probe::{btrfs, fat, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const ANDUINOS_KV: &str = "7.0.0-38-generic";

const ANDUINOS_ESP: &str = "a2d00105-0000-4000-8000-000000000001";

/// The btrfs (`btrfs::sample::image`'s UUID).
const ANDUINOS_ROOT: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";

/// The six subvolumes the installer makes, and where fstab mounts them.
const ANDUINOS_SUBVOLS: [(&str, &str); 6] = [
    ("@root", "/"),
    ("@home", "/home"),
    ("@log", "/var/log"),
    ("@snapshots", "/.snapshots"),
    ("@containers", "/var/lib/containers"),
    ("@libvirt", "/var/lib/libvirt/images"),
];

/// The Disk Snapshots Manager's two read-only "New OS" baselines, in its own
/// tree in @snapshots (anduinos2's layout): System's of @root, Home's of
/// @home, each under a directory named by its record's id.
const ANDUINOS_BASELINES: [(&str, &str, u32); 2] = [
    (
        "@snapshots/anduinos-btrfs-snapshots-manager/deployments/a2d0d3b1-0000-4000-8000-000000000001/root",
        "@root",
        256,
    ),
    (
        "@snapshots/anduinos-btrfs-snapshots-manager/personal/snapshots/a2d0d3b1-0000-4000-8000-000000000002/home",
        "@home",
        257,
    ),
];

/// `AnduinOS` 2.0.5 as its installer lays it out for "erase disk"
/// (docs/design/anduinos.md, "What A1 found"), in small (the ESP is 1 GiB
/// there): GPT with a 2 MiB BIOS boot partition holding GRUB's i386-pc core
/// (boot.img in the protective MBR: the installer runs grub-install
/// --target=i386-pc too), a vfat ESP at /boot/efi, a swap partition and one
/// btrfs whose six subvolumes are mounted defaults,subvol=@X,compress=zstd:3,
/// noatime, with the Disk Snapshots Manager's read-only baselines of @root
/// and @home in @snapshots; dracut's /boot/initrd.img-K (Debian's dracut.conf.d
/// names it so); `AnduinOS`'s GRUB, signed with the machine's MOK, behind
/// shim in EFI/AnduinOS and at the fallback path (shim, GRUB and
/// `MokManager`); booted from NVRAM's shim entry with Secure Boot on.
pub(super) fn anduinos() -> Tree {
    use crate::efi::GLOBAL;
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-anduinos");
    let k = ANDUINOS_KV;
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "a2d00105-0000-4000-8000-00000000d15c",
            parts: vec![
                (
                    BIOS_BOOT,
                    "a2d00105-0000-4000-8000-000000000004",
                    2048,
                    6143,
                    0,
                    "bios-boot",
                ),
                (ESP, ANDUINOS_ESP, 6144, 77823, 0, "efi-system"),
                (
                    SWAP,
                    "a2d00105-0000-4000-8000-000000000002",
                    77824,
                    86015,
                    0,
                    "swap",
                ),
                (
                    LINUX,
                    "a2d00105-0000-4000-8000-000000000003",
                    86016,
                    204_766,
                    0,
                    "root",
                ),
            ],
        },
    );
    // grub-install --target=i386-pc: boot.img's code in the protective MBR,
    // core.img in the BIOS boot partition.
    img[..440].copy_from_slice(&grub::grub2_boot_img(2048)[..440]);
    put(&mut img, 2048, &grub::grub2_diskboot_img());
    put(&mut img, 6144, &fat::sample::fat32(71680, 0xa2d0_0105, ""));
    put(&mut img, 77824, &misc::sample::swap(1024, ""));
    put(
        &mut img,
        86016,
        &btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let swap_uuid = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let mut mountinfo = String::new();
    let mut fstab = String::new();
    for (i, (sv, at)) in ANDUINOS_SUBVOLS.iter().enumerate() {
        let parent = if *at == "/" { 1 } else { 26 };
        mountinfo.push_str(&format!("{} {parent} 0:25 /{sv} {at} rw,noatime shared:{} - btrfs /dev/vda4 rw,compress=zstd:3,space_cache=v2,subvolid={},subvol=/{sv}\n", 26 + i, i + 1, 256 + i));
        fstab.push_str(&format!(
            "UUID={ANDUINOS_ROOT} {at} btrfs defaults,subvol={sv},compress=zstd:3,noatime 0 {}\n",
            if *at == "/" { 1 } else { 2 }
        ));
    }
    mountinfo.push_str(
        "40 26 254:2 / /boot/efi rw,relatime shared:9 - vfat /dev/vda2 rw,fmask=0077,dmask=0077\n",
    );
    fstab.push_str(&format!(
        "UUID=A2D0-0105 /boot/efi vfat umask=0077 0 1\nUUID={swap_uuid} none swap sw 0 0\n"
    ));
    let (shim, grub, mm) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200]);
    let stub = format!(
        "search.fs_uuid {ANDUINOS_ROOT} root \nset prefix=($root)'/@root/boot/grub'\nconfigfile $prefix/grub.cfg\n"
    );
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 4096, &img)
        .partition("vda", "vda2", "254:2", 2, 6144, 71680, &img)
        .partition("vda", "vda3", "254:3", 3, 77824, 8192, &img)
        .partition("vda", "vda4", "254:4", 4, 86016, 118_751, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{ANDUINOS_ESP}"), "../../vda2")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), efi_load_option("AnduinOS", 2, 6144, 71680, ANDUINOS_ESP, "\\EFI\\AnduinOS\\shimx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 1])
        .file("/proc/self/mountinfo", mountinfo)
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/vda3                               partition\t4096\t\t0\t\t-2\n/dev/zram0                              partition\t2048\t\t0\t\t100\n")
        .file("/etc/fstab", fstab)
        .file("/usr/lib/os-release", "PRETTY_NAME=\"AnduinOS 2.0.5\"\nNAME=\"AnduinOS\"\nVERSION_ID=\"2.0.5\"\nVERSION=\"2.0.5 (Resolute Ringtail)\"\nVERSION_CODENAME=resolute\nID=anduinos\nID_LIKE=debian\nUBUNTU_CODENAME=resolute\n")
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "forky/sid\n")
        .symlink("/lib", "usr/lib")
        .file("/etc/dracut.conf.d/01-debian.conf", "initrdname=\"initrd.img-${kernel}\"\n")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initrd.img-{k}"), "dracut")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{k}"))
        .symlink("/boot/initrd.img", &format!("initrd.img-{k}"))
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/boot/grub/i386-pc/normal.mod", "x")
        .file("/boot/grub/i386-pc/core.img", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("insmod part_gpt\ninsmod btrfs\nsearch --no-floppy --fs-uuid --set=root {ANDUINOS_ROOT}\nmenuentry 'AnduinOS' {{\n\tlinux\t/@root/boot/vmlinuz-{k} root=UUID={ANDUINOS_ROOT} ro rootflags=subvol=@root quiet splash\n\tinitrd\t/@root/boot/initrd.img-{k}\n}}\n"),
        )
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_DISTRIBUTOR=`( . /etc/os-release; echo ${NAME:-AnduinOS} ) 2>/dev/null || echo AnduinOS`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/boot/efi/EFI/AnduinOS/shimx64.efi", &shim)
        .file("/boot/efi/EFI/AnduinOS/grubx64.efi", &grub)
        .file("/boot/efi/EFI/AnduinOS/mmx64.efi", &mm)
        .file("/boot/efi/EFI/AnduinOS/grub.cfg", &stub)
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/grubx64.efi", &grub)
        .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm)
        .file("/var/lib/shim-signed/mok/MOK.der", b"0\x82\x03\x1fAnduinOS Secure Boot MOK (test)")
        .file("/var/lib/shim-signed/mok/MOK.priv", "not for the dump")
        .dir("/var/lib/anduinos-btrfs-snapshots-manager")
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "anduinos-pc\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@root/boot/vmlinuz-{k} root=UUID={ANDUINOS_ROOT} ro rootflags=subvol=@root quiet splash\n"));
    let pkgs = [
        ("anduinos-grub", "2.0.5+repack1-2"),
        ("anduinos-shim-signed", "1.61+15.8-0ubuntu1+anduinos1"),
        ("anduinos-secureboot-toolkit", "2.0.5-4"),
        ("anduinos-btrfs-snapshots-manager", "2.0.5-3"),
        ("mokutil", "0.7.2-1"),
        ("sbsigntool", "0.9.4-3.2"),
        ("dracut", "110-11ubuntu0.1"),
        ("linux-generic-hwe-26.04", "7.0.0-38.38"),
        ("linux-image-7.0.0-38-generic", "7.0.0-38.38"),
        ("efibootmgr", "18-2"),
        ("btrfs-progs", "6.17.1-1"),
        ("dosfstools", "4.2-1.2"),
        ("e2fsprogs", "1.47.3-1"),
    ];
    let status: String = pkgs
        .iter()
        .map(|(n, v)| {
            format!(
                "Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"
            )
        })
        .collect();
    t.file("/var/lib/dpkg/status", status);
    t
}

/// What btrfs answers on `AnduinOS`: the six subvolumes, and the snapshot
/// manager's two read-only "New OS" baselines (of @root and @home) in its
/// tree in @snapshots.
pub(super) fn anduinos_runner() -> FakeRunner {
    let u = |n: u32| format!("a2d0b7f5-0000-4000-8000-000000000{n}");
    let mut list = String::new();
    for (i, (sv, _)) in ANDUINOS_SUBVOLS.iter().enumerate() {
        let id = 256 + i as u32;
        list.push_str(&format!(
            "ID {id} gen 900 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/{sv}\n",
            u(id)
        ));
    }
    let mut ro = String::new();
    for (i, (path, _, parent)) in ANDUINOS_BASELINES.iter().enumerate() {
        let id = 262 + i as u32;
        list.push_str(&format!("ID {id} gen 640 parent 259 top level 259 parent_uuid {} uuid {} path <FS_TREE>/{path}\n", u(*parent), u(id)));
        ro.push_str(&format!(
            "ID {id} gen 640 top level 259 path <FS_TREE>/{path}\n"
        ));
    }
    let mut r = FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /", &list)
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", &ro);
    for (path, _, _) in ANDUINOS_BASELINES {
        let at = format!("/.snapshots{}", &path["@snapshots".len()..]);
        r = r
            .with(&format!("btrfs property get -t s {at}"), "ro=true\n")
            .with(&format!("btrfs property get -t i {at}"), "");
    }
    for (_, at) in ANDUINOS_SUBVOLS {
        r = r
            .with(&format!("btrfs property get -t s {at}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {at}"), "");
    }
    r
}

/// `AnduinOS`'s plan from a tree, the source disk vda going to vdb.
fn anduinos_plan(t: &Tree) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let v = run(t, true, anduinos_runner());
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// `AnduinOS` read back and planned (docs/design/anduinos.md): supported by
/// its ID; GRUB through shim from `BootCurrent`, the ESP directory's case
/// kept; boot.loader.mok with the certificate's SHA-256; dracut as the
/// generator; the six subvolumes and the read-only snapshot.  load runs
/// dracut's loop, no grub-install (the MOK-signed GRUB is the restored
/// ESP's), update-grub with os-prober off, makes shim's boot entry, and
/// notes the MOK and the snapshot manager's records.
#[test]
fn anduinos_guest() {
    use crate::load::{Stage, commands::Cmd};
    let k = ANDUINOS_KV;
    let (v, b) = anduinos_plan(&anduinos());
    assert_eq!(s(&v, &["os", "id"]), "anduinos");
    assert_eq!(s(&v, &["os", "version_id"]), "2.0.5");
    assert_eq!(s(&v, &["os", "pretty_name"]), "AnduinOS 2.0.5");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(true)));
    for (p, ver) in [
        ("anduinos-grub", "2.0.5+repack1-2"),
        ("anduinos-shim-signed", "1.61+15.8-0ubuntu1+anduinos1"),
        ("anduinos-secureboot-toolkit", "2.0.5-4"),
        ("anduinos-btrfs-snapshots-manager", "2.0.5-3"),
        ("mokutil", "0.7.2-1"),
        ("dracut", "110-11ubuntu0.1"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert_eq!(s(l, &["package"]), "anduinos-grub");
    assert_eq!(s(l, &["shim_package"]), "anduinos-shim-signed");
    assert_eq!(s(l, &["mok", "cert"]), "/var/lib/shim-signed/mok/MOK.der");
    let fp = crate::bytes::sha256_hex(b"0\x82\x03\x1fAnduinOS Secure Boot MOK (test)");
    assert_eq!(s(l, &["mok", "sha256"]), fp);
    assert!(!v.compact().contains("not for the dump"));
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    let kernels = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(
        kernels.len(),
        1,
        "{}",
        v.at(&["boot", "kernels"]).unwrap().compact()
    );
    assert_eq!(s(&kernels[0], &["version"]), k);
    assert_eq!(u(&kernels[0], &["initrd_bytes"]), 6);
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
        .collect();
    assert!(
        files.contains(&("EFI/BOOT/BOOTX64.EFI", Some("EFI/AnduinOS/shimx64.efi"))),
        "{files:?}"
    );
    assert_eq!(files.len(), 7, "{files:?}");
    let subs: Vec<(String, bool)> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| {
            (
                s(x, &["path"]).to_string(),
                x.get("readonly") == Some(&Value::Bool(true)),
            )
        })
        .collect();
    let mut want: Vec<(String, bool)> = ANDUINOS_SUBVOLS
        .iter()
        .map(|(sv, _)| (format!("<FS_TREE>/{sv}"), false))
        .collect();
    want.extend(
        ANDUINOS_BASELINES
            .iter()
            .map(|(p, _, _)| (format!("<FS_TREE>/{p}"), true)),
    );
    assert_eq!(subs, want);
    // The BIOS boot partition and GRUB's i386-pc core in it: the installer's
    // BIOS install beside the UEFI one.
    let disk = v.at(&["storage", "disks", "0"]).unwrap();
    assert_eq!(s(disk, &["partitions", "0", "type_name"]), "BIOS boot");
    assert_eq!(s(disk, &["boot_code", "kind"]), "grub2");
    assert_eq!(
        disk.at(&["boot_code", "grub_core_present"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(s(disk, &["boot_code", "grub_core_in"]), "partition");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    let top = format!("{RUN_DIR}/btrfs/{ANDUINOS_ROOT}");
    for (sv, _) in ANDUINOS_SUBVOLS {
        assert!(
            f.contains(&format!("btrfs subvolume create {top}/{sv}\n")),
            "{sv}: {f}"
        );
    }
    let p: String = b.stage(Stage::Partition).iter().map(Cmd::shell).collect();
    assert!(
        p.contains("/dev/vdb1 : start=2048, size=4096, type=21686148-6449-6E6F-744E-656564454649"),
        "{p}"
    );
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        m.contains("subvol=@libvirt,compress=zstd:3,noatime")
            && m.contains("/mnt/bko-target/var/lib/libvirt/images\n")
            && m.contains("/mnt/bko-target/boot/efi\n"),
        "{m}"
    );
    // Both baselines come back as snapshots of their parents, made exact
    // from the backup (extents shared), then read-only again.
    let r: String = {
        use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&[
            "l.json".to_string(),
            "--repo".into(),
            "/srv/repo".into(),
            "--password-file".into(),
            "/run/pw".into(),
        ]) else {
            unreachable!()
        };
        let rb = commands::build(
            &Layout::from_json(v.clone()).unwrap(),
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        );
        assert!(rb.problems.is_empty(), "{:?}", rb.problems);
        rb.stage(Stage::Restore).iter().map(Cmd::shell).collect()
    };
    for (path, parent, _) in ANDUINOS_BASELINES {
        let at = &path["@snapshots".len()..];
        let from = if parent == "@root" { "/" } else { "/home" };
        // BackShot2's btrfs-1 content, chattr +i and +a in @root's /srv
        // and not in the deployment's snapshot of it: off in the snapshot
        // before its exact restore removes them.
        assert!(r.contains(&format!("btrfs subvolume snapshot {top}/{parent} \"$d\" && {} clear-restricting-flags \"$d\" && RUSTIC_STRICT_EXIT=true ", unflag_exe())), "{parent}: {r}");
        assert!(
            r.contains(&format!(
                "--exact --clone-from {from}={top}/{parent} latest:/.snapshots{at} {top}/{path}"
            )),
            "{path}: {r}"
        );
        assert!(
            r.contains(&format!("btrfs property set -ts {top}/{path} ro true\n")),
            "{path}: {r}"
        );
    }
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let dracut = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            crate::load::shell_quote(crate::load::commands::DRACUT_EACH_KERNEL)
        ))
        .expect(&bt);
    let off = bt.find("[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C update-grub\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 2 --label AnduinOS --loader '\\EFI\\AnduinOS\\shimx64.efi'\n").expect(&bt);
    // The BIOS install made again (only the MBR, the BIOS boot partition
    // and /boot/grub/i386-pc), before update-grub; no EFI grub-install.
    let bios = bt
        .find("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    assert!(
        dracut < off && off < cfg && cfg < nvram && dracut < bios && bios < cfg,
        "{bt}"
    );
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("--target=x86_64-efi")
            && !bt.contains("update-initramfs")
            && !bt.contains("grub-mkconfig")
            && !bt.contains("mokutil")
            && !bt.contains("anduinos-grub-update"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(&format!("AnduinOS: shim, MokManager and AnduinOS's GRUB, signed with the MOK /var/lib/shim-signed/mok/MOK.der (SHA-256 {fp}), are the restored ESP's; grub-install --target=x86_64-efi isn't run"))
            && n.ends_with("enroll it again (`mokutil --import /var/lib/shim-signed/mok/MOK.der`, then confirm it at MokManager on the next boot) or turn Secure Boot off")),
        "{:?}",
        b.notes
    );
    assert!(b.notes.iter().any(|n| n.starts_with("AnduinOS: the Disk Snapshots Manager's records name each snapshot by its Btrfs subvolume UUID")), "{:?}", b.notes);
}

/// `AnduinOS` booted at the fallback path (no NVRAM entry, OVMF with blank
/// variables), Secure Boot off and no MOK variables: EFI/BOOT/BOOTX64.EFI
/// is a copy of shim, so it's through shim still; and without the MOK in
/// the dump, shim and anduinos-grub alone keep the ESP as restored.
#[test]
fn anduinos_fallback_boot() {
    use crate::efi::GLOBAL;
    use crate::load::{Stage, commands::Cmd};
    let t = anduinos();
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    std::fs::remove_file(t.p(&var("Boot0001"))).unwrap();
    t.file(
        &var("Boot0002"),
        efi_load_option(
            "UEFI Misc Device",
            2,
            6144,
            71680,
            ANDUINOS_ESP,
            "\\EFI\\BOOT\\BOOTX64.EFI",
        ),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
    .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0]);
    let (v, b) = anduinos_plan(&t);
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub");
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
    assert!(
        l.get("evidence")
            .unwrap()
            .compact()
            .contains("EFI/BOOT/BOOTX64.EFI is a copy of EFI/AnduinOS/shimx64.efi"),
        "{}",
        l.compact()
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("--target=x86_64-efi")
            && bt.contains("grub-install --target=i386-pc /dev/vdb\n")
            && bt.contains("update-grub\n"),
        "{bt}"
    );
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 2 --label 'UEFI Misc Device' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n"), "{bt}");
    std::fs::remove_file(t.p("/var/lib/shim-signed/mok/MOK.der")).unwrap();
    let (v, b) = anduinos_plan(&t);
    assert!(v.at(&["boot", "loader", "mok"]).is_none());
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("--target=x86_64-efi")
            && bt.contains("grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.contains(
            "signed with the MOK /var/lib/shim-signed/mok/MOK.der (its fingerprint not in the dump)"
        )),
        "{:?}",
        b.notes
    );
}
