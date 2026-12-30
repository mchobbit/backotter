//! Tests of commands/scripts.rs: the boot stage's longer scripts, really run
//! over a small tree, $R in place of the chroot's /, with fake programs in
//! place of the ones that make an initramfs.

use super::{
    age, boot_text, built_from, changed, err_of, fakes, luks_swap, mtime, one_entry, out_of,
    renamed_all, run_script_in, set, set_os, shells, signals, swapped, text, uefi_sample,
};
use crate::load::commands::cmd::Cmd;
use crate::load::commands::scripts::{
    CRYPT_SWAPS_VIEW, DRACUT_EACH_KERNEL, DRACUT_EACH_KERNEL_BSDTAR, DRACUT_EACH_KERNEL_TAB,
    DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB,
    DRACUT_ONE_IMAGE_TAB, DRACUT_REBUILD_RESUME, KAOS_DRACUT, UPDATE_INITRAMFS_RESUME,
};
use crate::load::{Stage, shell_quote};
use crate::testutil::{TempDir, executable};
use std::os::unix::fs::MetadataExt;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The first of `shells`, where one is enough.
const SH: &[&str] = &["/bin/sh"];

/// How a script ended, and what it said.
#[derive(Debug, PartialEq)]
struct Ran {
    status: Option<i32>,
    out: String,
    err: String,
}

fn ran(status: i32, out: &str, err: &str) -> Ran {
    Ran {
        status: Some(status),
        out: out.into(),
        err: err.into(),
    }
}

/// A restored system that a script runs in: `root` is its $R.
struct System {
    dir: TempDir,
    root: PathBuf,
}

impl System {
    /// One with FILES, all empty.
    fn new(name: &str, files: &[&str]) -> Self {
        let dir = TempDir::new(name);
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let system = Self { dir, root };
        for f in files {
            system.write(f, "");
        }
        system
    }

    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    fn has(&self, path: &str) -> bool {
        self.at(path).symlink_metadata().is_ok()
    }

    fn read(&self, path: &str) -> String {
        let text = std::fs::read_to_string(self.at(path));
        text.unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn write(&self, path: &str, text: &str) {
        let p = self.at(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    fn remove(&self, path: &str) {
        let p = self.at(path);
        if p.is_dir() {
            std::fs::remove_dir_all(p).unwrap();
        } else {
            std::fs::remove_file(p).unwrap();
        }
    }

    fn mode(&self, path: &str) -> u32 {
        std::fs::metadata(self.at(path)).unwrap().mode() & 0o7777
    }

    fn set_mode(&self, path: &str, mode: u32) {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(self.at(path), mode).unwrap();
    }

    fn mtime(&self, path: &str) -> SystemTime {
        mtime(&self.at(path))
    }

    /// `fakes` for this system's scripts.
    fn fakes(&self, programs: &[(&str, &str)]) -> String {
        let programs: Vec<_> = programs
            .iter()
            .map(|(n, b)| (*n, (*b).to_string()))
            .collect();
        fakes(self.dir.path(), &programs)
    }

    /// `fakes` for a PATH of its own, with the shells and these real TOOLS.
    fn fakes_and_only(&self, programs: &[(&str, &str)], tools: &[&str]) -> String {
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

    fn temporary_files(&self) -> usize {
        std::fs::read_dir(self.dir.path().join("tmp"))
            .unwrap()
            .count()
    }

    fn output(&self, sh: &[&str], script: &str, bin: &str, path: Option<&str>) -> Ran {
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
    fn run(&self, sh: &[&str], script: &str, bin: &str) -> Ran {
        let ran = self.output(sh, script, bin, None);
        assert_eq!(self.temporary_files(), 0, "temporary files left: {ran:?}");
        ran
    }

    /// `run` with nothing but BIN in PATH.
    #[track_caller]
    fn run_with_only(&self, sh: &[&str], script: &str, bin: &str) -> Ran {
        let ran = self.output(sh, script, bin, Some(bin));
        assert_eq!(self.temporary_files(), 0, "temporary files left: {ran:?}");
        ran
    }
}

/// SCRIPT with $R before the / in each of PLACES, wherever they are in it:
/// COUNT times in all.
#[track_caller]
fn under_r(script: &str, places: &[&str], count: usize) -> String {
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
const DRACUT: &str = r#"while [ $# -gt 0 ]; do printf '[%s]' "$1"
[ "$1" != --include ] || { printf '[%s]' "$(cat "$TMPDIR/${2##*/}")"; shift; }
shift; done; echo"#;

/// What lsinitrd prints of an image with these dracut MODULES and FILES (a
/// directory's name ends in /).
fn listing(modules: &[&str], files: &[&str]) -> String {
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
fn lsinitrd(answers: &[(&str, &str)]) -> String {
    let answer = |(args, text): &(&str, &str)| format!("'{args}') cat <<'EOF'\n{text}\nEOF\n;;\n");
    let answers: String = answers.iter().map(answer).collect();
    format!("case \"$*\" in\n{answers}*) echo \"no image for $*\" >&2; exit 1 ;;\nesac")
}

fn each_kernel() -> String {
    under_r(DRACUT_EACH_KERNEL, &["/lib/modules/*", "\"/$p\""], 2)
}

/// Every kernel module the restored image had that is still in the tree, in
/// its order; and dracut's resume module, with the resume= of the image's own
/// command line.
#[test]
fn each_kernels_image_keeps_its_modules_and_its_resume() {
    // autorewritten
    let k = "6.12.0-160100.8-default";
    let efivarfs = format!("usr/lib/modules/{k}/kernel/fs/efivarfs/efivarfs.ko.zst");
    let the_loop = format!("lib/modules/{k}/kernel/drivers/block/loop.ko");
    let s = System::new("dracut-each", &[&efivarfs, &the_loop]);
    let listing = listing(
        &["systemd", "resume", "btrfs"],
        &[
            &format!("usr/lib/modules/{k}/kernel/fs/efivarfs/"),
            &efivarfs,
            &the_loop,
            &format!("usr/lib/modules/{k}/kernel/drivers/scsi/gone.ko.xz"),
            "usr/lib/dracut/hooks/resume",
            &format!("usr/lib/modules/{k}/modules.dep"),
        ],
    );
    let lsinitrd = lsinitrd(&[
        (&format!("-k {k}"), &listing),
        (
            &format!("-k {k} -f etc/cmdline.d/95resume.conf"),
            " resume=UUID=eee0e84a-5975-4d26-b706-4145f8ebd5db",
        ),
    ]);
    let kept = format!(
        "[--force][--kver][{k}][--add-drivers][ efivarfs loop][--add][resume][--include][ resume=UUID=eee0e84a-5975-4d26-b706-4145f8ebd5db][/etc/cmdline.d/95resume.conf]\n"
    );
    let bin = s.fakes(&[("lsinitrd", &lsinitrd), ("dracut", DRACUT)]);
    for sh in shells() {
        assert_eq!(
            s.run(&sh, &each_kernel(), &bin),
            ran(0, &kept, ""),
            "{sh:?}"
        );
    }
}

#[test]
fn what_one_kernels_image_keeps_isnt_given_to_the_next() {
    // autorewritten
    let (keeps, plain) = ("6.12.0-160100.8-default", "7.0.1-1-default");
    let of_keeps = format!("lib/modules/{keeps}/kernel/drivers/block/loop.ko");
    let of_plain = format!("lib/modules/{plain}/kernel/drivers/block/loop.ko");
    let s = System::new("dracut-next-kernel", &[&of_keeps, &of_plain]);
    let lsinitrd = lsinitrd(&[
        (&format!("-k {keeps}"), &listing(&["resume"], &[&of_keeps])),
        (
            &format!("-k {keeps} -f etc/cmdline.d/95resume.conf"),
            " resume=/dev/vda2",
        ),
        (&format!("-k {plain}"), &listing(&["systemd"], &[])),
    ]);
    let bin = s.fakes(&[("lsinitrd", &lsinitrd), ("dracut", DRACUT)]);
    let each = format!(
        "[--force][--kver][{keeps}][--add-drivers][ loop][--add][resume][--include][ resume=/dev/vda2][/etc/cmdline.d/95resume.conf]\n[--force][--kver][{plain}]\n"
    );
    assert_eq!(s.run(SH, &each_kernel(), &bin), ran(0, &each, ""));
}

/// Files named resume are no dracut module.
#[test]
fn an_image_without_the_resume_module_gets_none() {
    // autorewritten
    let k = "7.0.1-1-default";
    let s = System::new(
        "dracut-no-resume",
        &[&format!("lib/modules/{k}/kernel/x.ko")],
    );
    let listing = listing(&["systemd", "btrfs"], &["resume"]);
    let lsinitrd = lsinitrd(&[(&format!("-k {k}"), &listing)]);
    let bin = s.fakes(&[("lsinitrd", &lsinitrd), ("dracut", DRACUT)]);
    let plain = format!("[--force][--kver][{k}]\n");
    assert_eq!(s.run(SH, &each_kernel(), &bin), ran(0, &plain, ""));
}

/// A removed kernel can leave a directory with depmod's files alone.
#[test]
fn each_kernel_with_modules_gets_an_image_and_a_leftover_directory_none() {
    // autorewritten
    let s = System::new(
        "dracut-kernels",
        &[
            "lib/modules/6.10.1/kernel/x.ko",
            "lib/modules/6.11.0-gone/modules.dep",
            "lib/modules/6.12.2/kernel/x.ko",
        ],
    );
    let bin = s.fakes(&[("lsinitrd", "exit 1"), ("dracut", DRACUT)]);
    assert_eq!(
        s.run(SH, &each_kernel(), &bin),
        ran(
            0,
            "[--force][--kver][6.10.1]\n[--force][--kver][6.12.2]\n",
            ""
        )
    );
}

/// Both scripts that remake every kernel's image.
#[test]
fn no_kernel_at_all_is_a_failure() {
    let s = System::new("dracut-no-kernel", &[]);
    std::fs::create_dir_all(s.at("lib/modules")).unwrap();
    let bin = s.fakes(&[("lsinitrd", "exit 1"), ("dracut", DRACUT)]);
    for script in [each_kernel(), each_kernel_by_bsdtar()] {
        assert_eq!(s.run(SH, &script, &bin), ran(1, "", ""));
    }
}

#[test]
fn dracuts_failure_at_a_kernel_is_the_scripts_and_ends_it() {
    // autorewritten
    let s = System::new(
        "dracut-fails",
        &["lib/modules/6.1/kernel/x.ko", "lib/modules/6.2/kernel/x.ko"],
    );
    let listing = listing(&["resume"], &[]);
    let resume = "-k 6.1 -f etc/cmdline.d/95resume.conf";
    let lsinitrd = lsinitrd(&[("-k 6.1", &listing), (resume, " resume=/dev/vda2")]);
    let dracut = "echo \"$3\"; exit 3";
    let bin = s.fakes(&[("lsinitrd", &lsinitrd), ("dracut", dracut)]);
    assert_eq!(s.run(SH, &each_kernel(), &bin), ran(3, "6.1\n", ""));
}

// The same for one image named by its path (Gentoo's).

const GENTOO: &str = "6.18.63-gentoo-dist-bin";

/// `DRACUT_ONE_IMAGE` for the kernel K and its image I.
fn one_image(k: &str, i: &str) -> String {
    let script = under_r(DRACUT_ONE_IMAGE, &["\"/$p\""], 1);
    format!("set -- {k} {i}; {script}")
}

#[test]
fn one_image_keeps_its_modules_and_its_resume() {
    // autorewritten
    let image = format!("/boot/initramfs-{GENTOO}.img");
    let efivarfs = format!("lib/modules/{GENTOO}/kernel/fs/efivarfs/efivarfs.ko.xz");
    let dm_mod = format!("lib/modules/{GENTOO}/kernel/drivers/md/dm-mod.ko.xz");
    let gone = format!("lib/modules/{GENTOO}/kernel/drivers/nvme/gone.ko.xz");
    let s = System::new("dracut-one", &[&efivarfs, &dm_mod]);
    let lsinitrd = lsinitrd(&[
        (
            &image,
            &listing(&["bash", "resume", "lvm"], &[&efivarfs, &dm_mod, &gone]),
        ),
        (
            &format!("-f etc/cmdline.d/95resume.conf {image}"),
            " resume=UUID=bc000000-0000-4000-8000-000000000004",
        ),
    ]);
    let kept = format!(
        "[--force][--add-drivers][ efivarfs dm-mod][--add][resume][--include][ resume=UUID=bc000000-0000-4000-8000-000000000004][/etc/cmdline.d/95resume.conf][{image}][{GENTOO}]\n"
    );
    let bin = s.fakes(&[("lsinitrd", &lsinitrd), ("dracut", DRACUT)]);
    assert_eq!(
        s.run(SH, &one_image(GENTOO, &image), &bin),
        ran(0, &kept, "")
    );

    let failing = s.fakes(&[("lsinitrd", &lsinitrd), ("dracut", "exit 3")]);
    let failed = s.run(SH, &one_image(GENTOO, &image), &failing);
    assert_eq!(failed, ran(3, "", ""), "dracut's failure is the script's");
}

#[test]
fn one_image_with_nothing_to_keep_or_unreadable_is_remade_plainly() {
    // autorewritten
    let s = System::new("dracut-one-plain", &[]);
    let image = "/boot/initramfs-6.18.9.img";
    // Its resume is only a file's name.
    let listing = listing(&["bash", "lvm"], &["usr/lib/dracut/hooks/resume"]);
    let lsinitrd = lsinitrd(&[(image, &listing)]);
    let bin = s.fakes(&[("lsinitrd", &lsinitrd), ("dracut", DRACUT)]);
    for i in [image, "/boot/missing.img"] {
        let plain = format!("[--force][{i}][6.18.9]\n");
        assert_eq!(s.run(SH, &one_image("6.18.9", i), &bin), ran(0, &plain, ""));
    }
}

/// `DRACUT_ONE_IMAGE_KEEP_MODE` is `DRACUT_ONE_IMAGE` with steps around it:
/// what the tests above say of the one holds for the other.
#[test]
fn the_one_image_scripts_share_their_parts() {
    // autorewritten
    let whole = |script: &'static str| {
        let inner = script.strip_prefix("k=$1; i=$2; ").unwrap();
        inner.strip_suffix("exit \"$s\"").unwrap()
    };
    let keep_mode = DRACUT_ONE_IMAGE_KEEP_MODE;
    assert_has!(keep_mode, whole(DRACUT_ONE_IMAGE));

    // Without a crypttab and with one, the same steps for the mode and owner,
    // before the first dracut and after the last.
    let before = keep_mode.split_once("l=$(lsinitrd").unwrap().0;
    let after = whole(keep_mode).split_once("rm -f \"$f\"; ").unwrap().1;
    assert_has!(before, "stat -c '%a %u:%g'");
    assert_has!(after, "chown");
    let tab = DRACUT_ONE_IMAGE_KEEP_MODE_TAB;
    assert_eq!(tab.matches(before).count(), 1);
    assert_eq!(tab.matches(after).count(), 1);
    assert!(tab.find(before) < tab.find("dracut --force"));
    assert!(tab.rfind("dracut --force") < tab.find(after));
    assert_eq!(
        tab.replace(before, "k=$1; i=$2; ").replace(after, ""),
        DRACUT_ONE_IMAGE_TAB
    );
}

/// A dracut that writes the image, its argument before the last, under its
/// umask 077, and ends with STATUS.
fn dracut_writing(status: i32) -> String {
    format!("umask 077; for a; do i=$k; k=$a; done; rm -f \"$i\"; echo new > \"$i\"; exit {status}")
}

/// `DRACUT_ONE_IMAGE_KEEP_MODE` run on the image boot/NAME.
#[track_caller]
fn keep_mode(s: &System, name: &str, dracut_status: i32) {
    // autorewritten
    let bin = s.fakes(&[
        ("lsinitrd", "exit 1"),
        ("dracut", &dracut_writing(dracut_status)),
    ]);
    let image = s.at(&format!("boot/{name}"));
    let script = format!(
        "set -- 6.18 {}; {DRACUT_ONE_IMAGE_KEEP_MODE}",
        image.display()
    );
    assert_eq!(s.run(SH, &script, &bin), ran(dracut_status, "", ""));
}

#[test]
fn a_remade_image_gets_back_its_mode_and_owner() {
    // autorewritten
    let s = System::new("dracut-mode", &["boot/initramfs.img"]);
    for mode in [0o644, 0o640] {
        s.set_mode("boot/initramfs.img", mode);
        keep_mode(&s, "initramfs.img", 0);
        assert_eq!(s.read("boot/initramfs.img"), "new\n");
        assert_eq!(s.mode("boot/initramfs.img"), mode);
        let owner = |path: &str| {
            let m = std::fs::metadata(s.at(path)).unwrap();
            (m.uid(), m.gid())
        };
        assert_eq!(owner("boot/initramfs.img"), owner("boot"));
    }
}

#[test]
fn an_image_that_wasnt_there_or_whose_dracut_failed_keeps_dracuts_mode() {
    let s = System::new("dracut-mode-kept", &["boot/initramfs.img"]);
    keep_mode(&s, "initramfs-new.img", 0);
    assert_eq!(s.mode("boot/initramfs-new.img"), 0o600);

    s.set_mode("boot/initramfs.img", 0o644);
    keep_mode(&s, "initramfs.img", 3);
    assert_eq!(s.mode("boot/initramfs.img"), 0o600);
}

// The same with bsdtar in place of lsinitrd (`OpenMandriva`,
// docs/design/openmandriva.md): /boot/initrd-K.img, read past an early cpio
// with dracut's skipcpio.

const OMV: &str = "7.2.7-desktop-1omv2690";

/// `DRACUT_EACH_KERNEL_BSDTAR`, each path that it reads under $R.
fn each_kernel_by_bsdtar() -> String {
    // autorewritten
    let places = [
        "/lib/modules/*",
        "\"/$p\"",
        "\"/boot/",
        "\"/efi/",
        "\"/usr/lib/modules/",
        "\"/etc/machine-id\"",
        " in /usr/lib/dracut/skipcpio ",
        " /usr/lib/dracut/src/",
    ];
    let script = under_r(DRACUT_EACH_KERNEL_BSDTAR, &places, 16);
    for p in ["\"/boot", "\"/efi", "\"/etc", "\"/usr", " /lib"] {
        assert_lacks!(script, p);
    }
    assert_lacks!(script, "$(lsinitrd");
    script
}

/// The stand-in for an image that `BSDTAR` reads: the NAMES in its main
/// archive, dracut's MODULES and its 95resume.conf, RESUME.
fn image(names: &[&str], modules: &[&str], resume: &str) -> String {
    format!(
        "ZSTD\nnames={}\nmodules.txt={}\n95resume.conf={resume}\nstatus=0\n",
        names.join(","),
        modules.join(",")
    )
}

/// An image of the kernel OMV with only these drivers of it.
fn image_with(drivers: &[&str]) -> String {
    let names: Vec<String> = drivers.iter().map(|d| driver(d)).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    image(&names, &[], "")
}

fn driver(name: &str) -> String {
    format!("lib/modules/{OMV}/kernel/fs/{name}/{name}.ko.zst")
}

/// The image MAIN behind an early cpio of the files EARLY.
fn after_early_cpio(early: &str, main: &str) -> String {
    format!("070701\nearly={early}\n{main}")
}

const SKIPCPIO: &str = "#!/bin/sh\nsed -n '/^ZSTD/,$p' \"$1\"\n";

/// Lists or reads an `image`; of one with an early cpio, that alone.
const BSDTAR: &str = r#"main=; [ "$2" != - ] || main=$(cat)
field() { printf '%s\n' "$main" | sed -n "s/^$1=//p" | tr , '\n'; }
case $main in *early=*) exit 1 ;; esac
case "$1 $2 $#" in
'-tf - 2') field names; exit "$(field status)" ;;
-tf\ *' 2') sed -n 's/^early=//p; s/^names=//p' "$2" | tr , '\n' ;;
'-xOf - 3') field names | grep -qxF "$3" || { echo "bsdtar: $3: Not found in archive" >&2; exit 1; }; field "${3##*/}" ;;
*) exit 2 ;;
esac"#;

/// A system of these KERNELS, with skipcpio.
fn omv_system(name: &str, kernels: &[&str]) -> System {
    // autorewritten
    let modules = |k: &&str| format!("lib/modules/{k}/kernel/x.ko");
    let modules: Vec<String> = kernels.iter().map(modules).collect();
    let s = System::new(
        name,
        &modules.iter().map(String::as_str).collect::<Vec<_>>(),
    );
    s.write("usr/lib/dracut/skipcpio", SKIPCPIO);
    executable(s.at("usr/lib/dracut/skipcpio"));
    s
}

/// `omv_system` of the kernel OMV with the drivers xfs and btrfs.
fn omv_system_with_drivers(name: &str) -> System {
    let s = omv_system(name, &[OMV]);
    for name in ["xfs", "btrfs"] {
        s.write(&driver(name), "");
    }
    s
}

/// S's images remade by each shell in turn, all with one outcome
/// (`OpenMandriva`'s sh is bash; no pipefail).
#[track_caller]
fn by_bsdtar(s: &System) -> Ran {
    let bin = s.fakes(&[("bsdtar", BSDTAR), ("dracut", DRACUT)]);
    let script = each_kernel_by_bsdtar();
    let mut all: Vec<Ran> = shells().iter().map(|sh| s.run(sh, &script, &bin)).collect();
    assert!(all.windows(2).all(|w| w[0] == w[1]), "{all:?}");
    all.remove(0)
}

/// As `each_kernels_image_keeps_its_modules_and_its_resume`; bsdtar gives a
/// name with ./ before it or without.
#[test]
fn an_image_read_by_bsdtar_keeps_its_modules_and_its_resume() {
    // autorewritten
    let s = omv_system("bsdtar-keeps", &[OMV]);
    let efivarfs = format!("usr/lib/modules/{OMV}/kernel/fs/efivarfs/efivarfs.ko.zst");
    let the_loop = format!("lib/modules/{OMV}/kernel/drivers/block/loop.ko");
    s.write(&efivarfs, "");
    s.write(&the_loop, "");
    let main = image(
        &[
            &format!("./{efivarfs}"),
            &the_loop,
            &format!("usr/lib/modules/{OMV}/kernel/drivers/scsi/gone.ko.xz"),
            "usr/lib/dracut/hooks/resume",
            "usr/lib/dracut/modules.txt",
            "etc/cmdline.d/95resume.conf",
        ],
        &["systemd", "resume", "btrfs"],
        " resume=UUID=0e1a2b3c-0000-4000-8000-0000000000aa",
    );
    let kept = format!(
        "[--force][--kver][{OMV}][--add-drivers][ efivarfs loop][--add][resume][--include][ resume=UUID=0e1a2b3c-0000-4000-8000-0000000000aa][/etc/cmdline.d/95resume.conf]\n"
    );
    let early = "early_cpio,kernel/x86/microcode/GenuineIntel.bin";
    for image in [
        main.clone(),
        after_early_cpio(early, &main),
        after_early_cpio("./early_cpio", &main),
        after_early_cpio("kernel/x86/microcode/AuthenticAMD.bin", &main),
        // Not compressed: a cpio, but no early one.
        main.replace("ZSTD\n", "070702\n"),
    ] {
        s.write(&format!("boot/initrd-{OMV}.img"), &image);
        assert_eq!(by_bsdtar(&s), ran(0, &kept, ""), "{image}");
    }
}

/// As `what_one_kernels_image_keeps_isnt_given_to_the_next`, by the script's
/// own resets: to an image with one driver and no resume, and to one that
/// bsdtar can't read.
#[test]
fn what_one_image_read_by_bsdtar_keeps_isnt_given_to_the_next() {
    // autorewritten
    let kernels @ [keeps, one_driver, unreadable] = ["7.2.5-omv", "7.2.6-omv", "7.2.7-omv"];
    let s = omv_system("bsdtar-next-kernel", &kernels);
    let modules_txt = "usr/lib/dracut/modules.txt";
    let (resume_conf, x) = ("etc/cmdline.d/95resume.conf", "kernel/x.ko");
    let x_of = |k: &str| format!("lib/modules/{k}/{x}");
    let xfs = format!("lib/modules/{one_driver}/kernel/fs/xfs.ko.zst");
    s.write(&xfs, "");
    let first = image(
        &[&x_of(keeps), modules_txt, resume_conf],
        &["systemd", "resume"],
        " resume=/dev/vda2",
    );
    let second = image(&[&xfs, modules_txt], &["systemd"], "");
    let third = image(&[&x_of(unreadable)], &[], "").replace("status=0", "status=1");
    for (k, image) in kernels.iter().zip([first, second, third]) {
        s.write(&format!("boot/initrd-{k}.img"), &image);
    }
    let each = format!(
        "[--force][--kver][{keeps}][--add-drivers][ x][--add][resume][--include][ resume=/dev/vda2][/etc/cmdline.d/95resume.conf]\n[--force][--kver][{one_driver}][--add-drivers][ xfs]\n[--force][--kver][{unreadable}]\n"
    );
    let said = format!(
        "{}: bsdtar can't read it: made again without its kernel modules and resume kept\n",
        s.at(&format!("boot/initrd-{unreadable}.img")).display()
    );
    assert_eq!(by_bsdtar(&s), ran(0, &each, &said));
}

/// dracut has modules.txt in one of four directories.
#[test]
fn bsdtar_finds_the_resume_module_wherever_dracut_lists_its_modules() {
    // autorewritten
    let s = omv_system("bsdtar-modules-txt", &[OMV]);
    for dir in ["lib64", "lib", "usr/lib64", "usr/lib"] {
        let names = [
            "usr/lib/dracut/hooks/resume",
            &format!("{dir}/dracut/modules.txt"),
        ];
        for (modules, added) in [
            (["systemd", "resume"], "[--add][resume]"),
            (["systemd", "btrfs"], ""),
        ] {
            s.write(
                &format!("boot/initrd-{OMV}.img"),
                &image(&names, &modules, ""),
            );
            let out = format!("[--force][--kver][{OMV}]{added}\n");
            assert_eq!(by_bsdtar(&s), ran(0, &out, ""), "{dir} {modules:?}");
        }
    }
}

/// skipcpio where a dracut run from its source tree has it.
#[test]
fn skipcpio_is_taken_from_dracuts_source_tree_too() {
    let s = omv_system_with_drivers("bsdtar-skipcpio-src");
    s.remove("usr/lib/dracut/skipcpio");
    s.write("usr/lib/dracut/src/skipcpio/skipcpio", SKIPCPIO);
    executable(s.at("usr/lib/dracut/src/skipcpio/skipcpio"));
    let image = after_early_cpio("early_cpio", &image_with(&["xfs"]));
    s.write(&format!("boot/initrd-{OMV}.img"), &image);
    let kept = format!("[--force][--kver][{OMV}][--add-drivers][ xfs]\n");
    assert_eq!(by_bsdtar(&s), ran(0, &kept, ""));
}

/// A missing tool, not a bad image: the step stops before that image's
/// dracut, which would drop what the image kept.
#[test]
fn an_early_cpio_without_skipcpio_stops_the_step() {
    // autorewritten
    let older = "7.2.6-desktop-1omv2690";
    let s = omv_system("bsdtar-no-skipcpio", &[older, OMV]);
    s.remove("usr/lib/dracut/skipcpio");
    let nothing_kept = image(&["init"], &[], "");
    s.write(&format!("boot/initrd-{older}.img"), &nothing_kept);
    let image = after_early_cpio("early_cpio", &image_with(&["xfs"]));
    s.write(&format!("boot/initrd-{OMV}.img"), &image);
    let path = s.at(&format!("boot/initrd-{OMV}.img"));
    let path = path.display();
    let said = format!(
        "{path} starts with an early cpio, but there's no /usr/lib/dracut/skipcpio to read past it\n\
         {path}: not read, for want of the tool above: stopped before dracut, which would make it again without its kernel modules and resume\n"
    );
    let older = format!("[--force][--kver][{older}]\n");
    assert_eq!(by_bsdtar(&s), ran(2, &older, &said));
}

#[test]
fn a_missing_bsdtar_stops_the_step() {
    // autorewritten
    let s = omv_system_with_drivers("bsdtar-missing");
    s.write(&format!("boot/initrd-{OMV}.img"), &image_with(&["xfs"]));
    let tools = ["head", "tr", "sed", "grep", "cat", "mktemp", "rm"];
    let bin = s.fakes_and_only(&[("dracut", DRACUT)], &tools);
    let path = s.at(&format!("boot/initrd-{OMV}.img"));
    let path = path.display();
    let said = format!(
        "there's no bsdtar to read {path} with\n\
         {path}: not read, for want of the tool above: stopped before dracut, which would make it again without its kernel modules and resume\n"
    );
    for sh in shells() {
        let ran_it = s.run_with_only(&sh, &each_kernel_by_bsdtar(), &bin);
        assert_eq!(ran_it, ran(2, "", &said), "{sh:?}");
    }
}

/// Also one that fails after some names, whose listing is no listing.
#[test]
fn an_image_that_bsdtar_cant_read_is_remade_plainly_and_named() {
    // autorewritten
    let s = omv_system_with_drivers("bsdtar-unreadable");
    let path = format!("boot/initrd-{OMV}.img");
    let whole = image_with(&["xfs", "btrfs"]);
    let kept = format!("[--force][--kver][{OMV}][--add-drivers][ xfs btrfs]\n");
    s.write(&path, &whole);
    assert_eq!(by_bsdtar(&s), ran(0, &kept, ""));

    let plain = format!("[--force][--kver][{OMV}]\n");
    let said = format!(
        "{}: bsdtar can't read it: made again without its kernel modules and resume kept\n",
        s.at(&path).display()
    );
    let nothing_in_it = image(&[], &[], "").replace("names=\n", "");
    for image in [&whole.replace("status=0", "status=1"), &nothing_in_it] {
        s.write(&path, image);
        assert_eq!(by_bsdtar(&s), ran(0, &plain, &said), "{image}");
    }
}

/// Where there is no /boot/initrd-K.img, the image is the one that dracut
/// 112's `lsinitrd -k` finds, in its order.
#[test]
fn without_its_named_image_a_kernel_keeps_what_lsinitrd_would_find() {
    // autorewritten
    let s = omv_system_with_drivers("bsdtar-other-images");
    let id = "0e1a2b3c00004000800000000000aa01";
    s.write("etc/machine-id", &format!("{id}\n"));
    let named = s.at(&format!("boot/initrd-{OMV}.img"));
    let named = named.display();
    let found = |path: &str, driver: &str| {
        let out = format!("[--force][--kver][{OMV}][--add-drivers][ {driver}]\n");
        let path = s.at(path);
        let said = format!(
            "{OMV} has no {named}: read {} instead, the image lsinitrd -k finds\n",
            path.display()
        );
        assert_eq!(by_bsdtar(&s), ran(0, &out, &said));
    };
    let places = [
        format!("efi/{id}/{OMV}/initrd"),
        format!("boot/{id}/{OMV}/initrd"),
        format!("boot/efi/{id}/{OMV}/initrd"),
        format!("lib/modules/{OMV}/initrd"),
        format!("lib/modules/{OMV}/initramfs.img"),
        format!("boot/initramfs-{OMV}.img"),
        format!("usr/lib/modules/{OMV}/initramfs.img"),
        format!("boot/initrd-{OMV}.img.bak"),
    ];
    let driver = |i: usize| if i % 2 == 0 { "xfs" } else { "btrfs" };
    for (i, place) in places.iter().enumerate() {
        s.write(place, &image_with(&[driver(i)]));
    }
    for (i, place) in places.iter().enumerate() {
        found(place, driver(i));
        s.remove(place);
    }
    // systemd's kernel-install says Default where there is no machine ID.
    let default = format!("boot/Default/{OMV}/initrd");
    s.write(&format!("boot/{id}/{OMV}/initrd"), &image_with(&["btrfs"]));
    s.write(&default, &image_with(&["xfs"]));
    found(&default, "xfs");
    for no_id in ["uninitialized\n", ""] {
        s.write("etc/machine-id", no_id);
        s.remove("boot/Default");
        s.write("boot/efi/Default/.keep", "");
        s.write(&default, &image_with(&["xfs"]));
        found(&default, "xfs");
        s.remove("boot/efi");
    }
}

#[test]
fn a_kernel_with_no_image_at_all_gets_a_plain_one_and_is_named() {
    let s = omv_system_with_drivers("bsdtar-no-image");
    let plain = format!("[--force][--kver][{OMV}]\n");
    let said = format!(
        "{OMV} has no {}, nor an image where lsinitrd -k looks: dracut makes one with no kernel modules or resume kept\n",
        s.at(&format!("boot/initrd-{OMV}.img")).display()
    );
    assert_eq!(by_bsdtar(&s), ran(0, &plain, &said));
}

#[test]
fn dracuts_failure_after_bsdtar_is_the_scripts() {
    let s = omv_system("bsdtar-dracut-fails", &[OMV]);
    let names = ["usr/lib/dracut/modules.txt", "etc/cmdline.d/95resume.conf"];
    let image = image(&names, &["resume"], " resume=/dev/vda2");
    s.write(&format!("boot/initrd-{OMV}.img"), &image);
    let bin = s.fakes(&[("bsdtar", BSDTAR), ("dracut", "exit 3")]);
    assert_eq!(s.run(SH, &each_kernel_by_bsdtar(), &bin), ran(3, "", ""));
}

// The crypttab lines that the restored image had (docs/design/centos.md, "The
// swap's crypttab line"): dracut run again for those it left out.

const TAB_ROOT: &str = "luks-aaaa /dev/disk/by-uuid/aaaa none discard,x-initrd.attach\n";

const TAB_SWAP: &str = "luks-bbbb /dev/disk/by-uuid/bbbb none discard\n";

/// `CentOS` 10's /etc/crypttab: /'s line, the swap's and /home's.
const TAB_EL10: &str = "luks-aaaa UUID=aaaa none discard,x-initrd.attach\n\
                        luks-bbbb UUID=bbbb none discard\n\
                        luks-cccc UUID=cccc none discard\n";

/// The kernel of most of these tests, dracut's first run for it, and the
/// second with the swap's devices.
const EL10: &str = "6.12.0-1";
const FIRST: &str = "[--force][--kver][6.12.0-1]\n";
const SECOND: &str = "[--force][--kver][6.12.0-1][--add-device][259:0][--add-device][259:4]\n";

/// `System` for these scripts, and its fake programs.
struct TabSystem {
    s: System,
    bin: String,
}

/// $R/img/KEY's crypttab, by the kernel or the image's path; $R/listing and
/// $R/resume (its 95resume.conf) are every image's.  With $R/broken it fails.
const TAB_LSINITRD: &str = r#"f=; while [ $# -gt 0 ]; do case $1 in -k) k=$2; shift ;; -f) f=$2; shift ;; *) k=${1##*/} ;; esac; shift; done
[ ! -e "$R/broken" ] || exit 1
case $f in
'') [ -e "$R/img/$k" ] && cat "$R/listing" && { [ ! -s "$R/img/$k" ] || echo "-rw-r--r-- 1 root root 99 Dec 12 18:02 etc/crypttab"; } ;;
etc/crypttab) [ -s "$R/img/$k" ] && cat "$R/img/$k" ;;
etc/cmdline.d/95resume.conf) [ -e "$R/resume" ] && cat "$R/resume" ;;
*) exit 1 ;;
esac"#;

/// After `DRACUT`: dracut's 90crypt writing $R/img/KEY's crypttab.  It takes a
/// line of /etc/crypttab with force or x-initrd.attach, or whose device is in
/// $R/counted or given with --add-device; none with $R/generic, as an image
/// that isn't host-only.  With $R/old there is no --add-device, and with
/// $R/fail it fails.
const TAB_DRACUT: &str = r#"w=" $(cat "$R/counted" 2>/dev/null) "; i=
while [ $# -gt 0 ]; do case $1 in
--add-device) [ ! -e "$R/old" ] || { echo "unrecognized option" >&2; exit 1; }; w="$w$2 "; shift ;;
--kver) i=$2; shift ;; --add-drivers | --add) shift ;; --include) shift 2 ;; --force) ;;
*) [ -n "$i" ] || i=${1##*/} ;; esac; shift; done
[ ! -e "$R/fail" ] || exit 3
{ [ -e "$R/generic" ] || while read -r n d k o || [ -n "$n" ]; do case $n in ''|\#*) continue ;; esac
p=$d; case $d in UUID=*) p=/dev/disk/by-uuid/${d#*=} ;; PARTUUID=*) p=/dev/disk/by-partuuid/${d#*=} ;; ID=*) p=/dev/disk/by-id/${d#*=} ;; PARTLABEL=*) p=/dev/disk/by-partlabel/${d#*=} ;; esac
y=; case ,$o, in *,force,* | *,x-initrd.attach,*) y=1 ;; esac
m=$(sed -n "s|^$p \([0-9:]*\) .*|\1|p" "$R/devs"); case $w in *" ${m:-none} "*) y=1 ;; esac
[ -z "$y" ] || echo "$n $p $k $o"; done < "$R/etc/crypttab"; } > "$R/img/$i""#;

/// $R/devs' devices: "DEVICE MAJ:MIN MODE MAJ MIN", from MODE on in hex.
const TAB_STAT: &str = r#"[ "$1 $2 $3" = "-L -c %f %t %T" ] || exit 2; sed -n "s|^$4 [0-9:]* ||p" "$R/devs" | grep . "#;

/// / on 259:3, the swap's LUKS partition 259:4 by all its names and /home's
/// 259:5, on the disk 259:0; and a file.
const TAB_DEVICES: &str = "/dev/disk/by-uuid/aaaa 259:3 61b0 103 3\n\
    /dev/disk/by-uuid/bbbb 259:4 61b0 103 4\n\
    /dev/disk/by-partuuid/bbbb-04 259:4 61b0 103 4\n\
    /dev/disk/by-partlabel/swap 259:4 61b0 103 4\n\
    /dev/nvme0n1p4 259:4 61b0 103 4\n\
    /dev/disk/by-id/nvme-x-part4 259:4 61b0 103 4\n\
    /dev/md127 259:4 61b0 103 4\n\
    /dev/disk/by-label/swap 259:4 61b0 103 4\n\
    /dev/disk/by-uuid/cccc 259:5 61b0 103 5\n\
    /dev/shm/file 0:0 81a4 0 0\n";

impl TabSystem {
    /// One with these images' crypttabs, by KEY (the kernel, or the image's
    /// name; None: no image), and /etc/crypttab TAB.
    fn new(images: &[(&str, Option<&str>)], tab: &str) -> Self {
        // autorewritten
        let s = System::new("dracut-tab", &["img/.keep", "sys/dev/block/.keep"]);
        for (key, crypttab) in images {
            s.write(&format!("lib/modules/{key}/kernel/x.ko"), "");
            if let Some(text) = crypttab {
                s.write(&format!("img/{key}"), text);
            }
        }
        s.write("etc/crypttab", tab);
        s.write("listing", &listing(&["crypt"], &[]));
        s.write("devs", TAB_DEVICES);
        let bin = s.fakes(&[
            ("lsinitrd", TAB_LSINITRD),
            (
                "dracut",
                &format!("(set -- \"$@\"; {DRACUT})\n{TAB_DRACUT}"),
            ),
            ("stat", TAB_STAT),
        ]);
        let system = Self { s, bin };
        system.make_nvme_disk();
        system
    }

    /// The disk in sysfs: in its controller's directory, whose `dev` is a
    /// character device's (236:0), and its partitions in its own.
    fn make_nvme_disk(&self) {
        let nvme0 = "sys/devices/pci0000:00/nvme/nvme0";
        self.add_device(nvme0, "236:0", "nvme");
        let disk = format!("{nvme0}/nvme0n1");
        self.add_block_device(&disk, "259:0");
        for (partition, number) in [("p3", "259:3"), ("p4", "259:4"), ("p5", "259:5")] {
            self.add_block_device(&format!("{disk}/nvme0n1{partition}"), number);
        }
    }

    fn add_block_device(&self, dir: &str, number: &str) {
        self.add_device(dir, number, "block");
        let link = self.s.at(&format!("sys/dev/block/{number}"));
        symlink(self.s.at(dir), link).unwrap();
    }

    fn add_device(&self, dir: &str, number: &str, class: &str) {
        self.s.write(&format!("{dir}/dev"), &format!("{number}\n"));
        let class = self.s.at(&format!("sys/class/{class}"));
        std::fs::create_dir_all(&class).unwrap();
        symlink(class, self.s.at(&format!("{dir}/subsystem"))).unwrap();
    }

    fn run(&self, sh: &[&str]) -> Ran {
        self.s
            .run(sh, &tab_script(DRACUT_EACH_KERNEL_TAB, 7), &self.bin)
    }

    /// `script`, a one-image one, for the kernel 6.12.0-1 and boot/NAME.
    fn run_one_image(&self, sh: &[&str], script: &str, name: &str) -> Ran {
        let script = tab_script(script, 6);
        let args = format!("set -- {EL10} /boot/{name}; ");
        self.s.run(sh, &(args + &script), &self.bin)
    }

    fn crypttab_in(&self, key: &str) -> String {
        self.s.read(&format!("img/{key}"))
    }
}

/// SCRIPT, with the COUNT paths that it reads under $R.
fn tab_script(script: &str, count: usize) -> String {
    let places = [
        "/lib/modules/*",
        "\"/$p\"",
        "</etc/crypttab",
        "\"/sys/dev/block/",
        " /sys/class/block ",
    ];
    under_r(script, &places, count).replace("<$R/etc/crypttab", "<\"$R/etc/crypttab\"")
}

/// The warning that the remade IMAGE still lacks LINES, and WHY.
fn tab_warning(image: &str, lines: &str, why: &str) -> String {
    format!(
        "warning: the remade initramfs {image} lacks crypttab lines the restored one had: {lines}; {why}\n"
    )
}

const MAY_ASK: &str = "the boot may ask for their passphrases";

/// Which the rescue system's dracut leaves out, as its swap isn't on.  Not
/// /home's, which no restored image had; and each kernel by its own image.
#[test]
fn a_luks_swaps_line_is_in_the_remade_image_again() {
    // autorewritten
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    for sh in shells() {
        let images = [
            ("6.12.0-1", Some(&*both)),
            ("6.12.0-2", Some(TAB_ROOT)),
            ("6.12.0-3", None),
        ];
        let system = TabSystem::new(&images, TAB_EL10);
        let runs =
            format!("{FIRST}{SECOND}[--force][--kver][6.12.0-2]\n[--force][--kver][6.12.0-3]\n");
        assert_eq!(system.run(&sh), ran(0, &runs, ""), "{sh:?}");
        for (kernel, crypttab) in [
            ("6.12.0-1", &*both),
            ("6.12.0-2", TAB_ROOT),
            ("6.12.0-3", TAB_ROOT),
        ] {
            assert_eq!(system.crypttab_in(kernel), crypttab, "{sh:?} {kernel}");
        }
    }
}

/// dracut runs once, with the arguments it always had.
#[test]
fn a_remade_image_with_the_lines_already_is_made_once() {
    // autorewritten
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    let forced = "luks-bbbb UUID=bbbb none discard,force\n";
    let plain = "luks-bbbb UUID=bbbb none discard\n";
    let comments = "# a\n\n \t\n#luks-bbbb UUID=bbbb none\n";
    let no_file = ("", "");
    for (what, image, tab, (file, text)) in [
        // LUKS on / alone, or LVM in LUKS: dracut counts /'s device itself.
        ("counted", TAB_SWAP, plain, ("counted", "259:4")),
        ("x-initrd.attach", TAB_ROOT, TAB_EL10, no_file),
        ("force", TAB_SWAP, forced, no_file),
        ("no crypttab in the image", "", TAB_EL10, no_file),
        ("not host-only", "", TAB_EL10, ("generic", "")),
        ("lsinitrd fails", &both, TAB_EL10, ("broken", "")),
        ("gone from /etc/crypttab", &both, TAB_ROOT, no_file),
        ("only comments", comments, plain, no_file),
    ] {
        for sh in shells() {
            let system = TabSystem::new(&[(EL10, Some(image))], tab);
            if !file.is_empty() {
                system.s.write(file, text);
            }
            assert_eq!(system.run(&sh), ran(0, FIRST, ""), "{sh:?}: {what}");
        }
    }
}

#[test]
fn without_an_etc_crypttab_no_line_is_missed() {
    for sh in shells() {
        let system = TabSystem::new(&[(EL10, Some(TAB_SWAP))], "");
        system.s.write("generic", "");
        system.s.remove("etc/crypttab");
        let r = system.run(&sh);
        assert_eq!((r.status, &*r.out), (Some(0), FIRST), "{sh:?}: {r:?}");
        assert_lacks!(r.err, "warning");
    }
}

/// The step still succeeds.
#[test]
fn a_line_whose_device_dracut_cant_be_given_is_named() {
    // autorewritten
    let kernels_names =
        "a /dev/nvme0n1p4 none\nluks-aaaa UUID=aaaa none x-initrd.attach\nb /dev/sdz9 none\n";
    for (tab, may_ask, not_found) in [
        ("x UUID=dddd none\n", "", "x (/dev/disk/by-uuid/dddd)"),
        ("x /dev/shm/file none\n", "x (/dev/shm/file)", ""),
        ("x FOO=bbbb none\n", "", "x (FOO=bbbb)"),
        // A kernel's name may be another disk's here.
        (kernels_names, "a (/dev/nvme0n1p4)", "b (/dev/sdz9)"),
        (
            "x UUID=dddd none\ny UUID=eeee none\n",
            "",
            "x (/dev/disk/by-uuid/dddd), y (/dev/disk/by-uuid/eeee)",
        ),
        (
            "x /dev/shm/file none\ny /dev/nvme0n1p4 none\n",
            "x (/dev/shm/file), y (/dev/nvme0n1p4)",
            "",
        ),
    ] {
        let mut said = String::new();
        for (lines, why) in [(may_ask, MAY_ASK), (not_found, "device not found")] {
            if !lines.is_empty() {
                said += &tab_warning("of kernel 6.12.0-1", lines, why);
            }
        }
        for sh in shells() {
            let system = TabSystem::new(&[(EL10, Some(tab))], tab);
            assert_eq!(system.run(&sh), ran(0, FIRST, &said), "{sh:?}: {tab}");
        }
    }
}

/// With tabs, a comment, blank lines and no newline at the end.
#[test]
fn a_crypttab_line_names_its_device_in_any_form() {
    // autorewritten
    let label_is_lost = tab_warning(
        "of kernel 6.12.0-1",
        "luks-bbbb (/dev/disk/by-label/swap)",
        MAY_ASK,
    );
    for (device, said) in [
        ("UUID=bbbb", ""),
        ("/dev/disk/by-uuid/bbbb", ""),
        ("PARTUUID=bbbb-04", ""),
        ("PARTLABEL=swap", ""),
        ("ID=nvme-x-part4", ""),
        ("/dev/disk/by-label/swap", ""),
        ("/dev/md127", ""),
        // 90crypt doesn't follow LABEL=: the line stays lost.
        ("LABEL=swap", &*label_is_lost),
    ] {
        let tab = format!("# swap\n\n \t# x\nluks-bbbb\t{device}\tnone\tdiscard");
        for sh in shells() {
            let system = TabSystem::new(&[(EL10, Some(&tab))], &tab);
            let runs = format!("{FIRST}{SECOND}");
            assert_eq!(system.run(&sh), ran(0, &runs, said), "{sh:?}: {device}");
        }
    }
}

/// The swap's LUKS container on an LV, 253:1, whose PV is 259:5: dracut is
/// given both, and the PV's disk.  But the kernel's name for the LV may be
/// another device's here: that line is only named.
#[test]
fn a_logical_volume_is_given_with_what_is_under_it() {
    // autorewritten
    let with_devices = format!(
        "{FIRST}[--force][--kver][6.12.0-1][--add-device][253:1][--add-device][259:0][--add-device][259:5]\n"
    );
    let dm_1_is_lost = tab_warning("of kernel 6.12.0-1", "luks-bbbb (/dev/dm-1)", MAY_ASK);
    for (device, runs, said) in [
        ("/dev/mapper/vg-swap", &*with_devices, ""),
        ("/dev/vg/swap", &with_devices, ""),
        ("/dev/dm-1", FIRST, &dm_1_is_lost),
    ] {
        let tab = format!("luks-bbbb {device} none discard\n");
        for sh in shells() {
            let system = TabSystem::new(&[(EL10, Some(&tab))], &tab);
            let s = &system.s;
            s.write("devs", &format!("{device} 253:1 61b0 fd 1\n"));
            let lv = "sys/devices/virtual/block/dm-1";
            s.write(&format!("{lv}/dm/name"), "vg-swap\n");
            std::fs::create_dir_all(s.at(&format!("{lv}/slaves"))).unwrap();
            let pv = std::fs::canonicalize(s.at("sys/dev/block/259:5")).unwrap();
            symlink(pv, s.at(&format!("{lv}/slaves/nvme0n1p5"))).unwrap();
            symlink(s.at(lv), s.at("sys/dev/block/253:1")).unwrap();
            assert_eq!(system.run(&sh), ran(0, runs, said), "{sh:?}: {device}");
        }
    }
}

fn swaps_line_is_lost() -> String {
    let line = "luks-bbbb (/dev/disk/by-uuid/bbbb)";
    tab_warning("of kernel 6.12.0-1", line, MAY_ASK)
}

#[test]
fn a_dracut_without_add_device_makes_the_first_image_again() {
    for sh in shells() {
        let system = TabSystem::new(&[(EL10, Some(TAB_SWAP))], TAB_EL10);
        system.s.write("old", "");
        let runs = format!("{FIRST}{SECOND}{FIRST}");
        let said = format!("unrecognized option\n{}", swaps_line_is_lost());
        assert_eq!(system.run(&sh), ran(0, &runs, &said), "{sh:?}");
        assert_eq!(system.crypttab_in(EL10), TAB_ROOT, "{sh:?}");
    }
}

/// The remade image isn't host-only any more, say.  One warning, for that
/// kernel alone.
#[test]
fn a_line_still_lost_after_the_second_run_is_named() {
    // autorewritten
    for sh in shells() {
        let images = [(EL10, Some(TAB_SWAP)), ("6.12.0-2", Some(""))];
        let system = TabSystem::new(&images, TAB_EL10);
        system.s.write("generic", "");
        let runs = format!("{FIRST}{SECOND}[--force][--kver][6.12.0-2]\n");
        assert_eq!(
            system.run(&sh),
            ran(0, &runs, &swaps_line_is_lost()),
            "{sh:?}"
        );
    }
}

#[test]
fn dracuts_failure_at_the_first_run_is_the_steps() {
    for sh in shells() {
        let system = TabSystem::new(&[(EL10, Some(TAB_SWAP))], TAB_EL10);
        system.s.write("fail", "");
        assert_eq!(system.run(&sh), ran(3, FIRST, ""), "{sh:?}");
    }
}

/// The second and the fallback too, in all three scripts.
#[test]
fn every_run_for_a_crypttab_keeps_the_modules_and_the_resume() {
    // autorewritten
    let keep = "[--add-drivers][ x][--add][resume][--include][ resume=/dev/mapper/luks-bbbb ][/etc/cmdline.d/95resume.conf]";
    let devices = "[--add-device][259:0][--add-device][259:4]";
    let runs = |start: &str, end: &str| {
        let line = |devices: &str| format!("{start}{keep}{devices}{end}\n");
        [line(""), line(devices), line("")].concat()
    };
    let name = "initramfs-6.12.0-1.img";
    let system = |key: &str| {
        let system = TabSystem::new(&[(EL10, None)], TAB_EL10);
        let s = &system.s;
        s.write(&format!("img/{key}"), TAB_SWAP);
        let module = format!("lib/modules/{EL10}/kernel/x.ko");
        s.write("listing", &listing(&["crypt", "resume"], &[&module]));
        s.write("resume", " resume=/dev/mapper/luks-bbbb ");
        s.write("old", "");
        system
    };
    for sh in shells() {
        let r = system(EL10).run(&sh);
        assert_eq!(r.out, runs("[--force][--kver][6.12.0-1]", ""), "{sh:?}");
        for script in [DRACUT_ONE_IMAGE_TAB, DRACUT_ONE_IMAGE_KEEP_MODE_TAB] {
            let r = system(name).run_one_image(&sh, script, name);
            let end = format!("[/boot/{name}][{EL10}]");
            assert_eq!(r.out, runs("[--force]", &end), "{sh:?}");
        }
    }
}

/// Gentoo's, read by its path.
#[test]
fn one_image_keeps_its_crypttab_lines() {
    // autorewritten
    let name = "initramfs-6.12.0-1.img";
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    let first = format!("[--force][/boot/{name}][{EL10}]\n");
    let second =
        format!("[--force][--add-device][259:0][--add-device][259:4][/boot/{name}][{EL10}]\n");
    for (crypttab, runs) in [(&*both, format!("{first}{second}")), (TAB_ROOT, first)] {
        for sh in shells() {
            let system = TabSystem::new(&[(name, Some(crypttab))], TAB_EL10);
            let r = system.run_one_image(&sh, DRACUT_ONE_IMAGE_TAB, name);
            assert_eq!(r, ran(0, &runs, ""), "{sh:?}");
            assert_eq!(system.crypttab_in(name), crypttab, "{sh:?}");
        }
    }
}

/// `TabSystem` whose dracut also writes the image itself, the argument before
/// the last, under its umask 077, and fails from its second run on with
/// $R/fail-later; and whose chown prints the owner it is given.
fn tab_system_of_a_real_image(name: &str, crypttab: Option<&str>) -> TabSystem {
    // autorewritten
    let mut system = TabSystem::new(&[(name, crypttab)], TAB_EL10);
    let tab = &system.bin;
    let bin = system.s.fakes(&[
        ("lsinitrd", &format!("exec {tab}/lsinitrd \"$@\"")),
        (
            "dracut",
            &format!(
                "(umask 077; for a; do i=$z; z=$a; done; rm -f \"$i\"; echo new > \"$i\")\n\
                 if [ -e \"$R/fail-later\" ]; then [ ! -e \"$R/ran\" ] || : > \"$R/fail\"; : > \"$R/ran\"; fi\n\
                 exec {tab}/dracut \"$@\""
            ),
        ),
        (
            "stat",
            &format!("[ \"$1 $2\" != '-c %a %u:%g' ] || exec /usr/bin/stat \"$@\"; exec {tab}/stat \"$@\""),
        ),
        ("chown", "echo \"chown $1\"; exec /usr/bin/chown \"$@\""),
    ]);
    system.bin = bin;
    system
}

/// `DRACUT_ONE_IMAGE_KEEP_MODE_TAB` for the image $R/NAME.
fn keep_mode_tab(name: &str) -> String {
    let script = tab_script(DRACUT_ONE_IMAGE_KEEP_MODE_TAB, 6);
    format!("set -- {EL10} \"$R/{name}\"; {script}")
}

/// After dracut's last run, whichever that is; nothing after a failure.
#[test]
fn an_image_remade_for_its_crypttab_gets_back_its_mode_and_owner() {
    // autorewritten
    let name = "initramfs-6.12.0-1.img";
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    let devices = "[--add-device][259:0][--add-device][259:4]";
    let of_line = "luks-bbbb (/dev/disk/by-uuid/bbbb)";
    for (what, crypttab, file, runs, status, says_lost) in [
        ("one run", TAB_ROOT, "", &[""][..], 0, false),
        ("no crypttab", "", "", &[""], 0, false),
        ("two runs", &both, "", &["", devices], 0, false),
        ("no --add-device", &both, "old", &["", devices, ""], 0, true),
        ("it fails", &both, "fail", &[""], 3, false),
        (
            "only the first works",
            &both,
            "fail-later",
            &["", devices, ""],
            3,
            false,
        ),
    ] {
        for sh in shells() {
            for mode in [0o644, 0o640] {
                let case = format!("{sh:?}: {what}, {mode:o}");
                let TabSystem { s, bin } = tab_system_of_a_real_image(name, Some(crypttab));
                if !file.is_empty() {
                    s.write(file, "");
                }
                s.write(name, "old");
                s.set_mode(name, mode);
                let owner = |m: std::fs::Metadata| format!("{}:{}", m.uid(), m.gid());
                let owned_by = owner(std::fs::metadata(s.at(name)).unwrap());

                let r = s.run(&sh, &keep_mode_tab(name), &bin);
                let image = s.at(name).display().to_string();
                let run = |devices: &&str| format!("[--force]{devices}[{image}][{EL10}]\n");
                let mut out: String = runs.iter().map(run).collect();
                if status == 0 {
                    out += &format!("chown {owned_by}\n");
                }
                assert_eq!((r.status, &r.out), (Some(status), &out), "{case}: {r:?}");
                let lost = tab_warning(&image, of_line, MAY_ASK);
                assert_eq!(r.err.contains(&lost), says_lost, "{case}: {r:?}");
                assert_eq!(r.err.contains("warning"), says_lost, "{case}: {r:?}");

                assert_eq!(s.read(name), "new\n", "{case}");
                let left = if status == 0 { mode } else { 0o600 };
                assert_eq!(s.mode(name), left, "{case}");
                assert_eq!(
                    owner(std::fs::metadata(s.at(name)).unwrap()),
                    owned_by,
                    "{case}"
                );
                if what == "two runs" {
                    assert_eq!(s.read(&format!("img/{name}")), both, "{case}");
                }
            }
        }
    }
}

/// None was there before, or a link was, which could lead to another file.
#[test]
fn an_image_that_was_no_file_keeps_dracuts_mode_and_isnt_chowned() {
    // autorewritten
    let name = "initramfs-6.12.0-1.img";
    for is_link in [false, true] {
        let TabSystem { s, bin } = tab_system_of_a_real_image(name, None);
        if is_link {
            s.write("elsewhere.img", "old");
            symlink("elsewhere.img", s.at(name)).unwrap();
        }
        let r = s.run(SH, &keep_mode_tab(name), &bin);
        assert_eq!(r.status, Some(0), "{r:?}");
        assert_lacks!(r.out, "chown");
        assert_eq!(s.mode(name), 0o600);
    }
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

// `CRYPT_SWAPS_VIEW`: update-initramfs shown the LUKS swap that a restored
// image unlocked (Linux Lite 8.2 on g3, 2026-12-19).

/// /proc/swaps with no swap on.
const NO_SWAPS: &str = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";

const TAB_WITH_SWAP: &str = "luks-root UUID=r none luks\nluks-swap UUID=s none luks\n";

const SWAPS_IMAGE: &str = "boot/initrd.img-7.3.0-linuxlite";

/// update-initramfs that prints the swaps it sees, writes in the target's /tmp
/// and makes each image as cryptsetup-initramfs's hook does: the swap's line
/// only where the device that its `get_resume_devno` reads in /proc/swaps is
/// the swap's mapping, /dev/dm-7.
const CRYPT_UPDATE: &str = r#"echo "update-initramfs $*"; grep '^/dev/' "$R/proc/swaps"
touch "$R/tmp/x" && rm "$R/tmp/x"
dev=$(grep ^/dev/ "$R/proc/swaps" | sort -rnk3 | head -n 1 | cut -d " " -f 1)
for i in "$R"/boot/initrd.img-*; do { echo 'luks-root UUID=r none luks'
[ "$dev" = /dev/dm-7 ] && echo 'luks-swap UUID=s none luks'; } > "$i"; done; :"#;

/// The programs around it: an image is its cryptroot/crypttab; mounting copies
/// the view over $R/proc/swaps, and both are written down in $R/log.
const SWAPS_PROGRAMS: [(&str, &str); 7] = [
    ("chroot", "shift; exec \"$@\""),
    (
        "unmkinitramfs",
        "mkdir -p \"$2/main/cryptroot\" && cp \"$1\" \"$2/main/cryptroot/crypttab\"",
    ),
    (
        "readlink",
        "[ \"$1 $2\" = '-f /dev/mapper/luks-swap' ] && echo /dev/dm-7",
    ),
    (
        "blockdev",
        "[ \"$1 $2\" = '--getsize64 /dev/dm-7' ] && echo 8589934592",
    ),
    (
        "mount",
        "echo \"mount $*\" >> \"$R/log\"; [ \"$1\" = --bind ] && cp \"$3\" \"$3.orig\" && cp \"$2\" \"$3\"",
    ),
    (
        "umount",
        "echo \"umount $*\" >> \"$R/log\"; mv \"$1.orig\" \"$1\"",
    ),
    ("update-initramfs", CRYPT_UPDATE),
];

struct SwapsSystem {
    s: System,
    tmp_was: SystemTime,
}

impl SwapsSystem {
    /// One whose restored image has CRYPTTAB.
    fn new(crypttab: &str) -> Self {
        let s = System::new("crypt-swaps", &["tmp/.keep"]);
        s.write("proc/swaps", NO_SWAPS);
        s.write(SWAPS_IMAGE, crypttab);
        let tmp_was = age(&s.at("tmp"));
        Self { s, tmp_was }
    }

    /// `CRYPT_SWAPS_VIEW` for the swap NAME, by SH, with PROGRAMS in place of
    /// `SWAPS_PROGRAMS`'.
    fn run(&self, sh: &[&str], name: &str, programs: &[(&str, &str)]) -> Ran {
        let bin = self.programs(programs);
        self.s.run(sh, &swaps_script(name, CRYPT_SWAPS_VIEW), &bin)
    }

    fn programs(&self, instead: &[(&str, &str)]) -> String {
        let mut programs = SWAPS_PROGRAMS;
        for (name, body) in instead {
            let old = programs.iter_mut().find(|(n, _)| n == name);
            old.unwrap().1 = body;
        }
        self.s.fakes(&programs)
    }

    fn mounted(&self) -> bool {
        self.s.has("log")
    }

    /// The target is as before but for its image: no view, and /tmp's times.
    #[track_caller]
    fn assert_as_before(&self) {
        assert_eq!(
            self.s.mtime("tmp"),
            self.tmp_was,
            "the target's /tmp's mtime"
        );
        assert_eq!(self.s.read("proc/swaps"), NO_SWAPS);
        assert!(!self.s.has("proc/swaps.orig"), "the view stays");
    }
}

/// VIEW run for the swap NAME before update-initramfs in the chroot.
fn swaps_script(name: &str, view: &str) -> String {
    format!(
        "set -- \"$R\" {} -- chroot \"$R\" update-initramfs -u -k all; {}",
        shell_quote(name),
        view.replace("/boot/", "$R/boot/")
    )
}

/// What it says of NAME, and update-initramfs then.
fn shown(name: &str) -> String {
    format!(
        "{name}: a restored initramfs unlocks it (its cryptroot/crypttab has its line): the chroot's /proc/swaps shows /dev/dm-7 while the initramfs is remade\nupdate-initramfs -u -k all\n"
    )
}

/// The swap's line is as the kernel's `swap_show` writes it: the path padded
/// with spaces to column 40, and two tabs after a size under 10000000 KiB.
#[test]
fn update_initramfs_sees_a_swap_that_the_restored_image_unlocks() {
    // autorewritten
    for (blockdev, size_and_tabs) in [
        ("echo 8589934592", "8388608\t\t"),
        ("echo 10239998976", "9999999\t\t"),
        ("echo 10240000000", "10000000\t"),
        ("echo 17179869184", "16777216\t"),
    ] {
        for sh in shells() {
            let system = SwapsSystem::new(TAB_WITH_SWAP);
            let r = system.run(&sh, "luks-swap", &[("blockdev", blockdev)]);
            let swap = format!("{:<40}partition\t{size_and_tabs}0\t\t-2\n", "/dev/dm-7");
            assert_eq!(r, ran(0, &(shown("luks-swap") + &swap), ""), "{sh:?}");
            assert_eq!(system.s.read(SWAPS_IMAGE), TAB_WITH_SWAP, "{sh:?}");
            system.assert_as_before();
        }
    }
}

#[test]
fn the_view_of_the_swaps_is_a_temporary_file_bound_and_taken_away() {
    // autorewritten
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    system.run(SH, "luks-swap", &[]);
    let log = system.s.read("log");
    let swaps = system.s.at("proc/swaps");
    let (swaps, tmp) = (swaps.display(), system.s.dir.path().join("tmp"));
    let start = format!("mount --bind {}/", tmp.display());
    assert!(log.starts_with(&start), "{log}");
    assert!(
        log.ends_with(&format!(" {swaps}\numount {swaps}\n")),
        "{log}"
    );
    assert_eq!(log.lines().count(), 2, "{log}");
}

/// In the plan's own script: device-mapper escapes the name in its node's.
#[test]
fn a_swaps_mapping_is_found_by_its_nodes_name() {
    // autorewritten
    const DUMPS_NAME: &str = "luks-c5c5c5c5-0000-4000-8000-000000000005";
    for (name, node) in [
        ("\u{e9}change", r"\xc3\xa9change"),
        ("swap(1)", r"swap\x281\x29"),
    ] {
        let in_crypttab = |name: &str| format!(r#""crypttab": [{{"name": "{name}""#);
        let dump = luks_swap("initramfs-tools", "");
        let dump = swapped(&dump, &in_crypttab(DUMPS_NAME), &in_crypttab(name));
        let dump = renamed_all(&dump, &[(DUMPS_NAME, &node.replace('\\', r"\\"))]);
        let b = built_from(&dump, &[]);
        let of_name = |c: &&Cmd| c.argv.get(5).is_some_and(|a| a == name);
        let view = b.stage(Stage::Boot).iter().find(of_name);
        let view = view.unwrap_or_else(|| panic!("{name}: {}", boot_text(&b)));
        let readlink = format!("[ \"$1 $2\" = '-f /dev/mapper/{node}' ] && echo /dev/dm-7");
        let update = CRYPT_UPDATE.replace("luks-swap", name);
        for sh in shells() {
            let crypttab = TAB_WITH_SWAP.replace("luks-swap", name);
            let system = SwapsSystem::new(&crypttab);
            let bin = system.programs(&[("readlink", &readlink), ("update-initramfs", &update)]);
            let r = system.s.run(&sh, &swaps_script(name, &view.argv[2]), &bin);
            assert!(r.out.starts_with(&shown(name)), "{sh:?}: {r:?}");
            assert_eq!((r.status, &*r.err), (Some(0), ""), "{sh:?}");
            assert_eq!(system.s.read(SWAPS_IMAGE), crypttab, "{sh:?}");
            system.assert_as_before();
        }
    }
}

/// update-initramfs as it is, then: nothing mounted, and nothing said.
#[test]
fn a_swap_that_no_restored_image_unlocks_isnt_shown() {
    // autorewritten
    let stopped = "mkdir -p \"$2/main/cryptroot\" && cp \"$1\" \"$2/main/cryptroot/crypttab\" && kill -TERM $PPID";
    let commented = "luks-root UUID=r none luks\n#luks-swap UUID=s none luks\n";
    let root = "luks-root UUID=r none luks\n";
    for (what, crypttab, name, programs) in [
        ("no line", root, "luks-swap", &[][..]),
        ("a comment", commented, "luks-swap", &[]),
        ("a name load doesn't give", TAB_WITH_SWAP, "luks-other", &[]),
        ("part of a name", TAB_WITH_SWAP, "luks-swa", &[]),
        // By a TERM to the chroot's shell, whose directory goes all the same.
        (
            "unpacking stopped",
            TAB_WITH_SWAP,
            "luks-swap",
            &[("unmkinitramfs", stopped)],
        ),
    ] {
        let system = SwapsSystem::new(crypttab);
        let r = system.run(SH, name, programs);
        assert_eq!(r, ran(0, "update-initramfs -u -k all\n", ""), "{what}");
        assert!(!system.mounted(), "{what}");
        system.assert_as_before();
    }
}

#[test]
fn no_swap_is_shown_without_unmkinitramfs() {
    // autorewritten
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let programs = [
        ("chroot", "shift; exec \"$@\""),
        ("update-initramfs", CRYPT_UPDATE),
    ];
    let tools = [
        "awk", "grep", "mktemp", "rm", "cat", "touch", "sort", "head", "cut",
    ];
    let bin = system.s.fakes_and_only(&programs, &tools);
    let script = swaps_script("luks-swap", CRYPT_SWAPS_VIEW);
    let r = system.s.run_with_only(SH, &script, &bin);
    assert_eq!(r, ran(0, "update-initramfs -u -k all\n", ""));
    system.assert_as_before();
}

#[test]
fn a_swap_whose_mapping_isnt_open_is_named() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let r = system.run(SH, "luks-swap", &[("readlink", "exit 1")]);
    let said = "warning: luks-swap: a restored initramfs unlocks it, but /dev/mapper/luks-swap isn't open: the remade one won't\n";
    assert_eq!(r, ran(0, "update-initramfs -u -k all\n", said));
    assert!(!system.mounted());
    system.assert_as_before();
}

#[test]
fn a_swap_that_the_remade_image_doesnt_unlock_is_named() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let deaf = "echo \"update-initramfs $*\"; echo 'luks-root UUID=r none luks' > \"$R/boot/initrd.img-7.3.0-linuxlite\"";
    let r = system.run(SH, "luks-swap", &[("update-initramfs", deaf)]);
    let said = "warning: luks-swap: no remade initramfs's cryptroot/crypttab has its line, which the restored one had: the restored system won't unlock it at boot\n";
    assert_eq!(r, ran(0, &shown("luks-swap"), said));
    system.assert_as_before();
}

/// And no check of the image after it.
#[test]
fn a_failed_update_initramfs_fails_the_step_and_the_view_goes() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let failing =
        "echo \"update-initramfs $*\"; grep -q '^/dev/dm-7' \"$R/proc/swaps\" || exit 9; exit 5";
    let r = system.run(SH, "luks-swap", &[("update-initramfs", failing)]);
    assert_eq!(r, ran(5, &shown("luks-swap"), ""));
    system.assert_as_before();
}

#[test]
fn the_view_goes_when_a_signal_ends_the_step() {
    // autorewritten
    for (signal, status) in signals() {
        let killed = format!(
            "grep -q '^/dev/dm-7' \"$R/proc/swaps\" && echo saw; kill -{signal} $PPID; echo built"
        );
        for sh in shells() {
            let system = SwapsSystem::new(TAB_WITH_SWAP);
            let r = system.run(&sh, "luks-swap", &[("update-initramfs", &killed)]);
            assert_eq!(r.status, Some(status), "{sh:?}: {r:?}");
            assert!(r.out.ends_with("saw\nbuilt\n"), "{sh:?}: {r:?}");
            assert_has!(system.s.read("log"), "umount ", "{sh:?}");
            system.assert_as_before();
        }
    }
}

/// Before update-initramfs runs.
#[test]
fn a_view_that_cant_be_bound_fails_the_step() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let r = system.run(SH, "luks-swap", &[("mount", "exit 32")]);
    assert_eq!(r.status, Some(32), "{r:?}");
    assert_lacks!(r.out, "update-initramfs");
    system.assert_as_before();
}

#[test]
fn a_view_that_isnt_taken_away_fails_the_step() {
    let system = SwapsSystem::new(TAB_WITH_SWAP);
    let r = system.run(SH, "luks-swap", &[("umount", "exit 32")]);
    assert_eq!(r.status, Some(1), "{r:?}");
    let said = "/proc/swaps: the view of the swaps not taken away\n";
    assert_has!(r.err, said);
    assert_eq!(system.s.mtime("tmp"), system.tmp_was);
}

// KaOS (docs/design/kaos.md): both of Limine's images, by linux's pacman hook
// or by dracut.

const KAOS_KERNEL: &str = "6.18.9-1-bkotest";
const KAOS_IMAGE: &str = "boot/initramfs-linux.img";
const KAOS_FALLBACK: &str = "boot/initramfs-linux-fallback.img";
const KAOS_VMLINUZ: &str = "boot/vmlinuz-linux";
const KAOS_HOOK: &str = "usr/share/libalpm/scripts/dracut-install";
const CONF_D: &str = "etc/dracut.conf.d";
const KEEP: &str = "etc/dracut.conf.d/zz-bko-holt-keep.conf";

/// The drop-in, as the hook or dracut finds it.
const KEPT: &str = "add_drivers+=\" xfs \"\nadd_dracutmodules+=\" resume \"\n";

/// Prints the drop-in and writes both images.
const HOOK: &str = r#"echo hook; cat "$R/etc/dracut.conf.d/zz-bko-holt-keep.conf" 2>/dev/null
echo new > "$R/boot/initramfs-linux.img"; echo new > "$R/boot/initramfs-linux-fallback.img""#;

/// Prints its arguments and the drop-in, and writes the image.
const KAOS_FAKE_DRACUT: &str = r#"echo "dracut $*"; cat "$R/etc/dracut.conf.d/zz-bko-holt-keep.conf" 2>/dev/null
for a; do case $a in -*) ;; *) echo new > "$a"; exit 0 ;; esac; done"#;

struct KaosSystem {
    s: System,
    /// What lsinitrd lists of the restored image; it fails without.
    listing: Option<String>,
}

impl KaosSystem {
    /// One kernel, with its images as old as the source, and no hook.  The
    /// image had the module xfs, one that isn't in the tree any more and
    /// dracut's resume module.
    fn new() -> Self {
        // autorewritten
        let xfs = format!("lib/modules/{KAOS_KERNEL}/kernel/fs/xfs/xfs.ko.zst");
        let gone = format!("lib/modules/{KAOS_KERNEL}/kernel/drivers/gone.ko.zst");
        // A directory with no kernel/ is no kernel's.
        let extra = "lib/modules/extramodules-6.18/x.ko";
        let s = System::new("kaos", &[&xfs, extra]);
        std::fs::create_dir_all(s.at(CONF_D)).unwrap();
        for f in [KAOS_IMAGE, KAOS_FALLBACK, KAOS_VMLINUZ] {
            s.write(f, "old");
            age(&s.at(f));
        }
        let files = [&*xfs, &gone, "usr/lib/dracut/hooks/resume"];
        let listing = Some(listing(&["crypt", "resume"], &files));
        Self { s, listing }
    }

    fn with_hook(hook: &str) -> Self {
        let system = Self::new();
        system.s.write(KAOS_HOOK, &format!("#!/bin/sh\n{hook}\n"));
        executable(system.s.at(KAOS_HOOK));
        system
    }

    /// `KAOS_DRACUT` run by SH, with PROGRAMS too.  However it ends, the times
    /// of /etc and dracut.conf.d stay, as does whether there is one; and the
    /// image's 95resume.conf isn't asked for, as dracut is
    /// --no-hostonly-cmdline here.
    #[track_caller]
    fn run_with(&self, sh: &[&str], programs: &[(&str, &str)]) -> Ran {
        // autorewritten
        let s = &self.s;
        let lsinitrd = match &self.listing {
            Some(text) => {
                format!("[ \"$1\" != -f ] || : > \"$R/asked-f\"\ncat <<'EOF'\n{text}EOF")
            }
            None => "exit 1".into(),
        };
        let fakes = [("dracut", KAOS_FAKE_DRACUT), ("lsinitrd", &*lsinitrd)];
        let bin = s.fakes(&[&fakes, programs].concat());
        let dirs = || [CONF_D, "etc"].map(|d| s.has(d).then(|| s.mtime(d)));
        for dir in [CONF_D, "etc"].iter().filter(|d| s.at(d).is_dir()) {
            age(&s.at(dir));
        }
        let was = dirs();
        let r = s.run(sh, &kaos_script(), &bin);
        assert_eq!(dirs(), was, "{r:?}");
        assert!(!s.has("asked-f"), "{r:?}");
        r
    }

    #[track_caller]
    fn run(&self) -> Ran {
        self.run_with(SH, &[])
    }
}

fn kaos_script() -> String {
    // autorewritten
    let places = [
        "/usr/share/",
        "/boot/",
        "/lib/modules",
        "=/etc/",
        " /etc",
        "\"/$p\"",
    ];
    under_r(KAOS_DRACUT, &places, 10)
}

#[test]
fn kaoss_images_are_made_by_dracut_without_the_hook() {
    // autorewritten
    let system = KaosSystem::new();
    let s = &system.s;
    let (image, fallback) = (s.at(KAOS_IMAGE), s.at(KAOS_FALLBACK));
    let runs = format!(
        "dracut -f --no-hostonly-cmdline {} --kver {KAOS_KERNEL}\n{KEPT}dracut -f --no-hostonly --no-hostonly-cmdline {} --kver {KAOS_KERNEL}\n{KEPT}",
        image.display(),
        fallback.display()
    );
    for sh in shells() {
        assert_eq!(system.run_with(&sh, &[]), ran(0, &runs, ""), "{sh:?}");
        assert_eq!([s.read(KAOS_IMAGE), s.read(KAOS_FALLBACK)], ["new\n"; 2]);
        assert!(!s.has(KEEP), "{sh:?}");
    }
}

/// These aren't the system's names for them, then: nothing is made.
#[test]
fn without_the_hook_each_of_linuxs_files_must_be_there() {
    // autorewritten
    for gone in [KAOS_VMLINUZ, KAOS_FALLBACK, KAOS_IMAGE] {
        let system = KaosSystem::new();
        system.s.remove(gone);
        let said = format!(
            "KaOS: no {}, and no {}: not linux's images to remake\n",
            system.s.at(KAOS_HOOK).display(),
            system.s.at(gone).display()
        );
        assert_eq!(system.run(), ran(1, "", &said), "{gone}");
        assert!(!system.s.has(gone), "{gone}");
        for other in [KAOS_IMAGE, KAOS_FALLBACK].iter().filter(|f| **f != gone) {
            assert_eq!(system.s.read(other), "old", "{gone}");
        }
    }
}

/// Which of them vmlinuz-linux is can't be told.
#[test]
fn without_the_hook_two_kernels_are_refused() {
    let system = KaosSystem::new();
    system.s.write("lib/modules/6.17.1-1/kernel/x.ko", "");
    let r = system.run();
    assert_eq!((r.status, &*r.out), (Some(1), ""), "{r:?}");
    assert_has!(r.err, "and 2 kernels with modules in ");
    assert_eq!(system.s.read(KAOS_IMAGE), "old");
}

#[test]
fn kaoss_hook_makes_both_images_and_finds_the_drop_in() {
    let system = KaosSystem::with_hook(HOOK);
    let kept = format!("hook\n{KEPT}");
    for sh in shells() {
        assert_eq!(system.run_with(&sh, &[]), ran(0, &kept, ""), "{sh:?}");
        assert!(!system.s.has(KEEP), "{sh:?}");
    }
}

#[test]
fn a_dracut_conf_d_made_for_the_drop_in_goes_with_it() {
    let system = KaosSystem::with_hook(HOOK);
    system.s.remove(CONF_D);
    assert_eq!(system.run(), ran(0, &format!("hook\n{KEPT}"), ""));
}

/// lsinitrd can't read a mkinitcpio image, or there is no dracut.
#[test]
fn an_unreadable_image_gives_no_drop_in() {
    let mut system = KaosSystem::with_hook(HOOK);
    system.listing = None;
    assert_eq!(system.run(), ran(0, "hook\n", ""));
}

#[test]
fn an_administrators_drop_in_of_that_name_stays() {
    // autorewritten
    let system = KaosSystem::with_hook(HOOK);
    system.s.write(KEEP, "# theirs\n");
    assert_eq!(system.run(), ran(0, "hook\n# theirs\n", ""));
    assert_eq!(system.s.read(KEEP), "# theirs\n");
    // A link that leads nowhere is someone's too.
    system.s.remove(KEEP);
    symlink("nowhere.conf", system.s.at(KEEP)).unwrap();
    assert_eq!(system.run(), ran(0, "hook\n", ""));
    assert!(system.s.at(KEEP).is_symlink());
}

#[test]
fn a_dracut_conf_d_that_isnt_a_directory_stays() {
    let system = KaosSystem::with_hook(HOOK);
    system.s.remove(CONF_D);
    system.s.write(CONF_D, "not a dir\n");
    assert_eq!(system.run(), ran(0, "hook\n", ""));
    assert_eq!(system.s.read(CONF_D), "not a dir\n");
}

/// dracut sources the drop-in as bash.  Every name is looked at, not the first
/// alone.
#[test]
fn a_module_name_that_bash_could_run_fails_the_step_first() {
    // autorewritten
    let mut system = KaosSystem::with_hook(HOOK);
    let module = format!("lib/modules/{KAOS_KERNEL}/kernel/fs/x\"y.ko.zst");
    system.s.write(&module, "");
    let xfs = format!("lib/modules/{KAOS_KERNEL}/kernel/fs/xfs/xfs.ko.zst");
    system.listing = Some(listing(&["crypt", "resume"], &[&xfs, &module]));
    let said = format!(
        "KaOS: a kernel module in {} has a name outside [A-Za-z0-9_-], not for {}\n",
        system.s.at(KAOS_IMAGE).display(),
        system.s.at(KEEP).display()
    );
    assert_eq!(system.run(), ran(1, "", &said));
    assert_eq!(system.s.read(KAOS_IMAGE), "old");
}

/// By an EXIT trap, which dash runs on no fatal signal, so the signals exit.
#[test]
fn a_signal_while_kaoss_hook_runs_leaves_no_drop_in() {
    // autorewritten
    let kept = format!("hook\n{KEPT}");
    for (signal, status) in signals() {
        for has_conf_d in [true, false] {
            for sh in shells() {
                let system = KaosSystem::with_hook(&format!("{HOOK}; kill -{signal} $PPID"));
                if !has_conf_d {
                    system.s.remove(CONF_D);
                }
                let r = system.run_with(&sh, &[]);
                let case = format!("{sh:?}: {signal}, {has_conf_d}");
                assert_eq!((r.status, &*r.out), (Some(status), &*kept), "{case}");
                assert!(!system.s.has(KEEP), "{case}");
            }
        }
    }
}

/// Before the cleanup would know to remove it, or after it has marked itself
/// done.
#[test]
fn a_signal_while_dracut_conf_d_is_made_or_removed_is_ignored() {
    // autorewritten
    let kept = format!("hook\n{KEPT}");
    for tool in ["mkdir", "rmdir"] {
        let stopped = format!("kill -TERM $PPID; exec /bin/{tool} \"$@\"");
        for sh in shells() {
            let system = KaosSystem::with_hook(HOOK);
            system.s.remove(CONF_D);
            let r = system.run_with(&sh, &[(tool, &stopped)]);
            assert_eq!((r.status, &*r.out), (Some(0), &*kept), "{sh:?}: {tool}");
        }
    }
}

/// Its status is its last command's: the image's own age tells.
#[test]
fn an_image_that_kaoss_hook_didnt_make_fails_the_step() {
    for (made, not_made) in [(KAOS_FALLBACK, KAOS_IMAGE), (KAOS_IMAGE, KAOS_FALLBACK)] {
        let system = KaosSystem::with_hook(&format!("false; echo new > \"$R/{made}\""));
        let said = format!("KaOS: {} wasn't remade\n", system.s.at(not_made).display());
        assert_eq!(system.run(), ran(1, "", &said));
    }
}

#[test]
fn kaoss_hooks_failure_is_the_steps() {
    let system = KaosSystem::with_hook("exit 5");
    assert_eq!(system.run(), ran(5, "", ""));
    assert!(!system.s.has(KEEP));
}

/// `KAOS_DRACUT` whichever generator the dump found, not dracut's own choice
/// of path; and Limine as restored, its NVRAM entry made again.
#[test]
fn a_plan_for_kaos_remakes_its_images_and_keeps_limine() {
    // autorewritten
    for generator in ["dracut", "mkinitcpio"] {
        let efi = one_entry("KaOS with Limine Bootloader", "\\limine\\BOOTX64.EFI");
        let mut dump = uefi_sample(&[], &efi);
        set_os(&mut dump, "kaos", "");
        set(&mut dump, "boot.esps.0.device", "vda1");
        set(&mut dump, "boot.esps.0.mounted_at", "/boot");
        let dump = changed(
            &dump,
            &[
                (
                    "boot.loader",
                    r#"{"name": "limine", "firmware": "uefi", "via_shim": false, "package": "limine"}"#,
                ),
                (
                    "boot.initramfs",
                    &format!(r#"{{"generator": "{generator}"}}"#),
                ),
                (
                    "boot.packages",
                    r#"{"dracut": "110-1", "limine": "10.6.3-1"}"#,
                ),
            ],
        );
        let b = built_from(&dump, &[]);
        assert_empty!(b.problems, "{generator}");
        let boot = text(b.stage(Stage::Boot));
        let kaos = shell_quote(KAOS_DRACUT);
        assert_has!(
            boot,
            format!("chroot /mnt/bko-target sh -c {kaos}\n"),
            "{generator}"
        );
        let each_kernel = shell_quote(DRACUT_EACH_KERNEL);
        for no in [&*each_kernel, "mkinitcpio -P", "--regenerate-all", "grub"] {
            assert_lacks!(boot, no, "{generator}");
        }
        assert_has!(
            boot,
            "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'KaOS with Limine Bootloader' --loader '\\limine\\BOOTX64.EFI'\n"
        );
        assert_has!(
            b.notes.join("\n"),
            "Limine: its EFI binary and limine.conf came back with the ESP; nothing to install"
        );
    }
}
