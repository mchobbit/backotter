// ---- Puppy Linux TrixiePup64 Wayland 2606 -----------------------------------

use super::{LINUX, arr, ext4_with, put, s, u};
use crate::fatfs::testimg::{dir, fat16, file};
use crate::json::Value;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::puppy::code;
use crate::puppy::tests::{SPECS, pupstate};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

/// The ext4 FrugalPup's install made (`pdrv=` and SAVESPEC name it).
const SAVE_UUID: &str = "0a1b2c3d-1111-4222-8333-444455556666";
const ESP_PARTUUID: &str = "c12a7328-0000-4000-8000-00000000e5b1";
const SAVE_PARTUUID: &str = "0fc63daf-0000-4000-8000-0000000000b2";
const PSUB: &str = "trixiepup64w";
const SFS: &[u8] = b"hsqs: puppy_dpupt64w_2606";
/// Where dump's own read-only mounts go offline.
const OWN_PROBE: &str = "/run/bko-holt/puppy-probe-vdb2";
const OWN_SAVE: &str = "/run/bko-holt/puppy-save";

/// FrugalPup's /grub.cfg on the ESP, as it writes it for an ext4 install.
fn grub_cfg(uuid: &str) -> String {
    format!(
        "insmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {uuid}\nmenuentry \"Start TrixiePup64 Wayland 2606\" {{\n  linux /{PSUB}/vmlinuz pmedia=atahd pdrv={uuid} psubdir=/{PSUB} pfix=fsck,fsckp,trim\n  initrd /{PSUB}/ucode.cpio /{PSUB}/initrd.gz\n}}\n"
    )
}

/// The ESP FrugalPup makes (FAT, volume id E5B1-0001, no label): shim and
/// GRUB in EFI/Puppy (without SHIM: no EFI/Puppy/bootx64.efi), the
/// removable copy, /grub.cfg.
fn esp(uuid: &str, shim: bool) -> Vec<u8> {
    let mut puppy = vec![
        file("grubx64.efi", "MZgrub"),
        file("grub.cfg", "source /grub.cfg\n"),
    ];
    if shim {
        puppy.insert(0, file("bootx64.efi", "MZshim"));
    }
    fat16(
        32768,
        0xe5b1_0001,
        "NO NAME",
        &[
            dir(
                "EFI",
                vec![
                    dir("Puppy", puppy),
                    dir("BOOT", vec![file("BOOTX64.EFI", "MZshim")]),
                ],
            ),
            file("grub.cfg", grub_cfg(uuid)),
        ],
    )
}

/// puppy-bootstrap.sh's disk, shrunk: GPT, p1 the ESP, p2 the ext4 (no
/// labels); MORE: a third partition (ext4) besides.
fn disk(more: bool) -> Vec<u8> {
    disk_with(more, true)
}

/// `disk`, the ESP with FrugalPup's shim or (SHIM false) without.
fn disk_with(more: bool, shim: bool) -> Vec<u8> {
    let mut img = vec![0u8; 40960 * 512];
    let mut parts = vec![
        (ESP, ESP_PARTUUID, 2048, 34815, 0, ""),
        (LINUX, SAVE_PARTUUID, 34816, 36863, 0, ""),
    ];
    if more {
        parts.push((LINUX, "0fc63daf-0000-4000-8000-0000000000b3", 36864, 38911, 0, ""));
    }
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "5eed0000-0000-4000-8000-00000000d15c",
            parts,
        },
    );
    put(&mut img, 2048, &esp(SAVE_UUID, shim));
    put(&mut img, 34816, &ext4_with("", SAVE_UUID));
    if more {
        put(&mut img, 36864, &ext4_with("", "0a1b2c3d-1111-4222-8333-444455557777"));
    }
    img
}

/// The frugal install's files on the ext4 mounted at BASE.
fn frugal_files(t: &Tree, base: &str) {
    let d = format!("{base}/{PSUB}");
    t.file(&format!("{d}/vmlinuz"), "MZkernel")
        .file(&format!("{d}/initrd.gz"), [0x1fu8, 0x8b])
        .file(&format!("{d}/ucode.cpio"), "070701")
        .file(&format!("{d}/puppy_dpupt64w_2606.sfs"), SFS)
        .file(&format!("{d}/zdrv_dpupt64w_2606.sfs"), "hsqs: zdrv")
        .file(&format!("{d}/AUTOSAVE"), "")
        .file(&format!("{d}/SAVESPEC"), format!("SS_ID='{SAVE_UUID}'\nSS_DIR='/{PSUB}'\n"))
        .file(&format!("{d}/dpupt64wsave/upper/etc/hostname"), "puppypc\n")
        .file(&format!("{d}/dpupt64wsave/upper/root/.bashrc"), "# x\n")
        .dir(&format!("{d}/dpupt64wsave/work"));
}

/// TrixiePup64 Wayland 2606 running from puppy-bootstrap.sh's disk (vda)
/// in PUPMODE MODE: `/` the overlay of the sfs files under the save
/// folder's upper, the ext4 at /initrd/mnt/dev_save, the ESP mounted
/// nowhere, /etc/fstab empty, os-release bdrv's (ID=debian); /run a
/// directory of the overlay (of the save layer), no tmpfs.
pub(super) fn live_tree(mode: u32, more: bool) -> Tree {
    live_tree_on(mode, more, &disk(more))
}

/// `live_tree` on the disk image IMG.
fn live_tree_on(mode: u32, more: bool, img: &[u8]) -> Tree {
    let t = Tree::new("scn-puppy");
    t.disk("vda", "254:0", img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 32768, img)
        .partition("vda", "vda2", "254:2", 2, 34816, 2048, img)
        .file("/sys/block/vda/device/model", "");
    if more {
        t.partition("vda", "vda3", "254:3", 3, 36864, 2048, img);
    }
    let save = format!("/initrd/mnt/dev_save/{PSUB}/dpupt64wsave");
    t.file(
        "/proc/self/mountinfo",
        format!(
            "20 1 0:20 / / rw,relatime shared:1 - overlay unionfs rw,lowerdir=/initrd/pup_ro2:/initrd/pup_z,upperdir={save}/upper,workdir={save}/work\n\
             21 20 254:2 / /initrd/mnt/dev_save rw,relatime shared:2 - ext4 /dev/vda2 rw\n"
        ),
    )
    .file("/sys/firmware/efi/fw_platform_size", "64\n")
    .file(
        &format!("/sys/firmware/efi/efivars/Boot0000-{}", crate::efi::GLOBAL),
        super::efi_load_option("Puppy Linux - Grub2", 1, 2048, 32768, ESP_PARTUUID, "\\EFI\\Puppy\\bootx64.efi"),
    )
    .file(
        &format!("/sys/firmware/efi/efivars/BootOrder-{}", crate::efi::GLOBAL),
        crate::efi::real::unhex("07000000 0000"),
    )
    .file("/etc/rc.d/PUPSTATE", pupstate(mode).replace("nvme0n1p2", "vda2"))
    .file("/etc/DISTRO_SPECS", SPECS)
    .file("/etc/os-release", "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nID=debian\n")
    .file("/etc/fstab", "")
    .file("/etc/hostname", "puppypc\n")
    .file("/proc/sys/kernel/osrelease", "6.12.58-dpupt64w\n")
    .file("/proc/cmdline", format!("pmedia=atahd pdrv={SAVE_UUID} psubdir=/{PSUB} pfix=fsck,fsckp,trim\n"));
    frugal_files(&t, "/initrd/mnt/dev_save");
    t
}

/// The dump as `bko-holt dump` makes it of the tree (`crate::dump_with`'s
/// steps: Puppy's os-release first, then the report), with the refusal lib
/// would make of it.
pub(super) fn live_run(t: &Tree) -> (Value, Option<String>) {
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let os = crate::puppy::live_os(&sys);
    assert_eq!(os.as_ref().and_then(|o| o.get("ID")), Some("puppy"));
    crate::osrel::check_supported(os.as_ref()).unwrap();
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-11T00:00:00Z");
    assert_eq!(
        crate::json::parse(&v.compact()).unwrap().compact(),
        v.compact()
    );
    let r = crate::puppy::refusal(&v).or_else(|| crate::report::refusal(&v));
    (v, r)
}

fn pp(v: &Value) -> &Value {
    v.at(&["boot", "puppy"]).expect("boot.puppy")
}

fn codes(v: &Value, k: &str) -> Vec<String> {
    arr(pp(v), &[k])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// TrixiePup64 in PUPMODE 12 (docs/design/puppy.md): os-release made from
/// DISTRO_SPECS (never bdrv's debian), boot.puppy from PUPSTATE, the
/// frugal directory and the ESP; backup_sources the ext4 where Puppy has
/// it and the ESP with the read-only mount a backup makes, never `/`.
#[test]
fn puppy_live_pupmode_12() {
    let (v, refused) = live_run(&live_tree(12, false));
    assert_eq!(refused, None, "{}", pp(&v).pretty());
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("puppy", "2606")
    );
    let p = pp(&v);
    assert_eq!(p.get("live"), Some(&Value::Bool(true)));
    assert_eq!((s(p, &["disk"]), u(p, &["pupmode"])), ("vda", 12));
    assert_eq!(s(p, &["psubdir"]), "/trixiepup64w");
    assert_eq!(s(p, &["distro", "file_prefix"]), "dpupt64w");
    let roles: Vec<(&str, &str, &str)> = arr(p, &["partitions"])
        .iter()
        .map(|x| (s(x, &["role"]), s(x, &["device"]), s(x, &["at"])))
        .collect();
    assert_eq!(
        roles,
        [
            ("esp", "vda1", "/run/puppy/esp"),
            ("save", "vda2", "/initrd/mnt/dev_save"),
        ]
    );
    assert_eq!(s(p, &["partitions", "1", "fs_uuid"]), SAVE_UUID);
    let sfs = arr(p, &["frugal", "sfs"]);
    assert_eq!(s(&sfs[0], &["name"]), "puppy_dpupt64w_2606.sfs");
    assert_eq!(s(&sfs[0], &["sha256"]), crate::bytes::sha256_hex(SFS));
    assert_eq!(u(&sfs[0], &["size_bytes"]), SFS.len() as u64);
    assert_eq!(s(p, &["frugal", "savespec", "ss_id"]), SAVE_UUID);
    assert_eq!(s(p, &["save", "path"]), "trixiepup64w/dpupt64wsave");
    assert_eq!(p.at(&["save", "upper"]), Some(&Value::Bool(true)));
    assert!(arr(p, &["save", "work_entries"]).is_empty());
    assert_eq!(p.at(&["esp", "shim"]), Some(&Value::Bool(true)));
    assert_eq!(
        arr(p, &["esp", "grub_cfg_uuids"]),
        &vec![Value::from(SAVE_UUID)]
    );
    assert!(codes(&v, "refusal_codes").is_empty());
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
            ("/initrd/mnt/dev_save", Some("/initrd/mnt/dev_save"), None, None),
            (
                "/run/puppy/esp",
                None,
                Some("/dev/vda1"),
                Some("ro,nodev,nosuid,noexec")
            ),
        ]
    );
    // Redacted for a bug report, it still plans.
    if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
        panic!("redaction: {e}");
    }
}

/// The shim put back on the ESP, as a dump without it said to: the next
/// dump reads the ESP through its own node, as it is now, not through the
/// whole disk's, whose cache (vda here) the mounted ext4 has kept.
#[test]
fn puppy_live_reads_the_esp_as_it_is_now() {
    let t = live_tree_on(12, false, &disk_with(false, false));
    t.file("/dev/vda1", esp(SAVE_UUID, true));
    let (v, refused) = live_run(&t);
    assert_eq!(refused, None, "{}", pp(&v).pretty());
    assert_eq!(pp(&v).at(&["esp", "shim"]), Some(&Value::Bool(true)));
}

/// PUPMODE 13 and 5 refused live, each saying why; a third partition on
/// the disk refused as a layout this module doesn't restore.
#[test]
fn puppy_live_refusals() {
    for (mode, more, want, words) in [
        (13, false, code::PUPMODE, "PUPMODE 13"),
        (5, false, code::PUPMODE, "PUPMODE 5"),
        (12, true, code::LAYOUT, "other partitions besides"),
    ] {
        let (v, refused) = live_run(&live_tree(mode, more));
        let r = refused.unwrap_or_else(|| panic!("{mode}: not refused"));
        assert!(r.contains(words), "{mode}: {r}");
        assert_eq!(codes(&v, "refusal_codes"), [want], "{mode}");
    }
}

/// The frugal install's partition not at /initrd/mnt/dev_save live:
/// refused, and not read by a mount of dump's own (a live device, and
/// /run/bko-holt would be in Puppy's save layer): a live Puppy dump makes
/// no directory and runs no mount.
#[test]
fn puppy_live_save_not_mounted_mounts_nothing() {
    let t = live_tree(12, false);
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        mi.lines()
            .filter(|l| !l.contains("/initrd/mnt/dev_save"))
            .map(|l| format!("{l}\n"))
            .collect::<String>(),
    );
    let o = crate::rolog::clean_options("ext4");
    let runner = FakeRunner::default()
        .with("dumpe2fs -h /dev/vda2", crate::rolog::samples::EXT_CLEAN)
        .with(&format!("mount -t ext4 -o {o} /dev/vda2 {OWN_SAVE}"), "")
        .with(&format!("umount {OWN_SAVE}"), "");
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let os = crate::puppy::live_os(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-11T00:00:00Z");
    assert_eq!(codes(&v, "refusal_codes"), [code::SAVE_NOT_MOUNTED], "{}", pp(&v).pretty());
    assert!(!t.p("/run/bko-holt").exists(), "a live Puppy dump made /run/bko-holt");
    assert!(pp(&v).get("frugal").is_some_and(Value::is_null));
}

/// Another system's installed root (/etc/fstab and an os-release) that
/// also holds a frugal Puppy directory isn't taken for Puppy, live.
#[test]
fn puppy_live_installed_root_refused() {
    for os_release in ["etc/os-release", "usr/lib/os-release"] {
        let t = live_tree(12, false);
        t.file("/initrd/mnt/dev_save/etc/fstab", "UUID=x / ext4 defaults 0 1\n")
            .file(&format!("/initrd/mnt/dev_save/{os_release}"), "ID=debian\n");
        let (v, refused) = live_run(&t);
        let r = refused.unwrap_or_else(|| panic!("{os_release}: not refused"));
        assert!(r.contains("installed root") && r.contains("source open"), "{r}");
        assert_eq!(codes(&v, "refusal_codes"), [code::INSTALLED_ROOT], "{os_release}");
    }
    // An fstab alone (no os-release) is no installed root.
    let t = live_tree(12, false);
    t.file("/initrd/mnt/dev_save/etc/fstab", "");
    assert_eq!(live_run(&t).1, None);
}

/// A Puppy tree without PUPSTATE is not Puppy: its os-release is read as
/// ever (no boot.puppy).
#[test]
fn puppy_needs_pupstate() {
    let t = live_tree(12, false);
    std::fs::remove_file(t.p("/etc/rc.d/PUPSTATE")).unwrap();
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    assert!(crate::puppy::live_os(&sys).is_none());
    let os = crate::osrel::read(&sys);
    let v = crate::report::build(&sys, os.as_ref(), "2026-12-11T00:00:00Z");
    assert!(v.at(&["boot", "puppy"]).is_none());
}

/// The disk attached to the rescue system as vdb (`dump --disk
/// /dev/vdb`): the ext4 mounted read-only to look for a frugal install and
/// again to read it, DISTRO_SPECS out of the puppy sfs, both roots with
/// the read-only mount a backup makes; UEFI by FrugalPup's shim.
pub(super) fn offline_tree() -> Tree {
    let t = Tree::new("scn-puppy-offline");
    t.file("/dev/vdb", disk(false));
    frugal_files(&t, OWN_PROBE);
    frugal_files(&t, OWN_SAVE);
    t
}

pub(super) fn offline_runner() -> FakeRunner {
    let o = crate::rolog::clean_options("ext4");
    FakeRunner::default()
        .with("dumpe2fs -h /dev/vdb2", crate::rolog::samples::EXT_CLEAN)
        .with(&format!("mount -t ext4 -o {o} /dev/vdb2 {OWN_PROBE}"), "")
        .with(&format!("umount {OWN_PROBE}"), "")
        .with(&format!("mount -t ext4 -o {o} /dev/vdb2 {OWN_SAVE}"), "")
        .with(&format!("umount {OWN_SAVE}"), "")
        .with(
            &format!("unsquashfs -cat {OWN_SAVE}/{PSUB}/puppy_dpupt64w_2606.sfs etc/DISTRO_SPECS"),
            SPECS,
        )
}

#[test]
fn puppy_offline() {
    let t = offline_tree();
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let v = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-11T00:00:00Z")
        .unwrap();
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("puppy", "2606")
    );
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let p = pp(&v);
    assert_eq!(p.get("live"), Some(&Value::Bool(false)));
    assert_eq!(s(p, &["psubdir"]), "/trixiepup64w");
    assert_eq!(s(p, &["distro", "source"]), "puppy_dpupt64w_2606.sfs etc/DISTRO_SPECS");
    assert_eq!(s(p, &["save", "path"]), "trixiepup64w/dpupt64wsave");
    assert!(arr(&v, &["storage", "fstab"]).is_empty());
    let bs: Vec<(&str, &str)> = arr(&v, &["storage", "backup_sources"])
        .iter()
        .map(|b| (s(b, &["path"]), s(b, &["mount", "device"])))
        .collect();
    assert_eq!(
        bs,
        [("/initrd/mnt/dev_save", "/dev/vdb2"), ("/run/puppy/esp", "/dev/vdb1")]
    );
    // The ESP is in the backup tree as files: no image of it.
    assert!(part_of(&v, "vdb1").get("esp_image").is_none());
    // No frugal install: not Puppy, and nothing dump --disk reads.
    let t = Tree::new("scn-puppy-none");
    t.file("/dev/vdb", disk(false)).dir(OWN_PROBE);
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let e = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-11T00:00:00Z")
        .unwrap_err();
    assert!(e.contains("a Puppy Linux frugal install, nor Tiny Hat's TINYHAT"), "{e}");
}

/// The partition NAME in the dump V's disks.
fn part_of<'a>(v: &'a Value, name: &str) -> &'a Value {
    arr(v, &["storage", "disks"])
        .iter()
        .flat_map(|d| arr(d, &["partitions"]))
        .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
        .unwrap_or_else(|| panic!("no {name}"))
}

/// Sculpt OS's disk, enough for `dump --disk` to take it for Sculpt: GPT
/// with GENODE* holding ext2.
fn sculpt_disk() -> Vec<u8> {
    let mut img = vec![0u8; 40960 * 512];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "5eed0000-0000-4000-8000-00000000d15d",
            parts: vec![(LINUX, "0fc63daf-0000-4000-8000-0000000000c1", 2048, 36863, 0, "GENODE*")],
        },
    );
    put(&mut img, 2048, &crate::probe::ext::sample::image(0, 2, 1, "GENODE"));
    img
}

/// `dump --disk` of two disks, one a GPT with an ESP and an ext4 that isn't
/// Puppy's: its ESP keeps its image (load writes it back), whether the
/// system is another disk's (Sculpt) or a Puppy frugal install on the
/// other disk; only the Puppy disk's ESP, in the tree as files, has none.
#[test]
fn puppy_offline_esp_image_only_dropped_for_puppy() {
    // Sculpt on vdb, a GPT with an ESP and an ext4 on vdc: not looked at
    // for Puppy, and its ESP's image kept.
    let t = Tree::new("scn-puppy-mixed-sculpt");
    t.file("/dev/vdb", sculpt_disk()).file("/dev/vdc", disk(false));
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let v = crate::other::offline::report(
        &sys,
        &["/dev/vdb".to_string(), "/dev/vdc".to_string()],
        "2026-12-11T00:00:00Z",
    )
    .unwrap();
    assert_eq!(s(&v, &["os", "id"]), "sculpt");
    assert!(!arr(part_of(&v, "vdc1"), &["esp_image"]).is_empty());
    // Puppy on vdb, a GPT with an ESP and an ext4 with no frugal install
    // on vdc: Puppy's ESP has no image, vdc's keeps its own.
    let t = offline_tree();
    t.file("/dev/vdc", disk(false));
    let o = crate::rolog::clean_options("ext4");
    let probe_c = "/run/bko-holt/puppy-probe-vdc2";
    let runner = offline_runner()
        .with("dumpe2fs -h /dev/vdc2", crate::rolog::samples::EXT_CLEAN)
        .with(&format!("mount -t ext4 -o {o} /dev/vdc2 {probe_c}"), "")
        .with(&format!("umount {probe_c}"), "");
    let sys = Sys::new(t.root(), Box::new(runner), true);
    let v = crate::other::offline::report(
        &sys,
        &["/dev/vdb".to_string(), "/dev/vdc".to_string()],
        "2026-12-11T00:00:00Z",
    )
    .unwrap();
    assert_eq!(s(&v, &["os", "id"]), "puppy");
    assert!(part_of(&v, "vdb1").get("esp_image").is_none());
    assert!(!arr(part_of(&v, "vdc1"), &["esp_image"]).is_empty());
}

/// Offline, an ext4 that is another system's installed root with a frugal
/// Puppy directory in it is refused, pointing at the installed system; an
/// ext4 that can't be read is said as part of the look for Puppy.
#[test]
fn puppy_offline_installed_root_and_unread() {
    let t = offline_tree();
    t.file(&format!("{OWN_PROBE}/etc/fstab"), "UUID=x / ext4 defaults 0 1\n")
        .file(&format!("{OWN_PROBE}/usr/lib/os-release"), "ID=debian\n");
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let e = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-11T00:00:00Z")
        .unwrap_err();
    assert!(
        e.contains("vdb2 holds a frugal Puppy directory (/trixiepup64w)") && e.contains("installed root") && e.contains("source open"),
        "{e}"
    );
    // A link on the way (etc -> elsewhere) is not followed: no root.
    let t = offline_tree();
    std::os::unix::fs::symlink("/elsewhere", t.p(&format!("{OWN_PROBE}/etc"))).unwrap();
    t.file("/elsewhere/fstab", "").file(&format!("{OWN_PROBE}/usr/lib/os-release"), "ID=debian\n");
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let v = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-11T00:00:00Z")
        .unwrap();
    assert_eq!(s(&v, &["os", "id"]), "puppy");
    // The ext4 unreadable (no dumpe2fs to tell its journal's state).
    let t = Tree::new("scn-puppy-unread");
    t.file("/dev/vdb", disk(false));
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    let e = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-11T00:00:00Z")
        .unwrap_err();
    assert!(e.starts_with("while looking for a Puppy Linux frugal install"), "{e}");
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

/// TrixiePup64 planned (docs/design/puppy.md): the GPT as it was, the
/// ext4's UUID and the FAT volume id kept, the two partitions mounted at
/// the backup's tree with no `/` and no fstab, work/ restored empty, a boot
/// stage with no chroot, grub-install or initramfs: the check, the old
/// "Puppy Linux" entries deleted and FrugalPup's made, the log.
#[test]
fn puppy_load_plan() {
    use crate::load::Stage;
    let (v, _) = live_run(&live_tree(12, false));
    let b = plan_of(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(
        crate::other::restored_marker(&v),
        "initrd/mnt/dev_save/trixiepup64w/initrd.gz"
    );
    let part = stage_text(&b, Stage::Partition).to_ascii_lowercase();
    for (n, ty, id) in [(1, ESP, ESP_PARTUUID), (2, LINUX, SAVE_PARTUUID)] {
        assert!(part.contains(&format!("/dev/vdb{n} : start=")), "{part}");
        assert!(part.contains(&format!("type={ty}, uuid={id}")), "{part}");
    }
    let fmt = stage_text(&b, Stage::Format);
    let line = |dev: &str| {
        fmt.lines()
            .find(|l| l.starts_with("mk") && (l.ends_with(dev) || l.contains(&format!("{dev} "))))
            .unwrap_or_else(|| panic!("{dev}: {fmt}"))
            .to_string()
    };
    assert!(line(" /dev/vdb1").contains("-i E5B10001"), "{fmt}");
    let ext = line(" /dev/vdb2");
    assert!(ext.contains(&format!("-U {SAVE_UUID}")) && ext.contains("-O none,"), "{ext}");
    // Made with the source's features only: no orphan_file (Puppy's
    // initrd's e2fsck refuses it).
    assert!(!ext.contains("orphan_file"), "{ext}");
    let m = stage_text(&b, Stage::Mount);
    for l in [
        "mount -t ext4 -o defaults /dev/vdb2 /mnt/bko-target/initrd/mnt/dev_save\n",
        "mount -t vfat -o defaults /dev/vdb1 /mnt/bko-target/run/puppy/esp\n",
    ] {
        assert!(m.contains(l), "{l}: {m}");
    }
    assert!(!m.contains("/mnt/bko-target\n"), "{m}");
    let r = stage_text(&b, Stage::Restore);
    assert!(
        r.contains("Puppy: leave out /initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/work/** too"),
        "{r}"
    );
    let b = plan_of(&v, &["--repo", "/run/x/repo", "--snapshot", "latest"]);
    let r = stage_text(&b, Stage::Restore);
    assert!(
        r.contains("!/initrd/mnt/dev_save/trixiepup64w/dpupt64wsave/work/**"),
        "{r}"
    );
    assert!(r.contains("Puppy's save folder has in work/"), "{r}");
    // The upper itself (its whiteouts, 0:0 character devices, and its
    // trusted.overlay.* xattrs) is restored as the archiver has it: no glob
    // names it, and the restore sets owners by number and every xattr
    // (--numeric-id, --target-metadata, as root).
    assert!(!r.contains("upper"), "{r}");
    assert!(r.contains("--numeric-id") && r.contains("--target-metadata"), "{r}");
    let bt = stage_text(&b, Stage::Boot);
    let run: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for no in ["chroot", "grub-install", "grub-mkconfig", "dracut", "update-initramfs", "--rbind"] {
        assert!(!run.contains(no), "{no}: {bt}");
    }
    let dedupe = run
        .find("efi-dedupe /dev/vdb 1 '\\EFI\\Puppy\\bootx64.efi' --label 'Puppy Linux'")
        .unwrap_or_else(|| panic!("{bt}"));
    let create = run
        .find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Puppy Linux - Grub2' --loader '\\EFI\\Puppy\\bootx64.efi'")
        .unwrap_or_else(|| panic!("{bt}"));
    assert!(dedupe < create);
    assert!(bt.contains("! -path /mnt/bko-target/run/puppy "), "{bt}");
    assert!(bt.contains("/mnt/bko-target/initrd/mnt/dev_save/bko-holt"), "{bt}");
    // --no-nvram: no entry, said.
    let b = plan_of(&v, &["--no-nvram"]);
    assert!(!stage_text(&b, Stage::Boot).contains("efibootmgr"));
    assert!(b.notes.iter().any(|n| n.contains("no NVRAM entry is made")));
}

/// --new-uuids refused on Puppy, saying what names the UUID; a dump that
/// refused the system refused again at load.
#[test]
fn puppy_load_refusals() {
    let (v, _) = live_run(&live_tree(12, false));
    let b = plan_of(&v, &["--new-uuids"]);
    let p = b
        .problems
        .iter()
        .find(|p| p.starts_with("Puppy with --new-uuids isn't restored"))
        .unwrap_or_else(|| panic!("{:?}", b.problems));
    for w in ["pdrv=", "search --fs-uuid", "SAVESPEC"] {
        assert!(p.contains(w), "{w}: {p}");
    }
    let (v, _) = live_run(&live_tree(13, false));
    let b = plan_of(&v, &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("the dump refused this system: Puppy: PUPMODE 13")),
        "{:?}",
        b.problems
    );
}

/// No EFI/Puppy/bootx64.efi on the ESP (FrugalPup's shim, which the NVRAM
/// entry boots; the removable copy still there): refused at dump, live and
/// offline (`no_shim`, the user's decision 2026-12-12), and at load, also
/// for a dump that didn't refuse it (an older bko-holt's, which warned).
#[test]
fn puppy_no_shim_refused() {
    use crate::load::Stage;
    let (v, refused) = live_run(&live_tree_on(12, false, &disk_with(false, false)));
    let r = refused.unwrap_or_else(|| panic!("not refused: {}", pp(&v).pretty()));
    assert!(r.contains("has no EFI/Puppy/bootx64.efi") && r.contains("Puppy Linux - Grub2"), "{r}");
    assert_eq!(codes(&v, "refusal_codes"), [code::NO_SHIM]);
    assert!(codes(&v, "warning_codes").is_empty(), "{:?}", codes(&v, "warning_codes"));
    assert_eq!(pp(&v).at(&["esp", "shim"]), Some(&Value::Bool(false)));
    let b = plan_of(&v, &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("the dump refused this system: Puppy: the ESP vda1 has no EFI/Puppy/bootx64.efi")),
        "{:?}",
        b.problems
    );
    // Offline (dump --disk).
    let t = offline_tree();
    t.file("/dev/vdb", disk_with(false, false));
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let e = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-11T00:00:00Z")
        .unwrap_err();
    assert!(e.contains("the ESP vdb1 has no EFI/Puppy/bootx64.efi"), "{e}");
    // A dump with no refusal but esp.shim false: load refuses it too, and
    // makes no NVRAM entry, even with --no-nvram.
    let (mut v, _) = live_run(&live_tree(12, false));
    *v.at_mut(&["boot", "puppy", "esp", "shim"]).unwrap() = Value::Bool(false);
    for extra in [&[][..], &["--no-nvram"][..]] {
        let b = plan_of(&v, extra);
        assert!(
            b.problems
                .iter()
                .any(|p| p.starts_with("Puppy: the dump says the source's ESP had no EFI/Puppy/bootx64.efi")),
            "{extra:?}: {:?}",
            b.problems
        );
        assert!(!stage_text(&b, Stage::Boot).contains("efibootmgr"), "{extra:?}");
    }
}

/// niche-2 (audit 2026-12-14): a Puppy booted by legacy BIOS through code in
/// the MBR (no /sys/firmware/efi): load must write boot code BIOS can start,
/// or the dump or load must refuse; not succeed with neither that nor an
/// NVRAM entry.
#[test]
#[ignore = "niche-2: a BIOS-booted Puppy gets no boot code"]
fn audit_niche2_bios_booted_puppy_is_refused_or_keeps_its_boot_code() {
    use crate::load::Stage;
    // Stand-in for syslinux's gptmbr.bin in the protective MBR's code area.
    let mut img = disk(false);
    img[..440].fill(0x90);
    img[..3].copy_from_slice(&[0x33, 0xc0, 0xfa]);
    let t = live_tree_on(12, false, &img);
    std::fs::remove_dir_all(t.p("/sys/firmware")).unwrap();
    let (v, refused) = live_run(&t);
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    let b = plan_of(&v, &[]);
    let run: String = [Stage::Partition, Stage::Format, Stage::Restore, Stage::Boot]
        .iter()
        .map(|st| stage_text(&b, *st))
        .collect::<String>()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    let writes_boot_code = [
        "boot-areas",
        "grub-install",
        "extlinux",
        "syslinux",
        "gptmbr",
    ]
    .iter()
    .any(|w| run.contains(w));
    assert!(
        refused.is_some() || !b.problems.is_empty() || writes_boot_code,
        "BIOS-booted source: no refusal, no plan problem, no boot code written, efibootmgr {}; notes: {:#?}",
        if run.contains("efibootmgr --quiet --create") {
            "entry made"
        } else {
            "entry not made"
        },
        b.notes
    );
}

/// niche-2, B5 (option 3): a Puppy booted by legacy BIOS is warned of at
/// dump and in the plan (a WARNING note with the NVRAM entry to make by
/// hand); the UEFI one is warned of by neither.  The boot stage is the
/// same: no boot code written, no NVRAM entry made.
#[test]
fn b5_bios_booted_puppy_is_warned_of() {
    use crate::load::Stage;
    let mut img = disk(false);
    img[..440].fill(0x90);
    img[..3].copy_from_slice(&[0x33, 0xc0, 0xfa]);
    let t = live_tree_on(12, false, &img);
    std::fs::remove_dir_all(t.p("/sys/firmware")).unwrap();
    let (v, refused) = live_run(&t);
    assert_eq!(refused, None);
    let w: Vec<&str> = arr(&v, &["warnings"]).iter().filter_map(Value::as_str).collect();
    assert!(
        w.iter().any(|x| x.starts_with("Puppy booted by BIOS: bko-holt load restores Puppy's UEFI boot only")),
        "{w:#?}"
    );
    let b = plan_of(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let warned: Vec<&String> = b.notes.iter().filter(|n| n.contains("booted by BIOS")).collect();
    assert_eq!(warned.len(), 1, "{:#?}", b.notes);
    assert!(
        warned[0].starts_with("WARNING: Puppy: the dump says the source booted by BIOS (the dump found unrecognised boot code in vda's MBR), but bko-holt load restores only Puppy's UEFI boot")
            && warned[0].contains("`efibootmgr --create --disk /dev/vdb --part 1 --label \"Puppy Linux - Grub2\" --loader '\\EFI\\Puppy\\bootx64.efi'`"),
        "{}",
        warned[0]
    );
    let bt = stage_text(&b, Stage::Boot);
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    // The UEFI one: no such warning at dump or in the plan.
    let (v, _) = live_run(&live_tree(12, false));
    assert!(!arr(&v, &["warnings"]).iter().any(|x| x.as_str().is_some_and(|x| x.contains("booted by BIOS"))));
    let b = plan_of(&v, &[]);
    assert!(!b.notes.iter().any(|n| n.contains("booted by BIOS")), "{:#?}", b.notes);
}

/// Puppy with a directory rpm left when it was used as a tool.
#[test]
fn puppy_with_a_stray_rpm_database() {
    super::stray_rpm_database(&live_tree(12, false), |t| live_run(t).0);
}
