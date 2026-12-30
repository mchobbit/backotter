//! Tests of commands/slackware.rs.

use super::{
    age, built_from, corpus_json, fakes, run_steps, shells, stopped_anywhere_and_run_again,
};
use crate::load::commands::cmd::Cmd;
use crate::load::commands::slackware::{
    WHICH_DIR, boot_name_of, class_disk, disk_class, kernel_dev_path, md_name,
};
use crate::load::commands::{Built, build};
use crate::load::layout::Layout;
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage};

/// Slackware's device names: /dev/md/N is /dev/mdN (load assembles
/// /dev/md/0, the kernel boots it as /dev/md0); links aren't names.
#[test]
fn slackware_md_names() {
    assert_eq!(md_name("/dev/md/0"), "/dev/md0");
    assert_eq!(md_name("/dev/md/127"), "/dev/md127");
    assert_eq!(md_name("/dev/md/root"), "/dev/md/root");
    assert_eq!(md_name("/dev/md0"), "/dev/md0");
    assert!(
        kernel_dev_path("/dev/md0") && kernel_dev_path("/dev/md/0") && kernel_dev_path("/dev/vda2")
    );
    assert!(
        !kernel_dev_path("/dev/disk/by-id/virtio-x")
            && !kernel_dev_path("/dev/mapper/root")
            && !kernel_dev_path("/dev/md/root")
            && !kernel_dev_path("UUID=x")
    );
}

/// The names disks have at boot (decision 5, option (d)): each class by
/// itself, the targets' places in the kernel's order, the letters past z.
#[test]
fn boot_names() {
    assert_eq!(disk_class("vda"), Some(("vd", 0, String::new())));
    assert_eq!(disk_class("sdab"), Some(("sd", 27, String::new())));
    assert_eq!(disk_class("xvdb"), Some(("xvd", 1, String::new())));
    assert_eq!(disk_class("nvme1n2"), Some(("nvme", 1, "n2".into())));
    assert_eq!(disk_class("mmcblk0"), Some(("mmcblk", 0, String::new())));
    for n in [
        "md0",
        "dm-0",
        "loop0",
        "nvme0n1p2",
        "mmcblk0boot0",
        "sda1",
        "vd",
    ] {
        assert_eq!(disk_class(n), None, "{n}");
    }
    for n in ["vda", "vdz", "vdaa", "sdab", "nvme3n1", "mmcblk2"] {
        let (c, p, r) = disk_class(n).unwrap();
        assert_eq!(class_disk(c, p, &r), n);
    }
    // The rescue's vda is no target: vdb is the first.
    assert_eq!(boot_name_of("vdb", &["vdb"]).as_deref(), Some("vda"));
    assert_eq!(boot_name_of("vdc", &["vdb", "vdc"]).as_deref(), Some("vdb"));
    assert_eq!(
        boot_name_of("vdaa", &["vdz", "vdaa"]).as_deref(),
        Some("vdb")
    );
    // Another class doesn't count.
    assert_eq!(boot_name_of("sdq", &["vdb", "sdq"]).as_deref(), Some("sda"));
    assert_eq!(
        boot_name_of("nvme1n1", &["nvme1n1", "sda"]).as_deref(),
        Some("nvme0n1")
    );
    assert_eq!(boot_name_of("md0", &["md0"]), None);
    // Named by where they are attached, not as found: kept.
    assert_eq!(
        boot_name_of("mmcblk1", &["mmcblk1"]).as_deref(),
        Some("mmcblk1")
    );
    assert_eq!(boot_name_of("xvdb", &["xvdb"]).as_deref(), Some("xvdb"));
    assert_eq!(boot_name_of("hdc", &["hdc"]).as_deref(), Some("hdc"));
}

/// bs1-slackware-current (nvme0n1) as if it were on sda, the target an
/// `NVMe` disk: a class change, refused for every name with why; onto
/// another `NVMe` controller's disk, the target's only one, no problem.
#[test]
fn slackware_class_change_refused() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/bs1-slackware-current/src.json"
    ))
    .unwrap();
    let plan = |json: &str, from: &str, to: &str| {
        let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".into()]) else {
            unreachable!()
        };
        build(
            &l,
            &o,
            &Mapping {
                pairs: vec![(from.into(), to.into())],
                ..Mapping::default()
            },
        )
    };
    let names = |b: &Built| {
        b.problems
            .iter()
            .filter(|p| p.starts_with("Slackware: ") && p.contains(" names /dev/"))
            .cloned()
            .collect::<Vec<_>>()
    };
    let b = plan(&j, "nvme0n1", "nvme1n1");
    assert!(names(&b).is_empty(), "{:?}", b.problems);
    let sd = j.replace("nvme0n1p", "sda").replace("nvme0n1", "sda");
    let b = plan(&sd, "sda", "nvme0n1");
    let p = names(&b);
    assert!(p.iter().any(|p| p.starts_with("Slackware: fstab's / names /dev/sda2, which is /dev/nvme0n1p2 here, on a disk of the nvme class, where the source's was of the sd class, so the restored kernel will call it /dev/nvme0n1p2, not /dev/sda2; the restored initrd mounts / by the name it was made with")), "{p:?}");
    assert!(!p.is_empty() && p.iter().all(|p| p.ends_with(": restore onto sd disks in the source's order (a future opt-in to rewrite them, --rename-devices, isn't built)")), "{p:?}");
}

/// Slackware's mkinitrd between the step that keeps /etc/ld.so.cache, the
/// aux-cache, their directories' times and the tree's /dev, and those that
/// put them back: stopped anywhere and run again, the tree is as after one
/// run.  With SOURCE_HAS them, or none.  MOUNTED_LATE: from what a run with
/// neither /var nor /boot mounted left, stopped after mkinitrd.
fn slackware_stopped_anywhere(name: &str, source_has: bool, mounted_late: bool) {
    if std::process::Command::new("bash")
        .args(["-c", "true"])
        .output()
        .is_err()
    {
        eprintln!("skipped: no bash");
        return;
    }
    let t = crate::testutil::TempDir::new(&format!("slackware-again-{name}"));
    let (root, run) = (t.path().join("target"), t.path().join("run"));
    // Made for a kernel more than is there: mkinitrd makes it again.
    let j = corpus_json("slackware15-uefi")
        .replace("mkinitrd -c -k 5.15.19 ", "mkinitrd -c -k 5.15.18:5.15.19 ");
    let b = built_from(&j, &["--target", root.to_str().unwrap()]);
    // From the step that keeps them to the one that puts them back.
    let boot = b.stage(Stage::Boot);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let is = |c: &Cmd| c.argv.iter().any(|a| a.contains("/slackware-initrd"));
    let (first, last) = (
        boot.iter().position(is).unwrap(),
        boot.iter().rposition(is).unwrap(),
    );
    let steps: Vec<String> = boot[first..=last]
        .iter()
        .map(|c| match &c.argv[..] {
            [sh, _, script] if sh == "sh" => script.clone(),
            argv => argv.join(" "),
        })
        .map(|s| s.replace(RUN_DIR, run.to_str().unwrap()))
        .collect();
    assert!(
        steps.len() == 4 && steps[1].contains(" mkinitrd -c -k "),
        "{steps:?}"
    );
    let r = root.display();
    // mkinitrd: its tree's /dev from the rescue's disks, then ldconfig,
    // which makes its own directory in /var/cache, but not that.
    let chroot = format!(
        r#"r={r}
case "$2" in
mkinitrd) rm -rf $r/boot/initrd-tree/dev; mkdir -p $r/boot/initrd-tree/dev
  echo rescue > $r/boot/initrd-tree/dev/vdb; echo rescue > $r/boot/initrd.gz
  [ ! -d $r/var/cache ] || mkdir -p $r/var/cache/ldconfig
  for f in etc/ld.so.cache var/cache/ldconfig/aux-cache; do
    [ ! -d $r/${{f%/*}} ] || {{ echo rescue > $r/$f~; mv $r/$f~ $r/$f; }}
  done ;;
*) cat $r/boot/initrd-tree/dev/* > $r/boot/initrd.gz ;;
esac"#
    );
    let bin = fakes(t.path(), &[("chroot", chroot)]);
    const ALL: [&str; 3] = [
        "etc/ld.so.cache",
        "var/cache/ldconfig/aux-cache",
        "boot/initrd-tree/dev/vda",
    ];
    let tree = || {
        let _ = std::fs::remove_dir_all(&root);
        for d in ["etc", "var/cache", "boot/initrd-tree"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        for f in ALL.iter().filter(|_| source_has) {
            let p = root.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, format!("the source's {f}")).unwrap();
            age(&p);
        }
        for d in ["etc", "var/cache/ldconfig"] {
            if root.join(d).exists() {
                age(&root.join(d));
            }
        }
    };
    let mv = |from: &str, to: &str| std::fs::rename(root.join(from), root.join(to)).unwrap();
    let fresh = || {
        tree();
        if mounted_late {
            for d in ["var", "boot"] {
                mv(d, &format!("{d}.fs"));
                std::fs::create_dir(root.join(d)).unwrap();
            }
            assert!(run_steps(&steps, &bin, Some((steps.len() - 1, 0))));
            for d in ["var", "boot"] {
                mv(d, &format!("{d}.under"));
                mv(&format!("{d}.fs"), d);
            }
        }
    };
    let state = || {
        let mut s = String::new();
        for f in ALL
            .iter()
            .chain(&["boot/initrd-tree/dev/vdb", "boot/initrd.gz"])
        {
            s += &format!("{f}: {:?}\n", std::fs::read_to_string(root.join(f)).ok());
        }
        for f in ["etc", "var/cache/ldconfig", ALL[0], ALL[1]] {
            let old = std::fs::metadata(root.join(f))
                .ok()
                .map(|m| m.modified().unwrap());
            s += &format!("{f}: {old:?}\n");
        }
        s
    };
    tree();
    let was = state();
    stopped_anywhere_and_run_again(name, &steps, &bin, &run, &fresh, &state);
    // And that one run is the source's, but for the image.
    let now = state();
    let of = |s: &str| {
        let not = |l: &&str| !l.contains("initrd");
        s.lines()
            .filter(not)
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(of(&now), of(&was), "{name}");
    assert_eq!(
        now.contains("boot/initrd.gz: Some(\"the source's"),
        source_has,
        "{name}: {now}"
    );
    // The put-back alone, by hand, removes nothing that was restored.
    if mounted_late && source_has {
        std::fs::remove_dir_all(&run).unwrap();
        std::fs::create_dir_all(&run).unwrap();
        fresh();
        assert!(!run_steps(&steps[steps.len() - 1..], &bin, None));
        assert_eq!(of(&state()), of(&was), "{name}: by hand");
    }
}

#[test]
fn slackwares_library_cache_survives_a_stop_anywhere() {
    slackware_stopped_anywhere("all", true, false);
}

#[test]
fn slackwares_having_no_library_cache_survives_a_stop_anywhere() {
    slackware_stopped_anywhere("nothing", false, false);
}

/// The first run had neither /var nor /boot mounted: what is there of the
/// source's once they are is kept, never removed as what mkinitrd made.
#[test]
fn slackwares_library_cache_survives_a_stop_anywhere_with_var_mounted_late() {
    slackware_stopped_anywhere("late", true, true);
}

#[test]
fn slackwares_having_no_library_cache_survives_with_var_mounted_late() {
    slackware_stopped_anywhere("late-nothing", false, true);
}

/// `WHICH_DIR` says the same of a directory whatever the time zone, and its
/// device and inode where `stat` has no birth time for it: 0, - or, busybox's,
/// a letter.
#[test]
fn a_directory_is_told_by_its_inode_and_birth_or_device() {
    let t = crate::testutil::TempDir::new("which-dir");
    let dir = t.path().join("a b");
    std::fs::create_dir(&dir).unwrap();
    let says = |sh: &[&str], bin: &str, dir: &std::path::Path, tz: &str| {
        let o = std::process::Command::new(sh[0])
            .args(&sh[1..])
            .args(["-c", &format!("{WHICH_DIR}w \"$1\""), "sh"])
            .arg(dir)
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .env("TZ", tz)
            .output()
            .unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
        String::from_utf8(o.stdout).unwrap()
    };
    let real = fakes(t.path(), &[]);
    for sh in shells() {
        let utc = says(&sh, &real, &dir, "UTC0");
        assert_eq!(utc, says(&sh, &real, &dir, "JST-9"), "{sh:?}");
        assert_ne!(utc, says(&sh, &real, t.path(), "UTC0"), "{sh:?}");
        assert_eq!(
            says(&sh, &real, &t.path().join("none"), "UTC0"),
            "\n",
            "{sh:?}"
        );
        for (birth, want) in [
            ("1766707200", "7 1766707200\n"),
            ("0", "3 7\n"),
            ("-", "3 7\n"),
            ("W", "3 7\n"),
        ] {
            let stat = format!("case $2 in '%d %i') echo 3 7 ;; *) echo '7 {birth}' ;; esac");
            let bin = fakes(t.path(), &[("stat", stat)]);
            assert_eq!(says(&sh, &bin, &dir, "UTC0"), want, "{sh:?}: {birth}");
        }
    }
}
