//! Tests of commands/grub.rs: which grub-install, with which options and on
//! which disks, for each system; and the fallback loader of an ESP.

use super::{
    Dump, NO_ENTRIES, at_mut, boot_text, builder, built, built_from, built_on, changed, corpus,
    corpus_json, disk_mut, esp_files, esp_of, every_command, every_step, fakes, has_bash,
    id_written, json, mapping, notes_of, one_entry, options, out_of, renamed_all, run_script,
    run_steps, set, set_os, started_from, stopped_anywhere_and_run_again, swapped, text, told,
    uefi_sample, with_esp_files,
};
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::scripts::{DRACUT_EACH_KERNEL, GRUB_BIOS_NILFS2, GRUB_KEEP_FALLBACK};
use crate::load::layout::{Layout, sample};
use crate::load::{RUN_DIR, Stage, shell_quote};
use crate::testutil::{TempDir, Tree, executable};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

// Steps of a boot stage, as `boot_text` has them.

const UPDATE_GRUB: &str = "\nchroot /mnt/bko-target env LANG=C update-grub\n";
const GRUB2_MKCONFIG: &str =
    "chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n";
const OS_PROBER_OFF: &str =
    "mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober";
const BIOS_GRUB_ON_VDB: &str = "chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n";

/// The grub-install of an x86 UEFI system into EFI/ID.
fn efi_install(id: &str) -> String {
    format!(
        "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={id} --no-nvram"
    )
}

/// The step that makes the boot entry LABEL again, for LOADER on vdb1.
fn entry_made(label: &str, loader: &str) -> String {
    format!(
        "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label {label} --loader '{loader}'\n"
    )
}

/// The first step of B's boot stage that runs grub-install.
fn grub_install_of(b: &Built) -> &Cmd {
    let mut boot = b.stage(Stage::Boot).iter();
    boot.find(|c| c.argv.iter().any(|a| a == "grub-install"))
        .expect("no grub-install")
}

// GRUB for BIOS: on which disks.

/// The disks that a build's boot stage runs BIOS grub-install on.
fn bios_grub_targets(b: &Built) -> Vec<String> {
    let installs = b.stage(Stage::Boot).iter().filter(|c| {
        let has = |word: &str| c.argv.iter().any(|a| a == word);
        has("grub-install") && has("--target=i386-pc")
    });
    installs.map(|c| c.argv.last().unwrap().clone()).collect()
}

/// Mint leaves grub-pc/install_devices empty: the disk whose MBR holds GRUB's
/// boot code is the one.
#[test]
fn bios_grub_device_from_the_mbr() {
    let v = changed(
        &sample::bios_mbr(),
        &[("boot.grub.debconf", r#"{"grub-pc/install_devices": ""}"#)],
    );
    let b = built_from(&v, &[]);
    assert_empty!(b.problems);
    assert_has!(boot_text(&b), BIOS_GRUB_ON_VDB);
}

/// ubuntu26-zfsmirror's debconf answer: both disks, whose MBRs hold GRUB; and
/// /boot is md0, a mirror over both.
const BOTH_DISKS: &str = r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#;

/// Its dump with the answer ANSWER.
fn zfsmirror(answer: &str) -> Value {
    let answer = format!(r#""grub-pc/install_devices": "{answer}""#);
    let dump = corpus_json("ubuntu26-zfsmirror");
    json(&swapped(&dump, BOTH_DISKS, &answer))
}

/// The disks that get GRUB when vda goes to sdq and vdb to sdr.
fn bios_grub_of_mirror(v: &Value) -> Vec<String> {
    let b = built_on(v, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
    bios_grub_targets(&b)
}

#[test]
fn bios_grub_on_both_disks_of_a_whole_zfsmirror() {
    let v = zfsmirror("/dev/vda, /dev/vdb");
    assert_eq!(bios_grub_of_mirror(&v), ["/dev/sdq", "/dev/sdr"]);
}

/// A debconf answer that names every disk of the layout is the list: a
/// disk whose MBR held GRUB but that debconf leaves out stays as it was.
#[test]
fn bios_grub_debconf_whole_answer_is_the_list() {
    assert_eq!(bios_grub_of_mirror(&zfsmirror("/dev/vdb")), ["/dev/sdr"]);
}

/// stick-stacks Q41 drop1: the stick dumped ubuntu26-zfsmirror with disk 1
/// missing; its disk 0, the guest's vda, is nvme0n1 on the stick's QEMU,
/// and the heal adds a copy of it named after the missing ZFS leaf's
/// /dev/vdb3, with no links or serial.  debconf's "/dev/vda, /dev/vdb"
/// then names only the added disk: GRUB went on it alone, and the disk
/// that was in the backup got zeros for boot code.  /dev/vda names nothing
/// of the layout, so the answer is stale, and every disk whose MBR held
/// GRUB 2 gets it, as a whole restore of the guest's own dump does.
#[test]
fn bios_grub_on_the_backup_disk_and_the_one_the_heal_added() {
    // autorewritten
    let dump = swapped(&corpus_json("ubuntu26-zfsmirror"), BOTH_DISKS, "@ANSWER@");
    let renamed = renamed_all(
        &dump,
        &[
            ("vda1", "nvme0n1p1"),
            ("vda2", "nvme0n1p2"),
            ("vda3", "nvme0n1p3"),
            ("vda", "nvme0n1"),
            ("@ANSWER@", BOTH_DISKS),
        ],
    );
    let mut v = json(&renamed);
    let added = disk_mut(&mut v, "vdb");
    let boot_code = added.at(&["boot_code", "kind"]).and_then(Value::as_str);
    assert_eq!(
        boot_code,
        Some("grub2"),
        "the heal's copy keeps the template's boot_code"
    );
    added.put("links", Value::Arr(vec![]));
    added.put("serial", Value::Null);

    let b = built_on(&v, &[("nvme0n1", "nvme0n1"), ("vdb", "nvme1n1")], &[]);
    let mut disks = bios_grub_targets(&b);
    disks.sort();
    assert_eq!(disks, ["/dev/nvme0n1", "/dev/nvme1n1"]);
    assert_lacks!(boot_text(&b), "grub-install --target=i386-pc /dev/vda");
}

/// A stale debconf answer (it names /dev/vdz, gone) adds the disks that GRUB
/// reads /boot from and whose MBR held GRUB 2 with its core.  Not one outside
/// that set, which debconf left out, nor one with GRUB's boot.img without its
/// core (leftover bytes; both the zfsmirror review's).
#[test]
fn bios_grub_with_a_stale_answer_adds_the_boot_set() {
    // autorewritten
    let stale = || zfsmirror("/dev/vdb, /dev/vdz");
    assert_eq!(bios_grub_of_mirror(&stale()), ["/dev/sdr", "/dev/sdq"]);

    let mut outside = stale();
    let arrays = at_mut(&mut outside, "storage.md_arrays").as_array_mut();
    let mut arrays = arrays.unwrap().iter_mut();
    let md0 = arrays.find(|m| m.get_str("name") == Some("md0")).unwrap();
    md0.put("slaves", vec!["vdb1"]);
    let members = at_mut(md0, "md.members").as_array_mut().unwrap();
    members.retain(|m| m.get_str("device") == Some("vdb1"));
    assert_eq!(bios_grub_of_mirror(&outside), ["/dev/sdr"]);

    let mut no_core = stale();
    let vda = disk_mut(&mut no_core, "vda");
    set(vda, "boot_code.grub_core_present", false);
    assert_eq!(bios_grub_of_mirror(&no_core), ["/dev/sdr"]);
}

/// cmds2-6: debconf names only disk 1, and grub-install was run on disk 2 of
/// the md RAID1 by hand.  The partition stage blanks disk 2's MBR: it must
/// get boot code again, or a note must say that it gets none.
#[test]
fn a_mirror_disk_that_held_grub_but_debconf_omits_is_not_left_blank_unsaid() {
    // autorewritten
    let mut v = zfsmirror("/dev/vda");
    let vdb = disk_mut(&mut v, "vdb");
    let core = vdb.at(&["boot_code", "grub_core_present"]);
    assert_eq!(core, Some(&Value::Bool(true)));
    let b = built_on(&v, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
    assert_empty!(b.problems);
    let targets = bios_grub_targets(&b);
    let said = b.notes.iter().any(|n| {
        (n.contains("vdb") || n.contains("/dev/sdr"))
            && (n.contains("GRUB") || n.contains("boot code"))
    });
    assert!(
        said || targets.iter().any(|d| d == "/dev/sdr"),
        "disk 2 gets no BIOS boot code and no note says so: grub-install on {targets:?}\nnotes: {:?}",
        b.notes
    );
}

// GRUB for BIOS on a disk whose last partition is NILFS2, to the disk's end:
// GRUB would take that one's secondary superblock, in the last whole 4 KiB of
// the disk, for a filesystem on the whole disk, so `GRUB_BIOS_NILFS2` clears
// its magic while grub-install runs (t2h-20261119T1959-f82c).

/// zorin18's / is one.  A layout without NILFS2 runs grub-install plain.
#[test]
fn bios_grub_install_with_nilfs2_at_the_disk_end() {
    // autorewritten
    let b = built_from(&corpus_json("zorin18"), &[]);
    let install = grub_install_of(&b);
    assert_eq!(install.argv[..3], ["sh", "-c", GRUB_BIOS_NILFS2]);
    assert_eq!(
        install.argv[3..].join(" "),
        "sh /dev/vdb chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb"
    );
    let boot = boot_text(&b);
    let installs = boot.matches(" grub-install --target=").count();
    assert_eq!(installs, 1, "{boot}");
    assert_has!(
        boot,
        "# /dev/vdb: GRUB would take a NILFS2 partition's secondary superblock"
    );
    assert_lacks!(boot_text(&built(&[])), "GRUB would take a NILFS2");
}

/// A file for the disk, on which `GRUB_BIOS_NILFS2` runs a command, with a
/// blockdev that knows files and logs what it flushes.
struct Nilfs2Disk {
    tree: Tree,
    disk: PathBuf,
    log: PathBuf,
}

/// 64 KiB and 1 KiB more: the superblock is in the last whole 4 KiB, its
/// magic two bytes at `NILFS2_MAGIC`.
const NILFS2_DISK: usize = 65 * 1024;
const NILFS2_SUPERBLOCK: usize = 15 * 4096;
const NILFS2_MAGIC: usize = NILFS2_SUPERBLOCK + 6;

impl Nilfs2Disk {
    fn new(tag: &str) -> Self {
        let tree = Tree::new(tag);
        let (disk, log) = (tree.p("/d/disk"), tree.p("/d/log"));
        let it = Self { tree, disk, log };
        it.program(
            "blockdev",
            "case $1 in --flushbufs) echo \"flush $2\" >> \"${2%/*}/log\" ;; --getsize64) wc -c < \"$2\" | tr -d ' ' ;; *) exit 1 ;; esac",
        );
        it
    }

    fn program(&self, name: &str, body: &str) {
        let path = format!("/bin/{name}");
        self.tree.file(&path, format!("#!/bin/sh\n{body}\n"));
        executable(self.tree.p(&path));
    }

    /// The disk's bytes, with MAGIC in its superblock's place.
    fn image(magic: [u8; 2]) -> Vec<u8> {
        let mut image = vec![0; NILFS2_DISK];
        image[NILFS2_DISK - 1] = 0xaa;
        image[NILFS2_SUPERBLOCK] = 2;
        image[NILFS2_MAGIC..NILFS2_MAGIC + 2].copy_from_slice(&magic);
        image[NILFS2_MAGIC + 2..NILFS2_MAGIC + 10].copy_from_slice(b"rest of ");
        image
    }

    /// Puts IMAGE on the disk and runs the sh script GRUB with ARGS under
    /// `GRUB_BIOS_NILFS2`; the disk must end as it was.  What it printed and
    /// what is in the log.
    #[track_caller]
    fn run(&self, image: &[u8], grub: &str, args: &[i32]) -> (Output, String) {
        // autorewritten
        self.tree.file("/d/disk", image);
        let _ = std::fs::remove_file(&self.log);
        let path = std::env::var("PATH").unwrap_or_default();
        let output = Command::new("sh")
            .args(["-c", GRUB_BIOS_NILFS2, "sh"])
            .arg(&self.disk)
            .args(["sh", "-c", grub, "grub"])
            .args(args.iter().map(i32::to_string))
            .env("PATH", format!("{}:{path}", self.tree.p("/bin").display()))
            .output()
            .unwrap();
        let disk = std::fs::read(&self.disk).unwrap();
        assert!(disk == image, "{args:?}: the disk changed: {output:?}");
        (output, std::fs::read_to_string(&self.log).unwrap())
    }
}

const MAGIC: [u8; 2] = [0x34, 0x34];

/// The command sees the magic cleared (the cache flushed before each read and
/// each write of it), and its exit status is the script's.  Without the magic,
/// the disk isn't written.
#[test]
fn grub_bios_nilfs2_hides_the_superblock_while_grub_runs() {
    // autorewritten
    let t = Nilfs2Disk::new("grub-nilfs2");
    // What GRUB sees of the magic goes to the log; then exit $1.
    let grub = format!(
        "dd if={} bs=1 skip={NILFS2_MAGIC} count=2 status=none | od -An -tx1 | tr -d ' \\n' >> {log}; echo >> {log}; exit \"$1\"",
        t.disk.display(),
        log = t.log.display()
    );
    let flush = format!("flush {}\n", t.disk.display());
    let hidden = format!("{flush}{flush}0000\n{flush}{flush}");
    let as_it_is = format!("{flush}1234\n");
    for (magic, status, want) in [
        (MAGIC, 0, &hidden),
        (MAGIC, 1, &hidden),
        ([0x12, 0x34], 0, &as_it_is),
        ([0x12, 0x34], 3, &as_it_is),
    ] {
        let (output, log) = t.run(&Nilfs2Disk::image(magic), &grub, &[status]);
        let case = format!("{magic:x?} {status}: {output:?}");
        assert_eq!(output.status.code(), Some(status), "{case}");
        assert_eq!(&log, want, "{case}");
        let said = out_of(&output).contains("NILFS2 superblock");
        assert_eq!(said, magic == MAGIC, "{case}");
    }
}

/// When the mounted NILFS2 writes its secondary superblock back while the
/// command runs (a superblock commit that flips onto it: its in-memory copy
/// has the magic; holt:zorin18 on clementi, t2h-20261209T0427-7ba7): a failed
/// command runs again, the magic cleared again after a sync, three runs at
/// most; a command that succeeded isn't run again; a failure with the magic
/// still cleared isn't retried.  The cache is flushed before each write of the
/// magic too, not only before each read: the `sync` after the last read
/// commits a superblock through the partition, which dd's read-modify-write
/// through the whole disk's stale cache would undo.
#[test]
fn grub_bios_nilfs2_clears_again_when_nilfs2_writes_it_back() {
    // autorewritten
    let t = Nilfs2Disk::new("grub-nilfs2-back");
    let log = t.log.display();
    t.program("sync", &format!("echo sync >> {log}"));
    // GRUB logs the magic that it sees.  While the count in d/left is over 0,
    // NILFS2 writes the magic back during the run, which then exits $1; else
    // it exits $2.
    let (disk, left) = (t.disk.display(), t.tree.p("/d/left"));
    let left = left.display();
    let grub = format!(
        "m=$(dd if={disk} bs=1 skip={NILFS2_MAGIC} count=2 status=none | od -An -tx1 | tr -d ' \\n'); echo \"grub $m\" >> {log}; n=$(cat {left}); \
         if [ \"$n\" -gt 0 ]; then echo $((n - 1)) > {left}; printf 44 | dd of={disk} bs=1 seek={NILFS2_MAGIC} count=2 conv=notrunc status=none; exit \"$1\"; fi; exit \"$2\""
    );
    let flush = format!("flush {disk}\n");
    // How often it is written back; the exits; the script's, and its runs.
    for (written_back, exits, status, runs) in [
        (1, [1, 0], 0, 2),
        (9, [1, 0], 1, 3),
        (1, [0, 0], 0, 1),
        (0, [1, 1], 1, 1),
    ] {
        t.tree.file("/d/left", format!("{written_back}\n"));
        let (output, log) = t.run(&Nilfs2Disk::image(MAGIC), &grub, &exits);
        let case = format!("{written_back} {exits:?}: {output:?}");
        assert_eq!(output.status.code(), Some(status), "{case}");
        // The last run's magic still cleared: it is put back.
        let put_back = if written_back < runs { &*flush } else { "" };
        let each = format!("sync\n{flush}grub 0000\n{flush}").repeat(runs);
        assert_eq!(log, format!("{flush}{each}{put_back}"), "{case}");
        let again = out_of(&output).contains("its magic cleared again");
        assert_eq!(again, runs > 1, "{case}");
    }
}

// Each system's tools and directory.

/// The sample with GRUB on UEFI (LOADER's other fields), as OS at VERSION,
/// with FILES on its ESP and the firmware's variables EFI.
fn uefi_grub((os, version): (&str, &str), loader: &str, files: &[&str], efi: &str) -> Value {
    let mut v = uefi_sample(files, efi);
    set_os(&mut v, os, version);
    let loader = format!(r#"{{"name": "grub", "firmware": "uefi", {loader}}}"#);
    set(&mut v, "boot.loader", json(&loader));
    v
}

#[test]
fn update_grub_runs_in_the_sources_language() {
    let v = changed(
        &sample::bios_mbr(),
        &[("boot.grub.grub_cfg", r#"{"lang": "en_US"}"#)],
    );
    assert_has!(
        boot_text(&built_from(&v, &[])),
        "chroot /mnt/bko-target env LANG=en_US.UTF-8 update-grub\n"
    );
}

/// KDE neon, and elementary OS (docs/design/elementary.md, decision 5): by
/// their IDs, not grub-mkconfig.
#[test]
fn ubuntus_derivatives_have_its_update_grub() {
    for (os, version) in [("neon", "24.04"), ("elementary", "8")] {
        let mut v = json(&sample::bios_mbr());
        set_os(&mut v, os, version);
        let boot = boot_text(&built_from(&v, &[]));
        assert_has!(boot, UPDATE_GRUB, "{os}");
        assert_lacks!(boot, "grub-mkconfig", "{os}");
    }
}

#[test]
fn kde_neons_grub_through_shim_is_in_efi_neon() {
    let entry = one_entry("neon", r"\EFI\neon\shimx64.efi");
    let mut v = uefi_grub(("neon", "24.04"), r#""via_shim": false"#, &[], &entry);
    set(&mut v, "boot.esps", Value::Arr(vec![]));
    let b = built_from(&v, &[]);
    assert_eq!(id_written(&b), "neon");
    assert_has!(boot_text(&b), "update-grub\n");
    assert_lacks!(boot_text(&b), "grub-mkconfig");
}

/// openSUSE Leap 16 (docs/design/leap16.md, L2) and `AlmaLinux` 10
/// (docs/design/alma.md), with GRUB 2 through shim.
const LEAP: (&str, &str) = ("opensuse-leap", "16.1");
const LEAPS_SHIM: &str = r"\EFI\opensuse\shim.efi";
const ALMA: (&str, &str) = ("almalinux", "10.3");
const ALMAS_SHIM: &str = r"\EFI\almalinux\shimx64.efi";

/// The sample as an RPM system with GRUB 2 through shim, started by the entry
/// LABEL for LOADER.
fn grub2_through_shim(os: (&str, &str), label: &str, loader: &str) -> Value {
    // autorewritten
    let entry = one_entry(label, loader);
    let mut v = uefi_grub(os, r#""via_shim": true"#, &[], &entry);
    // This bko-holt's dump: its package list is the source's own
    // (`foreign_package_list`).
    set(&mut v, "boot.package_db", "rpm");
    set(&mut v, "boot.esps", Value::Arr(vec![]));
    set(&mut v, "boot.grub", json(r#"{"dir": "/boot/grub2"}"#));
    let dracut = json(r#"{"generator": "dracut"}"#);
    set(&mut v, "boot.initramfs", dracut);
    v
}

/// As Fedora's, Rocky's and Tumbleweed's: no grub2-install or shim-install
/// over the signed files that the ESP brings back; dracut, grub2-mkconfig, and
/// the source's boot entry made again.
#[test]
fn grub2_through_shim_is_not_installed_again() {
    // autorewritten
    for (os, label, loader) in [
        (LEAP, "opensuse-secureboot", LEAPS_SHIM),
        (ALMA, "AlmaLinux", ALMAS_SHIM),
    ] {
        let b = built_from(&grub2_through_shim(os, label, loader), &[]);
        assert_empty!(b.problems, "{os:?}");
        let boot = boot_text(&b);
        for other in [
            "grub2-install",
            "grub-install",
            "shim-install",
            "update-grub",
            "grub-mkconfig",
        ] {
            assert_lacks!(boot, other, "{os:?}");
        }
        let entry = entry_made(label, loader);
        assert_order!(boot, ["dracut --force", GRUB2_MKCONFIG, &entry], "{os:?}");
        assert_has!(boot, OS_PROBER_OFF, "{os:?}");
        assert_starts!(
            b.notes,
            "UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE)",
            "{os:?}"
        );
    }
}

/// The loader's directory is the entry's, EFI/opensuse.
#[test]
fn leap16s_grub_tools_are_grub2s() {
    let l = grub2_through_shim(LEAP, "opensuse-secureboot", LEAPS_SHIM).layout();
    let (opts, onto) = (options(&[]), mapping(&[("vda", "vdb")]));
    let b = builder(&l, &opts, &onto);
    assert_eq!(b.bootloader_id(), "opensuse");
    assert_eq!(b.grub_tool("install"), "grub2-install");
    assert_eq!(b.grub_tool("mkconfig"), "grub2-mkconfig");
}

/// Load takes `AlmaLinux` by its osrel row, and only by its ID.
#[test]
fn almalinux_by_another_id_is_refused() {
    let v = grub2_through_shim(("alma", "10.3"), "AlmaLinux", ALMAS_SHIM);
    let refusal = Layout::from_json(v).expect_err("refused");
    assert_has!(refusal, "the source system is alma 10.3");
    assert_has!(refusal, "AlmaLinux 10,");
}

/// Leap 16 and `AlmaLinux` 10 on BIOS have no guest: a guest of their family's,
/// named so, has the boot stage of its own.
#[test]
fn leap16_and_almalinux10_on_bios_are_as_their_family() {
    // autorewritten
    for (guest, (os, version)) in [("tumbleweed", LEAP), ("rocky10-lvm", ALMA)] {
        let theirs = corpus(guest);
        let mut v = theirs.clone();
        set_os(&mut v, os, version);
        let b = built_from(&v, &[]);
        assert_empty!(b.problems, "{os}");
        let boot = boot_text(&b);
        assert_eq!(boot, boot_text(&built_from(&theirs, &[])), "{os}");
        for want in [
            "grub2-install --target=i386-pc /dev/vdb\n",
            "grub2-mkconfig -o /boot/grub2/grub.cfg\n",
            "dracut --force",
        ] {
            assert_has!(boot, want, "{os}");
        }
        assert_lacks!(boot, "grub-install", "{os}");
        assert_lacks!(boot, "update-grub", "{os}");
    }
}

// Kali (docs/design/kali.md): Debian's arms as they are, named EFI/kali.

const KALIS_GRUB: &str = r#""via_shim": false, "package": "grub-efi-amd64""#;
const KALIS_LOADER: &str = r"\EFI\kali\grubx64.efi";

/// Kali on UEFI, its ESP with the removable copy too (force-efi-extra-removable).
fn kali_uefi(loader: &str, efi: &str) -> Value {
    let files = [
        "EFI/BOOT/BOOTX64.EFI",
        "EFI/BOOT/grubx64.efi",
        "EFI/kali/grubx64.efi",
        "EFI/kali/grub.cfg",
    ];
    uefi_grub(("kali", "2026.3"), loader, &files, efi)
}

const UPDATE_INITRAMFS: &str = "chroot /mnt/bko-target update-initramfs -u -k all\n";

/// The vm-run guest: booted at the fallback path from blank variables, so no
/// entry at all; the ESP's EFI/kali names it.  The removable copy comes back
/// with the ESP; grub-install writes it again only with --removable.
#[test]
fn kali_with_no_boot_entry() {
    // autorewritten
    let b = built_from(&kali_uefi(KALIS_GRUB, NO_ENTRIES), &[]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    let install = efi_install("kali") + "\n";
    assert_order!(
        boot,
        [UPDATE_INITRAMFS, &install, OS_PROBER_OFF, UPDATE_GRUB]
    );
    assert_eq!(boot.matches("grub-install").count(), 1, "{boot}");
    for other in [
        "grub-mkconfig",
        "--removable",
        "efibootmgr",
        "--target=i386-pc",
    ] {
        assert_lacks!(boot, other);
    }
}

/// A real PC's install: the firmware's entry for EFI/kali is made again after
/// update-grub.
#[test]
fn kali_with_its_boot_entry() {
    // autorewritten
    let v = kali_uefi(KALIS_GRUB, &one_entry("kali", KALIS_LOADER));
    let install = efi_install("kali") + "\n";
    let entry = entry_made("kali", KALIS_LOADER);
    let boot = boot_text(&built_from(&v, &[]));
    assert_order!(boot, [&*install, UPDATE_GRUB, &entry]);

    let boot = boot_text(&built_from(&v, &["--removable"]));
    assert_has!(
        boot,
        format!(
            "*--force-extra-removable*) {} --force-extra-removable ;; ",
            efi_install("kali")
        )
    );

    let boot = boot_text(&built_from(&v, &["--no-nvram"]));
    assert_has!(boot, install);
    assert_lacks!(boot, "efibootmgr");
}

/// Kali has no shim-signed; one that had it: Debian's arm still.
#[test]
fn kali_through_shim() {
    // autorewritten
    let loader =
        r#""via_shim": true, "package": "grub-efi-amd64-signed", "shim_package": "shim-signed""#;
    let shim = r"\EFI\kali\shimx64.efi";
    let b = built_from(&kali_uefi(loader, &one_entry("kali", shim)), &[]);
    assert_empty!(b.problems);
    assert_eq!(id_written(&b), "kali");
    let boot = boot_text(&b);
    let (install, entry) = (efi_install("kali") + "\n", entry_made("kali", shim));
    assert_order!(boot, [&*install, UPDATE_GRUB, &entry]);
    assert_lacks!(boot, "grub-mkconfig");
}

/// Debian's i386-pc arm, with debconf's note.
#[test]
fn kali_on_bios() {
    // autorewritten
    let mut v = json(&sample::bios_mbr());
    set_os(&mut v, "kali", "2026.3");
    let b = built_from(&v, &[]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    assert_order!(boot, [UPDATE_INITRAMFS, BIOS_GRUB_ON_VDB, UPDATE_GRUB]);
    for other in ["x86_64-efi", "grub-mkconfig", "efibootmgr"] {
        assert_lacks!(boot, other);
    }
    assert_starts!(
        b.notes,
        "debconf's grub-pc/install_devices still names the source's disks"
    );
}

// `AnduinOS` (docs/design/anduinos.md): Ubuntu's update-grub and the generic
// dracut loop; through shim (or with the MOK in the dump) no grub-install,
// only grub.cfg and the boot entry, and a note naming the MOK.

/// A MOK of the dump's, and its fingerprint.
const ANDUINOS_MOK: &str = r#""mok": {"cert": "/var/lib/shim-signed/mok/MOK.der", "sha256": "5d41402abc4b2a76b9719d911017c592aaaabbbbccccddddeeeeffff00001111"}"#;
const ANDUINOS_SHIM: &str = r"\EFI\AnduinOS\shimx64.efi";

/// Its own GRUB and shim, and those before 2.0.5: Ubuntu's signed ones.
const ANDUINOS_PACKAGES: &str = r#"{"anduinos-grub": "2.0.5+repack1-2", "anduinos-shim-signed": "15.8-1", "anduinos-btrfs-snapshots-manager": "2.0.5-3", "dracut": "110-11ubuntu0.1"}"#;
const UBUNTUS_PACKAGES: &str = r#"{"grub-efi-amd64-signed": "1.218+2.14-2ubuntu1", "shim-signed": "1.61+15.8-0ubuntu1", "dracut": "110-11ubuntu0.1"}"#;

/// `AnduinOS` on UEFI, or on BIOS (LOADER None), as OS says it is.
fn anduinos(os: (&str, &str), loader: Option<&str>, packages: &str) -> Value {
    // autorewritten
    let mut v = match loader {
        None => json(&sample::bios_mbr()),
        Some(loader) => {
            let files = ["EFI/AnduinOS/shimx64.efi", "EFI/AnduinOS/grubx64.efi"];
            let entry = one_entry("AnduinOS", ANDUINOS_SHIM);
            uefi_grub(os, loader, &files, &entry)
        }
    };
    set_os(&mut v, os.0, os.1);
    let dracut = json(r#"{"generator": "dracut"}"#);
    set(&mut v, "boot.initramfs", dracut);
    set(&mut v, "boot.packages", json(packages));
    v
}

const ANDUINOS: (&str, &str) = ("anduinos", "2.0.5");
const MOK_NOTE: &str = "AnduinOS: shim, MokManager and AnduinOS's GRUB";
const SNAPSHOTS_NOTE: &str =
    "AnduinOS: the Disk Snapshots Manager's records name each snapshot by its Btrfs subvolume UUID";

fn dracut_loop() -> String {
    let script = shell_quote(DRACUT_EACH_KERNEL);
    format!("chroot /mnt/bko-target sh -c {script}\n")
}

#[test]
fn anduinos_through_shim_keeps_its_signed_grub() {
    // autorewritten
    let shim = format!(r#""via_shim": true, "package": "anduinos-grub", {ANDUINOS_MOK}"#);
    let v = anduinos(ANDUINOS, Some(&shim), ANDUINOS_PACKAGES);
    let b = built_from(&v, &[]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    for other in ["grub-install", "grub-mkconfig", "update-initramfs"] {
        assert_lacks!(boot, other);
    }
    let entry = entry_made("AnduinOS", ANDUINOS_SHIM);
    assert_order!(boot, [&*dracut_loop(), OS_PROBER_OFF, UPDATE_GRUB, &entry]);
    let mok = notes_of(&b, MOK_NOTE);
    for want in [
        "signed with the MOK /var/lib/shim-signed/mok/MOK.der (SHA-256 5d41402abc4b2a76b9719d911017c592aaaabbbbccccddddeeeeffff00001111)",
        "grub-install --target=x86_64-efi isn't run",
        "`mokutil --import /var/lib/shim-signed/mok/MOK.der`, then confirm it at MokManager",
        "or turn Secure Boot off",
    ] {
        assert_has!(mok, want);
    }
    assert_starts!(b.notes, SNAPSHOTS_NOTE);

    let boot = boot_text(&built_from(&v, &["--no-nvram"]));
    assert_lacks!(boot, "grub-install");
    assert_lacks!(boot, "efibootmgr");
    assert_has!(boot, "update-grub\n");
}

/// The MOK alone (booted at the fallback path, shim not told), or shim with
/// anduinos-grub but no MOK in the dump: kept too.
#[test]
fn anduinos_with_shim_or_a_mok_alone_keeps_its_signed_grub() {
    // autorewritten
    let mok_alone = format!(r#""via_shim": false, {ANDUINOS_MOK}"#);
    let unknown =
        "signed with the MOK /var/lib/shim-signed/mok/MOK.der (its fingerprint not in the dump)";
    for (loader, want) in [
        (&*mok_alone, ""),
        (r#""via_shim": true, "mok": null"#, ""),
        (r#""via_shim": true"#, unknown),
    ] {
        let v = anduinos(ANDUINOS, Some(loader), ANDUINOS_PACKAGES);
        let b = built_from(&v, &[]);
        let boot = boot_text(&b);
        assert_lacks!(boot, "grub-install", "{loader}");
        assert_has!(boot, "update-grub\n", "{loader}");
        assert_has!(notes_of(&b, MOK_NOTE), want, "{loader}");
    }
}

/// Without shim or a MOK, or before 2.0.5 with Ubuntu's signed GRUB: Ubuntu's
/// arm, the case of the ESP's directory kept.
#[test]
fn anduinos_with_ubuntus_grub_runs_grub_install() {
    // autorewritten
    let signed = r#""via_shim": true, "package": "grub-efi-amd64-signed""#;
    for (loader, packages) in [
        (r#""via_shim": false"#, ANDUINOS_PACKAGES),
        (signed, UBUNTUS_PACKAGES),
    ] {
        let b = built_from(&anduinos(ANDUINOS, Some(loader), packages), &[]);
        let install = efi_install("AnduinOS") + "\n";
        assert_order!(
            boot_text(&b),
            [&*dracut_loop(), &install, UPDATE_GRUB],
            "{loader}"
        );
        assert_empty!(notes_of(&b, MOK_NOTE), "{loader}");
        let snapshots = notes_of(&b, SNAPSHOTS_NOTE).len();
        assert_eq!(snapshots == 1, packages == ANDUINOS_PACKAGES, "{loader}");
    }
}

#[test]
fn anduinos_on_bios() {
    let b = built_from(&anduinos(ANDUINOS, None, ANDUINOS_PACKAGES), &[]);
    let boot = boot_text(&b);
    assert_order!(boot, [&*dracut_loop(), BIOS_GRUB_ON_VDB, UPDATE_GRUB]);
    for other in ["update-initramfs", "grub-mkconfig", "efibootmgr"] {
        assert_lacks!(boot, other);
    }
    assert_empty!(notes_of(&b, MOK_NOTE));
    assert_starts!(b.notes, SNAPSHOTS_NOTE);
}

#[test]
fn a_mok_in_the_dump_changes_nothing_on_ubuntu() {
    let shim = format!(r#""via_shim": true, "package": "anduinos-grub", {ANDUINOS_MOK}"#);
    let ubuntu = ("ubuntu", "26.04");
    let b = built_from(&anduinos(ubuntu, Some(&shim), ANDUINOS_PACKAGES), &[]);
    assert_has!(boot_text(&b), "grub-install --target=x86_64-efi");
    assert_empty!(notes_of(&b, "AnduinOS:"));
}

// The fallback loader, EFI/BOOT/BOOTX64.EFI, that a firmware without a boot
// entry starts.

/// Alpine's setup-disk installs upstream's GRUB in EFI/alpine and copies its
/// image to the fallback path, here EFI/boot/bootx64.efi.
fn alpine(via_shim: bool, files: &[&str]) -> Value {
    let loader = format!(r#""via_shim": {via_shim}, "package": "grub-efi""#);
    uefi_grub(("alpine", "3.24.3"), &loader, files, NO_ENTRIES)
}

const ALPINES_COPY: [&str; 2] = [
    "EFI/alpine/grubx64.efi",
    "EFI/boot/bootx64.efi = EFI/alpine/grubx64.efi",
];
const ALPINES_AND_ANOTHER: [&str; 2] = ["EFI/alpine/grubx64.efi", "EFI/boot/bootx64.efi"];

const RENEW_ALPINES: &str = "\ncp /mnt/bko-target/boot/efi/EFI/alpine/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n";

/// `BackShot2`'s fail-002 (testvm/backshot2/cases): grub-install renews
/// EFI/alpine only, and the fallback that the firmware boots kept the old
/// /boot partition's number, so the copy is renewed too, before grub.cfg.
#[test]
fn upstream_grubs_fallback_copy_is_renewed() {
    // autorewritten
    let either_way = [
        "EFI/alpine/grubx64.efi = EFI/boot/bootx64.efi",
        "EFI/boot/bootx64.efi = EFI/alpine/grubx64.efi",
    ];
    let both_of_a_third = [
        "EFI/BOOT/grubx64.efi = EFI/alpine/grubx64.efi",
        "EFI/alpine/grubx64.efi = EFI/BOOT/grubx64.efi",
        "EFI/BOOT/BOOTX64.EFI = EFI/BOOT/grubx64.efi",
    ];
    let install = efi_install("alpine") + "\n";
    for files in [&ALPINES_COPY[..], &either_way, &both_of_a_third] {
        // With --reformat, the dump's word for it is enough.
        for args in [&[][..], &["--reformat", "/=xfs"]] {
            let boot = boot_text(&built_from(&alpine(false, files), args));
            let case = format!("{files:?} {args:?}");
            let renew = RENEW_ALPINES.trim_start();
            let config = "grub-mkconfig -o /boot/grub/grub.cfg";
            assert_order!(boot, [&*install, renew, config], "{case}");
            assert_lacks!(boot, "fallback-is-grub", "{case}");
        }
    }
    // Another loader is left.
    let v = alpine(false, &ALPINES_AND_ANOTHER);
    let boot = boot_text(&built_from(&v, &[]));
    assert_has!(boot, install);
    assert_lacks!(boot, "BOOTX64");
}

/// fail-003: --removable gave grub-install Debian's --force-extra-removable,
/// which upstream's refuses; the image is copied there instead, or shim, with
/// GRUB beside it.
#[test]
fn removable_copies_upstream_grubs_image() {
    // autorewritten
    let efi = "/mnt/bko-target/boot/efi/EFI";
    let install = efi_install("alpine") + "\n";
    let copy = format!("mkdir -p {efi}/BOOT && cp {efi}/alpine/grubx64.efi {efi}/BOOT/BOOTX64.EFI");
    for files in [ALPINES_COPY, ALPINES_AND_ANOTHER] {
        let boot = boot_text(&built_from(&alpine(false, &files), &["--removable"]));
        assert_order!(boot, [&install, &copy], "{files:?}");
        assert_lacks!(boot, "--no-nvram --force-extra-removable", "{files:?}");
        assert_lacks!(boot, RENEW_ALPINES, "{files:?}");
    }
    let v = alpine(true, &ALPINES_AND_ANOTHER);
    assert_has!(
        boot_text(&built_from(&v, &["--removable"])),
        format!(
            "cp {efi}/alpine/shimx64.efi {efi}/BOOT/BOOTX64.EFI && cp {efi}/alpine/grubx64.efi {efi}/BOOT/grubx64.efi"
        )
    );
}

/// Debian's GRUB, by its grub-common or its family's IDs.
#[test]
fn removable_is_debians_option_on_its_family() {
    // autorewritten
    let mut v = alpine(false, &ALPINES_AND_ANOTHER);
    set_os(&mut v, "devuan", "6");
    let packages = json(r#"{"grub-common": "2.12-9"}"#);
    set(&mut v, "boot.packages", packages);
    let boot = boot_text(&built_from(&v, &["--removable"]));
    assert_has!(
        boot,
        "--bootloader-id=alpine --no-nvram --force-extra-removable ;; "
    );
    assert_lacks!(boot, "\nsh -c 'mkdir -p");
}

/// Where grub-install isn't Debian's, EFI/ID's own loader goes to the fallback
/// path: this system's, so whether a shim goes with it is whether EFI/ID has
/// one, not whether the source was started through the passed-over system's.
#[test]
fn removable_copies_what_the_own_directory_has() {
    // autorewritten
    let efi = "/mnt/bko-target/boot/efi/EFI";
    let with_shim = esp_of(&["arch", "debian"], "");
    let archs_shim = r#", {"path": "EFI/arch/shimx64.efi"}"#;
    let without = swapped(&with_shim, archs_shim, "");
    for (files, copy) in [
        (
            without,
            format!("cp {efi}/arch/grubx64.efi {efi}/BOOT/BOOTX64.EFI'"),
        ),
        (
            with_shim,
            format!(
                "cp {efi}/arch/shimx64.efi {efi}/BOOT/BOOTX64.EFI && cp {efi}/arch/grubx64.efi {efi}/BOOT/grubx64.efi'"
            ),
        ),
    ] {
        let mut v = started_from("ubuntu24-uefi", &files, "debian");
        set(&mut v, "os.id", "arch");
        set(&mut v, "os.version_id", Value::Null);
        set(&mut v, "boot.loader.via_shim", true);
        let v = without_debians_grub(&v);
        let b = built_from(&v, &["--removable"]);
        assert_eq!(id_written(&b), "arch");
        assert_has!(boot_text(&b), copy);
    }
}

/// V with no package of Debian's GRUB, and so no version of it.
fn without_debians_grub(v: &Value) -> Value {
    // autorewritten
    let renamed = renamed_all(
        &v.compact(),
        &[
            (r#""grub2-common":"#, r#""x-grub2-common":"#),
            (r#""grub-common":"#, r#""x-grub-common":"#),
            (r#""package":"grub-efi-"#, r#""package":"x-grub-efi-"#),
        ],
    );
    json(&renamed)
}

/// elementary 8's grub-install is Ubuntu's 2.12, which has no
/// --force-extra-removable (`BackShot2`, the slim builder's seed 2: load boot
/// failed on "unrecognized option") but --no-extra-removable, and writes the
/// fallback path by default.  The option is chosen by the restored
/// grub-install's --help: Debian's when it lists it, nothing when it lists
/// Ubuntu's, upstream's copy when neither; then the fallback must be
/// EFI/ubuntu's shim or GRUB, or load fails.
#[test]
fn elementary_removable_by_its_grub_installs_help() {
    // autorewritten
    let dump = corpus_json("elementary8-luks");
    let install = efi_install("ubuntu");
    let b = built_from(&dump, &["--removable"]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    let probe = "sh -c 'h=$(chroot /mnt/bko-target grub-install --help 2>&1); case \"$h\" in ";
    assert_eq!(boot.matches(probe).count(), 1, "{boot}");
    let copy = "mkdir -p /mnt/bko-target/boot/efi/EFI/BOOT && cp /mnt/bko-target/boot/efi/EFI/ubuntu/shimx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI && cp /mnt/bko-target/boot/efi/EFI/ubuntu/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/grubx64.efi";
    let or_fails = "{ cmp -s /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI /mnt/bko-target/boot/efi/EFI/ubuntu/shimx64.efi || cmp -s /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI /mnt/bko-target/boot/efi/EFI/ubuntu/grubx64.efi || { echo \"--removable: EFI/BOOT/BOOTX64.EFI is not a copy of EFI/ubuntu/shimx64.efi or grubx64.efi after grub-install\" >&2; exit 1; }; }'\n";
    for want in [
        format!("*--force-extra-removable*) {install} --force-extra-removable ;; "),
        format!("*--no-extra-removable*) {install} ;; "),
        format!("*) {install} && {copy} ;; esac && "),
        or_fails.to_string(),
    ] {
        assert_has!(boot, want);
    }
    // grub-install runs once, in the script: no other step of its own.
    assert_lacks!(boot, format!("\n{install}"));

    // Without --removable: grub-install as ever, no probe.
    let boot = boot_text(&built_from(&dump, &[]));
    assert_has!(boot, format!("\n{install}\n"));
    assert_lacks!(boot, "grub-install --help");
    assert_lacks!(boot, "extra-removable");
}

/// The options that the grub-installs' --help lists: Debian's, Ubuntu's, and
/// upstream's.
const DEBIANS_HELP: &str =
    "      --force-extra-removable  force installation to the removable media path also";
const UBUNTUS_HELP: &str =
    "      --no-extra-removable   Do not install bootloader code to the removable";
const UPSTREAMS_HELP: &str = "      --removable            the installation device is removable.";

/// That script, run by sh on fake grub-installs: each --help picks its arm,
/// and a fallback that isn't the loader fails.
#[test]
fn debian_grub_removable_script_runs() {
    // autorewritten
    let b = built_from(&corpus_json("elementary8-luks"), &["--removable"]);
    let scripts = b.stage(Stage::Boot).iter().filter_map(|c| c.argv.get(2));
    let mut scripts = scripts.filter(|script| script.starts_with("h=$(chroot"));
    let script = scripts.next().expect("the script");

    let dir = TempDir::new("debrm");
    let target = dir.path().join("target");
    let efi = target.join("boot/efi/EFI");
    let script = script.replace("/mnt/bko-target", target.to_str().unwrap());
    // Whether the script worked with a grub-install of HELP, whose default
    // writes the fallback or not, and the arguments that this one got.
    let run = |help: &str, writes_fallback: bool| {
        let _ = std::fs::remove_dir_all(&target);
        std::fs::create_dir_all(efi.join("ubuntu")).unwrap();
        let grub_install = format!(
            r#"[ "$1" != --help ] || {{ echo '{help}'; exit 0; }}
echo "$@" > {args}
cd {efi}
echo shim > ubuntu/shimx64.efi
echo grub > ubuntu/grubx64.efi
case "{writes_fallback} $*" in
true* | *--force-extra-removable*) mkdir -p BOOT; cp ubuntu/shimx64.efi BOOT/BOOTX64.EFI ;;
esac"#,
            args = dir.path().join("args").display(),
            efi = efi.display(),
        );
        let bin = fakes(
            dir.path(),
            &[
                ("chroot", "shift; exec \"$@\"".into()),
                ("grub-install", grub_install),
            ],
        );
        let output = run_script(&script, &bin, dir.path(), dir.path(), None);
        let args = std::fs::read_to_string(dir.path().join("args")).unwrap();
        (output.status.success(), args)
    };
    let install = efi_install("ubuntu");
    let plain = install.split_once("grub-install ").unwrap().1;

    let (ok, args) = run(DEBIANS_HELP, false);
    assert!(ok);
    assert_eq!(args, format!("{plain} --force-extra-removable\n"));

    let (ok, args) = run(UBUNTUS_HELP, true);
    assert!(ok);
    assert_eq!(args, format!("{plain}\n"));
    // Had its default not written it: load fails, not silently.
    let (ok, _) = run(UBUNTUS_HELP, false);
    assert!(!ok);

    // Upstream's: shim and GRUB are copied.
    let (ok, args) = run(UPSTREAMS_HELP, false);
    assert!(ok);
    assert_eq!(args, format!("{plain}\n"));
    for (file, loader) in [("BOOTX64.EFI", "shim\n"), ("grubx64.efi", "grub\n")] {
        let copied = std::fs::read_to_string(efi.join("BOOT").join(file));
        assert_eq!(copied.unwrap(), loader, "{file}");
    }
}

// Ubuntu's grub-install writes the fallback path by default, so a fallback
// that is another system's, by the dump's ESP inventory, is kept with
// --no-extra-removable (user, 2026-12-14; docs/design/sparky.md).

/// The ESP of an Ubuntu beside another system: its own loaders and FILES.
fn beside_ubuntu(files: &[&str]) -> String {
    let own = ["EFI/ubuntu/grubx64.efi", "EFI/ubuntu/shimx64.efi"];
    esp_files(&[&own, files].concat())
}

/// The same with a fallback that is a copy of FILE, another system's.
fn with_fallback_of(file: &str) -> String {
    beside_ubuntu(&[
        &format!("EFI/BOOT/BOOTX64.EFI = {file}"),
        &format!("{file} = EFI/BOOT/BOOTX64.EFI"),
    ])
}

fn ubuntu24(files: &str, entries: bool, args: &[&str]) -> Built {
    built_from(&with_esp_files("ubuntu24-uefi", files, entries), args)
}

/// Ubuntu 24.04's plan with FILES on the ESP, and boot entries or none, keeps
/// the fallback, a copy of OTHER.
#[track_caller]
fn assert_keeps_fallback(files: &str, entries: bool, other: &str) -> Built {
    // autorewritten
    let b = ubuntu24(files, entries, &[]);
    assert_empty!(b.problems, "{other}");
    // In the chroot, grub-install and its arguments in the argv, and named
    // grub-install in a `failed` event.
    let step = grub_install_of(&b);
    let install = efi_install("ubuntu");
    let (chroot, install_words) = install.split_once(" grub-install").unwrap();
    let mut want: Vec<&str> = chroot.split(' ').collect();
    want.extend(["sh", "-c", GRUB_KEEP_FALLBACK, "sh", "grub-install"]);
    want.extend(install_words.split_whitespace());
    assert_eq!(step.argv, want, "{other}");
    let program = crate::load::jsonout::program_of(step);
    assert_eq!(program.as_deref(), Some("grub-install"));

    let boot = boot_text(&b);
    assert_has!(
        boot,
        format!("EFI/BOOT/BOOTX64.EFI is a copy of {other}, not of EFI/ubuntu's loader")
    );
    // Once, and nothing else writes EFI/BOOT.
    assert_lacks!(boot, format!("\n{install}"), "{other}");
    assert_lacks!(boot, "/EFI/BOOT", "{other}");
    let makes_entry = boot.contains("efibootmgr --quiet --create");
    assert_eq!(makes_entry, entries, "{boot}");
    b
}

/// With a boot entry (the usual dual boot) and without one.
#[test]
fn ubuntus_grub_keeps_another_systems_fallback() {
    // autorewritten
    for (file, is_shim_or_grub) in [
        ("EFI/debian/shimx64.efi", true),
        ("EFI/fedora/shim.efi", false),
        ("EFI/arch/grubx64.efi", true),
        ("EFI/systemd/systemd-bootx64.efi", false),
        ("EFI/Microsoft/Boot/bootmgfw.efi", false),
    ] {
        for entries in [true, false] {
            let b = assert_keeps_fallback(&with_fallback_of(file), entries, file);
            // With no entry, Debian's note (of a shim or GRUB by its own
            // name); with one, none: the firmware doesn't boot the fallback.
            let said = told(&b, |n| n.contains("not renewed"));
            assert_eq!(said, !entries && is_shim_or_grub, "{file} {entries}");
            assert_lacks!(b.notes, "overwritten", "{file} {entries}");
        }
    }
}

/// By the other's `same_as` alone, or both naming a third; whatever the case
/// of their names (FAT's).
#[test]
fn another_systems_fallback_is_found_by_either_name() {
    // autorewritten
    let others_alone = [
        "EFI/Boot/bootx64.efi",
        "EFI/Debian/SHIMX64.EFI = EFI/Boot/bootx64.efi",
    ];
    let files = beside_ubuntu(&others_alone);
    assert_keeps_fallback(&files, true, "EFI/Debian/SHIMX64.EFI");
    let both_of_a_third = [
        "EFI/BOOT/BOOTX64.EFI = EFI/BOOT/a.efi",
        "EFI/debian/shimx64.efi = EFI/BOOT/a.efi",
    ];
    let files = beside_ubuntu(&both_of_a_third);
    assert_keeps_fallback(&files, true, "EFI/debian/shimx64.efi");
}

/// Its own fallback, here also a copy of another directory's shim, the same
/// signed one.
fn shared_shim() -> String {
    esp_files(&[
        "EFI/BOOT/BOOTX64.EFI = EFI/tuxedo/shimx64.efi",
        "EFI/tuxedo/shimx64.efi = EFI/BOOT/BOOTX64.EFI",
        "EFI/ubuntu/grubx64.efi",
        "EFI/ubuntu/shimx64.efi = EFI/BOOT/BOOTX64.EFI",
    ])
}

/// Or one that is a copy of nothing found, nor of the file beside it in
/// EFI/BOOT, or none at all.
#[test]
fn ubuntus_grub_renews_a_fallback_that_isnt_anothers() {
    // autorewritten
    let debians = "EFI/debian/shimx64.efi";
    let lone = beside_ubuntu(&["EFI/BOOT/BOOTX64.EFI", debians]);
    let of_its_neighbour = beside_ubuntu(&[
        "EFI/BOOT/BOOTX64.EFI = EFI/BOOT/x.efi",
        "EFI/BOOT/x.efi = EFI/BOOT/BOOTX64.EFI",
        debians,
    ]);
    let none = beside_ubuntu(&[debians]);
    for files in [shared_shim(), lone, of_its_neighbour, none] {
        for entries in [true, false] {
            let b = ubuntu24(&files, entries, &[]);
            assert_empty!(b.problems, "{files}");
            let boot = boot_text(&b);
            let install = efi_install("ubuntu");
            assert_has!(boot, format!("\n{install}\n"), "{files}");
            assert_lacks!(boot, "extra-removable", "{files}");
            assert_lacks!(b.notes, "booting fallback", "{files}");
        }
    }
}

/// --removable asks for it: the same boot stage whoever's it is.
#[test]
fn removable_overwrites_another_systems_fallback() {
    let debians = with_fallback_of("EFI/debian/shimx64.efi");
    let b = ubuntu24(&debians, true, &["--removable"]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    let install = efi_install("ubuntu");
    assert_has!(boot, format!("*--no-extra-removable*) {install} ;; "));
    let own = ubuntu24(&shared_shim(), true, &["--removable"]);
    assert_eq!(boot, boot_text(&own));
}

/// With no boot entry, over a GRUB's copy, it is refused as on Debian; a
/// fallback that no shim or GRUB is, is left, and said (not Windows's).
#[test]
fn a_reformat_with_another_systems_fallback() {
    // autorewritten
    let reformat = &["--reformat", "/=xfs"][..];
    let archs = with_fallback_of("EFI/arch/grubx64.efi");
    let b = ubuntu24(&archs, false, reformat);
    assert_has!(
        b.problems,
        "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/arch's GRUB, not renewed; "
    );
    assert_lacks!(b.problems, "overwrite");
    assert_has!(boot_text(&b), "--no-extra-removable");
    let b = ubuntu24(&archs, true, reformat);
    assert_lacks!(b.problems, "fallback");
    assert_has!(boot_text(&b), "--no-extra-removable");

    let left = "is no copy of EFI/ubuntu's loader and is left as restored";
    let systemds = with_fallback_of("EFI/systemd/systemd-bootx64.efi");
    assert_has!(ubuntu24(&systemds, false, reformat).notes, left);
    let windowss = with_fallback_of("EFI/Microsoft/Boot/bootmgfw.efi");
    assert_lacks!(ubuntu24(&windowss, false, reformat).notes, left);
}

/// BOOTAA64.EFI and shimaa64.efi; an x86 fallback beside is nothing to it.
#[test]
fn ubuntus_grub_keeps_another_systems_fallback_on_arm64() {
    // autorewritten
    let plan = |files: &str| built_from(&with_esp_files("ubuntu26-arm64", files, true), &[]);
    let install = efi_install("ubuntu").replace("x86_64-efi", "arm64-efi");
    let debians = esp_files(&[
        "EFI/BOOT/BOOTAA64.EFI = EFI/debian/shimaa64.efi",
        "EFI/debian/shimaa64.efi = EFI/BOOT/BOOTAA64.EFI",
        "EFI/ubuntu/grubaa64.efi",
        "EFI/ubuntu/shimaa64.efi",
    ]);
    let b = plan(&debians);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    for want in [
        "--no-extra-removable",
        " grub-install --target=arm64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n",
        "EFI/BOOT/BOOTAA64.EFI is a copy of EFI/debian/shimaa64.efi",
    ] {
        assert_has!(boot, want);
    }
    assert_lacks!(boot, format!("\n{install}"));

    let x86 = with_fallback_of("EFI/debian/shimx64.efi");
    assert_has!(boot_text(&plan(&x86)), format!("\n{install}\n"));
}

/// Debian's grub-install doesn't write the fallback: a real Debian's command
/// as it was, beside Ubuntu's fallback too.
#[test]
fn debians_grub_needs_no_option_to_keep_a_fallback() {
    // autorewritten
    let ubuntus = esp_files(&[
        "EFI/BOOT/BOOTX64.EFI = EFI/ubuntu/shimx64.efi",
        "EFI/debian/grubx64.efi",
        "EFI/debian/shimx64.efi",
        "EFI/ubuntu/shimx64.efi = EFI/BOOT/BOOTX64.EFI",
    ]);
    for entries in [true, false] {
        let v = with_esp_files("debian13-4kn", &ubuntus, entries);
        let boot = boot_text(&built_from(&v, &[]));
        assert_has!(boot, format!("\n{}\n", efi_install("debian")), "{entries}");
        assert_lacks!(boot, "extra-removable", "{entries}");
    }
}

/// Under --no-nvram no boot entry is made, and a kept fallback is another
/// system's: where the source started by its entry, the plan says that the
/// firmware won't start this system by itself.
#[test]
fn ubuntus_grub_and_a_kept_fallback_without_nvram() {
    // autorewritten
    #[track_caller]
    fn assert_said(fallback_of: &str, entries: bool, args: &[&str], said: bool) {
        let files = esp_files(&[
            &format!("EFI/BOOT/BOOTX64.EFI = {fallback_of}"),
            "EFI/Microsoft/Boot/bootmgfw.efi",
            "EFI/arch/grubx64.efi",
            "EFI/debian/shimx64.efi",
            "EFI/ubuntu/shimx64.efi",
        ]);
        let b = ubuntu24(&files, entries, args);
        let case = format!("{fallback_of} {entries} {args:?}");
        assert_empty!(b.problems, "{case}");
        if said {
            assert_has!(
                b.notes,
                format!(
                    "--no-nvram: no boot entry is made, and the fallback EFI/BOOT/BOOTX64.EFI is a copy of {fallback_of}, another system's, left as restored: firmware without the source's entries starts that loader, not this system's; make an entry for EFI/ubuntu's loader"
                ),
                "{case}"
            );
        } else {
            assert_lacks!(b.notes, "--no-nvram: no boot entry is made", "{case}");
        }
    }
    let no_nvram = &["--no-nvram"][..];
    for fallback_of in [
        "EFI/debian/shimx64.efi",
        "EFI/arch/grubx64.efi",
        "EFI/Microsoft/Boot/bootmgfw.efi",
    ] {
        assert_said(fallback_of, true, no_nvram, true);
        // Its entry is made; or the source had none, and started (or not) by
        // this same fallback.
        assert_said(fallback_of, true, &[], false);
        assert_said(fallback_of, false, no_nvram, false);
        // Asked for: this system's loader is at the fallback path.
        let removable = ["--no-nvram", "--removable"];
        assert_said(fallback_of, true, &removable, false);
    }
    // --reformat of this system's / doesn't break the other's fallback.
    let reformat = ["--no-nvram", "--reformat", "/=xfs"];
    assert_said("EFI/arch/grubx64.efi", true, &reformat, true);
    // Its own fallback, renewed, starts it.
    assert_said("EFI/ubuntu/shimx64.efi", true, no_nvram, false);
}

// A system can have two directories, the installer's and the one grub-install
// makes of GRUB_DISTRIBUTOR: a fallback that is a copy of either's loader isn't
// positively another system's, so grub-install is run as ever, and renews it.

/// elementary's dump, with the fallback a copy of `EFI/FALLBACK_OF`.
fn elementary_of_two(fallback_of: &str, entries: bool) -> Value {
    let fallback_of = format!("EFI/{fallback_of}");
    let files = esp_of(&["debian", "elementary", "ubuntu"], &fallback_of);
    with_esp_files("elementary8", &files, entries)
}

/// Linux Lite's, whose os-release ID is ubuntu, with no boot entry.
fn linux_lite_of_two(fallback_of: &str) -> Value {
    let fallback_of = format!("EFI/{fallback_of}");
    let files = esp_of(&["debian", "Linux_Lite", "linux"], &fallback_of);
    let mut v = with_esp_files("ubuntu24-uefi", &files, false);
    let distributor = "boot.grub.default_grub.GRUB_DISTRIBUTOR";
    set(&mut v, distributor, "Linux Lite");
    v
}

/// B writes GRUB to EFI/ID, and keeps the fallback or not.
#[track_caller]
fn assert_grub_in(b: &Built, id: &str, keeps_fallback: bool) {
    assert_eq!(id_written(b), id);
    let boot = boot_text(b);
    let option = boot.contains("--no-extra-removable");
    assert_eq!(option, keeps_fallback, "{boot}");
    let as_ever = boot.contains(&format!("\n{}\n", efi_install(id)));
    assert_eq!(as_ever, !keeps_fallback, "{boot}");
}

#[test]
fn a_fallback_of_the_systems_second_directory_is_its_own() {
    // autorewritten
    // With a boot entry (EFI/ubuntu's): nothing to say.
    for fallback_of in ["elementary/shimx64.efi", "elementary/grubx64.efi"] {
        let v = elementary_of_two(fallback_of, true);
        for args in [&[][..], &["--no-nvram"], &["--reformat", "/=xfs"]] {
            let b = built_from(&v, args);
            assert_grub_in(&b, "ubuntu", false);
            assert_lacks!(b.notes, "booting fallback", "{args:?}");
            assert_lacks!(b.notes, "another system's, left", "{args:?}");
            assert_lacks!(b.problems, "fallback", "{args:?}");
        }
    }
}

/// With no boot entry GRUB goes to the directory of the system's name, and the
/// note and the --reformat problem say "overwritten", as before 61892bc6.
#[test]
fn a_fallback_of_the_second_directory_with_no_boot_entry() {
    // autorewritten
    for (v, id, other) in [
        (
            elementary_of_two("ubuntu/grubx64.efi", false),
            "elementary",
            "ubuntu",
        ),
        (
            linux_lite_of_two("linux/grubx64.efi"),
            "Linux_Lite",
            "linux",
        ),
    ] {
        let overwritten = format!(
            "is a copy of EFI/{other}'s loader, and is overwritten: GRUB is written to EFI/{id}, "
        );
        let b = built_from(&v, &[]);
        assert_grub_in(&b, id, false);
        assert_empty!(b.problems);
        assert_has!(b.notes, overwritten);
        assert_lacks!(b.notes, "not renewed");

        let b = built_from(&v, &["--reformat", "/=xfs"]);
        assert_grub_in(&b, id, false);
        assert_has!(b.notes, overwritten);
        assert_has!(
            b.problems,
            format!(
                "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/{other}'s GRUB, which this system's grub-install (Ubuntu's) overwrites"
            )
        );
    }
}

#[test]
fn a_third_directorys_fallback_is_kept() {
    let elementary = elementary_of_two("debian/shimx64.efi", true);
    assert_grub_in(&built_from(&elementary, &[]), "ubuntu", true);
    let linux_lite = linux_lite_of_two("debian/shimx64.efi");
    assert_grub_in(&built_from(&linux_lite, &[]), "Linux_Lite", true);
}

/// Whose grub-install it is says the version of GRUB's package, and with none
/// in the dump the os-release's ID.
#[test]
fn whose_grub_it_is_by_its_version_or_the_os() {
    // autorewritten
    let beside = |fallback_of: &str| {
        let fallback = format!("EFI/BOOT/BOOTX64.EFI = {fallback_of}");
        let files = [
            &*fallback,
            "EFI/debian/shimx64.efi",
            "EFI/ubuntu/shimx64.efi",
        ];
        with_esp_files("ubuntu24-uefi", &esp_files(&files), true)
    };
    let no_version = |v: Value| {
        let renamed = renamed_all(
            &v.compact(),
            &[
                (r#""grub2-common":"#, r#""x-grub2-common":"#),
                (r#""grub-common":"#, r#""x-grub-common":"#),
            ],
        );
        json(&renamed)
    };
    let debians_version = |v: Value| {
        let (ubuntus, debians) = ("2.12-1ubuntu7.3", "2.12-9+deb13u2");
        json(&renamed_all(&v.compact(), &[(ubuntus, debians)]))
    };
    let as_mint = |mut v: Value, version: &str| {
        set_os(&mut v, "linuxmint", version);
        v
    };
    let debians = || beside("EFI/debian/shimx64.efi");
    let ubuntus = || beside("EFI/ubuntu/shimx64.efi");

    let b = built_from(&no_version(debians()), &[]);
    assert_has!(boot_text(&b), "--no-extra-removable");
    let b = built_from(&debians_version(debians()), &[]);
    assert_lacks!(boot_text(&b), "extra-removable");
    // The Ubuntu-based Mint's.
    let b = built_from(&as_mint(no_version(debians()), "22"), &[]);
    assert_has!(boot_text(&b), "--no-extra-removable");
    // Mint's Debian edition has Mint's ID and Debian's GRUB, with a version
    // and without: a real Ubuntu's fallback beside its EFI/debian needs no
    // --no-extra-removable.
    for v in [debians_version(ubuntus()), no_version(ubuntus())] {
        let b = built_from(&as_mint(v, "7"), &[]);
        assert_eq!(id_written(&b), "debian");
        assert_lacks!(boot_text(&b), "extra-removable");
    }
}

/// `GRUB_KEEP_FALLBACK` run by sh as the plan has it, on fake grub-installs:
/// --no-extra-removable is given when its --help lists it (on standard output
/// or error), else the command is as planned; its exit status is the step's.
#[test]
fn grub_keep_fallback_runs() {
    // autorewritten
    let files = with_fallback_of("EFI/debian/shimx64.efi");
    let b = ubuntu24(&files, true, &[]);
    let step = grub_install_of(&b);
    assert_has!(step.argv, GRUB_KEEP_FALLBACK);
    let dir = TempDir::new("keepfb");
    let (fallback, args) = (dir.path().join("fallback"), dir.path().join("args"));
    // Runs it with a grub-install of HELP, which writes the fallback unless
    // told not to, as Ubuntu's does: its exit status, the arguments that it
    // got, of every run, and what the fallback is then.
    let run = |help: &str, exit: i32| {
        std::fs::write(&args, "").unwrap();
        std::fs::write(&fallback, "debian's\n").unwrap();
        let chroot = r#"[ "$1" = /mnt/bko-target ] || exit 99; shift; exec "$@""#;
        let grub_install = format!(
            r#"if [ "$1" = --help ]; then {help}; exit 0; fi
printf '%s\n' "$@" >> {args}
case " $* " in *' --no-extra-removable '*) ;; *) echo ubuntu > {fallback} ;; esac
exit {exit}"#,
            args = args.display(),
            fallback = fallback.display()
        );
        let bin = fakes(
            dir.path(),
            &[("chroot", chroot.into()), ("grub-install", grub_install)],
        );
        let status = Command::new(Path::new(&bin).join(&step.argv[0]))
            .args(&step.argv[1..])
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .status()
            .unwrap();
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();
        (status.code(), read(&args), read(&fallback))
    };
    let plain =
        "--target=x86_64-efi\n--efi-directory=/boot/efi\n--bootloader-id=ubuntu\n--no-nvram\n";
    let kept = format!("{plain}--no-extra-removable\n");

    let ubuntus = format!("echo '{UBUNTUS_HELP}'; echo '                             media path.'");
    for help in [ubuntus.clone(), format!("{{ {ubuntus}; }} >&2")] {
        let (status, args, fallback) = run(&help, 0);
        assert_eq!(status, Some(0), "{help}");
        assert_eq!(fallback, "debian's\n", "{help}");
        assert_eq!(args, kept, "{help}");
    }
    for help in [
        DEBIANS_HELP,
        UPSTREAMS_HELP,
        "Usage: grub-install [OPTION...]",
    ] {
        let (status, args, _) = run(&format!("echo '{help}'"), 0);
        assert_eq!(status, Some(0), "{help}");
        assert_eq!(args, plain, "{help}");
    }
    let (status, args, _) = run(&ubuntus, 3);
    assert_eq!(status, Some(3));
    assert_eq!(args, kept);
}

/// --reformat's fallback loader: whether it was a copy of GRUB is told
/// before the first grub-install, so a stage stopped anywhere and run again
/// renews it as one run does, and never one that was no copy.  Where the ESP
/// wasn't mounted in the first run, the compare is made in the next.
#[test]
fn a_reformats_fallback_is_renewed_after_a_stop_anywhere() {
    // autorewritten
    if !has_bash() {
        return;
    }
    let t = TempDir::new("fallback-again");
    let (root, run) = (t.path().join("target"), t.path().join("run"));
    let args = ["--target", root.to_str().unwrap(), "--reformat", "/=xfs"];
    let b = built_from(&corpus_json("mageia10"), &args);
    // From the step that compares to the one that renews.
    let boot = b.stage(Stage::Boot);
    let about_it = |c: &Cmd| c.argv.iter().any(|a| a.contains("/fallback-is-grub"));
    let first = boot.iter().position(about_it).unwrap();
    let last = boot.iter().rposition(about_it).unwrap();
    let script = |c: &Cmd| match &c.argv[..] {
        [sh, _, script] if sh == "sh" => script.clone(),
        argv => argv.join(" "),
    };
    let steps = boot[first..=last].iter().map(script);
    let steps = steps.map(|s| s.replace(RUN_DIR, run.to_str().unwrap()));
    let steps: Vec<String> = steps.collect();
    let about = boot.iter().filter(|c| about_it(c)).count();
    assert_eq!((about, steps.len()), (2, 3), "{steps:?}");
    assert_has!(steps[1], " grub2-install ");

    let efi = root.join("boot/EFI/EFI");
    let (own, fallback) = (efi.join("mageia/grubx64.efi"), efi.join("BOOT/BOOTX64.EFI"));
    let install = format!("echo new > {}", own.display());
    let bin = fakes(t.path(), &[("chroot", install)]);
    // What GRUB and the fallback are, and what the fallback is in the end.
    for (case, grub, before, after) in [
        ("a copy", Some("old"), Some("old"), Some("new\n")),
        ("another loader", Some("old"), Some("other"), Some("other")),
        ("none", Some("old"), None, None),
        ("no GRUB there", None, Some("other"), Some("other")),
    ] {
        let fresh = || {
            let _ = std::fs::remove_dir_all(&root);
            for (file, content) in [(&own, grub), (&fallback, before)] {
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                if let Some(content) = content {
                    std::fs::write(file, content).unwrap();
                }
            }
        };
        let state = || format!("{:?}", std::fs::read_to_string(&fallback).ok());
        stopped_anywhere_and_run_again(case, &steps, &bin, &run, &fresh, &state);
        let after = format!("{:?}", after.map(str::to_string));
        assert_eq!(state(), after, "{case}");

        let _ = std::fs::remove_dir_all(&root);
        assert!(run_steps(&steps, &bin, Some((1, 0))));
        fresh();
        assert!(!run_steps(&steps, &bin, None));
        assert_eq!(state(), after, "{case}: the ESP mounted late");
    }
}

// A UEFI disk that boots by BIOS too: GRUB's core is in a BIOS boot partition.

const NO_CORE: &str = "vda has a BIOS boot partition, but the dump records no GRUB core in it";

/// `AnduinOS`'s erase-disk UEFI install is a BIOS install too (its golden
/// dump): the i386-pc grub-install comes back, and still no x86_64-efi one.
#[test]
fn anduinos_bios_install_too() {
    let b = built_from(&corpus_json("anduinos2"), &[]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    assert_order!(boot, [BIOS_GRUB_ON_VDB, UPDATE_GRUB]);
    assert_eq!(boot.matches("grub-install").count(), 1, "{boot}");
    assert_lacks!(boot, "--target=x86_64-efi");
    assert_empty!(notes_of(&b, NO_CORE));
}

/// A BIOS boot partition where the dump found no core, or couldn't read it
/// (null): no BIOS boot code is written over it, and the plan says so.
#[test]
fn no_bios_grub_is_written_without_a_core_in_the_dump() {
    // autorewritten
    let dump = corpus_json("anduinos2");
    let core = r#""grub_core_present": true"#;
    for no_core in ["false", "null"] {
        let no_core = format!(r#""grub_core_present": {no_core}"#);
        let b = built_from(&swapped(&dump, core, &no_core), &[]);
        assert_lacks!(boot_text(&b), "grub-install", "{no_core}");
        assert_has!(boot_text(&b), "update-grub\n", "{no_core}");
        assert_starts!(b.notes, NO_CORE, "{no_core}");
    }
}

/// UEFI guests whose arms write no BIOS GRUB: Debian's generic one and
/// Fedora's through shim.  Room for a BIOS boot partition on their first disk
/// (sector, sectors), and their grub-install.
const UEFI_ONLY: [(&str, u64, u64, &str); 2] = [
    ("debian13-hostile", 16_517_120, 2048, "grub-install"),
    ("fedora44-uefi", 33_552_384, 2015, "grub2-install"),
];

/// GUEST's dump with a BIOS boot partition added to its first disk at sector
/// AT, and the disk's boot code GRUB's, with its core there (CORE) or not
/// found there.
fn with_bios_boot(guest: &str, at: u64, sectors: u64, core: bool) -> Value {
    // autorewritten
    let mut v = corpus(guest);
    let disk = at_mut(&mut v, "storage.disks.0");
    let partitions = at_mut(disk, "partitions").as_array_mut().unwrap();
    let n = partitions.len() + 1;
    partitions.push(json(&format!(
        r#"{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "start_lba": {at}, "end_lba": {}, "sectors": {sectors}, "start_bytes": {}, "size_bytes": {}, "type": "21686148-6449-6e6f-744e-656564454649", "type_name": "BIOS boot", "uuid": "bc000000-0000-4000-8000-0000000000bb", "partlabel": "bios", "attributes": "0x0000000000000000", "attribute_flags": [], "links": [], "holders": [], "mounted_at": [], "content": null}}"#,
        at + sectors - 1,
        at * 512,
        sectors * 512
    )));
    let boot_code = json(&format!(
        r#"{{"kind": "grub2", "first_bytes": "eb639000000000000000000000000000", "grub_core_lba": {at}, "grub_boot_drive": "0xff", "grub_core_present": {core}, "grub_core_in": "partition"}}"#
    ));
    disk.put("boot_code", boot_code);
    v
}

/// cmds2-3, B5 (option 3): such a disk, restored by an arm that writes no BIOS
/// GRUB, gets a WARNING that it boots by UEFI only and how to install GRUB for
/// BIOS by hand; nothing that a stage runs changes.
#[test]
fn a_disk_that_boots_by_bios_too_is_warned_of_when_its_bios_code_isnt_written() {
    // autorewritten
    let by_bios_too = "boots by BIOS too";
    for (guest, at, sectors, install) in UEFI_ONLY {
        let b = built_from(&with_bios_boot(guest, at, sectors, true), &[]);
        let mut warnings = b.notes.clone();
        warnings.retain(|n| n.contains(by_bios_too));
        assert_eq!(warnings.len(), 1, "{guest}: {:#?}", b.notes);
        assert_starts!(
            warnings,
            "WARNING: vda boots by BIOS too (GRUB's core is in its BIOS boot partition, vda",
            "{guest}"
        );
        for want in [
            "this restore writes no BIOS boot code, so /dev/vdb boots by UEFI only",
            &format!("`{install} --target=i386-pc /dev/vdb` in a chroot of the restored system"),
        ] {
            assert_has!(warnings[0], want, "{guest}");
        }

        let no_core = built_from(&with_bios_boot(guest, at, sectors, false), &[]);
        assert_lacks!(no_core.notes, by_bios_too, "{guest}");
        assert_eq!(every_step(&b), every_step(&no_core), "{guest}");
        assert_eq!(b.problems, no_core.problems, "{guest}");
    }
}

/// An arm that writes the BIOS GRUB (`AnduinOS`, the transactional one,
/// `TrueNAS`), and a BIOS source.
#[test]
fn a_disk_whose_bios_code_is_written_is_not_warned_of() {
    for guest in ["anduinos2", "microos", "truenas25", "rocky10-lvm"] {
        let b = built_from(&corpus_json(guest), &[]);
        assert_lacks!(b.notes, "boots by BIOS too", "{guest}");
    }
}

/// cmds2-3: the partition stage blanks such a disk's start, so the boot stage
/// must write the i386-pc boot code again, as it does for `AnduinOS`
/// (`anduinos_bios_install_too`).
#[test]
#[ignore = "cmds2-3: a UEFI+BIOS disk gets no BIOS boot code back"]
fn a_disk_that_boots_by_bios_too_gets_its_bios_boot_code_back() {
    // autorewritten
    let mut lost = vec![];
    for (guest, at, sectors, install) in UEFI_ONLY {
        let mut v = with_bios_boot(guest, at, sectors, true);
        let platforms = vec!["i386-pc", "x86_64-efi"];
        set(&mut v, "boot.grub.installed_platforms", platforms);
        let b = built_from(&v, &[]);
        // The partition table has the BIOS boot partition.
        let partition = text(b.stage(Stage::Partition)).to_ascii_uppercase();
        let bios_boot = "21686148-6449-6E6F-744E-656564454649";
        assert_has!(partition, bios_boot, "{guest}");
        let boot = boot_text(&b);
        let written = boot.lines().any(|l| {
            l.contains(install) && l.contains("--target=i386-pc") && l.ends_with(" /dev/vdb")
        });
        if !written && b.problems.is_empty() {
            lost.push(format!(
                "{guest}: no {install} --target=i386-pc and no problem\nboot stage:\n{boot}notes: {:?}",
                b.notes
            ));
        }
    }
    assert_empty!(lost);
}

/// r2fields-8: Debian on BIOS with GRUB in the root partition (debconf's
/// `install_devices` /dev/vda1) and a generic MBR that chainloads it: that
/// grub-install needs --force (blocklists), and the MBR's code is written
/// again, or load says that it isn't.
#[test]
#[ignore = "r2fields-8: GRUB in a partition with a generic MBR gets no boot code"]
fn audit_r2fields8_grub_in_a_partition_boots_again() {
    // autorewritten
    let mut v = corpus("debian13");
    let answers = at_mut(&mut v, "boot.grub.debconf");
    answers.put("grub-pc/install_devices", "/dev/vda1");
    let disk = at_mut(&mut v, "storage.disks.0");
    // 440 bytes of another loader's MBR, under the key write-table reads.
    let code = "M8CO0LwA".repeat(55) + "M8CO0Lw=";
    let mbr =
        format!(r#"{{"kind": "unknown", "first_bytes": "33c08ed0bc00", "code_b64": "{code}"}}"#);
    set(disk, "boot_code", json(&mbr));
    set(disk, "partitions.0.boot_code", json(r#"{"kind": "grub2"}"#));
    let b = built_on(&v, &[("vda", "sdq")], &[]);
    assert_empty!(b.problems);

    let commands = every_command(&b);
    let has = |line: &str, word: &str| line.split_whitespace().any(|w| w == word);
    let install = commands
        .lines()
        .find(|l| l.contains("grub-install ") && has(l, "/dev/sdq1"))
        .unwrap_or_else(|| panic!("no grub-install on sdq1: {commands}"));
    let mut wrong = vec![];
    if !has(install, "--force") {
        wrong.push(format!(
            "grub-install on a partition without --force: {install}"
        ));
    }
    // A step that writes boot code onto the whole disk (not the zeroing).
    let on_the_disk = |l: &str| {
        let mut words = l.split(|c: char| c.is_whitespace() || c == '=' || c == '\'');
        words.any(|w| w == "/dev/sdq") && !l.contains("if=/dev/zero")
    };
    let is_boot_code = |l: &str| {
        let names = ["bs=440", "count=440", "mbr", "boot-code", "bootcode"];
        names.iter().any(|name| l.contains(name))
    };
    let written = commands.lines().any(|l| on_the_disk(l) && is_boot_code(l));
    if !written && !told(&b, |m| m.contains("MBR") || m.contains("boot code")) {
        wrong.push("the MBR's code is neither written nor spoken of".to_string());
    }
    assert_empty!(wrong, "notes {:?}\n{commands}", b.notes);
}
