//! ostree systems: Fedora Kinoite, Bazzite, Aurora; and Aurora on bootc's
//! composefs backend, which dump refuses.

use super::{LINUX, MIB, arr, put, run, s, u};
use crate::json::Value;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, ext, fat};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

const KINOITE_CSUM: &str = "10e6a37fe91449ab0256dc707f50023505f76d29b6d34844b63843d0950f7de6";

const KINOITE_BOOTCSUM: &str = "1cc099369334fad8952283b3221e6d78fd79263e6dedc35ce40302458681d413";

const KINOITE_KERNEL: &str = "7.3.3-200.fc44.x86_64";

/// The kinoite44 guest (docs/design/bazzite.md, "What B1 found"), booted:
/// UEFI through shim; GPT with the ESP, an ext4 /boot and a btrfs whose
/// subvolumes root, home and var fstab mounts at /, /home and /var.  `/` is
/// a composefs overlay; the physical root (subvolume root) is at /sysroot,
/// the booted deployment's etc bound at /etc before it in mountinfo, and the
/// stateroot's var bound beneath it.  Two deployments of one commit: .1
/// booted and the default (ostree-2.conf), .0 the rollback.
pub(super) fn kinoite_ostree() -> Tree {
    use crate::efi::GLOBAL;
    use crate::efi::real::*;
    let (c, b, v) = (KINOITE_CSUM, KINOITE_BOOTCSUM, KINOITE_KERNEL);
    let t = Tree::new("scn-ostree");
    let mut img = vec![0u8; 96 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "6f1c2c3d-0000-4000-8000-00000000cccc",
            parts: vec![
                (
                    ESP,
                    "e53caff6-0000-4000-8000-000000000001",
                    2048,
                    73727,
                    0,
                    "EFI System Partition",
                ),
                (
                    LINUX,
                    "e53caff6-0000-4000-8000-000000000002",
                    73728,
                    106_495,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "e53caff6-0000-4000-8000-000000000003",
                    106_496,
                    196_574,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1e3b_f9f2, ""));
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    put(
        &mut img,
        106_496,
        &btrfs::sample::image("fedora", 0x1 | 0x20 | 0x40 | 0x100 | 0x200),
    );
    let boot_uuid = "10111213-1415-1617-1819-1a1b1c1d1e1f";
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    // Fedora's shim entry: Debian's from Chopin, renamed (same lengths).
    let shim = BOOT0001_SHIM
        .replace(
            "6400 6500 6200 6900 6100 6e00",
            "4600 6500 6400 6f00 7200 6100",
        )
        .replace(
            "4400 4500 4200 4900 4100 4e00",
            "6600 6500 6400 6f00 7200 6100",
        );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let dep = |n: u32| format!("/sysroot/ostree/deploy/default/deploy/{c}.{n}");
    let fstab = format!(
        "# Updated by bootc-fstab-edit.service\nUUID={root_uuid} / btrfs subvol=root,compress=zstd:1,ro 0 0\nUUID={boot_uuid} /boot ext4 defaults 1 2\nUUID=1E3B-F9F2 /boot/efi vfat defaults,uid=0,gid=0,umask=077,shortname=winnt 0 2\nUUID={root_uuid} /home btrfs subvol=home,compress=zstd:1 0 0\nUUID={root_uuid} /var btrfs subvol=var,compress=zstd:1 0 0\n"
    );
    let bls = |n: u32, ser: u32, extra: &str| {
        format!(
            "title Fedora Linux 44.20261111.0 (Kinoite) (ostree:{ser})\nversion {n}\noptions ostree=/ostree/boot.1/default/{b}/{ser} console=tty0 console=ttyS0,115200n8 root=UUID={root_uuid} rootflags=subvol=root rw{extra}\nlinux /ostree/default-{b}/vmlinuz-{v}\ninitrd /ostree/default-{b}/initramfs-{v}.img\n"
        )
    };
    t.disk("vda", "253:0", &img, 512)
        .partition("vda", "vda1", "253:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "253:2", 2, 73728, 32768, &img)
        .partition("vda", "vda3", "253:3", 3, 106_496, 90079, &img)
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0001"), unhex(&shim))
        .file(&var("BootOrder"), unhex("07000000 0100"))
        .file(&var("BootCurrent"), unhex("06000000 0100"))
        .file(&var("SecureBoot"), unhex("06000000 00"))
        .file("/usr/lib/os-release", "NAME=\"Fedora Linux\"\nVERSION=\"44.20261111.0 (Kinoite)\"\nID=fedora\nVERSION_ID=44\nPRETTY_NAME=\"Fedora Linux 44.20261111.0 (Kinoite)\"\nVARIANT_ID=kinoite\nOSTREE_VERSION='44.20261111.0'\n")
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/run/ostree-booted", "")
        .file(
            "/proc/self/mountinfo",
            format!(
                "51 1 0:42 / / ro,relatime shared:1 - overlay composefs ro,seclabel,lowerdir+=/run/ostree/.private/cfsroot-lower,datadir+=/sysroot/ostree/repo/objects,redirect_dir=on,metacopy=on
48 51 0:37 /root/ostree/deploy/default/deploy/{c}.1/etc /etc rw,relatime shared:2 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=258,subvol=/root
52 51 0:37 /root /sysroot ro,relatime shared:3 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=258,subvol=/root
53 52 0:37 /root/ostree/deploy/default/var /sysroot/ostree/deploy/default/var rw,relatime shared:4 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=258,subvol=/root
42 51 0:9 / /dev rw,nosuid shared:5 - devtmpfs devtmpfs rw,seclabel
125 51 0:37 /var /var rw,relatime shared:215 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=256,subvol=/var
82 125 0:37 /home /var/home rw,relatime shared:203 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=257,subvol=/home
120 51 253:2 / /boot rw,relatime shared:209 - ext4 /dev/vda2 rw,seclabel
220 120 253:1 / /boot/efi rw,relatime shared:221 - vfat /dev/vda1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=winnt,errors=remount-ro
"
            ),
        )
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/zram0 partition 3984380 0 100\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=(hd0,gpt2)/ostree/default-{b}/vmlinuz-{v} ostree=/ostree/boot.1/default/{b}/0 console=tty0 console=ttyS0,115200n8 root=UUID={root_uuid} rootflags=subvol=root rw bko.rollback=1\n"))
        .file("/proc/sys/kernel/osrelease", format!("{v}\n"))
        .file("/proc/sys/kernel/hostname", "kinoite44\n")
        .file("/etc/fstab", &fstab)
        .file("/etc/crypttab", "")
        .dir("/usr/lib/sysimage/rpm")
        .dir(&format!("/usr/lib/modules/{v}/kernel"))
        .file("/usr/lib/ostree/prepare-root.conf", "[composefs]\nenabled = yes\n[sysroot]\nreadonly = true\n")
        // The physical root.
        .file(&format!("{}/etc/fstab", dep(0)), &fstab)
        .file(&format!("{}/etc/fstab", dep(1)), &fstab)
        .file(&format!("{}/etc/bko-deployment", dep(1)), format!("deployment {c}.1\n"))
        .file(&format!("{}.origin", dep(0)), "[origin]\ncontainer-image-reference=ostree-unverified-registry:quay.io/fedora/fedora-kinoite:44\n")
        .file(&format!("{}.origin", dep(1)), "[origin]\ncontainer-image-reference=ostree-unverified-registry:quay.io/fedora/fedora-kinoite:44\n")
        .dir("/sysroot/ostree/deploy/default/var/tmp")
        .dir("/sysroot/ostree/deploy/default/backing")
        .file("/sysroot/ostree/repo/config", "[core]\nrepo_version=1\nmode=bare\n\n[remote \"default\"]\nurl=quay.io/fedora/fedora-kinoite@sha256:d78c9d54\ngpg-verify=false\n\n[sysroot]\nreadonly=true\nbootloader=none\n")
        .file("/sysroot/ostree/repo/objects/03/ce65e1429cd57bf8e169ef1eb52ede93040a1cc054cf160b1d1f8dafb5b3a2.file", "x")
        .symlink("/sysroot/ostree/boot.1", "boot.1.1")
        .symlink(&format!("/sysroot/ostree/boot.1.1/default/{b}/0"), &format!("../../../deploy/default/deploy/{c}.1"))
        .symlink(&format!("/sysroot/ostree/boot.1.1/default/{b}/1"), &format!("../../../deploy/default/deploy/{c}.0"))
        // /boot and the ESP.
        .symlink("/boot/boot", ".")
        .symlink("/boot/loader", "loader.1")
        .file("/boot/loader.1/entries/ostree-1.conf", bls(1, 1, ""))
        .file("/boot/loader.1/entries/ostree-2.conf", bls(2, 0, " bko.rollback=1"))
        .file(&format!("/boot/ostree/default-{b}/vmlinuz-{v}"), vec![0u8; 19])
        .file(&format!("/boot/ostree/default-{b}/initramfs-{v}.img"), vec![0u8; 24])
        .file(&format!("/boot/ostree/default-{b}/.vmlinuz-{v}.hmac"), "x")
        .file("/boot/bootupd-state.json", "{\"installed\":{\"EFI\":{}}}\n")
        .file("/boot/grub2/grub.cfg", "# Generated by bootupd\nset timeout=1\nsearch --no-floppy --set=root --fs-uuid 10111213-1415-1617-1819-1a1b1c1d1e1f\ninsmod blscfg\nblscfg\n")
        .file("/boot/grub2/grubenv", "# GRUB Environment Block\nboot_success=1\n######\n")
        .file("/boot/grub2/bootuuid.cfg", format!("set BOOT_UUID=\"{boot_uuid}\"\n"))
        .file("/boot/efi/EFI/fedora/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/fedora/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/fedora/grub.cfg", "search --no-floppy --root-dev-only --fs-uuid --set=dev 10111213-1415-1617-1819-1a1b1c1d1e1f\nset prefix=($dev)/grub2\nconfigfile $prefix/grub.cfg\n")
        .file("/boot/efi/EFI/fedora/bootuuid.cfg", format!("set BOOT_UUID=\"{boot_uuid}\"\n"))
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![1u8; 300]);
    t
}

/// What rpm, btrfs and bootc answer on kinoite44.  The btrfs tools are
/// asked at /sysroot, never at /etc (which comes first in mountinfo).
pub(super) fn kinoite_runner() -> FakeRunner {
    let mut r = FakeRunner::default()
        .with(
            "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
            "grub2-efi-x64\t2.12-66.fc44\tx86_64\nshim-x64\t16.1-7\tx86_64\ngrub2-tools\t2.12-66.fc44\tx86_64\ndracut\t110-1.fc44\tx86_64\nbtrfs-progs\t6.17-1.fc44\tx86_64\nkernel-core\t7.3.3-200.fc44\tx86_64\nostree\t2026.4-1.fc44\tx86_64\nbootupd\t0.3.2-1.fc44\tx86_64\nefibootmgr\t18-11.fc44\tx86_64\n",
        )
        .with("btrfs subvolume list -a -p -u -q /sysroot", "ID 256 gen 113 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000256 path var\nID 257 gen 88 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000257 path home\nID 258 gen 113 parent 5 top level 5 parent_uuid - uuid 6c8a1b2c-0000-4000-8000-000000000258 path root\n")
        .with("btrfs subvolume list -a -r /sysroot", "")
        .with("btrfs subvolume get-default /sysroot", "ID 5 (FS_TREE)\n")
        .with(
            "bootc status --json",
            r#"{"apiVersion": "org.containers.bootc/v1", "kind": "BootcHost", "status": {"staged": null, "booted": {"image": {"image": {"image": "quay.io/fedora/fedora-kinoite:44", "transport": "registry"}, "version": "44.20261111.0", "imageDigest": "sha256:c5e91226b7c92214a5fff04ca2836504663bb8025792ad77c9c70b9c5ace3b19"}, "ostree": {"stateroot": "default", "deploySerial": 1}}}}"#,
        );
    for p in ["/sysroot", "/var", "/var/home"] {
        r = r
            .with(&format!("btrfs property get -t s {p}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {p}"), "");
    }
    r
}

#[test]
fn kinoite_ostree_guest() {
    let (c, b, kv) = (KINOITE_CSUM, KINOITE_BOOTCSUM, KINOITE_KERNEL);
    let v = run(&kinoite_ostree(), true, kinoite_runner());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(s(&v, &["os", "id"]), "fedora");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    // Storage: the composefs / isn't a layout mount; /etc and the stateroot
    // var are aliases of /sysroot; the backup tree is fstab's.
    let st = v.get("storage").unwrap();
    assert_eq!(s(st, &["physical_root"]), "/sysroot");
    let ms = arr(st, &["mounts"]);
    let targets: Vec<&str> = ms
        .iter()
        .map(|m| m.get("target").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(
        targets,
        vec![
            "/etc",
            "/sysroot",
            "/sysroot/ostree/deploy/default/var",
            "/var",
            "/var/home",
            "/boot",
            "/boot/efi"
        ]
    );
    let alias: Vec<Option<&str>> = ms
        .iter()
        .map(|m| m.get("alias_of").and_then(Value::as_str))
        .collect();
    assert_eq!(
        alias,
        vec![
            Some("/sysroot"),
            None,
            Some("/sysroot"),
            None,
            None,
            None,
            None
        ]
    );
    let src: Vec<(&str, &str, &str)> = arr(st, &["backup_sources"])
        .iter()
        .map(|x| {
            (
                x.get("path").and_then(Value::as_str).unwrap(),
                x.get("from").and_then(Value::as_str).unwrap(),
                x.get("device").and_then(Value::as_str).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        src,
        vec![
            ("/", "/sysroot", "vda3"),
            ("/boot", "/boot", "vda2"),
            ("/boot/efi", "/boot/efi", "vda1"),
            ("/home", "/var/home", "vda3"),
            ("/var", "/var", "vda3")
        ]
    );
    // Its paths are the mount points fstab gives, as load plans them.
    let mut fs: Vec<&str> = arr(st, &["fstab"])
        .iter()
        .map(|e| e.get("file").and_then(Value::as_str).unwrap())
        .collect();
    fs.sort();
    assert_eq!(src.iter().map(|x| x.0).collect::<Vec<_>>(), fs);
    assert_eq!(s(st, &["fstab", "0", "resolves_to"]), "vda3");
    // btrfs: subvolume root's properties from /sysroot (not the /etc bind),
    // and only the subvolumes' own mounts.
    let bt = st.at(&["btrfs", "0"]).unwrap();
    let msv: Vec<(&str, &str)> = arr(bt, &["mounted_subvolumes"])
        .iter()
        .map(|x| {
            (
                x.get("target").and_then(Value::as_str).unwrap(),
                x.get("subvol").and_then(Value::as_str).unwrap(),
            )
        })
        .collect();
    assert_eq!(
        msv,
        vec![
            ("/sysroot", "/root"),
            ("/var", "/var"),
            ("/var/home", "/home")
        ]
    );
    for (i, path) in [(0, "var"), (1, "home"), (2, "root")] {
        assert_eq!(s(bt, &["subvolumes", &i.to_string(), "path"]), path);
        assert_eq!(
            s(bt, &["subvolumes", &i.to_string(), "properties", "ro"]),
            "false",
            "{path}"
        );
    }
    // Boot: GRUB through shim from Fedora's packages, bootupd's grub.cfg.
    let bo = v.get("boot").unwrap();
    assert_eq!(s(bo, &["loader", "name"]), "grub");
    assert_eq!(bo.at(&["loader", "via_shim"]), Some(&Value::Bool(true)));
    assert_eq!(s(bo, &["loader", "package"]), "grub2-efi-x64");
    assert_eq!(s(bo, &["loader", "shim_package"]), "shim-x64");
    assert_eq!(s(bo, &["grub", "dir"]), "/boot/grub2");
    assert!(
        bo.get("systemd_boot").unwrap().is_null(),
        "{}",
        bo.get("systemd_boot").unwrap().compact()
    );
    assert_eq!(s(bo, &["initramfs", "generator"]), "prebuilt");
    let k = arr(bo, &["kernels", "installed"]);
    assert_eq!(k.len(), 1);
    assert_eq!(s(&k[0], &["version"]), kv);
    assert_eq!(s(&k[0], &["dir"]), format!("/boot/ostree/default-{b}"));
    assert_eq!(k[0].get("running"), Some(&Value::Bool(true)));
    assert_eq!(u(&k[0], &["initrd_bytes"]), 24);
    assert_eq!(s(bo, &["packages", "grub2-efi-x64"]), "2.12-66.fc44");
    // boot.ostree.
    let o = bo.get("ostree").unwrap();
    assert_eq!(o.get("booted"), Some(&Value::Bool(true)));
    assert_eq!(s(o, &["karg"]), format!("/ostree/boot.1/default/{b}/0"));
    assert_eq!(s(o, &["physical_root"]), "/sysroot");
    assert_eq!(s(o, &["stateroot"]), "default");
    assert_eq!(
        s(o, &["booted_deployment"]),
        format!("/ostree/deploy/default/deploy/{c}.1")
    );
    let d = arr(o, &["deployments"]);
    assert_eq!(d.len(), 2);
    assert_eq!(
        (u(&d[0], &["serial"]), d[0].get("booted")),
        (0, Some(&Value::Bool(false)))
    );
    assert_eq!(
        (u(&d[1], &["serial"]), d[1].get("booted")),
        (1, Some(&Value::Bool(true)))
    );
    assert_eq!(s(&d[1], &["checksum"]), c);
    assert_eq!(
        s(&d[1], &["origin"]),
        "ostree-unverified-registry:quay.io/fedora/fedora-kinoite:44"
    );
    assert_eq!(d[0].get("has_etc"), Some(&Value::Bool(true)));
    let e = arr(o, &["entries"]);
    assert_eq!(
        (
            s(&e[0], &["file"]),
            s(&e[0], &["version"]),
            s(&e[0], &["deployment"])
        ),
        (
            "ostree-1.conf",
            "1",
            format!("/ostree/deploy/default/deploy/{c}.0").as_str()
        )
    );
    assert_eq!(
        (
            s(&e[1], &["file"]),
            s(&e[1], &["version"]),
            s(&e[1], &["deployment"])
        ),
        (
            "ostree-2.conf",
            "2",
            format!("/ostree/deploy/default/deploy/{c}.1").as_str()
        )
    );
    assert!(s(&e[1], &["options"]).ends_with(" rw bko.rollback=1"));
    assert_eq!(
        s(&e[1], &["linux"]),
        format!("/ostree/default-{b}/vmlinuz-{kv}")
    );
    assert_eq!(s(o, &["boot_loader"]), "loader.1");
    assert_eq!(s(o, &["boot_links", "boot.1"]), "boot.1.1");
    assert_eq!(s(o, &["prepare_root", "composefs"]), "yes");
    assert_eq!(s(o, &["prepare_root", "readonly"]), "true");
    assert_eq!(
        s(o, &["prepare_root", "files", "0"]),
        "/usr/lib/ostree/prepare-root.conf"
    );
    assert_eq!(s(o, &["repo", "mode"]), "bare");
    assert_eq!(s(o, &["repo", "sysroot_readonly"]), "true");
    assert_eq!(s(o, &["repo", "sysroot_bootloader"]), "none");
    assert!(o.at(&["repo", "ex_fsverity"]).unwrap().is_null());
    assert_eq!(o.get("bootupd_state"), Some(&Value::Bool(true)));
    assert_eq!(s(o, &["grubenv", "boot_success"]), "1");
    assert!(o.at(&["grubenv", "boot_counter"]).unwrap().is_null());
    assert_eq!(
        s(o, &["image", "image"]),
        "quay.io/fedora/fedora-kinoite:44"
    );
    assert_eq!(
        s(o, &["image", "digest"]),
        "sha256:c5e91226b7c92214a5fff04ca2836504663bb8025792ad77c9c70b9c5ace3b19"
    );
}

/// The same tree as Bazzite names itself, and with composefs left to
/// prepare-root.conf in /etc and fs-verity required by the repository:
/// what load's plan problems will read.  Without /run/ostree-booted it's
/// still told by its composefs `/` and its ostree= karg.
#[test]
fn bazzite_ostree_guest() {
    let t = kinoite_ostree();
    std::fs::remove_file(t.p("/run/ostree-booted")).unwrap();
    std::fs::remove_file(t.p("/usr/lib/os-release")).unwrap();
    t.file(
        "/usr/lib/os-release",
        "NAME=\"Bazzite\"\nID=bazzite\nID_LIKE=\"fedora\"\nVERSION_ID=44\nVARIANT_ID=bazzite\n",
    )
    .file(
        "/etc/ostree/prepare-root.conf",
        "[composefs]\nenabled = verity\n",
    )
    .file(
        "/sysroot/ostree/repo/config",
        "[core]\nmode=bare\n[ex-fsverity]\nrequired=true\n",
    );
    let v = run(&t, true, kinoite_runner());
    assert_eq!(s(&v, &["os", "id"]), "bazzite");
    let o = v.at(&["boot", "ostree"]).unwrap();
    assert_eq!(o.get("booted"), Some(&Value::Bool(false)));
    assert_eq!(s(o, &["prepare_root", "composefs"]), "verity");
    // /etc's file replaces /usr/lib's whole: its readonly = true is gone.
    assert!(o.at(&["prepare_root", "readonly"]).unwrap().is_null());
    assert_eq!(arr(o, &["prepare_root", "files"]).len(), 2);
    assert_eq!(s(o, &["repo", "ex_fsverity", "required"]), "true");
    assert!(o.at(&["repo", "sysroot_bootloader"]).unwrap().is_null());
    // Without ostree's markers, the same tree is an ordinary system.
    std::fs::remove_file(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        "52 1 0:37 /root /sysroot ro - btrfs /dev/vda3 rw,subvolid=258,subvol=/root\n",
    )
    .file("/proc/cmdline", "root=UUID=x rw\n");
    let v = run(&t, true, kinoite_runner());
    assert!(v.at(&["boot", "ostree"]).is_none());
    assert_eq!(
        s(&v, &["storage", "backup_sources", "0", "path"]),
        "/sysroot"
    );
}

/// On ostree, a mount no fstab entry matched is said, not left for restore
/// to find: here fstab's `/` names a subvolume that isn't the one at
/// /sysroot (as when its UUID resolves to another btrfs member), and then
/// /etc/fstab can't be read at all.
#[test]
fn ostree_unmatched_fstab_warns() {
    let t = kinoite_ostree();
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    std::fs::remove_file(t.p("/etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        fstab
            .replace(" / btrfs subvol=root,", " / btrfs subvol=root2,")
            .replace(" /home btrfs subvol=home,", " /home btrfs subvol=home2,"),
    );
    let v = run(&t, true, kinoite_runner());
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert_eq!(w.len(), 2, "{w:?}");
    assert!(w[0].starts_with("ostree: no running mount matched these fstab entries by device and subvol=: / (UUID=b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf -> vda3), /home (UUID="), "{}", w[0]);
    assert!(
        w[1].starts_with(
            "ostree: no running mount matched fstab's `/`, so backup_sources has no `/`"
        ),
        "{}",
        w[1]
    );
    assert_eq!(super::refusals(&v), []);
    let st = v.get("storage").unwrap();
    assert!(st.get("physical_root").unwrap().is_null());
    let paths: Vec<&str> = arr(st, &["backup_sources"])
        .iter()
        .map(|x| x.get("path").and_then(Value::as_str).unwrap())
        .collect();
    assert_eq!(
        paths,
        vec!["/boot", "/boot/efi", "/sysroot", "/var", "/var/home"]
    );
    // boot.ostree still reads the physical root at /sysroot.
    assert_eq!(s(&v, &["boot", "ostree", "physical_root"]), "/sysroot");
    assert_eq!(arr(&v, &["boot", "ostree", "deployments"]).len(), 2);
    // No fstab: only the missing `/` is said, and that load refuses it.
    std::fs::remove_file(t.p("/etc/fstab")).unwrap();
    let v = run(&t, true, kinoite_runner());
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .map(|x| x.as_str().unwrap())
        .collect();
    assert_eq!(
        w,
        vec![
            "ostree: /etc/fstab could not be read, so backup_sources has no `/`, storage.physical_root is null and boot.ostree read /sysroot: bko-holt load refuses this layout"
        ]
    );
    assert_eq!(super::refusals(&v), vec![(w[0].to_string(), None)]);
}

/// A deployment of a 45 system, as P1 read it (docs/design/bazzite45-aurora.md).
struct Deployed {
    csum: &'static str,
    serial: u32,
    bootcsum: &'static str,
    /// Its number under its bootcsum in ostree/boot.N.
    boot_serial: u32,
    kernel: &'static str,
    title: &'static str,
    image: &'static str,
    /// The end of its entry's options, after `rw`.
    args: &'static str,
}

/// One of the three 45 systems P1 looked at: its deployments, the booted
/// one (the default) first and its rollback after it.
struct Sys45 {
    os_release: &'static str,
    /// boot.N and loader.N.
    boot: u32,
    deployed: [Deployed; 2],
    version: &'static str,
    digest: &'static str,
    rpms: &'static str,
}

const KINOITE45_IMAGE: &str = "quay.io/fedora/fedora-kinoite:45";
const KINOITE45_ROLLBACK: Deployed = Deployed {
    csum: "5a7e28864ff467cf0e8532d06fe760e26b3ff0158cf5e42a13097c84e8b94e54",
    serial: 0,
    bootcsum: "8797b3a668daaefc2bebb0d6c750443f82c3af1a886b7b924829222fc61aded2",
    boot_serial: 1,
    kernel: "7.3.11-300.fc45.x86_64",
    title: "Fedora Linux 45.20261226.0 (Kinoite)",
    image: KINOITE45_IMAGE,
    args: "",
};
const BAZZITE45_ROLLBACK: Deployed = Deployed {
    csum: "8d26ee0d964a4e86221f305f707242e295e0a3f4b77b5a9a968cd4666d5f1c32",
    serial: 0,
    bootcsum: "b3b24de967573a263f58974ec062246b77c6334cbdb7e3b48c433d2c6d7edee7",
    boot_serial: 1,
    kernel: "7.3.9-ogc1.1.fc45.x86_64",
    title: "Bazzite",
    image: "ghcr.io/ublue-os/bazzite:stable",
    args: " bko.rollback=1 quiet rhgb",
};

/// Kinoite 45 as make-fedora.sh installs it, two deployments of one commit.
const KINOITE45: Sys45 = Sys45 {
    os_release: crate::osrel::tests::KINOITE45,
    boot: 1,
    deployed: [
        Deployed {
            serial: 1,
            boot_serial: 0,
            args: " bko.rollback=1",
            ..KINOITE45_ROLLBACK
        },
        KINOITE45_ROLLBACK,
    ],
    version: "45.20261226.0",
    digest: "sha256:4ff625416bb9e5d4322f0c81c50cbae1cccd4abb9e6e3e8153c042773164f22a",
    rpms: "grub2-efi-x64\t2.12-84.fc45\tx86_64\nshim-x64\t16.1-7\tx86_64\ngrub2-tools\t2.12-84.fc45\tx86_64\ndracut\t111-5.fc45\tx86_64\nbtrfs-progs\t7.1-1.fc45\tx86_64\nkernel-core\t7.3.11-300.fc45\tx86_64\nefibootmgr\t18-13.fc45\tx86_64\n",
};

/// Bazzite 45, switched to from Kinoite: it restarted itself with a kernel
/// argument of its own, so both deployments are Bazzite's.
const BAZZITE45: Sys45 = Sys45 {
    os_release: crate::osrel::tests::BAZZITE45,
    boot: 1,
    deployed: [
        Deployed {
            serial: 1,
            boot_serial: 0,
            args: " bko.rollback=1 quiet rhgb bluetooth.disable_ertm=1",
            ..BAZZITE45_ROLLBACK
        },
        BAZZITE45_ROLLBACK,
    ],
    version: "45.20261221",
    digest: "sha256:f4657136464032661431b24559223ad54e7a1f5181ab5c8718eae0a55259f94c",
    rpms: "grub2-efi-x64\t2.12-84.fc45\tx86_64\nshim-x64\t16.1-7\tx86_64\ngrub2-tools\t2.12-84.fc45\tx86_64\ndracut\t111-5.fc45\tx86_64\nbtrfs-progs\t7.1-1.fc45\tx86_64\nkernel-core\t7.3.9-ogc1.1.fc45\tx86_64\nefibootmgr\t18-13.fc45\tx86_64\n",
};

/// Aurora 45, switched to from Kinoite, which is its rollback: two images,
/// so two kernels and two bootcsums, in boot.0.
const AURORA45: Sys45 = Sys45 {
    os_release: crate::osrel::tests::AURORA45,
    boot: 0,
    deployed: [
        Deployed {
            csum: "129e034e0e1e0dd00ce97b7efe12148484050222c877e89ad79f6970d8daa531",
            serial: 0,
            bootcsum: "ff150f8c3d22fb797e3525a1fae1491ea301946b18ba00ed2bfc4dbf1bf13a2c",
            boot_serial: 0,
            kernel: "7.3.9-300.fc45.x86_64",
            title: "Aurora (Version: 45.20261222.1)",
            image: "ghcr.io/ublue-os/aurora:stable",
            args: " bko.rollback=1 quiet rhgb",
        },
        Deployed {
            serial: 1,
            boot_serial: 0,
            args: " bko.rollback=1",
            ..KINOITE45_ROLLBACK
        },
    ],
    version: "45.20261222.1",
    digest: "sha256:2efe6af6acf1821d2f7d77f5e369c34f31754bf9213aa6e7300e4807caa063a4",
    rpms: "grub2-efi-x64\t2.12-84.fc45\tx86_64\nshim-x64\t16.1-7\tx86_64\ngrub2-tools\t2.12-84.fc45\tx86_64\ndracut\t111-5.fc45\tx86_64\nbtrfs-progs\t7.1-1.fc45\tx86_64\nkernel-core\t7.3.9-300.fc45\tx86_64\nefibootmgr\t18-13.fc45\tx86_64\n",
};

/// S on `kinoite_ostree`'s disk and ESP: P1 found the partitions, the
/// subvolumes and the order of the mounts the same as on 44.  New on 45:
/// `/boot` before ostree's path in the loader entries and in `BOOT_IMAGE`
/// (`bootprefix=true` in the repository's config), and /boot mounted `ro`,
/// by fstab.
fn tree45(s: &Sys45) -> Tree {
    let t = kinoite_ostree();
    for p in [
        "/boot/loader.1",
        "/boot/ostree",
        "/sysroot/ostree",
        "/usr/lib/modules",
    ] {
        std::fs::remove_dir_all(t.p(p)).unwrap();
    }
    let read = |p: &str| std::fs::read_to_string(t.p(p)).unwrap();
    let (boot, now) = (s.boot, &s.deployed[0]);
    let deploy = "/sysroot/ostree/deploy/default/deploy";
    let fstab = read("/etc/fstab").replace(" /boot ext4 defaults 1 2", " /boot ext4 ro 1 2");
    let root_uuid = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
    let mountinfo = read("/proc/self/mountinfo")
        .replace(
            &format!("{KINOITE_CSUM}.1/etc"),
            &format!("{}.{}/etc", now.csum, now.serial),
        )
        .replace(" /boot rw,relatime ", " /boot ro,relatime ");
    for (i, d) in s.deployed.iter().enumerate() {
        let (b, k) = (d.bootcsum, d.kernel);
        let options = format!(
            "ostree=/ostree/boot.{boot}/default/{b}/{} console=tty0 console=ttyS0,115200n8 root=UUID={root_uuid} vconsole.keymap=us rootflags=subvol=root rw{}",
            d.boot_serial, d.args
        );
        if i == 0 {
            t.file(
                "/proc/cmdline",
                format!("BOOT_IMAGE=(hd0,gpt2)/boot/ostree/default-{b}/vmlinuz-{k} {options}\n"),
            );
        }
        let version = 2 - i;
        t.file(
            &format!("/boot/loader.{boot}/entries/ostree-{version}.conf"),
            format!(
                "title {} (ostree:{i})\nversion {version}\noptions {options}\nlinux /boot/ostree/default-{b}/vmlinuz-{k}\ninitrd /boot/ostree/default-{b}/initramfs-{k}.img\n",
                d.title
            ),
        )
        .file(&format!("/boot/ostree/default-{b}/vmlinuz-{k}"), vec![0u8; 19])
        .file(&format!("/boot/ostree/default-{b}/initramfs-{k}.img"), vec![0u8; 24])
        .file(&format!("/boot/ostree/default-{b}/.vmlinuz-{k}.hmac"), "x")
        .file(&format!("{deploy}/{}.{}/etc/fstab", d.csum, d.serial), &fstab)
        .file(
            &format!("{deploy}/{}.{}.origin", d.csum, d.serial),
            format!(
                "[origin]\ncontainer-image-reference=ostree-unverified-registry:{}\n",
                d.image
            ),
        )
        .symlink(
            &format!("/sysroot/ostree/boot.{boot}.1/default/{b}/{}", d.boot_serial),
            &format!("../../../deploy/default/deploy/{}.{}", d.csum, d.serial),
        );
    }
    t.symlink("/boot/loader", &format!("loader.{boot}"))
        .symlink(&format!("/sysroot/ostree/boot.{boot}"), &format!("boot.{boot}.1"))
        .dir("/sysroot/ostree/deploy/default/var/tmp")
        .dir("/sysroot/ostree/deploy/default/backing")
        .file("/sysroot/ostree/repo/config", "[core]\nrepo_version=1\nmode=bare\n\n[remote \"default\"]\nurl=quay.io/fedora/fedora-kinoite@sha256:a1727eca\ngpg-verify=false\n\n[sysroot]\nbootprefix=true\nreadonly=true\nbootloader=none\n")
        .dir(&format!("/usr/lib/modules/{}/kernel", now.kernel))
        .file("/usr/lib/os-release", s.os_release)
        .file("/proc/self/mountinfo", mountinfo)
        .file("/proc/sys/kernel/osrelease", format!("{}\n", now.kernel))
        .file("/etc/fstab", &fstab);
    t
}

fn runner45(s: &Sys45) -> FakeRunner {
    kinoite_runner()
        .with(
            "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
            s.rpms,
        )
        .with(
            "bootc status --json",
            &format!(
                r#"{{"apiVersion": "org.containers.bootc/v1", "kind": "BootcHost", "status": {{"staged": null, "booted": {{"image": {{"image": {{"image": "{}", "transport": "registry"}}, "version": "{}", "imageDigest": "{}"}}, "ostree": {{"stateroot": "default", "deploySerial": {}}}, "composefs": null}}}}}}"#,
                s.deployed[0].image, s.version, s.digest, s.deployed[0].serial
            ),
        )
}

pub(super) fn kinoite45_dump() -> Value {
    run(&tree45(&KINOITE45), true, runner45(&KINOITE45))
}

pub(super) fn bazzite45_dump() -> Value {
    run(&tree45(&BAZZITE45), true, runner45(&BAZZITE45))
}

pub(super) fn aurora45_dump() -> Value {
    run(&tree45(&AURORA45), true, runner45(&AURORA45))
}

/// Kinoite, Bazzite and Aurora 45, each under its own os-release: dumped
/// without a warning, the loader entries in their new form, each leading to
/// its deployment, and /boot `ro` in fstab.
#[test]
fn atomic_45_guests() {
    for (s45, id, kernels) in [
        (&KINOITE45, "fedora", 1),
        (&BAZZITE45, "bazzite", 1),
        (&AURORA45, "aurora", 2),
    ] {
        let t = tree45(s45);
        // The whole of `bko-holt dump`, its refusals included.
        let sys = Sys::new(t.root(), Box::new(runner45(s45)), true);
        assert_eq!(crate::dump(&sys).err(), None, "{id}");

        let v = run(&t, true, runner45(s45));
        assert!(
            arr(&v, &["warnings"]).is_empty(),
            "{id}: {:?}",
            v.get("warnings")
        );
        assert_eq!(super::refusals(&v), [], "{id}");
        assert_eq!(s(&v, &["os", "id"]), id);
        assert_eq!(s(&v, &["os", "version_id"]), "45");
        let st = v.get("storage").unwrap();
        assert_eq!(s(st, &["physical_root"]), "/sysroot");
        let src: Vec<(&str, &str)> = arr(st, &["backup_sources"])
            .iter()
            .map(|x| (s(x, &["path"]), s(x, &["from"])))
            .collect();
        assert_eq!(
            src,
            [
                ("/", "/sysroot"),
                ("/boot", "/boot"),
                ("/boot/efi", "/boot/efi"),
                ("/home", "/var/home"),
                ("/var", "/var")
            ],
            "{id}"
        );
        assert_eq!(s(st, &["fstab", "1", "file"]), "/boot");
        assert_eq!(s(st, &["fstab", "1", "options"]), "ro");

        let now = &s45.deployed[0];
        let k = arr(&v, &["boot", "kernels", "installed"]);
        assert_eq!(k.len(), kernels, "{id}");
        let running: Vec<(&str, &str)> = k
            .iter()
            .filter(|k| k.get("running") == Some(&Value::Bool(true)))
            .map(|k| (s(k, &["version"]), s(k, &["dir"])))
            .collect();
        let dir = format!("/boot/ostree/default-{}", now.bootcsum);
        assert_eq!(running, [(now.kernel, dir.as_str())], "{id}");

        let o = v.at(&["boot", "ostree"]).unwrap();
        assert_eq!(o.get("booted"), Some(&Value::Bool(true)));
        let path = |d: &Deployed| format!("/ostree/deploy/default/deploy/{}.{}", d.csum, d.serial);
        assert_eq!(s(o, &["booted_deployment"]), path(now), "{id}");
        assert_eq!(s(o, &["boot_loader"]), format!("loader.{}", s45.boot));
        assert_eq!(s(o, &["repo", "mode"]), "bare");
        assert_eq!(s(o, &["prepare_root", "composefs"]), "yes");
        assert_eq!(s(o, &["image", "image"]), now.image);
        assert_eq!(arr(o, &["deployments"]).len(), 2);
        // ostree-1.conf is the rollback's, ostree-2.conf the default's.
        let entries = arr(o, &["entries"]);
        assert_eq!(entries.len(), 2);
        for (e, d) in entries.iter().zip(s45.deployed.iter().rev()) {
            assert_eq!(s(e, &["deployment"]), path(d), "{id}");
            let at = format!("/boot/ostree/default-{}", d.bootcsum);
            assert_eq!(s(e, &["linux"]), format!("{at}/vmlinuz-{}", d.kernel));
            assert_eq!(
                s(e, &["initrd"]),
                format!("{at}/initramfs-{}.img", d.kernel)
            );
        }
    }
}

/// Aurora 45 as `bootc install to-disk --composefs-backend` lays it out
/// (P1): the ESP at /boot, no ostree repository, no fstab, and `/` a
/// composefs by its digest.  Its os-release is Aurora's on ostree.
fn composefs_backend_tree() -> Tree {
    let t = kinoite_ostree();
    for p in ["/boot", "/sysroot"] {
        std::fs::remove_dir_all(t.p(p)).unwrap();
    }
    for p in ["/run/ostree-booted", "/etc/fstab"] {
        std::fs::remove_file(t.p(p)).unwrap();
    }
    let d = "eb3dbd8fa996dc78f0a7125dcfa223e3000e63b4019f86cd64a0be18a1eef60ec518225d3a9c9b533145457ea8c35242377e3e9a61315725974959776e24fd29";
    t.file("/usr/lib/os-release", crate::osrel::tests::AURORA45)
        .file(
            "/proc/self/mountinfo",
            format!(
                "52 1 0:41 / / ro,relatime shared:1 - overlay composefs:{d} ro,seclabel,lowerdir=/proc/self/fd/5::/proc/self/fd/6,redirect_dir=on,metacopy=on,verity=require
48 52 0:37 / /sysroot ro,relatime shared:2 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=5,subvol=/
54 52 0:37 /state/deploy/{d}/etc /etc rw,relatime shared:3 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=5,subvol=/
56 52 0:37 /state/os/default/var /var rw,relatime shared:4 - btrfs /dev/vda3 rw,seclabel,discard=async,space_cache=v2,subvolid=5,subvol=/
42 52 0:9 / /dev rw,nosuid shared:5 - devtmpfs devtmpfs rw,seclabel
75 52 253:1 / /boot rw,nosuid,nodev,noexec,relatime shared:112 - vfat /dev/vda1 rw,fmask=0177,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,errors=remount-ro
"
            ),
        )
        .file("/proc/cmdline", format!("BOOT_IMAGE=(hd0,gpt3)/boot/bootc_composefs-{d}/vmlinuz root=UUID=b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf rw console=ttyS0,115200n8 systemd.wants=sshd.service composefs.digest=v1-sha512-12:{d} quiet rhgb\n"))
        .file("/boot/EFI/fedora/shimx64.efi", vec![1u8; 300])
        .file("/boot/EFI/fedora/grubx64.efi", vec![2u8; 400])
        .symlink("/sysroot/ostree/bootc", "../composefs/bootc")
        .dir(&format!("/sysroot/state/deploy/{d}/etc"))
        .dir("/sysroot/state/os/default/var");
    t
}

/// dump refuses bootc's composefs backend, whatever the system calls
/// itself, before it looks whether that one is supported.
#[test]
fn composefs_backend_is_refused() {
    use crate::osrel::tests::{AURORA45, BAZZITE45, KINOITE45};
    let bluefin = AURORA45.replace("ID=aurora", "ID=bluefin");
    for os in [
        AURORA45,
        BAZZITE45,
        KINOITE45,
        "ID=bazzite\nVERSION_ID=44\n",
        "ID=debian\nVERSION_ID=\"13\"\n",
        &bluefin,
    ] {
        let t = composefs_backend_tree();
        t.file("/usr/lib/os-release", os);
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let e = crate::dump(&sys).unwrap_err();
        assert!(
            e.contains("installed with bootc's own composefs backend and not with ostree (its / is mounted from a composefs image by digest)")
                && e.contains("fs-verity on the system's files, which a backup doesn't keep"),
            "{os}: {e}"
        );
    }
}

/// The refusal takes none of the other systems laid out by ostree: 44's
/// Kinoite and Bazzite, openKylin (its `/` a directory of the physical
/// root, no composefs) and deepin (`ostree=auto`, `/` an ordinary mount).
#[test]
fn ostree_systems_are_not_the_composefs_backend() {
    let bazzite44 = kinoite_ostree();
    bazzite44.file(
        "/usr/lib/os-release",
        "NAME=\"Bazzite\"\nID=bazzite\nID_LIKE=\"fedora\"\nVERSION_ID=44\nVARIANT_ID=bazzite\n",
    );
    for (name, t) in [
        ("kinoite 44", kinoite_ostree()),
        ("bazzite 44", bazzite44),
        ("openkylin", super::openkylin::openkylin_tree()),
        ("deepin", super::deepin::deepin_tree(true)),
        ("deepin, not encrypted", super::deepin::deepin_tree(false)),
    ] {
        let sys = Sys::new(t.root(), Box::new(kinoite_runner()), true);
        let os = crate::osrel::read(&sys);
        let mounts =
            crate::mounts::parse_mountinfo(&sys.read("/proc/self/mountinfo").unwrap_or_default());
        assert!(!mounts.is_empty(), "{name}");
        assert_eq!(
            crate::ostree::composefs_backend(&sys, &mounts, os.as_ref()),
            None,
            "{name}"
        );
    }
}
