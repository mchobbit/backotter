//! Tests of commands/slackware.rs: the names its disks have at boot, and
//! what its mkinitrd leaves behind.

use super::{
    age, built_from, built_on, corpus_json, fakes, has_bash, mtime, out_of, renamed_all, run_steps,
    shells, stopped_anywhere_and_run_again,
};
use crate::load::commands::cmd::Cmd;
use crate::load::commands::slackware::{
    WHICH_DIR, boot_name_of, class_disk, disk_class, kernel_dev_path, md_name,
};
use crate::load::{RUN_DIR, Stage};
use crate::testutil::TempDir;
use std::path::{Path, PathBuf};
use std::process::Command;

// Device names.

/// load assembles /dev/md/0, and the kernel boots it as /dev/md0.
#[test]
fn a_numbered_array_goes_by_the_kernels_name() {
    for (path, name) in [
        ("/dev/md/0", "/dev/md0"),
        ("/dev/md/127", "/dev/md127"),
        ("/dev/md/root", "/dev/md/root"),
        ("/dev/md0", "/dev/md0"),
    ] {
        assert_eq!(md_name(path), name, "{path}");
    }
}

#[test]
fn a_link_isnt_a_kernels_name() {
    // autorewritten
    for path in ["/dev/md0", "/dev/md/0", "/dev/vda2"] {
        assert!(kernel_dev_path(path), "{path}");
    }
    for path in [
        "/dev/disk/by-id/virtio-x",
        "/dev/mapper/root",
        "/dev/md/root",
        "UUID=x",
    ] {
        assert!(!kernel_dev_path(path), "{path}");
    }
}

#[test]
fn a_disks_name_has_a_class_a_place_and_a_rest() {
    // autorewritten
    for (name, class, place, rest) in [
        ("vda", "vd", 0, ""),
        ("vdz", "vd", 25, ""),
        ("vdaa", "vd", 26, ""),
        ("sdab", "sd", 27, ""),
        ("xvdb", "xvd", 1, ""),
        ("nvme1n2", "nvme", 1, "n2"),
        ("nvme3n1", "nvme", 3, "n1"),
        ("mmcblk0", "mmcblk", 0, ""),
        ("mmcblk2", "mmcblk", 2, ""),
    ] {
        assert_eq!(disk_class(name), Some((class, place, rest.into())));
        assert_eq!(class_disk(class, place, rest), name, "and back");
    }
}

#[test]
fn a_partition_or_a_virtual_device_has_no_disk_class() {
    // autorewritten
    for name in [
        "md0",
        "dm-0",
        "loop0",
        "nvme0n1p2",
        "mmcblk0boot0",
        "sda1",
        "vd",
    ] {
        assert_eq!(disk_class(name), None, "{name}");
    }
}

/// The kernel names the disks of a class in their order, the targets being
/// all there is at boot (decision 5, option (d)).
#[test]
fn a_disks_name_at_boot_is_its_place_among_the_targets() {
    // autorewritten
    for (disk, targets, at_boot) in [
        // The rescue system's vda is no target.
        ("vdb", &["vdb"][..], Some("vda")),
        ("vdc", &["vdb", "vdc"], Some("vdb")),
        ("vdaa", &["vdz", "vdaa"], Some("vdb")),
        // Another class doesn't count.
        ("sdq", &["vdb", "sdq"], Some("sda")),
        ("nvme1n1", &["nvme1n1", "sda"], Some("nvme0n1")),
        // Named by where they are attached, not as found.
        ("mmcblk1", &["mmcblk1"], Some("mmcblk1")),
        ("xvdb", &["xvdb"], Some("xvdb")),
        ("hdc", &["hdc"], Some("hdc")),
        ("md0", &["md0"], None),
    ] {
        let name = boot_name_of(disk, targets);
        assert_eq!(name.as_deref(), at_boot, "{disk} of {targets:?}");
    }
}

// A restore onto a disk of another class.

/// The problems of the restore of DUMP (bs1-slackware-current's) onto disk
/// TO that are about a /dev name.
fn device_name_problems(dump: &str, from: &str, to: &str) -> Vec<String> {
    let b = built_on(dump, &[(from, to)], &[]);
    let about_a_name = |p: &String| p.starts_with("Slackware: ") && p.contains(" names /dev/");
    b.problems
        .iter()
        .filter(|p| about_a_name(p))
        .cloned()
        .collect()
}

#[test]
fn another_nvme_controllers_disk_keeps_the_name() {
    let dump = corpus_json("bs1-slackware-current");
    assert_empty!(device_name_problems(&dump, "nvme0n1", "nvme1n1"));
}

#[test]
fn a_disk_of_another_class_is_refused_for_every_name() {
    // autorewritten
    let nvme = corpus_json("bs1-slackware-current");
    let sd = renamed_all(&nvme, &[("nvme0n1p", "sda"), ("nvme0n1", "sda")]);
    let problems = device_name_problems(&sd, "sda", "nvme0n1");
    assert_starts!(
        problems,
        "Slackware: fstab's / names /dev/sda2, which is /dev/nvme0n1p2 here, on a disk of the nvme class, where the source's was of the sd class, so the restored kernel will call it /dev/nvme0n1p2, not /dev/sda2; the restored initrd mounts / by the name it was made with"
    );
    for p in &problems {
        assert!(p.ends_with(": restore onto sd disks in the source's order (a future opt-in to rewrite them, --rename-devices, isn't built)"), "{p}");
    }
}

// mkinitrd, stopped anywhere and run again.

/// What mkinitrd changes besides the image, and the steps around it keep.
const KEPT: [&str; 3] = [
    "etc/ld.so.cache",
    "var/cache/ldconfig/aux-cache",
    "boot/initrd-tree/dev/vda",
];

/// The restored system's tree around Slackware's mkinitrd.
struct Restored {
    root: PathBuf,
    /// Whether the source had the files of `KEPT`.
    source_has: bool,
}

impl Restored {
    /// The tree as the restore left it, with the source's old times.
    fn make(&self) {
        // autorewritten
        let _ = std::fs::remove_dir_all(&self.root);
        for d in ["etc", "var/cache", "boot/initrd-tree"] {
            std::fs::create_dir_all(self.root.join(d)).unwrap();
        }
        for f in KEPT.iter().filter(|_| self.source_has) {
            let p = self.root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, format!("the source's {f}")).unwrap();
            age(&p);
        }
        for d in ["etc", "var/cache/ldconfig"].map(|d| self.root.join(d)) {
            if d.exists() {
                age(&d);
            }
        }
    }

    /// The tree after a run stopped past mkinitrd with neither /var nor
    /// /boot mounted, and both mounted since.
    fn make_with_late_mounts(&self, steps: &[String], bin: &str) {
        // autorewritten
        let mv = |from: String, to: String| {
            std::fs::rename(self.root.join(from), self.root.join(to)).unwrap();
        };
        self.make();
        for d in ["var", "boot"] {
            mv(d.into(), format!("{d}.fs"));
            std::fs::create_dir(self.root.join(d)).unwrap();
        }
        assert!(run_steps(steps, bin, Some((steps.len() - 1, 0))));
        for d in ["var", "boot"] {
            mv(d.into(), format!("{d}.under"));
            mv(format!("{d}.fs"), d.into());
        }
    }

    /// The files' texts and the times that must stay, a line each.
    fn state(&self) -> String {
        // autorewritten
        let made = ["boot/initrd-tree/dev/vdb", "boot/initrd.gz"];
        let texts = KEPT.iter().chain(&made).map(|f| {
            let text = std::fs::read_to_string(self.root.join(f)).ok();
            format!("{f}: {text:?}\n")
        });
        let timed = ["etc", "var/cache/ldconfig", KEPT[0], KEPT[1]];
        let times = timed.iter().map(|f| {
            let p = self.root.join(f);
            format!("{f}: {:?}\n", p.exists().then(|| mtime(&p)))
        });
        texts.chain(times).collect()
    }

    /// `state` without the image and its tree, which mkinitrd makes anew.
    fn state_but_the_image(&self) -> Vec<String> {
        let state = self.state();
        let lines = state.lines().filter(|l| !l.contains("initrd"));
        lines.map(str::to_string).collect()
    }

    /// A chroot whose mkinitrd fills its tree's /dev from the rescue
    /// system's disks, then runs ldconfig, which makes its own directory in
    /// /var/cache, but not /var/cache.
    fn chroot(&self) -> String {
        // autorewritten
        let r = self.root.display();
        format!(
            r#"r={r}
case "$2" in
mkinitrd) rm -rf "${{r:?}}/boot/initrd-tree/dev"; mkdir -p $r/boot/initrd-tree/dev
  echo rescue > $r/boot/initrd-tree/dev/vdb; echo rescue > $r/boot/initrd.gz
  [ ! -d $r/var/cache ] || [ -d $r/var/cache/ldconfig ] || mkdir $r/var/cache/ldconfig
  for f in etc/ld.so.cache var/cache/ldconfig/aux-cache; do
    [ ! -d $r/${{f%/*}} ] || {{ echo rescue > $r/$f~; mv $r/$f~ $r/$f; }}
  done ;;
*) cat $r/boot/initrd-tree/dev/* > $r/boot/initrd.gz ;;
esac"#
        )
    }
}

/// The plan's steps from the one that keeps the files of `KEPT` to the one
/// that puts them back, mkinitrd between them, as lines for a shell, with
/// load's run directory at RUN.
fn mkinitrd_steps(root: &Path, run: &Path) -> Vec<String> {
    // autorewritten
    // Made for a kernel more than is there: mkinitrd makes it again.
    let dump = renamed_all(
        &corpus_json("slackware15-uefi"),
        &[(" -k 5.15.19 ", " -k 5.15.18:5.15.19 ")],
    );
    let b = built_from(&dump, &["--target", root.to_str().unwrap()]);
    assert_empty!(b.problems);
    let boot = b.stage(Stage::Boot);
    let keeps = |c: &Cmd| c.argv.iter().any(|a| a.contains("/slackware-initrd"));
    let first = boot.iter().position(keeps).unwrap();
    let last = boot.iter().rposition(keeps).unwrap();
    let line = |c: &Cmd| match &c.argv[..] {
        [sh, _, script] if sh == "sh" => script.clone(),
        argv => argv.join(" "),
    };
    let at_run = |line: String| line.replace(RUN_DIR, run.to_str().unwrap());
    let steps: Vec<String> = boot[first..=last].iter().map(line).map(at_run).collect();
    assert_eq!(steps.len(), 4, "{steps:?}");
    assert_has!(steps[1], " mkinitrd -c -k ");
    steps
}

/// Stopped anywhere and run again, the tree is as after one run: the
/// source's, but for the image.
fn mkinitrd_survives_a_stop_anywhere(name: &str, source_has: bool, late_mounts: bool) {
    // autorewritten
    if !has_bash() {
        return;
    }
    let t = TempDir::new(&format!("slackware-again-{name}"));
    let run = t.path().join("run");
    let root = t.path().join("target");
    let tree = Restored { root, source_has };
    let steps = mkinitrd_steps(&tree.root, &run);
    let bin = fakes(t.path(), &[("chroot", tree.chroot())]);
    tree.make();
    let restored = tree.state_but_the_image();
    // The tree and the run directory are made once, and copied for each stop:
    // a stopped run is slow to make.
    let kept = t.path().join("kept");
    let copy = |from: &Path, to: &Path| {
        std::fs::create_dir_all(to).unwrap();
        let mut cp = Command::new("cp");
        let done = cp.arg("-a").arg(from.join(".")).arg(to).status().unwrap();
        assert!(done.success(), "{name}");
    };
    if late_mounts {
        std::fs::create_dir_all(&run).unwrap();
        tree.make_with_late_mounts(&steps, &bin);
        copy(&tree.root, &kept.join("target"));
        copy(&run, &kept.join("run"));
    }
    let fresh = || {
        if late_mounts {
            std::fs::remove_dir_all(&tree.root).unwrap();
            copy(&kept.join("target"), &tree.root);
            copy(&kept.join("run"), &run);
        } else {
            tree.make();
        }
    };
    stopped_anywhere_and_run_again(name, &steps, &bin, &run, &fresh, &|| tree.state());
    assert_eq!(tree.state_but_the_image(), restored, "{name}");
    let of_the_sources_disks = tree.state().contains("boot/initrd.gz: Some(\"the source's");
    assert_eq!(of_the_sources_disks, source_has, "{name}: {}", tree.state());
    // The put-back alone, by hand, removes nothing that was restored.
    if late_mounts && source_has {
        std::fs::remove_dir_all(&run).unwrap();
        std::fs::create_dir_all(&run).unwrap();
        fresh();
        assert!(!run_steps(&steps[steps.len() - 1..], &bin, None));
        assert_eq!(tree.state_but_the_image(), restored, "{name}: by hand");
    }
}

#[test]
fn the_library_cache_survives_a_stop_anywhere() {
    mkinitrd_survives_a_stop_anywhere("all", true, false);
}

#[test]
fn having_no_library_cache_survives_a_stop_anywhere() {
    mkinitrd_survives_a_stop_anywhere("nothing", false, false);
}

/// The first run had neither /var nor /boot mounted: what is there of the
/// source's once they are is kept, never removed as what mkinitrd made.
#[test]
fn the_library_cache_survives_var_and_boot_mounted_late() {
    mkinitrd_survives_a_stop_anywhere("late", true, true);
}

#[test]
fn having_no_library_cache_survives_var_and_boot_mounted_late() {
    mkinitrd_survives_a_stop_anywhere("late-nothing", false, true);
}

// WHICH_DIR: which directory it is, in a line.

/// What `WHICH_DIR` says of DIR, run by the shell SH in time zone TZ.
fn which_dir(sh: &[&str], bin: &str, dir: &Path, tz: &str) -> String {
    // autorewritten
    let o = Command::new(sh[0])
        .args(&sh[1..])
        .args(["-c", &format!("{WHICH_DIR}w \"$1\""), "sh"])
        .arg(dir)
        .env("PATH", format!("{bin}:/usr/bin:/bin"))
        .env("TZ", tz)
        .output()
        .unwrap();
    assert_ran!(o);
    assert_empty!(o.stderr);
    out_of(&o)
}

#[test]
fn a_directory_is_told_apart_whatever_the_time_zone() {
    // autorewritten
    let t = TempDir::new("which-dir");
    let dir = t.path().join("a b");
    std::fs::create_dir(&dir).unwrap();
    let bin = fakes(t.path(), &[]);
    for sh in shells() {
        let it = which_dir(&sh, &bin, &dir, "UTC0");
        assert_eq!(it, which_dir(&sh, &bin, &dir, "JST-9"), "{sh:?}");
        assert_ne!(it, which_dir(&sh, &bin, t.path(), "UTC0"), "{sh:?}");
        let none = which_dir(&sh, &bin, &t.path().join("none"), "UTC0");
        assert_eq!(none, "\n", "{sh:?}");
    }
}

/// Where `stat` has no birth time, it says 0, - or, busybox's, a letter:
/// then the device and the inode tell.
#[test]
fn a_directory_is_told_by_its_inode_and_birth_or_device() {
    // autorewritten
    let t = TempDir::new("which-dir-birth");
    for (birth, want) in [
        ("1766707200", "7 1766707200\n"),
        ("0", "3 7\n"),
        ("-", "3 7\n"),
        ("W", "3 7\n"),
    ] {
        let stat = format!("case $2 in '%d %i') echo 3 7 ;; *) echo '7 {birth}' ;; esac");
        let bin = fakes(t.path(), &[("stat", stat)]);
        for sh in shells() {
            assert_eq!(
                which_dir(&sh, &bin, t.path(), "UTC0"),
                want,
                "{sh:?}: {birth}"
            );
        }
    }
}
