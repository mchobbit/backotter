// ---- openKylin 3.0 SP1, the installer's custom layout (docs/design/openkylin-custom.md, 6) ----

use super::openkylin::{
    BACKUP, BOOT, BOOTCSUM, CSUM, ESP_ID, KV, SWAP, ext4, openkylin_plan_to, stage, with_at,
};
use super::{LINUX, MIB, arr, efi_load_option, plan_text, put, run, s};
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::{Stage, shell_quote};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, fat, misc, xfs};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const SWAP_GUID: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
/// The PARTUUIDs, p1 to p7.
const PART: [&str; 7] = [
    "0c5c0c5c-28fe-4272-915d-af240c250001",
    "0c5c0c5c-28fe-4272-915d-af240c250002",
    "0c5c0c5c-28fe-4272-915d-af240c250003",
    "0c5c0c5c-28fe-4272-915d-af240c250004",
    "0c5c0c5c-28fe-4272-915d-af240c250005",
    "0c5c0c5c-28fe-4272-915d-af240c250006",
    "0c5c0c5c-28fe-4272-915d-af240c250007",
];
/// The GPT names, as 10partition-efi-custom gives them.
const NAMES: [&str; 7] = ["EFI", "boot", "SYSROOT", "backup", "data", "srv", "logical"];
/// The partitions' (first sector, sectors).
const GEOM: [(u64, u64); 7] = [
    (2048, 32768),
    (34816, 32768),
    (67584, 32768),
    (100_352, 16384),
    (116_736, 32768),
    (149_504, 16384),
    (165_888, 38879),
];
/// The physical root's XFS (`xfs::sample::image`'s UUID, its first byte
/// 0x5c).
const ROOT: &str = "5ca1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";
/// /data's btrfs (`btrfs::sample::image`'s UUID, its first byte 0xda).
const DATA: &str = "dab1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
/// The srv partition's ext4 (`ext::sample`'s UUID, its first byte 0x5e).
const SRV: &str = "5e111213-1415-1617-1819-1a1b1c1d1e1f";

/// `xfs::sample::image(LABEL)` with ROOT's UUID.
fn xfs_root() -> Vec<u8> {
    let mut i = xfs::sample::image("SYSROOT");
    i[32] = 0x5c;
    i
}

/// `btrfs::sample::image("DATA", ..)`, mkfs.btrfs 6.x's defaults, with
/// DATA's UUID.
fn btrfs_data() -> Vec<u8> {
    let mut i = btrfs::sample::image("DATA", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    i[0x10020] = 0xda;
    i
}

/// openKylin 3.0 SP1 installed by kylin-os-installer's custom mode on the
/// `A100` (docs/design/openkylin-custom.md, 2. and 6.2), in small: GPT on
/// nvme0n1 with the ESP (vfat `ESP`), an ext4 /boot (`SYSBOOT`), the XFS
/// physical root (`SYSROOT`), the ext4 `KYLIN-BACKUP` (fstab's noauto
/// /backup), a btrfs `DATA` (/data, the top level only, /home and /root
/// bound from it), an ext4 `srv` that fstab mounts at /srv (systemd
/// follows the deployment's `srv -> var/srv` link: mounted at /var/srv) and
/// a swap partition named `logical`.  No LUKS, no LVM, no crypttab line.
/// The rest as `openkylin_tree`: kylin's ostree with its overlays, two
/// deployments of one commit, loader.0, kylin's update-initramfs.
fn openkylin_custom_tree() -> Tree {
    use crate::efi::GLOBAL;
    let (c, b, k) = (CSUM, BOOTCSUM, KV);
    let t = Tree::new("scn-openkylin3-custom");
    let mut img = vec![0u8; 100 * MIB];
    let types = [ESP, LINUX, LINUX, LINUX, LINUX, LINUX, SWAP_GUID];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "0c5c0c5c-0000-4000-8000-00000000d15c",
            parts: (0..7)
                .map(|i| {
                    let (start, n) = GEOM[i];
                    (types[i], PART[i], start, start + n - 1, 0, NAMES[i])
                })
                .collect(),
        },
    );
    let at = |i: usize| GEOM[i].0 as usize;
    put(&mut img, at(0), &fat::sample::fat32(32768, ESP_ID, "ESP"));
    put(&mut img, at(1), &ext4("SYSBOOT", 0x78));
    put(&mut img, at(2), &xfs_root());
    put(&mut img, at(3), &ext4("KYLIN-BACKUP", 0xf9));
    put(&mut img, at(4), &btrfs_data());
    put(&mut img, at(5), &ext4("srv", 0x5e));
    put(&mut img, at(6), &misc::sample::swap(16, "SWAP"));
    t.file("/etc/os-release", crate::osrel::tests::OPENKYLIN3)
        .file("/usr/lib/os-release", crate::osrel::tests::OPENKYLIN3)
        .disk("nvme0n1", "259:0", &img, 512)
        .file("/sys/block/nvme0n1/device/model", "Samsung PM9C1a\n");
    for (i, (start, n)) in GEOM.iter().enumerate() {
        let name = format!("nvme0n1p{}", i + 1);
        t.partition(
            "nvme0n1",
            &name,
            &format!("259:{}", i + 1),
            i as u32 + 1,
            *start,
            *n,
            &img,
        )
        .symlink(&format!("/dev/disk/by-partuuid/{}", PART[i]), &format!("../../{name}"));
    }
    let dep = |n: u32| format!("/ostree/deploy/openkylin/deploy/{c}.{n}");
    let ovl = format!("/root/sysroot/ostree/pkgs/ovl-{c}.1");
    let overlay = |what: &str, sub: &str| {
        format!(
            "lowerdir={ovl}/{what}-ovl/{what}-upper{sub}:{ovl}/{what}-ovl/{what}-lower{sub}:/root/{what}{sub},upperdir={ovl}/{what}-ovl/{what}-tmpupper{sub},workdir={ovl}/{what}-ovl/{what}-work{sub},uuid=on"
        )
    };
    let xo = "rw,attr2,inode64,logbufs=8,logbsize=32k,noquota";
    let bo = "rw,ssd,discard=async,space_cache=v2,subvolid=5,subvol=/";
    let mountinfo = format!(
        "24 1 259:3 {d1} / rw,relatime shared:1 - xfs /dev/nvme0n1p3 {xo}
25 24 259:3 {d1}/usr /usr ro,relatime shared:2 - xfs /dev/nvme0n1p3 {xo}
26 25 0:30 / /usr rw,relatime shared:3 - overlay overlay rw,{usr}
27 24 259:3 / /sysroot rw,relatime shared:4 - xfs /dev/nvme0n1p3 {xo}
28 24 259:3 /var /var rw,relatime shared:5 - xfs /dev/nvme0n1p3 {xo}
29 28 0:31 / /var/lib rw,relatime shared:6 - overlay overlay rw,{varlib}
30 24 0:32 / /etc rw,relatime shared:7 - overlay overlay rw,{etc}
31 24 0:5 / /dev rw,nosuid,relatime shared:8 - devtmpfs udev rw
32 24 0:41 / /data rw,relatime shared:9 - btrfs /dev/nvme0n1p5 {bo}
33 24 0:41 /home /home rw,relatime shared:10 - btrfs /dev/nvme0n1p5 {bo}
34 24 0:41 /root /root rw,relatime shared:11 - btrfs /dev/nvme0n1p5 {bo}
35 24 259:2 / /boot rw,relatime shared:12 - ext4 /dev/nvme0n1p2 rw
36 35 259:1 / /boot/efi rw,relatime shared:13 - vfat /dev/nvme0n1p1 rw,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro
37 28 259:6 / /var/srv rw,relatime shared:14 - ext4 /dev/nvme0n1p6 rw
",
        d1 = dep(1),
        usr = overlay("usr", ""),
        varlib = overlay("var", "/lib"),
        etc = overlay("etc", ""),
    );
    // genfstab -p -U /sysroot's lines (27generate-fstab), /backup made
    // noauto, then the installer's own /data line and binds.
    let fstab = format!(
        "# /etc/fstab: static file system information.\n#\n# /dev/nvme0n1p3 LABEL=SYSROOT\nUUID={ROOT}\t/         \txfs       \trw,relatime,attr2,inode64,logbufs=8,logbsize=32k,noquota\t0 1\n\n# /dev/nvme0n1p2 LABEL=SYSBOOT\nUUID={BOOT}\t/boot     \text4      \trw,relatime\t0 0\n\n# /dev/nvme0n1p1 LABEL=ESP\nUUID=C5CD-29D5      \t/boot/efi \tvfat      \trw,relatime,fmask=0022,dmask=0022,codepage=437,iocharset=iso8859-1,shortname=mixed,errors=remount-ro\t0 0\n\n# /dev/nvme0n1p4 LABEL=KYLIN-BACKUP\nUUID={BACKUP}\t/backup     \text4     \tnoauto     \t0 0\n\n# /dev/nvme0n1p6 LABEL=srv\nUUID={SRV}\t/srv      \text4      \trw,relatime\t0 0\n\n# /dev/nvme0n1p7 LABEL=SWAP\nUUID={SWAP}\tnone      \tswap      \tdefaults  \t0 0\n\nUUID={DATA}     \t/data     \tnone     \trw,relatime     \t0 0\n/data/home     \t/home     \tnone     \tdefaults,bind     \t0 0\n/data/root     \t/root     \tnone     \tdefaults,bind     \t0 0\n"
    );
    let bls = |n: u32, ser: u32, other: u32| {
        format!(
            "title openkylin v3.0sp1 community amd64\nversion {n}\noptions root=UUID={ROOT} rw ostree=/ostree/boot.0/openkylin/{b}/{ser}\nlinux /ostree/openkylin-{b}/vmlinuz-{k}\ninitrd /ostree/openkylin-{b}/initramfs-{k}.img\naboot {}/usr/lib/ostree-boot/aboot.img\nabootcfg {}/usr/lib/ostree-boot/aboot.cfg\n",
            dep(other),
            dep(other)
        )
    };
    let dpkg: String = [
        ("grub-efi-amd64", "2.12-ok5.12"),
        ("grub-efi-amd64-bin", "2.12-ok5.12"),
        ("grub-common", "2.12-ok5.12"),
        ("efibootmgr", "18-ok2"),
        ("initramfs-tools", "0.150ok3.10"),
        ("cryptsetup", "2:2.8.4-1ok10"),
        ("cryptsetup-bin", "2:2.8.4-1ok10"),
        ("cryptsetup-initramfs", "2:2.8.4-1ok10"),
        ("lvm2", "2.03.31-ok1"),
        ("e2fsprogs", "1.47.2-ok3"),
        ("xfsprogs", "6.13.0-ok1"),
        ("btrfs-progs", "6.14-ok1"),
        ("dosfstools", "4.2-ok1"),
        ("ostree", "2024.5-1ok22update6"),
        ("linux-image-7.0.0-4-generic", "7.0.0-4.4"),
    ]
    .iter()
    .map(|(p, v)| {
        format!("Package: {p}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n")
    })
    .collect();
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let sysroot = |p: &str| format!("/sysroot{p}");
    t.file("/proc/self/mountinfo", mountinfo)
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n/dev/nvme0n1p7 partition 19077116 0 -2\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/ostree/openkylin-{b}/vmlinuz-{k} root=UUID={ROOT} rw ostree=/ostree/boot.0/openkylin/{b}/0 quiet splash loglevel=0 systemd.unified_cgroup_hierarchy=1 psi=1\n"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "okytest\n")
        .file("/run/ostree-booted", "")
        .file("/etc/fstab", &fstab)
        .file("/etc/crypttab", "# <target name>\t<source device>\t\t<key file>\t<options>\n")
        .file("/etc/ostree-release", "version=openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n")
        .file("/etc/default/grub", "GRUB_DEFAULT=0\nGRUB_DISTRIBUTOR=`( . /etc/os-release; echo ${NAME:-openKylin} ) 2>/dev/null || echo openKylin`\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash loglevel=0  systemd.unified_cgroup_hierarchy=1 psi=1\"\nGRUB_DISABLE_OS_PROBER=false\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=dep\nCOMPRESS=zstd\n")
        .file("/usr/sbin/update-initramfs", "#!/bin/sh\nif [ -e /etc/ostree-release ] && [ -d /boot/ostree ]; then\n\tBOOTDIR=\"/boot/ostree/${osname}-${bootcsum}\"\nfi\n")
        .file("/var/lib/dpkg/status", dpkg)
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        // The deployment's srv, ostree's link into /var.
        .symlink("/srv", "var/srv")
        .dir("/var/srv")
        // The physical root: the repository, both deployments with their
        // etc (and srv links), kylin's overlay layers, the top-level var
        // with systemd's var/srv, and the mount points 13mount-target-custom
        // (srv) and 16copy-basic-filesystem (backup) make; no data.
        .file(&sysroot("/ostree/repo/config"), "[core]\nrepo_version=1\nmode=bare\n")
        .file(&sysroot("/ostree/repo/objects/03/ce65e1429cd57bf8e169ef1eb52ede93040a1cc054cf160b1d1f8dafb5b3a2.file"), "x")
        .file(&sysroot(&format!("{}/etc/fstab", dep(0))), "")
        .file(&sysroot(&format!("{}/etc/fstab", dep(1))), "")
        .file(&sysroot(&format!("{}/usr/etc/default/grub", dep(1))), "")
        .symlink(&sysroot(&format!("{}/srv", dep(0))), "var/srv")
        .symlink(&sysroot(&format!("{}/srv", dep(1))), "var/srv")
        .file(&sysroot(&format!("{}.origin", dep(0))), "[origin]\nrefspec=openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n")
        .file(&sysroot(&format!("{}.origin", dep(1))), "[origin]\nrefspec=openkylin:openkylin/desktop/v3.0sp1/community/general/all/release/amd64\n")
        .dir(&sysroot(&format!("/ostree/pkgs/ovl-{c}.1/etc-ovl/etc-lower")))
        .dir(&sysroot(&format!("/ostree/pkgs/ovl-{c}.0/etc-ovl/etc-lower")))
        .dir(&sysroot("/ostree/deploy/openkylin/var"))
        .dir(&sysroot("/var/log"))
        .dir(&sysroot("/var/lib"))
        .dir(&sysroot("/var/srv"))
        .dir(&sysroot("/backup"))
        .dir(&sysroot("/srv"))
        .dir(&sysroot("/boot"))
        .symlink(&sysroot("/ostree/boot.0"), "boot.0.1")
        .symlink(&sysroot(&format!("/ostree/boot.0.1/openkylin/{b}/0")), &format!("../../../deploy/openkylin/deploy/{c}.1"))
        .symlink(&sysroot(&format!("/ostree/boot.0.1/openkylin/{b}/1")), &format!("../../../deploy/openkylin/deploy/{c}.0"))
        // /boot and the ESP.
        .symlink("/boot/boot", ".")
        .symlink("/boot/loader", "loader.0")
        .file("/boot/loader.0/entries/ostree-1.conf", bls(1, 1, 0))
        .file("/boot/loader.0/entries/ostree-2.conf", bls(2, 0, 1))
        .file("/boot/loader.0/grub.cfg", "insmod blscfg\nblscfg\n")
        .symlink("/boot/grub/grub.cfg", "../loader/grub.cfg")
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file(&format!("/boot/ostree/openkylin-{b}/vmlinuz-{k}"), vec![b'k'; 19])
        .file(&format!("/boot/ostree/openkylin-{b}/initramfs-{k}.img"), vec![b'i'; 24])
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/initrd.img-{k}"), vec![b'j'; 23])
        .file("/boot/efi/EFI/openkylin/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", vec![2u8; 400])
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0002"),
            efi_load_option(
                "openkylin",
                1,
                2048,
                32768,
                PART[0],
                "\\EFI\\openkylin\\grubx64.efi",
            ),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0]);
    t
}

/// What btrfs-progs answers at /data: the top level alone, no subvolumes.
fn openkylin_custom_runner() -> FakeRunner {
    FakeRunner::default()
        .with("btrfs subvolume list -a -p -u -q /data", "")
        .with("btrfs subvolume list -a -r /data", "")
        .with("btrfs subvolume get-default /data", "ID 5 (FS_TREE)\n")
        .with("btrfs property get -t s /data", "ro=false\n")
        .with("btrfs property get -t i /data", "")
}

pub(crate) fn openkylin_custom_dump() -> Value {
    run(&openkylin_custom_tree(), true, openkylin_custom_runner())
}

fn plan(v: &Value, extra: &[&str]) -> Built {
    openkylin_plan_to(v, extra, "nvme1n1", Some("nvme"))
}

/// The dump: the XFS physical root at /sysroot; the backup tree fstab's
/// (/, /boot, /boot/efi, /data, /srv, and /backup by its mount hint), /srv
/// at fstab's path though it is mounted at /var/srv; /data the btrfs top
/// level, /home and /root directories of it; no crypttab line; only /data
/// absent from the physical root.
#[test]
fn openkylin_custom_dump_reads_the_custom_layout() {
    let v = openkylin_custom_dump();
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert_eq!(s(&v, &["os", "id"]), "openkylin");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let st = v.get("storage").unwrap();
    assert_eq!(s(st, &["physical_root"]), "/sysroot");
    let src: Vec<(&str, Option<&str>, Option<&str>)> = arr(st, &["backup_sources"])
        .iter()
        .map(|x| {
            (
                x.get("path").and_then(Value::as_str).unwrap(),
                x.get("from").and_then(Value::as_str),
                x.get("fstype").and_then(Value::as_str),
            )
        })
        .collect();
    assert_eq!(
        src,
        vec![
            ("/", Some("/sysroot"), Some("xfs")),
            ("/backup", None, Some("ext4")),
            ("/boot", Some("/boot"), Some("ext4")),
            ("/boot/efi", Some("/boot/efi"), Some("vfat")),
            ("/data", Some("/data"), Some("btrfs")),
            ("/srv", Some("/var/srv"), Some("ext4")),
        ]
    );
    let by = |p: &str| {
        arr(st, &["backup_sources"])
            .iter()
            .find(|x| x.get("path").and_then(Value::as_str) == Some(p))
            .unwrap()
    };
    let cmd: Vec<&str> = arr(by("/backup"), &["mount", "command"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(cmd, ["bko-holt", "ro-mount", "/dev/nvme0n1p4", "/backup"]);
    assert_eq!(s(by("/backup"), &["device"]), "nvme0n1p4");
    assert_eq!(s(by("/srv"), &["device"]), "nvme0n1p6");
    assert_eq!(s(by("/"), &["device"]), "nvme0n1p3");
    assert_eq!(s(by("/data"), &["device"]), "nvme0n1p5");
    // The top level.
    assert_eq!(s(by("/data"), &["subvol"]), "/");
    let alias = |t: &str| {
        arr(st, &["mounts"])
            .iter()
            .find(|m| m.get("target").and_then(Value::as_str) == Some(t))
            .and_then(|m| m.get("alias_of"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    for t in ["/", "/var"] {
        assert_eq!(alias(t).as_deref(), Some("/sysroot"), "{t}");
    }
    for t in ["/home", "/root"] {
        assert_eq!(alias(t).as_deref(), Some("/data"), "{t}");
    }
    let parts = arr(st, &["disks", "0", "partitions"]);
    assert_eq!(parts.len(), 7);
    for (i, (kind, uuid, label)) in [
        ("vfat", "C5CD-29D5", "ESP"),
        ("ext4", BOOT, "SYSBOOT"),
        ("xfs", ROOT, "SYSROOT"),
        ("ext4", BACKUP, "KYLIN-BACKUP"),
        ("btrfs", DATA, "DATA"),
        ("ext4", SRV, "srv"),
        ("swap", SWAP, "SWAP"),
    ]
    .into_iter()
    .enumerate()
    {
        let p = &parts[i];
        assert_eq!(s(p, &["content", "type"]), kind, "p{}", i + 1);
        assert_eq!(s(p, &["content", "uuid"]), uuid, "p{}", i + 1);
        assert_eq!(s(p, &["content", "label"]), label, "p{}", i + 1);
    }
    assert!(
        st.get("crypttab")
            .is_none_or(|c| c.as_array().is_none_or(Vec::is_empty)),
        "{:?}",
        st.get("crypttab")
    );
    assert!(
        st.at(&["lvm", "volume_groups"])
            .is_none_or(|g| g.as_array().is_none_or(Vec::is_empty))
    );
    assert!(json_of(st, "swaps").contains("nvme0n1p7"), "{:?}", st.get("swaps"));
    let o = v.at(&["boot", "ostree"]).unwrap();
    assert_eq!(o.get("booted"), Some(&Value::Bool(true)));
    assert_eq!(s(o, &["stateroot"]), "openkylin");
    assert_eq!(s(o, &["boot_loader"]), "loader.0");
    assert_eq!(o.get("update_initramfs_ostree"), Some(&Value::Bool(true)));
    assert_eq!(
        arr(o, &["mount_points_absent"])
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>(),
        ["/data"]
    );
    let bo = v.get("boot").unwrap();
    assert_eq!(s(bo, &["initramfs", "modules"]), "dep");
    assert_eq!(s(&v, &["storage", "disks", "0", "transport"]), "nvme");
    assert_eq!(s(bo, &["packages", "xfsprogs"]), "6.13.0-ok1");
    assert_eq!(s(bo, &["packages", "btrfs-progs"]), "6.14-ok1");
}

/// The compact JSON of ST's KEY (empty when absent).
fn json_of(st: &Value, key: &str) -> String {
    st.get(key).map(Value::compact).unwrap_or_default()
}

/// load's plan onto an `NVMe` disk: no problem; nothing about LUKS, LVM or
/// a cipher probe; the source's GPT as it was; each file system made with
/// its label and UUID (XFS with its feature words, btrfs, swap); fstab's
/// tree mounted, p6 at the target's /srv (fstab's path, the physical
/// root's srv) and not at var/srv; /data made and mounted as the btrfs it
/// is, guarded and taken away again as on the default layout.
#[test]
fn openkylin_custom_plan() {
    let v = openkylin_custom_dump();
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let has_note = |n: &str| b.notes.iter().any(|x| x.starts_with(n) || x.contains(n));
    for n in [
        "openKylin: the source's physical root has no /data (fstab mounts it on the deployment's root)",
        "fstab's /data has type none on nvme0n1p5, which isn't a bind: mounted for the restore as btrfs",
        "composefs",
        "ostree: no /boot/bootupd-state.json",
    ] {
        assert!(has_note(n), "{n}: {:?}", b.notes);
    }
    for no in ["LUKS", "LVM", "cipher"] {
        assert!(!b.notes.iter().any(|x| x.contains(no)), "{no}: {:?}", b.notes);
    }
    let all = plan_text(&b);
    for no in ["cryptsetup", "cipher-probe", "vgcfgrestore", "pvcreate", "luksFormat"] {
        assert!(!all.contains(no), "{no}: {all}");
    }
    // The partition table: the source's starts, sizes, types, PARTUUIDs and
    // names.
    let part = stage(&b, Stage::Partition);
    let types = [
        ESP,
        LINUX,
        LINUX,
        LINUX,
        LINUX,
        LINUX,
        "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
    ];
    for (i, (start, n)) in GEOM.iter().enumerate() {
        let line = format!(
            "/dev/nvme1n1p{} : start={start}, size={n}, type={}, uuid={}, name=\"{}\"\n",
            i + 1,
            types[i].to_uppercase(),
            PART[i].to_uppercase(),
            NAMES[i]
        );
        assert!(part.contains(&line), "{line}: {part}");
    }
    assert!(part.contains("label-id: 0c5c0c5c-0000-4000-8000-00000000d15c\n"), "{part}");
    // mkfs.
    let line = |pre: &str, has: &str| {
        all.lines()
            .find(|l| l.starts_with(pre) && l.contains(has))
            .unwrap_or_else(|| panic!("{pre} {has}: {all}"))
            .to_string()
    };
    let vfat = line("mkfs.fat ", "/dev/nvme1n1p1");
    assert!(vfat.contains(" -F 32 -i C5CD29D5 -n ESP "), "{vfat}");
    for (label, uuid, p) in [
        ("SYSBOOT", BOOT, "p2"),
        ("KYLIN-BACKUP", BACKUP, "p4"),
        ("srv", SRV, "p6"),
    ] {
        let l = line("mke2fs ", &format!(" -U {uuid} "));
        assert!(
            l.contains(&format!(" -L {} ", shell_quote(label)))
                && l.contains(" -t ext4 ")
                && l.ends_with(&format!("/dev/nvme1n1{p} 65536k")),
            "{label}: {l}"
        );
    }
    let x = line("mkfs.xfs ", "/dev/nvme1n1p3");
    assert!(x.contains(&format!("uuid={ROOT}")), "{x}");
    assert!(x.contains(" -L SYSROOT "), "{x}");
    for w in [
        "crc=1", "finobt=1", "rmapbt=1", "reflink=1", "bigtime=1", "inobtcount=1", "metadir=0",
        "sparse=1", "nrext64=1", "exchange=0", "parent=0",
    ] {
        assert!(x.contains(w), "{w}: {x}");
    }
    let bt = line("mkfs.btrfs ", "/dev/nvme1n1p5");
    assert!(bt.contains(&format!(" -U {DATA} -L DATA ")), "{bt}");
    assert!(bt.contains(" -O extref,skinny-metadata,no-holes,"), "{bt}");
    let sw = line("mkswap ", "/dev/nvme1n1p7");
    assert!(sw.contains(&format!("-U {SWAP} ")) && sw.contains(" -L SWAP "), "{sw}");
    // The mount stage: fstab's tree, /srv at the target's srv.
    let m = stage(&b, Stage::Mount);
    for l in [
        "mount -t xfs -o rw,relatime,attr2,inode64,logbufs=8,logbsize=32k,noquota /dev/nvme1n1p3 /mnt/bko-target\n",
        "mount -t ext4 -o rw,relatime /dev/nvme1n1p2 /mnt/bko-target/boot\n",
        "/dev/nvme1n1p1 /mnt/bko-target/boot/efi\n",
        "mount -t ext4 -o defaults /dev/nvme1n1p4 /mnt/bko-target/backup\n",
        "mount -t ext4 -o rw,relatime /dev/nvme1n1p6 /mnt/bko-target/srv\n",
        "mount -t btrfs -o rw,relatime /dev/nvme1n1p5 /mnt/bko-target/data\n",
    ] {
        assert!(m.contains(l), "{l}: {m}");
    }
    assert!(!m.contains("/mnt/bko-target/var/srv"), "{m}");
    assert!(
        !m.contains("-t none") && !m.contains("/mnt/bko-target/home") && !m.contains("/mnt/bko-target/root\n"),
        "{m}"
    );
    let ms = b.stage(Stage::Mount);
    let argv2 = |c: &Cmd| c.argv.get(2).cloned().unwrap_or_default();
    let pass = "[ ! -e /run/bko-holt/boot.done ] || [ ! -e /mnt/bko-target/ostree/repo/config ] || exit 0";
    let i = ms
        .iter()
        .position(|c| argv2(c).contains("mkdir /mnt/bko-target/data"))
        .unwrap_or_else(|| panic!("{ms:?}"));
    assert_eq!(
        argv2(&ms[i]),
        format!("{pass}; [ ! -d /mnt/bko-target/data ] || exit 0; [ -d /mnt/bko-target ] || {{ echo '/mnt/bko-target/data: its parent isn'\\''t there to make it in' >&2; exit 1; }}; r=$(mktemp) || exit 1; touch -r /mnt/bko-target \"$r\" || {{ rm -f \"$r\"; exit 1; }}; mkdir /mnt/bko-target/data; s=$?; touch -c -r \"$r\" /mnt/bko-target || s=1; rm -f \"$r\"; exit $s")
    );
    assert_eq!(
        ms[i + 1].mount_argv().map(|a| a.join(" ")),
        Some("mount -t btrfs -o rw,relatime /dev/nvme1n1p5 /mnt/bko-target/data".into())
    );
    assert!(ms.iter().any(|c| c.argv == ["mkdir", "-p", "/mnt/bko-target/srv"]), "{ms:?}");
    assert!(ms.iter().any(|c| c.argv == ["mkdir", "-p", "/mnt/bko-target/backup"]), "{ms:?}");
    // The boot stage: nothing remade; /data unmounted and removed last.
    let boot = b.stage(Stage::Boot);
    let um = boot
        .iter()
        .position(|c| argv2(c) == "! mountpoint -q /mnt/bko-target/data || umount /mnt/bko-target/data")
        .unwrap_or_else(|| panic!("{boot:?}"));
    assert_eq!(
        argv2(&boot[um + 1]),
        "[ -d /mnt/bko-target/data ] && [ ! -L /mnt/bko-target/data ] || exit 0; r=$(mktemp) || exit 1; touch -r /mnt/bko-target \"$r\" || { rm -f \"$r\"; exit 1; }; rmdir /mnt/bko-target/data; s=$?; touch -c -r \"$r\" /mnt/bko-target || s=1; rm -f \"$r\"; exit $s"
    );
    assert_eq!(boot.len(), um + 2, "{boot:?}");
    let bt = stage(&b, Stage::Boot);
    let ran: String = bt.lines().filter(|l| !l.starts_with('#')).collect::<Vec<_>>().join("\n");
    for no in ["chroot", "update-initramfs", "grub-install", "update-grub", "cryptsetup"] {
        assert!(!ran.contains(no), "{no}: {bt}");
    }
    assert!(bt.contains("--label openkylin --loader '\\EFI\\openkylin\\grubx64.efi'\n"), "{bt}");
    assert!(bt.contains(" log-copy /mnt/bko-target /mnt/bko-target/var/log/bko-holt\n"), "{bt}");
    // The restore: guarded by /data's mount, as on the default layout.
    let b = plan(&v, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    let rs = b.stage(Stage::Restore);
    assert!(rs.iter().any(|c| c.archiver), "{rs:?}");
    assert_eq!(
        argv2(&rs[0]),
        "mountpoint -q /mnt/bko-target/data || { echo '/mnt/bko-target/data isn'\\''t mounted: the boot stage has taken it away (the source'\\''s physical root has no /data); run the mount stage again before the restore' >&2; exit 1; }"
    );
}

/// The restore puts the source's /srv (backed up from /var/srv, p6) at the
/// target's /srv, where the mount stage mounts p6: p6's files go back on
/// p6, not into the XFS's var/srv.  The snapshot's paths are the backup
/// sources' (`/srv`), restored whole into the target.
#[test]
fn openkylin_custom_restore_maps_srv() {
    let v = openkylin_custom_dump();
    let points = crate::load::shared::backup_mount_points(&v);
    assert!(points.iter().any(|p| p == "/srv"), "{points:?}");
    assert!(!points.iter().any(|p| p == "/var/srv"), "{points:?}");
    let b = plan(&v, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    assert!(b.mount_points.iter().any(|p| p == "/mnt/bko-target/srv"), "{:?}", b.mount_points);
    assert!(!b.mount_points.iter().any(|p| p.ends_with("/var/srv")), "{:?}", b.mount_points);
    let rs = stage(&b, Stage::Restore);
    let restore = rs
        .lines()
        .find(|l| !l.starts_with('#') && l.contains("rustic-bko ") && l.contains(" restore "))
        .unwrap_or_else(|| panic!("{rs}"));
    assert!(restore.ends_with(" latest /mnt/bko-target"), "{restore}");
    assert!(!plan_text(&b).contains("var/srv"), "{}", plan_text(&b));
}

/// MODULES=dep: `NVMe` to `NVMe` passes, onto virtio-blk is refused.
#[test]
fn openkylin_custom_modules_dep() {
    let v = openkylin_custom_dump();
    assert!(openkylin_plan_to(&v, &[], "nvme1n1", Some("nvme")).problems.is_empty());
    let p = openkylin_plan_to(&v, &[], "vdb", Some("virtio")).problems;
    assert!(
        p.iter().any(|x| x.contains("initramfs.conf has MODULES=dep")
            && x.contains("(nvme0n1: nvme), and /dev/vdb is virtio")),
        "{p:?}"
    );
    // MODULES=most: never refused.
    let w = with_at(&v, &["boot", "initramfs", "modules"], Value::Str("most".into()));
    assert!(openkylin_plan_to(&w, &[], "vdb", Some("virtio")).problems.is_empty());
}
