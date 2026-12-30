//! Tests of commands/scripts.rs: the boot stage's longer scripts, really run
//! over a small tree, $R in place of the chroot's /, with fake programs in
//! place of the ones that make an initramfs.
//!
//! Here: what these tests share, dracut-rebuild and update-initramfs.  By
//! script: `scripts_dracut` (dracut for each kernel, or for one image),
//! `scripts_crypttab` (the same, with the image's crypttab lines),
//! `scripts_swapsview` (`CRYPT_SWAPS_VIEW`) and `scripts_kaos` (`KAOS_DRACUT`).

use super::{age, err_of, fakes, mtime, out_of, run_script_in, shells, signals};
use crate::load::commands::scripts::{DRACUT_REBUILD_RESUME, UPDATE_INITRAMFS_RESUME};
use crate::testutil::TempDir;
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The first of `shells`, where one is enough.
pub(super) const SH: &[&str] = &["/bin/sh"];

/// How a script ended, and what it said.
#[derive(Debug, PartialEq)]
pub(super) struct Ran {
    pub(super) status: Option<i32>,
    pub(super) out: String,
    pub(super) err: String,
}

pub(super) fn ran(status: i32, out: &str, err: &str) -> Ran {
    Ran {
        status: Some(status),
        out: out.into(),
        err: err.into(),
    }
}

/// A restored system that a script runs in: `root` is its $R.
pub(super) struct System {
    pub(super) dir: TempDir,
    pub(super) root: PathBuf,
}

impl System {
    /// One with FILES, all empty.
    pub(super) fn new(name: &str, files: &[&str]) -> Self {
        let dir = TempDir::new(name);
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let system = Self { dir, root };
        for f in files {
            system.write(f, "");
        }
        system
    }

    pub(super) fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    pub(super) fn has(&self, path: &str) -> bool {
        self.at(path).symlink_metadata().is_ok()
    }

    pub(super) fn read(&self, path: &str) -> String {
        let text = std::fs::read_to_string(self.at(path));
        text.unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    pub(super) fn write(&self, path: &str, text: &str) {
        let p = self.at(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    pub(super) fn remove(&self, path: &str) {
        let p = self.at(path);
        if p.is_dir() {
            std::fs::remove_dir_all(p).unwrap();
        } else {
            std::fs::remove_file(p).unwrap();
        }
    }

    pub(super) fn mode(&self, path: &str) -> u32 {
        std::fs::metadata(self.at(path)).unwrap().mode() & 0o7777
    }

    pub(super) fn set_mode(&self, path: &str, mode: u32) {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(self.at(path), mode).unwrap();
    }

    pub(super) fn mtime(&self, path: &str) -> SystemTime {
        mtime(&self.at(path))
    }

    /// `fakes` for this system's scripts.
    pub(super) fn fakes(&self, programs: &[(&str, &str)]) -> String {
        let programs: Vec<_> = programs
            .iter()
            .map(|(n, b)| (*n, (*b).to_string()))
            .collect();
        fakes(self.dir.path(), &programs)
    }

    /// `fakes` for a PATH of its own, with the shells and these real TOOLS.
    pub(super) fn fakes_and_only(&self, programs: &[(&str, &str)], tools: &[&str]) -> String {
        // autorewritten
        let bin = self.fakes(programs);
        for tool in [&["sh", "bash", "busybox"], tools].concat() {
            let places = ["/usr/bin", "/bin"].map(|d| Path::new(d).join(tool));
            match places.iter().find(|p| p.exists()) {
                Some(real) => symlink(real, Path::new(&bin).join(tool)).unwrap(),
                None => assert!(["bash", "busybox"].contains(&tool), "no {tool}"),
            }
        }
        bin
    }

    pub(super) fn temporary_files(&self) -> usize {
        std::fs::read_dir(self.dir.path().join("tmp"))
            .unwrap()
            .count()
    }

    pub(super) fn output(&self, sh: &[&str], script: &str, bin: &str, path: Option<&str>) -> Ran {
        let tmp = self.dir.path().join("tmp");
        let o = run_script_in(sh, script, bin, &self.root, &tmp, path);
        Ran {
            status: o.status.code(),
            out: out_of(&o),
            err: err_of(&o),
        }
    }

    /// SCRIPT run by SH with the programs of BIN first in PATH.  However it
    /// ends, it leaves no temporary file.
    #[track_caller]
    pub(super) fn run(&self, sh: &[&str], script: &str, bin: &str) -> Ran {
        let ran = self.output(sh, script, bin, None);
        assert_eq!(self.temporary_files(), 0, "temporary files left: {ran:?}");
        ran
    }

    /// `run` with nothing but BIN in PATH.
    #[track_caller]
    pub(super) fn run_with_only(&self, sh: &[&str], script: &str, bin: &str) -> Ran {
        let ran = self.output(sh, script, bin, Some(bin));
        assert_eq!(self.temporary_files(), 0, "temporary files left: {ran:?}");
        ran
    }
}

/// SCRIPT with $R before the / in each of PLACES, wherever they are in it:
/// COUNT times in all.
#[track_caller]
pub(super) fn under_r(script: &str, places: &[&str], count: usize) -> String {
    let mut script = script.to_string();
    for place in places {
        let (before, path) = place.split_once('/').unwrap();
        script = script.replace(place, &format!("{before}$R/{path}"));
    }
    assert_eq!(script.matches("$R/").count(), count, "{script}");
    script
}

// dracut, reading the restored image with lsinitrd.

/// A dracut that prints its arguments, the text of --include's file for its
/// name, which mktemp made.
pub(super) const DRACUT: &str = r#"while [ $# -gt 0 ]; do printf '[%s]' "$1"
[ "$1" != --include ] || { printf '[%s]' "$(cat "$TMPDIR/${2##*/}")"; shift; }
shift; done; echo"#;

/// What lsinitrd prints of an image with these dracut MODULES and FILES (a
/// directory's name ends in /).
pub(super) fn listing(modules: &[&str], files: &[&str]) -> String {
    // autorewritten
    let line = "========================================================================\n";
    let file = |f: &&str| match f.strip_suffix('/') {
        Some(d) => format!("drwxr-xr-x   1 root     root            0 Nov 14 10:46 {d}\n"),
        None => format!("-rw-r--r--   1 root     root        17655 Oct 19 06:31 {f}\n"),
    };
    format!(
        "Image: /boot/initrd: 24M\n{line}Version: dracut-059+suse.640.g3a1b2c3d\n\nArguments:  --force\n\ndracut modules:\n{}\n{line}lrwxrwxrwx   1 root     root            7 Oct 19 06:31 lib -> usr/lib\n{}{line}",
        modules.join("\n"),
        files.iter().map(file).collect::<String>()
    )
}

/// An lsinitrd that answers these arguments with these texts, and no others.
pub(super) fn lsinitrd(answers: &[(&str, &str)]) -> String {
    let answer = |(args, text): &(&str, &str)| format!("'{args}') cat <<'EOF'\n{text}\nEOF\n;;\n");
    let answers: String = answers.iter().map(answer).collect();
    format!("case \"$*\" in\n{answers}*) echo \"no image for $*\" >&2; exit 1 ;;\nesac")
}

// dracut-rebuild (`EndeavourOS`, Garuda): the resume module by a drop-in.

const RESUME_DROP_IN: &str = "etc/dracut.conf.d/zz-bko-holt-resume.conf";

/// A system with an image and a fallback one, whose dracut modules `REBUILD_LSINITRD`
/// takes from beside them.
fn rebuild_system(name: &str, modules: &str, fallbacks: &str) -> System {
    let s = System::new(name, &["etc/dracut.conf.d/.keep"]);
    for (image, modules) in [("linux", modules), ("linux-fallback", fallbacks)] {
        s.write(&format!("boot/initramfs-{image}.img"), "");
        s.write(&format!("boot/initramfs-{image}.img.modules"), modules);
    }
    s
}

const REBUILD_LSINITRD: &str = r#"echo 'dracut modules:'; cat "$1.modules"; echo '=====
-rw-r--r-- 1 root root 1 Oct 19 06:31 resume'"#;

/// Prints the drop-ins it finds.
const REBUILD: &str = "cat \"$R\"/etc/dracut.conf.d/*.conf 2>/dev/null; echo rebuilt";

const WITH_RESUME: &str = "add_dracutmodules+=\" resume \"\nrebuilt\n";

/// `DRACUT_REBUILD_RESUME` run by SH with PROGRAMS too: dracut.conf.d has the
/// mtime it had after it.
#[track_caller]
fn rebuild(s: &System, sh: &[&str], programs: &[(&str, &str)]) -> Ran {
    let bin = s.fakes(&[&[("lsinitrd", REBUILD_LSINITRD)], programs].concat());
    let script = under_r(DRACUT_REBUILD_RESUME, &["/boot/", "c=/etc/"], 2);
    let was = age(&s.at("etc/dracut.conf.d"));
    let r = s.run(sh, &script, &bin);
    assert_eq!(s.mtime("etc/dracut.conf.d"), was, "{r:?}");
    r
}

#[test]
fn dracut_rebuild_adds_the_resume_module_an_image_had() {
    let s = rebuild_system("rebuild", "systemd\nresume\n", "systemd\n");
    for sh in shells() {
        let r = rebuild(&s, &sh, &[("dracut-rebuild", REBUILD)]);
        assert_eq!(r, ran(0, WITH_RESUME, ""), "{sh:?}");
        assert!(!s.has(RESUME_DROP_IN), "{sh:?}");
    }
}

/// Which isn't host-only, and so has it always.
#[test]
fn a_fallback_images_resume_module_isnt_added() {
    let s = rebuild_system("rebuild-fallback", "systemd\n", "systemd\nresume\n");
    let r = rebuild(&s, SH, &[("dracut-rebuild", REBUILD)]);
    assert_eq!(r, ran(0, "rebuilt\n", ""));
}

#[test]
fn the_systems_own_resume_drop_in_stays() {
    let s = rebuild_system("rebuild-own", "resume\n", "resume\n");
    s.write(RESUME_DROP_IN, "# mine\n");
    let r = rebuild(&s, SH, &[("dracut-rebuild", REBUILD)]);
    assert_eq!(r, ran(0, "# mine\nrebuilt\n", ""));
    assert_eq!(s.read(RESUME_DROP_IN), "# mine\n");
}

#[test]
fn the_resume_drop_in_goes_when_dracut_rebuild_fails() {
    let s = rebuild_system("rebuild-fails", "resume\n", "");
    let failing = format!("{REBUILD}; exit 4");
    let r = rebuild(&s, SH, &[("dracut-rebuild", &failing)]);
    assert_eq!(r, ran(4, WITH_RESUME, ""));
    assert!(!s.has(RESUME_DROP_IN));
}

/// By an EXIT trap, which dash runs on no fatal signal, so the signals exit.
#[test]
fn the_resume_drop_in_goes_when_a_signal_ends_the_step() {
    // autorewritten
    let s = rebuild_system("rebuild-signal", "resume\n", "");
    for (signal, status) in signals() {
        let stopped = format!("{REBUILD}; kill -{signal} $PPID");
        for sh in shells() {
            let r = rebuild(&s, &sh, &[("dracut-rebuild", &stopped)]);
            assert_eq!(
                (r.status, &*r.out),
                (Some(status), WITH_RESUME),
                "{sh:?}: {signal}"
            );
            assert!(!s.has(RESUME_DROP_IN), "{sh:?}: {signal}");
        }
    }
}

/// So the mtime still comes back.
#[test]
fn a_signal_while_the_resume_drop_in_is_removed_is_ignored() {
    let s = rebuild_system("rebuild-cleanup", "resume\n", "");
    let rm = "case $* in *zz-bko-holt-resume.conf) kill -TERM $PPID ;; esac; exec /bin/rm \"$@\"";
    for sh in shells() {
        let r = rebuild(&s, &sh, &[("dracut-rebuild", REBUILD), ("rm", rm)]);
        assert_eq!(r, ran(0, WITH_RESUME, ""), "{sh:?}");
        assert!(!s.has(RESUME_DROP_IN), "{sh:?}");
    }
}

/// Audit mut-7: the shell runs a trap only once dracut-rebuild has ended, and
/// bko-holt kills it with SIGKILL 10 s after it passed the signal on
/// (`TERM_GRACE`; power loss is the same).  The boot stage run again doesn't
/// take the drop-in for the system's own.
#[test]
fn a_killed_dracut_rebuild_leaves_no_resume_drop_in() {
    // autorewritten
    let s = rebuild_system("rebuild-killed", "resume\n", "");
    let was = age(&s.at("etc/dracut.conf.d"));
    let script = under_r(DRACUT_REBUILD_RESUME, &["/boot/", "c=/etc/"], 2);
    let run = |rebuild: &str| {
        let bin = s.fakes(&[("lsinitrd", REBUILD_LSINITRD), ("dracut-rebuild", rebuild)]);
        s.output(SH, &script, &bin, None)
    };
    assert_eq!(run("kill -KILL $PPID").status, None);
    assert!(s.has(RESUME_DROP_IN), "it was killed before it made one");
    assert_eq!(run(REBUILD), ran(0, WITH_RESUME, ""));
    assert!(!s.has(RESUME_DROP_IN));
    assert_eq!(s.mtime("etc/dracut.conf.d"), was, "the source's");
}

// update-initramfs (Debian's), and the resume device that the resume hook had
// picked by itself.

const AUTO_RESUME: &str = "etc/initramfs-tools/conf.d/zz-resume-auto";

const RESUME_DEVICE: &str = "RESUME=UUID=bc000000-0000-4000-8000-000000000003\n";

/// A system with IMAGES, by their kernels: each its zz-resume-auto.
fn resume_system(name: &str, images: &[(&str, &str)]) -> System {
    let s = System::new(name, &["etc/initramfs-tools/conf.d/.keep"]);
    for (kernel, resume) in images {
        s.write(&format!("boot/initrd.img-{kernel}"), resume);
    }
    s
}

/// Unpacks an image, the main one in main/ where it is after an early one: of
/// a kernel 6.12.5*.
const UNMKINITRAMFS: &str = r#"d=$2; case ${1##*/} in *-6.12.5*) mkdir "$2/early"; d=$2/main ;; esac
mkdir -p "$d/conf/conf.d" && cp "$1" "$d/conf/conf.d/zz-resume-auto""#;

/// Prints its arguments and the conf.d files it finds.
const UPDATE: &str =
    "echo \"update-initramfs $*\"; cat \"$R\"/etc/initramfs-tools/conf.d/* 2>/dev/null; :";

fn updated_with(resume: &str) -> String {
    format!("update-initramfs -u -k all\n{resume}")
}

fn update_resume() -> String {
    under_r(UPDATE_INITRAMFS_RESUME, &["/boot/", "c=/etc/"], 2)
}

/// `UPDATE_INITRAMFS_RESUME` run by SH: conf.d has the mtime it had after it
/// (t2h-20261118T2305-edbb).
#[track_caller]
fn update(s: &System, sh: &[&str], update: &str) -> Ran {
    let bin = s.fakes(&[
        ("unmkinitramfs", UNMKINITRAMFS),
        ("update-initramfs", update),
    ]);
    let was = age(&s.at("etc/initramfs-tools/conf.d"));
    let r = s.run(sh, &update_resume(), &bin);
    assert_eq!(s.mtime("etc/initramfs-tools/conf.d"), was, "{r:?}");
    r
}

/// From the first image whose resume hook had found a swap.
#[test]
fn update_initramfs_keeps_the_resume_device_that_an_image_had() {
    // autorewritten
    let other = "RESUME=UUID=bc000000-0000-4000-8000-00000000000a\n";
    for (what, images) in [
        (
            "after an early image",
            &[("6.12.57+deb13-amd64", RESUME_DEVICE)][..],
        ),
        ("a plain image", &[("6.12.48+deb13-amd64", RESUME_DEVICE)]),
        (
            "the older found none",
            &[
                ("6.12.48+deb13-amd64", "RESUME=\n"),
                ("6.12.57+deb13-amd64", RESUME_DEVICE),
            ],
        ),
        (
            "the first of two",
            &[
                ("6.12.48+deb13-amd64", RESUME_DEVICE),
                ("6.12.57+deb13-amd64", other),
            ],
        ),
    ] {
        for sh in shells() {
            let s = resume_system("resume", images);
            let r = update(&s, &sh, UPDATE);
            assert_eq!(
                r,
                ran(0, &updated_with(RESUME_DEVICE), ""),
                "{sh:?}: {what}"
            );
            assert!(!s.has(AUTO_RESUME), "{sh:?}: {what}");
        }
    }
}

#[test]
fn update_initramfs_is_as_it_is_where_no_image_had_a_resume_device() {
    let s = resume_system("resume-none", &[("6.12.48+deb13-amd64", "RESUME=\n")]);
    assert_eq!(update(&s, SH, UPDATE), ran(0, &updated_with(""), ""));
}

#[test]
fn the_systems_own_zz_resume_auto_stays() {
    let s = resume_system("resume-own", &[("6.12.57+deb13-amd64", RESUME_DEVICE)]);
    s.write(AUTO_RESUME, "RESUME=/dev/vda5\n");
    let r = update(&s, SH, UPDATE);
    assert_eq!(r, ran(0, &updated_with("RESUME=/dev/vda5\n"), ""));
    assert_eq!(s.read(AUTO_RESUME), "RESUME=/dev/vda5\n");
}

/// Chimera's initramfs-tools, say.
#[test]
fn update_initramfs_is_as_it_is_without_unmkinitramfs() {
    let s = resume_system("resume-bare", &[("6.12.57+deb13-amd64", RESUME_DEVICE)]);
    let bin = s.fakes_and_only(&[("update-initramfs", UPDATE)], &["cat"]);
    let r = s.run_with_only(SH, &update_resume(), &bin);
    assert_eq!(r, ran(0, &updated_with(""), ""));
}

#[test]
fn update_initramfss_failure_is_the_scripts_and_the_file_goes() {
    let s = resume_system("resume-fails", &[("6.12.57+deb13-amd64", RESUME_DEVICE)]);
    assert_eq!(update(&s, SH, "exit 5"), ran(5, "", ""));
    assert!(!s.has(AUTO_RESUME));
}

/// Audit mut-6: it has no trap.  Stopped while update-initramfs runs
/// (bko-holt passes its SIGTERM or SIGHUP on to the script's shell; power loss
/// does the same), it leaves its zz-resume-auto, and the boot stage run again
/// doesn't take it for the system's own.
#[test]
fn a_stopped_update_initramfs_leaves_no_resume_conf() {
    // autorewritten
    let s = resume_system("resume-stopped", &[("6.12.48+deb13-amd64", RESUME_DEVICE)]);
    let was = age(&s.at("etc/initramfs-tools/conf.d"));
    let run = |update: &str| {
        let bin = s.fakes(&[
            ("unmkinitramfs", UNMKINITRAMFS),
            ("update-initramfs", update),
        ]);
        s.output(SH, &update_resume(), &bin, None)
    };
    assert_ne!(run("kill -TERM $PPID").status, Some(0));
    assert!(s.has(AUTO_RESUME), "it was stopped before it made one");
    assert_eq!(run(UPDATE), ran(0, &updated_with(RESUME_DEVICE), ""));
    assert!(!s.has(AUTO_RESUME));
    assert_eq!(s.mtime("etc/initramfs-tools/conf.d"), was, "the source's");
}
