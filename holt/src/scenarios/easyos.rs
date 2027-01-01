// ---- EasyOS 7.5.3 -----------------------------------------------------------

use super::{arr, put, s, u, without_sizes};
use crate::easyos::code;
use crate::easyos::tests::{DEVUAN, SPECS, cpio, limine_conf, pupstate};
use crate::fatfs::testimg::{dir, fat16, file};
use crate::json::Value;
use crate::parttable::build::mbr_entry;
use crate::probe::ext;
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

/// The image's working partition (limine.conf's wkg_uuid=).
const WKG_UUID: &str = "0be90b8b-f199-4087-a35e-8c30e52b6bf4";
const SFS: &[u8] = b"hsqs: easy_7.5.3_amd64";
const SFS_REL: &str = "easyos/sfs/easyos/devuan/excalibur/easy_7.5.3_amd64.sfs";
/// Limine's stage 1 (the MBR's code) and stage 2 (the gap's sectors 1-60).
const MBR_CODE: &[u8] = b"\xfa\xeb\x00LIMINE  LIMINE stage 1";
/// Where dump's own read-only mounts go offline.
const OWN_PROBE: &str = "/run/bko-holt/easyos-probe-vdb2";
const OWN_WKG: &str = "/run/bko-holt/easyos-wkg";

/// The image's FAT (FAT16, volume id 7F0F-41C8, label EASYOS1): Limine,
/// with CONF as limine.conf.
fn fat(conf: &str) -> Vec<u8> {
    fat16(
        32768,
        0x7f0f_41c8,
        "EASYOS1",
        &[
            dir(
                "EFI",
                vec![dir(
                    "BOOT",
                    vec![file("BOOTX64.EFI", "MZlimine64"), file("BOOTIA32.EFI", "MZlimine32")],
                )],
            ),
            file("limine.conf", conf),
            file("limine-bios.sys", "LIMINE stage 3"),
        ],
    )
}

/// The ext4 the image has: label easyos2, the encrypt feature.
fn wkg_fs() -> Vec<u8> {
    let mut img = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20,
        0x2 | 0x40 | 0x80 | 0x200 | 0x10000,
        0x1 | 0x2 | 0x400,
        "easyos2",
    );
    let b: Vec<u8> = (0..16)
        .map(|i| u8::from_str_radix(&WKG_UUID.replace('-', "")[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    img[1024 + 104..1024 + 120].copy_from_slice(&b);
    img
}

/// easy-7.5.3-amd64.img, shrunk: MBR (id 0x122b88eb), p1 the FAT at 2048
/// (type ef, bootable), p2 the ext4; Limine's stage 1 in the MBR and stage
/// 2 in sectors 1-60; MORE: a third partition (ext4) besides.
fn disk(more: bool) -> Vec<u8> {
    disk_conf(more, &limine_conf(WKG_UUID))
}

/// `disk`, with CONF as the FAT's limine.conf.
fn disk_conf(more: bool, conf: &str) -> Vec<u8> {
    let mut img = vec![0u8; 40960 * 512];
    img[..MBR_CODE.len()].copy_from_slice(MBR_CODE);
    img[440..444].copy_from_slice(&0x122b_88ebu32.to_le_bytes());
    mbr_entry(&mut img, 0, 0x80, 0xef, 2048, 32768);
    mbr_entry(&mut img, 1, 0, 0x83, 34816, 2048);
    if more {
        mbr_entry(&mut img, 2, 0, 0x83, 36864, 2048);
    }
    img[510] = 0x55;
    img[511] = 0xaa;
    let mut stage2 = b"LIMINE stage 2".to_vec();
    stage2.resize(60 * 512, 0x5a);
    put(&mut img, 1, &stage2);
    put(&mut img, 2048, &fat(conf));
    put(&mut img, 34816, &wkg_fs());
    if more {
        put(&mut img, 36864, &super::ext4_with("", "0a1b2c3d-1111-4222-8333-444455557777"));
    }
    img
}

/// The working partition's files at BASE, as the first boot leaves them
/// (easy.sfs moved to sfs/, releases/easy-7.5.3) with ZRAMTL as
/// .zramtl.flg (None: none).
fn wkg_files(t: &Tree, base: &str, zramtl: Option<&str>) {
    let d = format!("{base}/easyos");
    t.file(&format!("{d}/vmlinuz"), "MZkernel")
        .file(
            &format!("{d}/initrd"),
            cpio(&[("init", b"#!/bin/sh\n"), ("etc/DISTRO_SPECS", SPECS.as_bytes())]),
        )
        .file(&format!("{base}/{SFS_REL}"), SFS)
        .file(&format!("{d}/releases/easy-7.5.3/vmlinuz"), "MZkernel")
        .file(&format!("{d}/sfs/settings/initrd/CONFIG"), "KEYMAP='us'\n")
        .file(&format!("{d}/.qlang"), "en")
        .file(&format!("{d}/.session/session1/etc/hostname"), "easypc")
        .file(&format!("{d}/.session/session1/root/.bashrc"), "# x\n")
        .dir(&format!("{d}/.session/tempwork/work"))
        .dir(&format!("{d}/containers"))
        .dir(&format!("{d}/files"));
    std::os::unix::fs::symlink(
        "../../sfs/easyos/devuan/excalibur/easy_7.5.3_amd64.sfs",
        t.p(&format!("{d}/releases/easy-7.5.3/easy.sfs")),
    )
    .unwrap();
    if let Some(z) = zramtl {
        t.file(&format!("{d}/.zramtl.flg"), z);
    }
}

/// EasyOS 7.5.3 running from the image on vda: `/` the overlay of easy.sfs
/// under .session/session1, the ext4 at /mnt/vda2, the FAT mounted
/// nowhere; easy.sfs's PUPSTATE (rewritten by the initrd), DISTRO_SPECS
/// and Devuan's os-release; /run a directory of the session.
pub(super) fn live_tree(more: bool, zramtl: Option<&str>) -> Tree {
    let t = Tree::new("scn-easyos");
    let img = disk(more);
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 32768, &img)
        .partition("vda", "vda2", "254:2", 2, 34816, 2048, &img)
        .file("/sys/block/vda/device/model", "");
    if more {
        t.partition("vda", "vda3", "254:3", 3, 36864, 2048, &img);
    }
    let s1 = "/mnt/vda2/easyos/.session";
    // As the initrd leaves them (init, inc/09mnt-easy-sfs, inc/layer0):
    // easy.sfs on loop0 at /easy_ro/easy_sfs, moved with /easy_ro to
    // /mnt/.easy_ro; /dev, /proc, /sys moved; shmfs on /dev/shm; rc.sysinit's
    // tmpfs on /tmp.  And a zram swap a user added (EasyOS makes none: its
    // rc.sysinit swaps on swap partitions or the working partition's
    // pupswap.swp only).
    let sfs = format!("/mnt/vda2/{SFS_REL}");
    t.disk("loop0", "7:0", &[0u8; 4096], 512)
        .file("/sys/block/loop0/loop/backing_file", format!("{sfs}\n"))
        .disk("zram0", "252:0", &[0u8; 4096], 4096)
        .file(
            "/proc/swaps",
            "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/zram0                              partition\t4096\t\t0\t\t100\n",
        );
    t.file(
        "/proc/self/mountinfo",
        format!(
            "20 1 0:20 / / rw,relatime shared:1 - overlay overlay rw,lowerdir=/easy_ro/easy_sfs,upperdir={s1}/session1,workdir={s1}/tempwork,xino=on,uuid=null\n\
             21 20 254:2 / /mnt/vda2 rw,noatime shared:2 - ext4 /dev/vda2 rw,commit=30,data=ordered\n\
             23 20 0:24 / /mnt/.easy_ro rw,relatime shared:4 - tmpfs tmpfs rw,size=1500000k\n\
             24 23 7:0 / /mnt/.easy_ro/easy_sfs ro,noatime shared:5 - squashfs /dev/loop0 ro,errors=continue\n\
             25 20 0:5 / /dev rw,nosuid shared:6 - devtmpfs devtmpfs rw,size=4000000k,mode=755\n\
             26 25 0:25 / /dev/shm rw,relatime shared:7 - tmpfs shmfs rw,size=1000000k\n\
             27 20 0:26 / /proc rw,relatime shared:8 - proc proc rw\n\
             28 20 0:27 / /sys rw,relatime shared:9 - sysfs sysfs rw\n\
             22 20 0:22 / /tmp rw shared:3 - tmpfs tmpfs rw,size=1000k\n"
        ),
    )
    .file("/sys/firmware/efi/fw_platform_size", "64\n")
    .file("/etc/rc.d/PUPSTATE", pupstate("vda2", WKG_UUID, 0, 0))
    .file("/etc/DISTRO_SPECS", SPECS)
    .file("/etc/os-release", DEVUAN)
    .file("/etc/fstab", "")
    .file("/etc/hostname", "easypc")
    .file("/proc/sys/kernel/osrelease", "7.2.12\n")
    .file(
        "/proc/cmdline",
        format!("rw intel_iommu=igfx_off wkg_uuid={WKG_UUID} wkg_dir=easyos/\n"),
    );
    wkg_files(&t, "/mnt/vda2", zramtl);
    t
}

/// The dump as `bko-holt dump` makes it of the tree (`crate::dump_with`'s
/// steps: EasyOS's os-release first, then the report), with the refusal
/// lib would make of it.
pub(super) fn live_run(t: &Tree) -> (Value, Option<String>) {
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let os = crate::easyos::live_os(&sys)
        .or_else(|| crate::puppy::live_os(&sys))
        .or_else(|| crate::osrel::read(&sys));
    assert_eq!(os.as_ref().and_then(|o| o.get("ID")), Some("easyos"));
    crate::osrel::check_supported(os.as_ref()).unwrap();
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-12T00:00:00Z");
    assert_eq!(
        crate::json::parse(&v.compact()).unwrap().compact(),
        v.compact()
    );
    let r = crate::easyos::refusal(&v)
        .or_else(|| crate::puppy::refusal(&v))
        .or_else(|| crate::report::refusal(&v));
    (v, r)
}

fn eo(v: &Value) -> &Value {
    v.at(&["boot", "easyos"]).expect("boot.easyos")
}

fn codes(v: &Value, k: &str) -> Vec<String> {
    arr(eo(v), &[k])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// easy.sfs has Puppy's PUPSTATE and Devuan 6's os-release: neither Puppy
/// nor Devuan is taken, live, and no boot.puppy is made.
#[test]
fn easyos_is_neither_puppy_nor_devuan() {
    let t = live_tree(false, Some("0"));
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    assert!(crate::easyos::is_easyos(&sys));
    assert!(crate::puppy::live_os(&sys).is_none());
    // What os-release alone would say: Devuan 6, a supported system.
    let devuan = crate::osrel::read(&sys).unwrap();
    assert_eq!((devuan.get("ID"), devuan.get("VERSION_ID")), (Some("devuan"), Some("6")));
    let (v, _) = live_run(&t);
    assert!(v.at(&["boot", "puppy"]).is_none(), "{}", v.pretty());
    assert_eq!(s(&v, &["os", "id"]), "easyos");
    // Without DISTRO_SPECS's EasyOS name it is not EasyOS.
    t.file("/etc/DISTRO_SPECS", crate::puppy::tests::SPECS);
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    assert!(!crate::easyos::is_easyos(&sys) && crate::easyos::live_os(&sys).is_none());
}

/// EasyOS with .zramtl.flg 0 (docs/design/easyos.md): os-release made from
/// DISTRO_SPECS, boot.easyos from the cmdline, PUPSTATE, the working
/// directory and the FAT; backup_sources the ext4 where EasyOS has it and
/// the FAT with the read-only mount a backup makes, never `/`.
#[test]
fn easyos_live() {
    let (v, refused) = live_run(&live_tree(false, Some("0")));
    assert_eq!(refused, None, "{}", eo(&v).pretty());
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("easyos", "7.5.3")
    );
    let e = eo(&v);
    assert_eq!(e.get("live"), Some(&Value::Bool(true)));
    assert_eq!((s(e, &["disk"]), s(e, &["wkg_dir"]), s(e, &["wkg_at"])), ("vda", "easyos", "/mnt/vda2"));
    assert_eq!(s(e, &["wkg_uuid"]), WKG_UUID);
    let roles: Vec<(&str, &str, &str, &str)> = arr(e, &["partitions"])
        .iter()
        .map(|x| (s(x, &["role"]), s(x, &["device"]), s(x, &["type"]), s(x, &["at"])))
        .collect();
    assert_eq!(
        roles,
        [("esp", "vda1", "0xef", "/run/easyos/esp"), ("wkg", "vda2", "0x83", "/mnt/vda2")]
    );
    assert_eq!(e.at(&["partitions", "0", "bootable"]), Some(&Value::Bool(true)));
    assert_eq!(s(e, &["partitions", "1", "fs_uuid"]), WKG_UUID);
    assert_eq!(s(e, &["distro", "name_normal"]), "EasyOS");
    assert_eq!(s(e, &["wkg", "sfs", "path"]), SFS_REL);
    assert_eq!(s(e, &["wkg", "sfs", "sha256"]), crate::bytes::sha256_hex(SFS));
    assert_eq!(u(e, &["wkg", "sfs", "size_bytes"]), SFS.len() as u64);
    assert_eq!(s(e, &["wkg", "initrd", "path"]), "easyos/initrd");
    assert_eq!(s(e, &["wkg", "zramtl"]), "0");
    assert!(arr(e, &["wkg", "fscrypt"]).is_empty());
    assert_eq!(e.at(&["session", "upper"]), Some(&Value::Bool(true)));
    assert_eq!(arr(e, &["session", "tempwork_entries"]), &vec![Value::from("work")]);
    assert_eq!(s(e, &["esp", "label"]), "EASYOS1");
    assert_eq!(arr(e, &["esp", "limine_wkg_uuids"]), &vec![Value::from(WKG_UUID)]);
    assert_eq!(
        s(e, &["esp", "bootx64", "sha256"]),
        crate::bytes::sha256_hex(b"MZlimine64")
    );
    assert_eq!(
        s(e, &["boot_areas", "mbr_code_sha256"]),
        {
            let mut c = MBR_CODE.to_vec();
            c.resize(440, 0);
            crate::bytes::sha256_hex(&c)
        }
    );
    assert_eq!(u(e, &["boot_areas", "gap", "last_sector"]), 60);
    assert!(codes(&v, "refusal_codes").is_empty());
    // The sfs's loop mount, /dev/shm, the zram swap: none said.
    assert!(codes(&v, "warning_codes").is_empty(), "{:?}", codes(&v, "warning_codes"));
    let bs: Vec<(&str, Option<&str>, Option<&str>, Option<&str>)> =
        arr(&v, &["storage", "backup_sources"])
            .iter()
            .map(|b| {
                (
                    s(b, &["path"]),
                    b.get("from").and_then(Value::as_str),
                    b.at(&["mount", "device"]).and_then(Value::as_str),
                    b.at(&["mount", "options"]).and_then(Value::as_str),
                )
            })
            .collect();
    assert_eq!(
        bs,
        [
            ("/mnt/vda2", Some("/mnt/vda2"), None, None),
            ("/run/easyos/esp", None, Some("/dev/vda1"), Some("ro,nodev,nosuid,noexec")),
        ]
    );
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
}

/// limine.conf edited since another dump in this boot: the FAT is read
/// through its own node, as it is now, not through the whole disk's, whose
/// cache (vda here) the mounted ext4 has kept from that dump.
#[test]
fn easyos_live_reads_the_fat_as_it_is_now() {
    let t = live_tree(false, Some("0"));
    let conf = limine_conf(WKG_UUID) + "# edited\n";
    t.file("/dev/vda1", fat(&conf));
    let (v, refused) = live_run(&t);
    assert_eq!(refused, None, "{}", eo(&v).pretty());
    assert_eq!(
        s(eo(&v), &["esp", "limine_conf", "sha256"]),
        crate::bytes::sha256_hex(conf.as_bytes())
    );
}

/// Zram mode (no .zramtl.flg: the build's default; or the overlay's upper
/// on zram), lockdown, a third partition, and no wkg_uuid= refused live,
/// each saying why.
#[test]
fn easyos_live_refusals() {
    let (v, r) = live_run(&live_tree(false, None));
    assert!(r.unwrap().contains("EOS_TOP_LEVEL_ZRAM=1"));
    assert_eq!(codes(&v, "refusal_codes"), [code::ZRAM]);
    let (v, r) = live_run(&live_tree(false, Some("1")));
    assert!(r.unwrap().contains("session is in zram"));
    assert_eq!(codes(&v, "refusal_codes"), [code::ZRAM]);
    // The flag says 0, but this boot runs from zram (layer2): the upper is
    // zram's and the session a lower layer.
    let t = live_tree(false, Some("0"));
    t.file("/etc/rc.d/PUPSTATE", pupstate("vda2", WKG_UUID, 2, 1)).file(
        "/proc/self/mountinfo",
        "20 1 0:20 / / rw,relatime shared:1 - overlay overlay rw,lowerdir=/mnt/vda2/easyos/.session/session1:/easy_ro/easy_sfs,upperdir=/easy_rw/mainrw,workdir=/easy_rw/tempwork\n\
         21 20 254:2 / /mnt/vda2 rw,noatime shared:2 - ext4 /dev/vda2 rw\n",
    );
    let (v, _) = live_run(&t);
    assert_eq!(codes(&v, "refusal_codes"), [code::SESSION, code::ZRAM]);
    let t = live_tree(false, Some("0"));
    t.file("/mnt/vda2/easyos/.lockdown.flg", "lock1:0");
    let (v, r) = live_run(&t);
    assert!(r.unwrap().contains("lockdown"));
    assert_eq!(codes(&v, "refusal_codes"), [code::LOCKDOWN]);
    let (v, r) = live_run(&live_tree(true, Some("0")));
    assert!(r.unwrap().contains("other partitions besides"));
    assert_eq!(codes(&v, "refusal_codes"), [code::LAYOUT]);
    let t = live_tree(false, Some("0"));
    t.file("/proc/cmdline", "rw quiet\n");
    let (v, _) = live_run(&t);
    assert_eq!(codes(&v, "refusal_codes"), [code::CMDLINE]);
}

/// The working partition not at /mnt/<dev> live: refused, and not read by
/// a mount of dump's own (/run is the session's): no directory, no mount.
#[test]
fn easyos_live_wkg_not_mounted_mounts_nothing() {
    let t = live_tree(false, Some("0"));
    t.file(
        "/proc/self/mountinfo",
        "20 1 0:20 / / rw,relatime shared:1 - overlay overlay rw,lowerdir=/easy_ro/easy_sfs,upperdir=/mnt/vda2/easyos/.session/session1,workdir=/mnt/vda2/easyos/.session/tempwork\n",
    );
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let os = crate::easyos::live_os(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-12T00:00:00Z");
    assert_eq!(codes(&v, "refusal_codes"), [code::WKG_NOT_MOUNTED], "{}", eo(&v).pretty());
    assert!(!t.p("/run/bko-holt").exists(), "a live EasyOS dump made /run/bko-holt");
}

/// A read that stops in Limine's stage 2 (the disk's image cut short, so its
/// FAT is gone too, and refused for that): no boot areas, why, and a warning.
#[test]
fn easyos_boot_areas_read_short_are_said() {
    let t = live_tree(false, Some("0"));
    let img = std::fs::read(t.p("/dev/vda")).unwrap();
    t.file("/dev/vda", &img[..30 * 512])
        .file("/dev/vda1", &img[2048 * 512..2056 * 512]);
    let (v, _) = live_run(&t);
    assert_eq!(codes(&v, "refusal_codes"), [code::FAT]);
    let e = eo(&v);
    assert_eq!(e.get("boot_areas"), Some(&Value::Null));
    assert_eq!(s(e, &["boot_areas_error"]), "reading stopped at byte 14848 of 1048064");
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .filter(|w| w.starts_with("EasyOS: the dump has no copy of vda's boot areas"))
        .collect();
    assert_eq!(w.len(), 1, "{:?}", v.get("warnings"));
}

/// The disk attached to the rescue system as vdb (`dump --disk
/// /dev/vdb`): limine.conf names the working partition, which is mounted
/// read-only to look and again to read it; the release out of the
/// initrd's DISTRO_SPECS; both roots with the read-only mount a backup
/// makes; zram mode (no .zramtl.flg) read as the disk has it.
fn offline_tree() -> Tree {
    let t = Tree::new("scn-easyos-offline");
    t.file("/dev/vdb", disk(false));
    wkg_files(&t, OWN_PROBE, None);
    wkg_files(&t, OWN_WKG, None);
    t
}

fn offline_runner() -> FakeRunner {
    let o = crate::rolog::clean_options("ext4");
    FakeRunner::default()
        .with("dumpe2fs -h /dev/vdb2", crate::rolog::samples::EXT_CLEAN)
        .with(&format!("mount -t ext4 -o {o} /dev/vdb2 {OWN_PROBE}"), "")
        .with(&format!("umount {OWN_PROBE}"), "")
        .with(&format!("mount -t ext4 -o {o} /dev/vdb2 {OWN_WKG}"), "")
        .with(&format!("umount {OWN_WKG}"), "")
}

/// Offline too, a second disk is marked as load refuses it.
#[test]
fn easyos_offline_second_disk() {
    use super::audit_probe::{ext4, mbr_disk};
    let t = offline_tree();
    t.file("/dev/vdc", mbr_disk(&ext4(0x33, "data")));
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let disks = ["/dev/vdb".to_string(), "/dev/vdc".to_string()];
    let v = crate::other::offline::report(&sys, &disks, "2026-12-12T00:00:00Z").unwrap();
    let v = without_sizes(v);
    let marks = arr(&v, &["restore_refused"]);
    assert_eq!(marks.len(), 1, "{marks:?}");
    assert_eq!(s(&marks[0], &["accept"]), "--leave-out-disk");
    assert!(
        s(&marks[0], &["text"]).starts_with("EasyOS: nothing of the backup's tree is on vdc ("),
        "{marks:?}"
    );
}

/// The partition NAME in the dump V's disks.
fn part_of<'a>(v: &'a Value, name: &str) -> &'a Value {
    arr(v, &["storage", "disks"])
        .iter()
        .flat_map(|d| arr(d, &["partitions"]))
        .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
        .unwrap_or_else(|| panic!("no {name}"))
}

#[test]
fn easyos_offline() {
    let t = offline_tree();
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let v = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-12T00:00:00Z")
        .unwrap();
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("easyos", "7.5.3")
    );
    let mut boots: Vec<&str> = arr(&v, &["firmware", "boots"]).iter().filter_map(Value::as_str).collect();
    boots.sort_unstable();
    assert_eq!(boots, ["bios", "uefi"]);
    let e = eo(&v);
    assert_eq!(e.get("live"), Some(&Value::Bool(false)));
    assert_eq!(s(e, &["distro", "source"]), "easyos/initrd etc/DISTRO_SPECS");
    assert_eq!(s(e, &["wkg", "sfs", "path"]), SFS_REL);
    assert!(e.at(&["wkg", "zramtl"]).is_some_and(Value::is_null));
    assert!(codes(&v, "refusal_codes").is_empty(), "{:?}", codes(&v, "refusal_codes"));
    assert!(arr(&v, &["storage", "fstab"]).is_empty());
    let bs: Vec<(&str, &str)> = arr(&v, &["storage", "backup_sources"])
        .iter()
        .map(|b| (s(b, &["path"]), s(b, &["mount", "device"])))
        .collect();
    assert_eq!(bs, [("/mnt/vdb2", "/dev/vdb2"), ("/run/easyos/esp", "/dev/vdb1")]);
    // The FAT is in the backup tree as files: no image of it.
    assert!(part_of(&v, "vdb1").get("esp_image").is_none());
    // An fscrypt-free disk with .lockdown.flg is refused offline too.
    let t = offline_tree();
    t.file(&format!("{OWN_WKG}/easyos/.lockdown.flg"), "lock1:1");
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let err = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-12T00:00:00Z")
        .unwrap_err();
    assert!(err.contains("lockdown"), "{err}");
    // No working directory: not EasyOS, and nothing dump --disk reads.
    let t = Tree::new("scn-easyos-none");
    t.file("/dev/vdb", disk(false)).dir(OWN_PROBE);
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let err = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-12T00:00:00Z")
        .unwrap_err();
    assert!(err.contains("EasyOS's drive image"), "{err}");
}

/// load's plan of V onto vdb, with EXTRA.
fn plan_of(v: &Value, extra: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["/run/x/l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

fn stage_text(b: &crate::load::commands::Built, st: crate::load::Stage) -> String {
    b.stage(st)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect()
}

/// EasyOS planned (docs/design/easyos.md): the MBR as it was (types, the
/// boot flag), the ext4's UUID, label and encrypt feature and the FAT's
/// volume id kept, the two partitions mounted at the backup's tree with no
/// `/` and no fstab, tempwork restored empty, a boot stage with no chroot,
/// loader install, initramfs or NVRAM entry: the check, Limine's MBR code
/// and stage 2 written back, the log beside the working directory.
#[test]
fn easyos_load_plan() {
    use crate::load::Stage;
    let (v, _) = live_run(&live_tree(false, Some("0")));
    let b = plan_of(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(crate::other::restored_marker(&v), "mnt/vda2/easyos/initrd");
    let part = stage_text(&b, Stage::Partition).to_ascii_lowercase();
    assert!(part.contains("label: dos") && part.contains("label-id: 0x122b88eb"), "{part}");
    assert!(part.contains("/dev/vdb1 : start=2048, size=32768, type=ef, bootable"), "{part}");
    assert!(part.contains("/dev/vdb2 : start=34816"), "{part}");
    let fmt = stage_text(&b, Stage::Format);
    let line = |dev: &str| {
        fmt.lines()
            .find(|l| l.starts_with("mk") && (l.ends_with(dev) || l.contains(&format!("{dev} "))))
            .unwrap_or_else(|| panic!("{dev}: {fmt}"))
            .to_string()
    };
    let fatl = line(" /dev/vdb1");
    assert!(fatl.contains("-i 7F0F41C8") && fatl.contains("EASYOS1"), "{fatl}");
    let ext = line(" /dev/vdb2");
    assert!(ext.contains(&format!("-U {WKG_UUID}")) && ext.contains("-L easyos2"), "{ext}");
    assert!(ext.contains(",encrypt") && !ext.contains("orphan_file"), "{ext}");
    let m = stage_text(&b, Stage::Mount);
    for l in [
        "mount -t ext4 -o defaults /dev/vdb2 /mnt/bko-target/mnt/vda2\n",
        "mount -t vfat -o defaults /dev/vdb1 /mnt/bko-target/run/easyos/esp\n",
    ] {
        assert!(m.contains(l), "{l}: {m}");
    }
    assert!(!m.contains("/mnt/bko-target\n"), "{m}");
    // The source's root had no lost+found: mke2fs's removed right after
    // the mount, before the restore sets the root's metadata.
    assert_eq!(eo(&v).at(&["wkg", "root_lost_found"]), Some(&Value::Bool(false)));
    let ml: Vec<&str> = m.lines().filter(|l| !l.starts_with('#')).collect();
    let mi = ml.iter().position(|l| l.starts_with("mount -t ext4") && l.ends_with("/mnt/bko-target/mnt/vda2")).unwrap();
    let mark = crate::load::easyos::lost_found_mark();
    assert!(ml[mi + 1].starts_with(&format!("sh -c 'm={mark}; [ -e \"$m\" ] || exit 0; d=/mnt/bko-target/mnt/vda2/lost+found; if [ -d")), "{m}");
    assert_eq!(ml.iter().filter(|l| l.contains("lost+found")).count(), 1, "{m}");
    // Only after this load's own format stage made the ext4: its mark, the
    // stage's last command, after the working partition's mke2fs.
    let fl: Vec<&str> = fmt.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(fl.last().copied(), Some(format!("sh -c 'mkdir -p {} && printf '\\''%s\\n'\\'' /dev/vdb2 > {mark}'", crate::load::RUN_DIR).as_str()), "{fmt}");
    assert!(fl.iter().any(|l| l.starts_with("mke2fs") || l.starts_with("mkfs.ext4")), "{fmt}");
    let r = stage_text(&b, Stage::Restore);
    assert!(r.contains("EasyOS: leave out /mnt/vda2/easyos/.session/tempwork/** too"), "{r}");
    let b = plan_of(&v, &["--repo", "/run/x/repo", "--snapshot", "latest"]);
    let r = stage_text(&b, Stage::Restore);
    assert!(r.contains("!/mnt/vda2/easyos/.session/tempwork/**"), "{r}");
    assert!(r.contains("EasyOS's .session/tempwork"), "{r}");
    assert!(!r.contains("session1"), "{r}");
    assert!(r.contains("--numeric-id") && r.contains("--target-metadata"), "{r}");
    let bt = stage_text(&b, Stage::Boot);
    let run: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for no in ["chroot", "grub-install", "limine bios-install", "efibootmgr", "dracut", "update-initramfs", "--rbind", "fstab"] {
        assert!(!run.contains(no), "{no}: {bt}");
    }
    assert!(run.contains("boot-areas /run/x/l.json vda /dev/vdb"), "{bt}");
    assert!(bt.contains("! -path /mnt/bko-target/run/easyos "), "{bt}");
    assert!(bt.contains("/mnt/bko-target/mnt/vda2/bko-holt"), "{bt}");
    // Dumped running: the running flags reset as a clean shutdown leaves
    // them, after the restore's check, before the log is copied; said in
    // the plan's notes and the step's comment (--plan-only prints both).
    let why = "# EasyOS: dumped running, so the restored working directory's running flags are reset as a clean shutdown leaves them: easyos/.fsckme.flg removed";
    assert!(bt.contains(why) && bt.contains("easyos/.XLOADED's true written false in place"), "{bt}");
    let bl: Vec<&str> = bt.lines().filter(|l| !l.starts_with('#')).collect();
    let fi = bl.iter().position(|l| l.starts_with("sh -c 'p=/mnt/bko-target/mnt/vda2; r=easyos; s=easyos/; ")).unwrap_or_else(|| panic!("{bt}"));
    let ci = bl.iter().position(|l| l.contains("the dump counted")).unwrap();
    let ai = bl.iter().position(|l| l.contains(" boot-areas ")).unwrap();
    let li = bl.iter().position(|l| l.contains("log-copy")).unwrap();
    assert!(ci < ai && ai < fi && fi < li, "after the boot areas, before the log copy: {bt}");
    assert!(b.notes.iter().any(|n| n.starts_with("EasyOS: dumped running, so the restored working directory's running flags are reset")), "{:?}", b.notes);
    // The format stage removes the times an earlier load saved, before its
    // last command, the lost+found mark.
    let [dt, xt, xn] = crate::load::easyos::flags_refs();
    let clear = format!("rm -f {dt} {xt} {xn}");
    let fmt = stage_text(&b, Stage::Format);
    let fl: Vec<&str> = fmt.lines().filter(|l| !l.starts_with('#')).collect();
    assert_eq!(fl[fl.len() - 2], clear, "{fmt}");
    // And the restore stage (with --repo), after the archiver, before the
    // atimes are listed: a restore made again is a new start for the reset.
    let br = plan_of(&v, &["--repo", "/run/x/repo", "--snapshot", "latest"]);
    let rl: Vec<String> = stage_text(&br, Stage::Restore).lines().filter(|l| !l.starts_with('#')).map(str::to_string).collect();
    let ri = rl.iter().position(|l| *l == clear).unwrap_or_else(|| panic!("{rl:?}"));
    let arch = rl.iter().position(|l| l.starts_with("rustic-bko") || l.contains(" restore ")).unwrap();
    assert!(arch < ri && rl[ri + 1].contains("atimes.before"), "{rl:?}");
    // The boot areas boot-areas would write: Limine's stage 1 and 2.
    let w = crate::load::snapcore::boot_area_writes(&v, "vda").unwrap();
    assert_eq!(w.iter().map(|x| (x.0, x.2)).collect::<Vec<_>>(), [(0, "the MBR's boot code"), (512, "the gap's core.img (sectors 1 to the first partition)")]);
    assert!(w[1].1.starts_with(b"LIMINE stage 2") && w[1].1.len() == 2047 * 512);
}

/// --new-uuids refused on EasyOS, saying what names the UUID; the FAT
/// made another size refused; a dump that refused the system refused again
/// at load.
#[test]
fn easyos_load_refusals() {
    let (v, _) = live_run(&live_tree(false, Some("0")));
    let b = plan_of(&v, &["--new-uuids"]);
    let p = b
        .problems
        .iter()
        .find(|p| p.starts_with("EasyOS with --new-uuids isn't restored"))
        .unwrap_or_else(|| panic!("{:?}", b.problems));
    assert!(p.contains("wkg_uuid="), "{p}");
    // The FAT made another size (and moved): the layout's FAT against the
    // image's, as boot.easyos has it.
    let mut w = v.clone();
    let fatp = w.at_mut(&["boot", "easyos", "partitions", "0"]).unwrap();
    let was = fatp.get("size_bytes").and_then(Value::as_u64).unwrap();
    *fatp.get_mut("size_bytes").unwrap() = Value::from(was + 1_048_576);
    *fatp.get_mut("start_bytes").unwrap() = Value::from(4096 * 512_u64);
    let b = plan_of(&w, &[]);
    let size = format!("EasyOS: the FAT (vda1) would be {was} bytes instead of the image's {}", was + 1_048_576);
    assert!(b.problems.iter().any(|p| p.starts_with(&size) && p.contains("--fit")), "{size}: {:?}", b.problems);
    assert!(
        b.problems.iter().any(|p| p.starts_with("EasyOS: the FAT (vda1) would start at byte 1048576 instead of the image's 2097152")),
        "{:?}",
        b.problems
    );
    let (v, _) = live_run(&live_tree(false, None));
    let b = plan_of(&v, &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("the dump refused this system: EasyOS: the session is in zram")),
        "{:?}",
        b.problems
    );
}

/// Boot areas that the boot stage would refuse are refused by the plan,
/// before a disk is written.  Each has its own right SHA-256: a faulty
/// dump's sums match what it recorded.
#[test]
fn easyos_faulty_boot_areas_are_refused_by_the_plan() {
    let (v, _) = live_run(&live_tree(false, Some("0")));
    let gap = crate::bytes::unbase64(s(&v, &["boot", "easyos", "boot_areas", "gap", "image_b64"])).unwrap();
    for (code, img, first, want) in [
        (440, gap.clone(), 1u64, None),
        (440, vec![0x52; 2047 * 512], 1, None),
        (441, gap.clone(), 1, Some("EasyOS: the MBR's boot code in the dump is over 440 bytes")),
        (440, vec![0x52; 2048 * 512], 1, Some("EasyOS: the gap's Limine stage 2 (1048576 bytes from sector 1) would reach the first partition at sector 2048")),
        (440, gap.clone(), 2, Some("EasyOS: the gap's Limine stage 2 in the dump doesn't start at sector 1 in whole sectors")),
        (440, gap[..700].to_vec(), 1, Some("EasyOS: the gap's Limine stage 2 in the dump doesn't start at sector 1 in whole sectors")),
    ] {
        let mut w = v.clone();
        let a = w.at_mut(&["boot", "easyos", "boot_areas"]).unwrap();
        a.put("mbr_code_b64", crate::bytes::base64(&vec![0x90; code]));
        a.put("mbr_code_sha256", crate::bytes::sha256_hex(&vec![0x90; code]));
        let g = a.get_mut("gap").unwrap();
        g.put("image_b64", crate::bytes::base64(&img));
        g.put("sha256", crate::bytes::sha256_hex(&img));
        g.put("first_sector", first);
        let p = plan_of(&w, &[]).problems;
        assert_eq!(p.iter().map(String::as_str).collect::<Vec<_>>(), want.into_iter().collect::<Vec<_>>());
        assert_eq!(crate::load::snapcore::boot_area_writes(&w, "vda").is_err(), want.is_some());
    }
}

/// An fscrypt policy anywhere on the working partition is refused, not
/// only on EasyOS's four folders: here directories whose flags can't be
/// read (taken as maybe encrypted), deep in data/ and inside the session.
/// Run as root they read: then nothing is refused.
#[test]
fn easyos_live_fscrypt_anywhere() {
    use std::os::unix::fs::PermissionsExt;
    let t = live_tree(false, Some("0"));
    t.dir("/mnt/vda2/easyos/data/photos/2026/private")
        .dir("/mnt/vda2/easyos/.session/session1/root/vault");
    let locked = [
        t.p("/mnt/vda2/easyos/data/photos/2026/private"),
        t.p("/mnt/vda2/easyos/.session/session1/root/vault"),
    ];
    for l in &locked {
        std::fs::set_permissions(l, std::fs::Permissions::from_mode(0)).unwrap();
    }
    let root = std::fs::File::open(&locked[0]).is_ok();
    let (v, r) = live_run(&t);
    for l in &locked {
        std::fs::set_permissions(l, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    if root {
        assert!(codes(&v, "refusal_codes").is_empty());
        return;
    }
    assert_eq!(codes(&v, "refusal_codes"), [code::FSCRYPT]);
    let r = r.unwrap();
    assert!(
        r.contains("easyos/.session/session1/root/vault (") && r.contains("easyos/data/photos/2026/private ("),
        "{r}"
    );
}

/// Folders whose names aren't UTF-8 (Latin-1, from an old archive) are
/// looked at like any other: nothing is refused for the name.
#[test]
#[cfg(target_os = "linux")]
fn easyos_live_names_not_utf8() {
    use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
    let t = live_tree(false, Some("0"));
    let files = t.p("/mnt/vda2/easyos/files");
    std::fs::create_dir_all(files.join(OsStr::from_bytes(b"caf\xe9/\xe9t\xe9"))).unwrap();
    let (v, r) = live_run(&t);
    assert_eq!(r, None);
    assert!(codes(&v, "refusal_codes").is_empty());
    assert!(arr(eo(&v), &["wkg", "fscrypt"]).is_empty());
}

/// wkg_dir= with a path load wouldn't make: refused before anything under
/// it is read, live (the cmdline) and offline (limine.conf).
#[test]
fn easyos_unsafe_wkg_dir() {
    let t = live_tree(false, Some("0"));
    t.file("/proc/cmdline", format!("rw wkg_uuid={WKG_UUID} wkg_dir=../../etc/\n"));
    let (v, r) = live_run(&t);
    assert!(r.unwrap().contains("wkg_dir \"../../etc\""));
    // And the overlay's upper isn't under it: said too.
    assert_eq!(codes(&v, "refusal_codes"), [code::SESSION, code::NOT_EASYOS]);
    assert!(eo(&v).get("wkg").is_none_or(Value::is_null), "{}", eo(&v).pretty());
    assert!(eo(&v).get("distro").is_none_or(Value::is_null), "{}", eo(&v).pretty());
    // Offline: limine.conf's; no mount made to look.
    let t = Tree::new("scn-easyos-unsafe");
    let conf = limine_conf(WKG_UUID).replace("wkg_dir=easyos/", "wkg_dir=../x/");
    t.file("/dev/vdb", disk_conf(false, &conf));
    let sys = Sys::new(
        t.root(),
        Box::new(FakeRunner::default().with("dumpe2fs -h /dev/vdb2", crate::rolog::samples::EXT_CLEAN)),
        true,
    );
    let err = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-12T00:00:00Z")
        .unwrap_err();
    assert!(err.contains("limine.conf's wkg_dir \"../x\""), "{err}");
    assert!(!t.p(OWN_PROBE).exists());
}

/// A load planned from an offline dump (`dump --disk` of vdb), onto vdc:
/// the working partition at the tree's /mnt/vdb2, as dump --disk named it.
#[test]
fn easyos_load_from_offline_dump() {
    use crate::load::{Parsed, Stage, commands, layout::Layout, target::Mapping};
    let t = offline_tree();
    // Shut down uncleanly: rc.sysinit's running flag still there.
    t.file(&format!("{OWN_WKG}/easyos/.fsckme.flg"), "vdb2,ext4,");
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let v = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-12T00:00:00Z")
        .unwrap();
    assert_eq!(crate::other::restored_marker(&v), "mnt/vdb2/easyos/initrd");
    assert_eq!(eo(&v).at(&["wkg", "fsckme_flg"]), Some(&Value::Bool(true)));
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&[
        "/run/x/l.json".to_string(),
        "--repo".into(),
        "/run/x/repo".into(),
        "--snapshot".into(),
        "latest".into(),
    ]) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vdb".into(), "vdc".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let part = stage_text(&b, Stage::Partition).to_ascii_lowercase();
    assert!(part.contains("/dev/vdc1 : start=2048, size=32768, type=ef, bootable"), "{part}");
    let fmt = stage_text(&b, Stage::Format);
    assert!(fmt.contains(&format!("-U {WKG_UUID}")) && fmt.contains("-i 7F0F41C8"), "{fmt}");
    let m = stage_text(&b, Stage::Mount);
    assert!(m.contains("mount -t ext4 -o defaults /dev/vdc2 /mnt/bko-target/mnt/vdb2\n"), "{m}");
    assert!(m.contains("/dev/vdc1 /mnt/bko-target/run/easyos/esp\n"), "{m}");
    let r = stage_text(&b, Stage::Restore);
    assert!(r.contains("!/mnt/vdb2/easyos/.session/tempwork/**"), "{r}");
    let bt = stage_text(&b, Stage::Boot);
    assert!(bt.contains("boot-areas /run/x/l.json vdb /dev/vdc"), "{bt}");
    assert!(bt.contains("/mnt/bko-target/mnt/vdb2/bko-holt"), "{bt}");
    for no in ["chroot ", "grub-install", "efibootmgr"] {
        assert!(!bt.lines().filter(|l| !l.starts_with('#')).any(|l| l.contains(no)), "{no}: {bt}");
    }
    // Offline: the flags restored as they are (a .fsckme.flg there is an
    // unclean shutdown's, and EasyOS should check its file system).
    assert!(!bt.contains("running flag") && !bt.contains(".XLOADED"), "{bt}");
    assert!(!fmt.contains("easyos-wkgdir-times") && !r.contains("easyos-wkgdir-times"), "{fmt}{r}");
    assert!(!b.notes.iter().any(|n| n.contains("running flags")), "{:?}", b.notes);
}

/// Another disk, which `dump --disk` was given by a link: the plan names it
/// as the layout does (disk/by-id/ata-DATA_1), and --leave-out-disk takes
/// that name and leaves it out.
#[test]
fn easyos_leaves_out_a_disk_named_by_a_link() {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    const DATA: &str = "disk/by-id/ata-DATA_1";
    let t = offline_tree();
    let mut data = vec![0u8; 8192 * 512];
    mbr_entry(&mut data, 0, 0, 0x83, 2048, 4096);
    put(&mut data, 2048, &super::ext4_with("data", "c0ffee00-0000-4000-8000-000000000001"));
    t.file(&format!("/dev/{DATA}"), &data);
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let devs = ["/dev/vdb".to_string(), format!("/dev/{DATA}")];
    let v = crate::other::offline::report(&sys, &devs, "2026-12-12T00:00:00Z").unwrap();
    let l = Layout::from_json(v).unwrap();
    let plan = |l: &Layout, o: &crate::load::Options| {
        let m = Mapping { pairs: vec![("vdb".into(), "vdc".into())], ..Mapping::default() };
        commands::build(l, o, &m).problems
    };
    let o = crate::load::Options::new("/run/x/l.json");
    let flag = format!("--leave-out-disk {DATA}");
    let p = plan(&l, &o);
    assert!(p.iter().any(|p| p.contains(&format!("give load {flag}; or"))), "{p:?}");
    let mut a = vec!["/run/x/l.json".to_string()];
    a.extend(flag.split(' ').map(str::to_string));
    let o = match crate::load::parse_args(&a) {
        Ok(Parsed::Run(o)) => o,
        x => panic!("{x:?}"),
    };
    let left = l.leave_out_disks(&o.leave_out);
    assert!(left.problems.is_empty(), "{:?}", left.problems);
    assert!(left.layout.disk(DATA).is_none() && left.layout.disk("vdb").is_some());
    let p = plan(&left.layout, &o);
    assert!(!p.iter().any(|p| p.contains(DATA)), "{p:?}");
}

/// A working partition whose root has lost+found (made by another mke2fs):
/// recorded, and load leaves mke2fs's (the restore's own then); an older
/// dump that doesn't say leaves it too.  Other systems: never.
#[test]
fn easyos_lost_found_kept_where_the_source_had_one() {
    use crate::load::Stage;
    let t = live_tree(false, Some("0"));
    t.dir("/mnt/vda2/lost+found");
    let (v, r) = live_run(&t);
    assert_eq!(r, None);
    assert_eq!(eo(&v).at(&["wkg", "root_lost_found"]), Some(&Value::Bool(true)));
    let b = plan_of(&v, &[]);
    assert!(!stage_text(&b, Stage::Mount).contains("lost+found"));
    assert!(!stage_text(&b, Stage::Format).contains("lost-found"));
    let (mut v, _) = live_run(&live_tree(false, Some("0")));
    let w = v.at_mut(&["boot", "easyos", "wkg"]).unwrap();
    if let Value::Obj(o) = w {
        o.retain(|(k, _)| k != "root_lost_found");
    } else {
        panic!("wkg");
    }
    let b = plan_of(&v, &[]);
    assert!(!stage_text(&b, Stage::Mount).contains("lost+found"));
}

/// EasyOS with a directory rpm left when it was used as a tool.
#[test]
fn easyos_with_a_stray_rpm_database() {
    super::stray_rpm_database(&live_tree(false, Some("0")), |t| live_run(t).0);
}
