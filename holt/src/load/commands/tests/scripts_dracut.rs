//! Tests of commands/scripts.rs: dracut run for each kernel, or for one image,
//! with what the restored image had, read by lsinitrd or by bsdtar.

use super::scripts::{DRACUT, Ran, SH, System, listing, lsinitrd, ran, under_r};
use super::shells;
use crate::load::commands::scripts::{
    DRACUT_EACH_KERNEL, DRACUT_EACH_KERNEL_BSDTAR, DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_KEEP_MODE,
    DRACUT_ONE_IMAGE_KEEP_MODE_TAB, DRACUT_ONE_IMAGE_TAB,
};
use crate::testutil::executable;
use std::os::unix::fs::MetadataExt;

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
