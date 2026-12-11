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
/// GRUB in EFI/Puppy, the removable copy, /grub.cfg.
fn esp(uuid: &str) -> Vec<u8> {
    fat16(
        32768,
        0xe5b1_0001,
        "NO NAME",
        &[
            dir(
                "EFI",
                vec![
                    dir(
                        "Puppy",
                        vec![
                            file("bootx64.efi", "MZshim"),
                            file("grubx64.efi", "MZgrub"),
                            file("grub.cfg", "source /grub.cfg\n"),
                        ],
                    ),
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
    put(&mut img, 2048, &esp(SAVE_UUID));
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
/// nowhere, /etc/fstab empty, os-release bdrv's (ID=debian).
fn live_tree(mode: u32, more: bool) -> Tree {
    let t = Tree::new("scn-puppy");
    let img = disk(more);
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 32768, &img)
        .partition("vda", "vda2", "254:2", 2, 34816, 2048, &img)
        .file("/sys/block/vda/device/model", "");
    if more {
        t.partition("vda", "vda3", "254:3", 3, 36864, 2048, &img);
    }
    let save = format!("/initrd/mnt/dev_save/{PSUB}/dpupt64wsave");
    t.file(
        "/proc/self/mountinfo",
        format!(
            "20 1 0:20 / / rw,relatime shared:1 - overlay unionfs rw,lowerdir=/initrd/pup_ro2:/initrd/pup_z,upperdir={save}/upper,workdir={save}/work\n\
             21 20 254:2 / /initrd/mnt/dev_save rw,relatime shared:2 - ext4 /dev/vda2 rw\n\
             22 20 0:21 / /run rw,nosuid,nodev shared:3 - tmpfs tmpfs rw,mode=755\n"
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
fn live_run(t: &Tree) -> (Value, Option<String>) {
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
fn offline_tree() -> Tree {
    let t = Tree::new("scn-puppy-offline");
    t.file("/dev/vdb", disk(false));
    frugal_files(&t, OWN_PROBE);
    frugal_files(&t, OWN_SAVE);
    t
}

fn offline_runner() -> FakeRunner {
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
    // No frugal install: not Puppy, and nothing dump --disk reads.
    let t = Tree::new("scn-puppy-none");
    t.file("/dev/vdb", disk(false)).dir(OWN_PROBE);
    let sys = Sys::new(t.root(), Box::new(offline_runner()), true);
    let e = crate::other::offline::report(&sys, &["/dev/vdb".to_string()], "2026-12-11T00:00:00Z")
        .unwrap_err();
    assert!(e.contains("a Puppy Linux frugal install, nor Tiny Hat's TINYHAT"), "{e}");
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
