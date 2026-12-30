//! Tests of commands/scripts.rs.

use super::{
    age, built_from, fakes, luks_swap, mtime, run_script, run_script_in, shells, swapped, text,
    touch,
};
use crate::load::commands::scripts::{
    CRYPT_SWAPS_VIEW, DRACUT_EACH_KERNEL, DRACUT_EACH_KERNEL_BSDTAR, DRACUT_EACH_KERNEL_TAB,
    DRACUT_ONE_IMAGE, DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB,
    DRACUT_ONE_IMAGE_TAB, DRACUT_REBUILD_RESUME, KAOS_DRACUT, UPDATE_INITRAMFS_RESUME,
};
use crate::load::layout::sample;
use crate::load::{Stage, shell_quote};

/// `DRACUT_EACH_KERNEL` run by sh over a fake tree ($R for the chroot's
/// /), with a fake lsinitrd (the restored images' listings, as
/// openSUSE's prints them) and a dracut that prints its arguments and
/// the files it was given to --include.
#[test]
fn dracut_keeps_the_restored_images_modules() {
    let t = crate::testutil::TempDir::new("dracut-mods");
    let (r, k, k2) = (
        t.path().join("root"),
        "6.12.0-160100.8-default",
        "7.0.1-1-default",
    );
    touch(
        &r,
        &[
            format!("usr/lib/modules/{k}/kernel/fs/efivarfs/efivarfs.ko.zst"),
            format!("lib/modules/{k}/kernel/drivers/block/loop.ko"),
            format!("lib/modules/{k2}/kernel/fs/btrfs/btrfs.ko.zst"),
            "lib/modules/6.11.0-gone/modules.dep".into(),
        ],
    );
    let listing = format!(
        "Image: /boot/initrd-{k}: 24M\n\
             ========================================================================\n\
             Version: dracut-059+suse.640.g3a1b2c3d\n\
             \n\
             Arguments:  --force --kver '{k}'\n\
             \n\
             dracut modules:\n\
             systemd\n\
             resume\n\
             btrfs\n\
             ========================================================================\n\
             lrwxrwxrwx   1 root     root            7 Oct 19 06:31 lib -> usr/lib\n\
             drwxr-xr-x   1 root     root            0 Nov 14 10:46 usr/lib/modules/{k}/kernel/fs/efivarfs\n\
             -rw-r--r--   1 root     root        17655 Oct 19 06:31 usr/lib/modules/{k}/kernel/fs/efivarfs/efivarfs.ko.zst\n\
             -rw-r--r--   1 root     root        25282 Oct 19 06:31 lib/modules/{k}/kernel/drivers/block/loop.ko\n\
             -rw-r--r--   1 root     root        25282 Oct 19 06:31 usr/lib/modules/{k}/kernel/drivers/scsi/gone.ko.xz\n\
             -rw-r--r--   1 root     root          512 Oct 19 06:31 usr/lib/dracut/hooks/resume\n\
             -rw-r--r--   1 root     root         9001 Oct 19 06:31 usr/lib/modules/{k}/modules.dep\n\
             ========================================================================\n"
    );
    // k2's image had no resume module: its listing names only files
    // with "resume" in them.
    let listing2 = format!(
        "Image: /boot/initrd-{k2}: 20M\n\
             dracut modules:\n\
             systemd\n\
             btrfs\n\
             ========================================================================\n\
             -rw-r--r--   1 root     root          512 Oct 19 06:31 resume\n\
             ========================================================================\n"
    );
    let lsinitrd = format!(
        "[ \"$1\" = -k ] || exit 2\n\
             case \"$2 $3 $4\" in\n\
             '{k} -f etc/cmdline.d/95resume.conf') echo ' resume=UUID=eee0e84a-5975-4d26-b706-4145f8ebd5db' ;;\n\
             '{k}  ') cat <<'EOF'\n{listing}EOF\n;;\n\
             '{k2}  ') cat <<'EOF'\n{listing2}EOF\n;;\n\
             *) echo \"no initramfs for $2\" >&2; exit 1 ;;\nesac\n"
    );
    let dracut = "printf '[%s]' \"$@\"; echo\nwhile [ $# -gt 0 ]; do [ \"$1\" = --include ] && echo \"$3: $(cat \"$2\")\"; shift; done\n".to_string();
    let bin = fakes(
        t.path(),
        &[("lsinitrd", lsinitrd.clone()), ("dracut", dracut)],
    );
    let script = DRACUT_EACH_KERNEL
        .replace("/lib/modules/*", "$R/lib/modules/*")
        .replace("\"/$p\"", "\"$R/$p\"");
    assert_eq!(script.matches("$R/").count(), 2, "{script}");
    let tmp = t.path().join("tmp");
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    let mut lines = out.lines();
    // The modules the image had and the tree still has, in its order;
    // the resume module, and the resume= its command line had.
    let first = lines.next().unwrap();
    let inc = first
        .find("[--include][")
        .map(|i| &first[i + 12..])
        .and_then(|r| r.split(']').next())
        .unwrap_or_else(|| panic!("{first}"));
    assert_eq!(
        first,
        format!(
            "[--force][--kver][{k}][--add-drivers][ efivarfs loop][--add][resume][--include][{inc}][/etc/cmdline.d/95resume.conf]"
        )
    );
    assert_eq!(
        lines.next(),
        Some("/etc/cmdline.d/95resume.conf:  resume=UUID=eee0e84a-5975-4d26-b706-4145f8ebd5db")
    );
    // A kernel whose image had no resume module: none added; a
    // directory with no kernel/ (6.11.0-gone) is no kernel.
    assert_eq!(
        lines.next(),
        Some(format!("[--force][--kver][{k2}]").as_str())
    );
    assert_eq!(lines.next(), None);
    // The --include file is removed.
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    // No kernel at all: it fails, as before.
    let empty = t.path().join("empty");
    std::fs::create_dir_all(empty.join("lib/modules")).unwrap();
    assert!(
        !run_script(&script, &bin, &empty, &tmp, None)
            .status
            .success()
    );
    // dracut's failure is the script's, and the file is removed.
    let failing = fakes(
        t.path(),
        &[("dracut", "exit 3".into()), ("lsinitrd", lsinitrd)],
    );
    assert_eq!(
        run_script(&script, &failing, &r, &tmp, None).status.code(),
        Some(3)
    );
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
}

/// `DRACUT_EACH_KERNEL_BSDTAR` (`OpenMandriva`, docs/design/openmandriva.md)
/// run by sh over a fake tree ($R for the chroot's /), with a fake bsdtar
/// and skipcpio reading stand-in images (an early cpio then the main
/// archive, or the main archive alone) and a dracut that prints its
/// arguments and the files it was given to --include.  The same keeping as
/// `DRACUT_EACH_KERNEL`'s, from `/boot/initrd-K.img`: the modules still in
/// the tree (a leading ./ or none), the resume module from modules.txt (not
/// from a file named resume) with its 95resume.conf; no image, plain
/// dracut with a message; an image bsdtar can't read, plain dracut with a
/// message; an early cpio with no skipcpio, a stop before dracut (2).
#[cfg(unix)]
#[test]
fn dracut_bsdtar_keeps_the_restored_images_modules() {
    let t = crate::testutil::TempDir::new("dracut-bsdtar");
    let (r, l) = (t.path().join("root"), t.path().join("L"));
    let (k6, k7, k8, k9) = (
        "7.2.6-desktop-1omv2690",
        "7.2.7-desktop-1omv2690",
        "7.2.8-desktop-1omv2690",
        "7.2.9-desktop-1omv2690",
    );
    touch(
        &r,
        &[
            format!("lib/modules/{k6}/kernel/x"),
            format!("usr/lib/modules/{k7}/kernel/fs/efivarfs/efivarfs.ko.zst"),
            format!("lib/modules/{k7}/kernel/drivers/block/loop.ko"),
            format!("lib/modules/{k8}/kernel/fs/btrfs/btrfs.ko.zst"),
            format!("lib/modules/{k9}/kernel/y"),
        ],
    );
    let write = |p: std::path::PathBuf, body: &str| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
    };
    let boot = |k: &str| r.join(format!("boot/initrd-{k}.img"));
    write(
        boot(k7),
        &format!("070701\nearly=early_cpio,kernel/x86/microcode/GenuineIntel.bin\nmain={k7}\n"),
    );
    write(boot(k8), &format!("ZSTD..\nmain={k8}\n"));
    write(boot(k9), &format!("ZSTD..\nmain={k9}\n"));
    write(
        l.join(format!("{k7}.list")),
        &format!(
            "early_cpio\n./usr/lib/modules/{k7}/kernel/fs/efivarfs/efivarfs.ko.zst\nlib/modules/{k7}/kernel/drivers/block/loop.ko\nusr/lib/modules/{k7}/kernel/drivers/scsi/gone.ko.xz\nusr/lib/dracut/hooks/resume\nusr/lib/dracut/modules.txt\netc/cmdline.d/95resume.conf\n"
        ),
    );
    write(
        l.join(k7).join("usr/lib/dracut/modules.txt"),
        "systemd\nresume\nbtrfs\n",
    );
    write(
        l.join(k7).join("etc/cmdline.d/95resume.conf"),
        " resume=UUID=0e1a2b3c-0000-4000-8000-0000000000aa\n",
    );
    // k8's image had no resume module: only a file named resume.
    write(
        l.join(format!("{k8}.list")),
        &format!(
            "lib/modules/{k8}/kernel/fs/btrfs/btrfs.ko.zst\nusr/lib/dracut/hooks/resume\nusr/lib/dracut/modules.txt\n"
        ),
    );
    write(
        l.join(k8).join("usr/lib/dracut/modules.txt"),
        "systemd\nbtrfs\n",
    );
    let skipcpio = r.join("usr/lib/dracut/skipcpio");
    write(skipcpio.clone(), "#!/bin/sh\ngrep '^main=' \"$1\"\n");
    crate::testutil::executable(&skipcpio);
    let bsdtar = "L=\"$R/../L\"\ncase \"$1\" in\n\
         -tf) if [ \"$2\" = - ]; then k=$(sed -n 's/^main=//p'); [ -f \"$L/$k.list\" ] || exit 1; cat \"$L/$k.list\"; else sed -n 's/^early=//p' \"$2\" | tr , '\\n'; fi ;;\n\
         -xOf) k=$(sed -n 's/^main=//p'); [ -f \"$L/$k/$3\" ] || { echo \"bsdtar: $3: Not found in archive\" >&2; exit 1; }; cat \"$L/$k/$3\" ;;\n\
         *) exit 2 ;;\nesac\n"
        .to_string();
    let dracut = "printf '[%s]' \"$@\"; echo\nwhile [ $# -gt 0 ]; do [ \"$1\" = --include ] && echo \"$3: $(cat \"$2\")\"; shift; done\n".to_string();
    let bin = fakes(t.path(), &[("bsdtar", bsdtar.clone()), ("dracut", dracut)]);
    let script = bsdtar_script_at_r();
    let tmp = t.path().join("tmp");
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    let mut lines = out.lines();
    assert_eq!(
        lines.next(),
        Some(format!("[--force][--kver][{k6}]").as_str())
    );
    let second = lines.next().unwrap();
    let inc = second
        .find("[--include][")
        .map(|i| &second[i + 12..])
        .and_then(|r| r.split(']').next())
        .unwrap_or_else(|| panic!("{second}"));
    assert_eq!(
        second,
        format!(
            "[--force][--kver][{k7}][--add-drivers][ efivarfs loop][--add][resume][--include][{inc}][/etc/cmdline.d/95resume.conf]"
        )
    );
    assert_eq!(
        lines.next(),
        Some("/etc/cmdline.d/95resume.conf:  resume=UUID=0e1a2b3c-0000-4000-8000-0000000000aa")
    );
    assert_eq!(
        lines.next(),
        Some(format!("[--force][--kver][{k8}][--add-drivers][ btrfs]").as_str())
    );
    assert_eq!(
        lines.next(),
        Some(format!("[--force][--kver][{k9}]").as_str())
    );
    assert_eq!(lines.next(), None);
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_eq!(
        err.lines().collect::<Vec<_>>(),
        [
            format!(
                "{k6} has no {}, nor an image where lsinitrd -k looks: dracut makes one with no kernel modules or resume kept",
                boot(k6).display()
            ),
            format!(
                "{}: bsdtar can't read it: made again without its kernel modules and resume kept",
                boot(k9).display()
            )
        ],
        "{err}"
    );
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    // An early cpio with no skipcpio to read past it: a missing tool, not
    // a bad image; the step stops before k7's dracut, which would drop
    // what the image kept.
    std::fs::remove_file(&skipcpio).unwrap();
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert_eq!(
        o.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        format!("[--force][--kver][{k6}]\n")
    );
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert!(
        err.contains("starts with an early cpio, but there's no /usr/lib/dracut/skipcpio")
            && err.contains(&format!(
                "{}: not read, for want of the tool above: stopped before dracut",
                boot(k7).display()
            )),
        "{err}"
    );
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    // No kernel at all: it fails, as DRACUT_EACH_KERNEL does.
    let empty = t.path().join("empty");
    std::fs::create_dir_all(empty.join("lib/modules")).unwrap();
    assert!(
        !run_script(&script, &bin, &empty, &tmp, None)
            .status
            .success()
    );
    // dracut's failure is the script's, and the file is removed.
    write(skipcpio.clone(), "#!/bin/sh\ngrep '^main=' \"$1\"\n");
    crate::testutil::executable(&skipcpio);
    let failing = fakes(t.path(), &[("dracut", "exit 3".into()), ("bsdtar", bsdtar)]);
    assert_eq!(
        run_script(&script, &failing, &r, &tmp, None).status.code(),
        Some(3)
    );
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
}

/// `DRACUT_EACH_KERNEL_BSDTAR` with $R for the chroot's /: every absolute
/// path it reads is under $R (messages and skipcpio's second place aside),
/// and no lsinitrd run.
fn bsdtar_script_at_r() -> String {
    let script = DRACUT_EACH_KERNEL_BSDTAR
        .replace("/lib/modules/*", "$R/lib/modules/*")
        .replace("\"/$p\"", "\"$R/$p\"")
        .replace("\"/boot/", "\"$R/boot/")
        .replace("\"/efi/", "\"$R/efi/")
        .replace("\"/usr/lib/modules/", "\"$R/usr/lib/modules/")
        .replace("\"/etc/machine-id\"", "\"$R/etc/machine-id\"")
        .replace("for y in /usr/lib/dracut/", "for y in $R/usr/lib/dracut/");
    assert_eq!(script.matches("$R/").count(), 15, "{script}");
    for p in ["\"/boot", "\"/efi", "\"/etc", "\"/usr", " /lib"] {
        assert!(!script.contains(p), "{p}: {script}");
    }
    assert!(!script.contains("$(lsinitrd"), "{script}");
    script
}

/// `DRACUT_EACH_KERNEL_BSDTAR`'s other cases, under fakes: no bsdtar is a
/// stop before dracut (2), not a plain remake; no `/boot/initrd-K.img` is
/// said, and the image read is the one dracut 112's `lsinitrd -k` finds,
/// in its order (the machine-id's, or Default's, then
/// /boot/initramfs-K.img, then /boot/initr*K*), or none, a plain dracut;
/// a bsdtar that fails after some names is an image it can't read (plain
/// dracut, a message), not a listing.  In each of `shells`.
#[cfg(unix)]
#[test]
fn dracut_bsdtar_missing_tools_other_images_partial_lists() {
    let t = crate::testutil::TempDir::new("dracut-bsdtar-cases");
    let r = t.path().join("root");
    let k = "7.2.7-desktop-1omv2690";
    touch(
        &r,
        &[
            format!("lib/modules/{k}/kernel/fs/xfs/xfs.ko.zst"),
            format!("lib/modules/{k}/kernel/fs/btrfs/btrfs.ko.zst"),
        ],
    );
    let write = |p: &str, body: &str| {
        let p = r.join(p);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, body).unwrap();
    };
    // An image: the names its main archive lists, and bsdtar's status
    // after them.
    let image = |names: &str, status: u8| format!("ZSTD\nnames={names}\nstatus={status}\n");
    let bsdtar = "[ \"$1 $2\" = '-tf -' ] || exit 2\nin=$(cat)\nprintf '%s\\n' \"$in\" | sed -n 's/^names=//p' | tr , '\\n'\nexit $(printf '%s\\n' \"$in\" | sed -n 's/^status=//p')";
    let dracut = "printf '[%s]' \"$@\"; echo";
    let bin = fakes(
        t.path(),
        &[("bsdtar", bsdtar.into()), ("dracut", dracut.into())],
    );
    let script = bsdtar_script_at_r();
    let tmp = t.path().join("tmp");
    // Each shell gives the same (OpenMandriva's sh is bash; no pipefail).
    let run = |bin: &str, path: Option<&str>| {
        let all: Vec<_> = shells()
            .iter()
            .map(|sh| {
                // By its path: PATH may be BIN alone.
                let at = ["/usr/bin", "/bin"]
                    .iter()
                    .map(|d| std::path::Path::new(d).join(sh[0]))
                    .find(|p| p.exists())
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| sh[0].to_string());
                let sh: Vec<&str> = std::iter::once(at.as_str())
                    .chain(sh[1..].iter().copied())
                    .collect();
                let o = run_script_in(&sh, &script, bin, &r, &tmp, path);
                (
                    o.status.code(),
                    String::from_utf8_lossy(&o.stdout).into_owned(),
                    String::from_utf8_lossy(&o.stderr).into_owned(),
                )
            })
            .collect();
        assert!(all.windows(2).all(|w| w[0] == w[1]), "{all:?}");
        all.into_iter().next().unwrap()
    };
    let xfs = format!("lib/modules/{k}/kernel/fs/xfs/xfs.ko.zst");
    let btrfs = format!("./lib/modules/{k}/kernel/fs/btrfs/btrfs.ko.zst");
    let plain = format!("[--force][--kver][{k}]\n");
    let rp = |p: &str| format!("{}/{p}", r.display());

    // No bsdtar: a missing tool, not a bad image; dracut not run.
    write(&format!("boot/initrd-{k}.img"), &image(&xfs, 0));
    let bare = fakes(t.path(), &[("dracut", dracut.into())]);
    for tool in ["head", "tr", "sed", "grep", "cat", "mktemp", "rm"] {
        let real = ["/usr/bin", "/bin"]
            .iter()
            .map(|d| std::path::Path::new(d).join(tool))
            .find(|p| p.exists())
            .unwrap_or_else(|| panic!("no {tool}"));
        std::os::unix::fs::symlink(real, std::path::Path::new(&bare).join(tool)).unwrap();
    }
    let (code, out, err) = run(&bare, Some(&bare));
    assert_eq!(code, Some(2), "{err}");
    assert_eq!(out, "");
    assert!(
        err.contains(&format!(
            "there's no bsdtar to read {}",
            rp(&format!("boot/initrd-{k}.img"))
        )) && err.contains("stopped before dracut"),
        "{err}"
    );

    // bsdtar failing after some names: not a listing; plain, with a message.
    write(
        &format!("boot/initrd-{k}.img"),
        &image(&format!("{xfs},{btrfs}"), 1),
    );
    let (code, out, err) = run(&bin, None);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(out, plain);
    assert_eq!(
        err,
        format!(
            "{}: bsdtar can't read it: made again without its kernel modules and resume kept\n",
            rp(&format!("boot/initrd-{k}.img"))
        )
    );
    // The same names, bsdtar's status 0: kept.
    write(
        &format!("boot/initrd-{k}.img"),
        &image(&format!("{xfs},{btrfs}"), 0),
    );
    let (code, out, err) = run(&bin, None);
    assert_eq!((code, err.as_str()), (Some(0), ""));
    assert_eq!(
        out,
        format!("[--force][--kver][{k}][--add-drivers][ xfs btrfs]\n")
    );

    // No /boot/initrd-K.img: said, and lsinitrd -k's image read instead,
    // in its order.
    std::fs::remove_file(r.join(format!("boot/initrd-{k}.img"))).unwrap();
    let mid = "0e1a2b3c00004000800000000000aa01";
    write("etc/machine-id", &format!("{mid}\n"));
    write(&format!("boot/{mid}/{k}/initrd"), &image(&xfs, 0));
    write(&format!("boot/initramfs-{k}.img"), &image(&btrfs, 0));
    write(
        &format!("boot/initrd-{k}.img.bak"),
        &image(&format!("{xfs},{btrfs}"), 0),
    );
    let found = |p: &str, drivers: &str| {
        let (code, out, err) = run(&bin, None);
        assert_eq!(code, Some(0), "{err}");
        assert_eq!(
            err,
            format!(
                "{k} has no {}: read {} instead, the image lsinitrd -k finds\n",
                rp(&format!("boot/initrd-{k}.img")),
                rp(p)
            )
        );
        assert_eq!(
            out,
            format!("[--force][--kver][{k}][--add-drivers][{drivers}]\n")
        );
    };
    found(&format!("boot/{mid}/{k}/initrd"), " xfs");
    // "uninitialized" is Default's.
    write("etc/machine-id", "uninitialized\n");
    write(&format!("boot/Default/{k}/initrd"), &image(&btrfs, 0));
    found(&format!("boot/Default/{k}/initrd"), " btrfs");
    std::fs::remove_dir_all(r.join("boot/Default")).unwrap();
    std::fs::remove_dir_all(r.join(format!("boot/{mid}"))).unwrap();
    found(&format!("boot/initramfs-{k}.img"), " btrfs");
    std::fs::remove_file(r.join(format!("boot/initramfs-{k}.img"))).unwrap();
    found(&format!("boot/initrd-{k}.img.bak"), " xfs btrfs");
    // None: plain dracut, said.
    std::fs::remove_file(r.join(format!("boot/initrd-{k}.img.bak"))).unwrap();
    let (code, out, err) = run(&bin, None);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(out, plain);
    assert_eq!(
        err,
        format!(
            "{k} has no {}, nor an image where lsinitrd -k looks: dracut makes one with no kernel modules or resume kept\n",
            rp(&format!("boot/initrd-{k}.img"))
        )
    );
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
}

/// `DRACUT_ONE_IMAGE` run by sh over a fake tree, as Gentoo's boot stage
/// runs it (KVER and IMAGE its arguments), with a fake lsinitrd (dracut
/// 112's listing of a host-only image with the resume module, read by
/// the image's path) and a dracut that prints its arguments and the
/// files it was given to --include.
#[test]
fn dracut_one_image_keeps_modules_and_resume() {
    let t = crate::testutil::TempDir::new("dracut-one");
    let (r, k) = (t.path().join("root"), "6.18.63-gentoo-dist-bin");
    let (img, img2) = (
        format!("/boot/initramfs-{k}.img"),
        "/boot/initramfs-6.18.9-gentoo-dist-bin.img",
    );
    touch(
        &r,
        &[
            format!("lib/modules/{k}/kernel/fs/efivarfs/efivarfs.ko.xz"),
            format!("lib/modules/{k}/kernel/drivers/md/dm-mod.ko.xz"),
        ],
    );
    let listing = format!(
        "Image: {img}: 18M\n\
             ========================================================================\n\
             Version: dracut-112\n\
             \n\
             Arguments:  --kver '{k}' --force\n\
             \n\
             dracut modules:\n\
             bash\n\
             resume\n\
             lvm\n\
             ========================================================================\n\
             -rw-r--r--   1 root     root        11204 Nov 12 18:02 lib/modules/{k}/kernel/fs/efivarfs/efivarfs.ko.xz\n\
             -rw-r--r--   1 root     root        81116 Nov 12 18:02 lib/modules/{k}/kernel/drivers/md/dm-mod.ko.xz\n\
             -rw-r--r--   1 root     root        30020 Nov 12 18:02 lib/modules/{k}/kernel/drivers/nvme/gone.ko.xz\n\
             ========================================================================\n"
    );
    // The other image's resume is only a file's name; it has no module.
    let listing2 = "Image: x: 9M\ndracut modules:\nbash\nlvm\n====\n-rw-r--r-- 1 root root 1 Nov 12 18:02 usr/lib/dracut/hooks/resume\n====\n";
    let lsinitrd = format!(
        "case \"$*\" in\n\
             '-f etc/cmdline.d/95resume.conf {img}') echo ' resume=UUID=bc000000-0000-4000-8000-000000000004' ;;\n\
             '{img}') cat <<'EOF'\n{listing}EOF\n;;\n\
             '{img2}') cat <<'EOF'\n{listing2}EOF\n;;\n\
             *) echo \"no such image $*\" >&2; exit 1 ;;\nesac\n"
    );
    let dracut = "printf '[%s]' \"$@\"; echo\nwhile [ $# -gt 0 ]; do [ \"$1\" = --include ] && echo \"$3: $(cat \"$2\")\"; shift; done\n".to_string();
    let bin = fakes(
        t.path(),
        &[("lsinitrd", lsinitrd.clone()), ("dracut", dracut)],
    );
    let script = DRACUT_ONE_IMAGE.replace("\"/$p\"", "\"$R/$p\"");
    assert_eq!(script.matches("$R/").count(), 1, "{script}");
    let with = |k: &str, i: &str| format!("set -- {k} {i}; {script}");
    let tmp = t.path().join("tmp");
    let o = run_script(&with(k, &img), &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let out = String::from_utf8_lossy(&o.stdout).into_owned();
    let mut lines = out.lines();
    let first = lines.next().unwrap();
    let inc = first
        .find("[--include][")
        .map(|i| &first[i + 12..])
        .and_then(|r| r.split(']').next())
        .unwrap_or_else(|| panic!("{first}"));
    assert_eq!(
        first,
        format!(
            "[--force][--add-drivers][ efivarfs dm-mod][--add][resume][--include][{inc}][/etc/cmdline.d/95resume.conf][{img}][{k}]"
        )
    );
    assert_eq!(
        lines.next(),
        Some("/etc/cmdline.d/95resume.conf:  resume=UUID=bc000000-0000-4000-8000-000000000004")
    );
    assert_eq!(lines.next(), None);
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    // An image with no resume module (and no module still in the
    // tree): plain dracut.
    let o = run_script(&with("6.18.9-gentoo-dist-bin", img2), &bin, &r, &tmp, None);
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        format!("[--force][{img2}][6.18.9-gentoo-dist-bin]\n")
    );
    // No image lsinitrd can read: plain dracut, as before.
    let o = run_script(&with(k, "/boot/missing.img"), &bin, &r, &tmp, None);
    assert!(o.status.success());
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        format!("[--force][/boot/missing.img][{k}]\n")
    );
    // dracut's failure is the script's, and the file is removed.
    let failing = fakes(
        t.path(),
        &[("dracut", "exit 3".into()), ("lsinitrd", lsinitrd)],
    );
    assert_eq!(
        run_script(&with(k, &img), &failing, &r, &tmp, None)
            .status
            .code(),
        Some(3)
    );
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
}

/// A fake chroot for `dracut_keep_tab`!: dracut as 90crypt filters
/// /etc/crypttab (a line with force or x-initrd.attach, or whose device is
/// in $R/counted or given with --add-device), printing its arguments;
/// lsinitrd reading the images it writes ($R/img/KVER, its crypttab, and
/// with $R/listing its listing and $R/resume its 95resume.conf); stat
/// knowing $R/devs' "DEVICE MAJ:MIN MODE MAJ MIN" (MODE on in hex).
fn tab_fakes(dir: &std::path::Path) -> String {
    let lsinitrd = r#"f=; while [ $# -gt 0 ]; do case $1 in -k) k=$2; shift ;; -f) f=$2; shift ;; *) k=${1##*/} ;; esac; shift; done
[ ! -e "$R/broken" ] || exit 1
case $f in
'') [ -e "$R/img/$k" ] && cat "$R/listing" && { [ ! -s "$R/img/$k" ] || echo "-rw-r--r-- 1 root root 99 Dec 12 18:02 etc/crypttab"; } ;;
etc/crypttab) [ -s "$R/img/$k" ] && cat "$R/img/$k" ;;
etc/cmdline.d/95resume.conf) [ -e "$R/resume" ] && cat "$R/resume" ;;
*) exit 1 ;;
esac
"#;
    let dracut = r#"printf '[%s]' "$@"; echo
w=" $(cat "$R/counted" 2>/dev/null) "; i=
while [ $# -gt 0 ]; do case $1 in
--add-device) [ ! -e "$R/old" ] || { echo "unrecognized option" >&2; exit 1; }; w="$w$2 "; shift ;;
--kver) i=$2; shift ;; --add-drivers | --add) shift ;; --include) shift 2 ;; --force) ;;
*) [ -n "$i" ] || i=${1##*/} ;; esac; shift; done
[ ! -e "$R/fail" ] || exit 3
{ [ -e "$R/generic" ] || while read -r n d k o || [ -n "$n" ]; do case $n in ''|\#*) continue ;; esac
p=$d; case $d in UUID=*) p=/dev/disk/by-uuid/${d#*=} ;; PARTUUID=*) p=/dev/disk/by-partuuid/${d#*=} ;; ID=*) p=/dev/disk/by-id/${d#*=} ;; esac
y=; case ,$o, in *,force,* | *,x-initrd.attach,*) y=1 ;; esac
m=$(sed -n "s|^$p \([0-9:]*\) .*|\1|p" "$R/devs"); case $w in *" ${m:-none} "*) y=1 ;; esac
[ -z "$y" ] || echo "$n $p $k $o"; done < "$R/etc/crypttab"; } > "$R/img/$i"
"#;
    let stat = r#"[ "$1 $2 $3" = "-L -c %f %t %T" ] || exit 2; sed -n "s|^$4 [0-9:]* ||p" "$R/devs" | grep . "#;
    fakes(
        dir,
        &[
            ("lsinitrd", lsinitrd.into()),
            ("dracut", dracut.into()),
            ("stat", stat.into()),
        ],
    )
}

/// SCRIPT with the paths `dracut_keep_tab`! reads under $R.
fn tab_script(script: &str) -> String {
    let script = script
        .replace("/lib/modules/*", "$R/lib/modules/*")
        .replace("\"/$p\"", "\"$R/$p\"")
        .replace("</etc/crypttab", "<\"$R/etc/crypttab\"")
        .replace("\"/sys/dev/block/", "\"$R/sys/dev/block/")
        .replace(" /sys/class/block ", " \"$R/sys/class/block\" ");
    for p in [
        "<\"$R/etc/crypttab\"",
        "\"$R/sys/dev/block/$1/slaves/",
        "\"$R/sys/dev/block/$1/..\"",
        "\"$R/sys/dev/block/$d/dm\"",
        " -ef \"$R/sys/class/block\" ",
    ] {
        assert_eq!(script.matches(p).count(), 1, "{script}");
    }
    script
}

/// The fake chroot's files: KVERS' kernels, each restored image holding the
/// crypttab IMG (none: no image), /etc/crypttab TAB, and the devices: / on
/// 259:3, the swap's LUKS partition 259:4 on the disk 259:0, /home's 259:5.
/// The disk is an NVMe one, as sysfs has it: in its controller's directory,
/// whose `dev` is a character device's (236:0).
fn tab_tree(r: &std::path::Path, kvers: &[(&str, Option<&str>)], tab: &str) {
    for (k, img) in kvers {
        touch(
            r,
            &[format!("lib/modules/{k}/kernel/x.ko"), "img/.keep".into()],
        );
        if let Some(i) = img {
            std::fs::write(r.join("img").join(k), i).unwrap();
        }
    }
    touch(r, &["etc/crypttab".into(), "sys/dev/block/.keep".into()]);
    std::fs::write(r.join("etc/crypttab"), tab).unwrap();
    std::fs::write(
        r.join("listing"),
        "Image: x\ndracut modules:\ncrypt\n=====\n",
    )
    .unwrap();
    std::fs::write(
        r.join("devs"),
        "/dev/disk/by-uuid/aaaa 259:3 61b0 103 3\n\
         /dev/disk/by-uuid/bbbb 259:4 61b0 103 4\n\
         /dev/disk/by-partuuid/bbbb-04 259:4 61b0 103 4\n\
         /dev/nvme0n1p4 259:4 61b0 103 4\n\
         /dev/disk/by-id/nvme-x-part4 259:4 61b0 103 4\n\
         /dev/md127 259:4 61b0 103 4\n\
         /dev/disk/by-label/swap 259:4 61b0 103 4\n\
         /dev/disk/by-uuid/cccc 259:5 61b0 103 5\n\
         /dev/shm/file 0:0 81a4 0 0\n",
    )
    .unwrap();
    // sysfs: the partitions' links lead into their disk's directory.
    let link = |to: &std::path::Path, l: std::path::PathBuf| {
        if l.symlink_metadata().is_err() {
            std::os::unix::fs::symlink(to, l).unwrap();
        }
    };
    let class = |c: &str| r.join("sys/class").join(c);
    let device = |dir: &std::path::Path, n: &str, c: &str| {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::create_dir_all(class(c)).unwrap();
        std::fs::write(dir.join("dev"), format!("{n}\n")).unwrap();
        link(&class(c), dir.join("subsystem"));
    };
    let ctrl = r.join("sys/devices/pci0000:00/nvme/nvme0");
    device(&ctrl, "236:0", "nvme");
    let disk = ctrl.join("nvme0n1");
    device(&disk, "259:0", "block");
    link(&disk, r.join("sys/dev/block/259:0"));
    for (n, p) in [("259:3", "p3"), ("259:4", "p4"), ("259:5", "p5")] {
        let d = disk.join(format!("nvme0n1{p}"));
        device(&d, n, "block");
        link(&d, r.join("sys/dev/block").join(n));
    }
}

/// The warning for an image IMG that still lacks the crypttab LINES.
fn tab_warning(img: &str, lines: &str) -> String {
    tab_warning_of(img, lines, "the boot may ask for their passphrases")
}

/// The same, of lines lost for, or with the effect, WHY.
fn tab_warning_of(img: &str, lines: &str, why: &str) -> String {
    format!(
        "warning: the remade initramfs {img} lacks crypttab lines the restored one had: {lines}; {why}\n"
    )
}

const TAB_ROOT: &str = "luks-aaaa /dev/disk/by-uuid/aaaa none discard,x-initrd.attach\n";

const TAB_SWAP: &str = "luks-bbbb /dev/disk/by-uuid/bbbb none discard\n";

const TAB_EL10: &str = "luks-aaaa UUID=aaaa none discard,x-initrd.attach\n\
                        luks-bbbb UUID=bbbb none discard\n\
                        luks-cccc UUID=cccc none discard\n";

/// A LUKS swap's line, which the rescue system's dracut leaves out (its
/// swap isn't on), is in the remade image again, /home's, which the
/// restored image didn't have, isn't; each kernel by its own image; in
/// every shell.
#[test]
fn dracut_keeps_the_restored_images_crypttab() {
    let t = crate::testutil::TempDir::new("dracut-tab");
    let bin = tab_fakes(t.path());
    let script = tab_script(DRACUT_EACH_KERNEL_TAB);
    let tmp = t.path().join("tmp");
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    for (i, sh) in shells().iter().enumerate() {
        let r = t.path().join(format!("root{i}"));
        // 6.12.0-2's image had the root's line alone, 6.12.0-3 no image.
        let kv = [
            ("6.12.0-1", Some(both.as_str())),
            ("6.12.0-2", Some(TAB_ROOT)),
            ("6.12.0-3", None),
        ];
        tab_tree(&r, &kv, TAB_EL10);
        let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
        assert!(o.status.success(), "{sh:?}: {o:?}");
        assert_eq!(
            String::from_utf8_lossy(&o.stdout),
            "[--force][--kver][6.12.0-1]\n\
             [--force][--kver][6.12.0-1][--add-device][259:0][--add-device][259:4]\n\
             [--force][--kver][6.12.0-2]\n\
             [--force][--kver][6.12.0-3]\n",
            "{sh:?}"
        );
        assert_eq!(String::from_utf8_lossy(&o.stderr), "", "{sh:?}");
        let img = |k: &str| std::fs::read_to_string(r.join("img").join(k)).unwrap();
        assert_eq!(img("6.12.0-1"), both, "{sh:?}");
        assert_eq!(img("6.12.0-2"), TAB_ROOT, "{sh:?}");
        assert_eq!(img("6.12.0-3"), TAB_ROOT, "{sh:?}");
    }
}

/// Where the remade image has the lines already, or they can't be had,
/// dracut runs once, with the arguments it always had.  A line that is lost
/// is named on stderr, and the step still succeeds.
#[test]
fn dracut_crypttab_first_run_stands() {
    let t = crate::testutil::TempDir::new("dracut-tab-same");
    let bin = tab_fakes(t.path());
    let script = tab_script(DRACUT_EACH_KERNEL_TAB);
    let tmp = t.path().join("tmp");
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    let plain = "luks-bbbb UUID=bbbb none discard\n";
    // (what, the restored image's crypttab, /etc/crypttab, files in $R,
    // the lines lost, and those lost for a device that isn't there)
    type Case<'a> = (
        &'a str,
        &'a str,
        &'a str,
        &'a [(&'a str, &'a str)],
        [&'a str; 2],
    );
    let cases: &[Case<'_>] = &[
        // LUKS on / alone (no x-initrd.attach), and LVM in LUKS: dracut
        // counts /'s device itself.
        (
            "counted",
            TAB_SWAP,
            plain,
            &[("counted", "259:4")],
            ["", ""],
        ),
        ("attach", TAB_ROOT, TAB_EL10, &[], ["", ""]),
        (
            "forced",
            TAB_SWAP,
            "luks-bbbb UUID=bbbb none discard,force\n",
            &[],
            ["", ""],
        ),
        // The image had no crypttab (no LUKS, or not host-only).
        ("none in the image", "", TAB_EL10, &[], ["", ""]),
        ("not host-only", "", TAB_EL10, &[("generic", "")], ["", ""]),
        // lsinitrd fails; the device is gone; isn't a block device; the
        // line is gone from /etc/crypttab, or the file is.
        ("lsinitrd", &both, TAB_EL10, &[("broken", "")], ["", ""]),
        (
            "device",
            "x /dev/disk/by-uuid/dddd none\n",
            "x UUID=dddd none\n",
            &[],
            ["", "x (/dev/disk/by-uuid/dddd)"],
        ),
        (
            "file",
            "x /dev/shm/file none\n",
            "x /dev/shm/file none\n",
            &[],
            ["x (/dev/shm/file)", ""],
        ),
        (
            "no such tag",
            "x FOO=bbbb none\n",
            "x FOO=bbbb none\n",
            &[],
            ["", "x (FOO=bbbb)"],
        ),
        // A kernel name may be another disk's here: not given to dracut.
        (
            "kernel names",
            "a /dev/nvme0n1p4 none\nluks-aaaa UUID=aaaa none x-initrd.attach\nb /dev/sdz9 none\n",
            "a /dev/nvme0n1p4 none\nluks-aaaa UUID=aaaa none x-initrd.attach\nb /dev/sdz9 none\n",
            &[],
            ["a (/dev/nvme0n1p4)", "b (/dev/sdz9)"],
        ),
        ("stale", &both, TAB_ROOT, &[], ["", ""]),
        (
            "comments",
            "# a\n\n \t\n#luks-bbbb UUID=bbbb none\n",
            plain,
            &[],
            ["", ""],
        ),
    ];
    for (n, sh) in shells().iter().enumerate() {
        for (i, (what, img, tab, files, [lost, gone])) in cases.iter().enumerate() {
            let r = t.path().join(format!("root{n}-{i}"));
            tab_tree(&r, &[("6.12.0-1", Some(img))], tab);
            for (f, text) in *files {
                std::fs::write(r.join(f), text).unwrap();
            }
            let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
            assert!(o.status.success(), "{sh:?} {what}: {o:?}");
            assert_eq!(
                String::from_utf8_lossy(&o.stdout),
                "[--force][--kver][6.12.0-1]\n",
                "{sh:?} {what}"
            );
            let mut want = String::new();
            for (lines, why) in [
                (lost, "the boot may ask for their passphrases"),
                (gone, "device not found"),
            ] {
                if !lines.is_empty() {
                    want += &tab_warning_of("of kernel 6.12.0-1", lines, why);
                }
            }
            assert_eq!(String::from_utf8_lossy(&o.stderr), want, "{sh:?} {what}");
        }
        // No /etc/crypttab at all.
        let r = t.path().join(format!("no-tab{n}"));
        tab_tree(&r, &[("6.12.0-1", Some(&both))], "");
        std::fs::write(r.join("generic"), "").unwrap();
        std::fs::remove_file(r.join("etc/crypttab")).unwrap();
        let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
        assert!(o.status.success(), "{sh:?}: {o:?}");
        assert_eq!(
            String::from_utf8_lossy(&o.stdout),
            "[--force][--kver][6.12.0-1]\n"
        );
    }
}

/// The forms field 2 takes, tabs, comments, blank lines and a last line
/// with no newline; what is under the device (an LV's PV); a dracut that
/// refuses --add-device; a dracut that fails.
#[test]
fn dracut_crypttab_forms_and_failures() {
    let t = crate::testutil::TempDir::new("dracut-tab-forms");
    let bin = tab_fakes(t.path());
    let script = tab_script(DRACUT_EACH_KERNEL_TAB);
    let tmp = t.path().join("tmp");
    let first = "[--force][--kver][6.12.0-1]\n";
    let second =
        "[--force][--kver][6.12.0-1][--add-device][259:0][--add-device][259:4]\n".to_string();
    for (n, sh) in shells().iter().enumerate() {
        for (i, dev) in [
            "UUID=bbbb",
            "/dev/disk/by-uuid/bbbb",
            "PARTUUID=bbbb-04",
            "ID=nvme-x-part4",
            "/dev/disk/by-label/swap",
            "/dev/md127",
            "LABEL=swap",
        ]
        .iter()
        .enumerate()
        {
            let r = t.path().join(format!("form{n}-{i}"));
            let tab = format!("# swap\n\n \t# x\nluks-bbbb\t{dev}\tnone\tdiscard");
            tab_tree(&r, &[("6.12.0-1", Some(&tab))], &tab);
            let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
            assert!(o.status.success(), "{sh:?} {dev}: {o:?}");
            assert_eq!(
                String::from_utf8_lossy(&o.stdout),
                format!("{first}{second}"),
                "{sh:?} {dev}"
            );
            // 90crypt doesn't follow LABEL=: the line stays lost, and is named.
            let want = if *dev == "LABEL=swap" {
                tab_warning("of kernel 6.12.0-1", "luks-bbbb (/dev/disk/by-label/swap)")
            } else {
                String::new()
            };
            assert_eq!(String::from_utf8_lossy(&o.stderr), want, "{sh:?} {dev}");
        }
        // On an LV (253:1) whose PV is 259:5: both are dracut's host devices.
        // By either of its names, but not by the kernel's, which may be another
        // device's here: that line is only named.
        for (i, (dev, given)) in [
            ("/dev/mapper/vg-swap", true),
            ("/dev/vg/swap", true),
            ("/dev/dm-1", false),
        ]
        .iter()
        .enumerate()
        {
            let r = t.path().join(format!("lv{n}-{i}"));
            let tab = format!("luks-bbbb {dev} none discard\n");
            tab_tree(&r, &[("6.12.0-1", Some(&tab))], &tab);
            std::fs::write(r.join("devs"), format!("{dev} 253:1 61b0 fd 1\n")).unwrap();
            let dm = r.join("sys/devices/virtual/block/dm-1");
            for d in ["slaves", "dm"] {
                std::fs::create_dir_all(dm.join(d)).unwrap();
            }
            for (to, l) in [
                (r.join("sys/dev/block/259:5"), dm.join("slaves/nvme0n1p5")),
                (dm.clone(), r.join("sys/dev/block/253:1")),
            ] {
                std::os::unix::fs::symlink(std::fs::canonicalize(to).unwrap(), l).unwrap();
            }
            let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
            assert!(o.status.success(), "{sh:?} {dev}: {o:?}");
            let (runs, want) = if *given {
                (
                    format!(
                        "{first}[--force][--kver][6.12.0-1][--add-device][253:1][--add-device][259:0][--add-device][259:5]\n"
                    ),
                    String::new(),
                )
            } else {
                (
                    first.to_string(),
                    tab_warning("of kernel 6.12.0-1", "luks-bbbb (/dev/dm-1)"),
                )
            };
            assert_eq!(String::from_utf8_lossy(&o.stdout), runs, "{sh:?} {dev}");
            assert_eq!(String::from_utf8_lossy(&o.stderr), want, "{sh:?} {dev}");
        }
        // No --add-device: the plain image is made again, and stands.
        let r = t.path().join(format!("old{n}"));
        tab_tree(&r, &[("6.12.0-1", Some(TAB_SWAP))], TAB_EL10);
        std::fs::write(r.join("old"), "").unwrap();
        let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
        assert!(o.status.success(), "{sh:?}: {o:?}");
        assert_eq!(
            String::from_utf8_lossy(&o.stdout),
            format!("{first}{second}{first}")
        );
        assert_eq!(
            std::fs::read_to_string(r.join("img/6.12.0-1")).unwrap(),
            TAB_ROOT
        );
        let lost = tab_warning("of kernel 6.12.0-1", "luks-bbbb (/dev/disk/by-uuid/bbbb)");
        assert_eq!(
            String::from_utf8_lossy(&o.stderr),
            format!("unrecognized option\n{lost}")
        );
        // The second run works and the line is still lost (no longer a
        // host-only image): one warning, for that kernel alone.
        let r = t.path().join(format!("lost{n}"));
        let kv = [("6.12.0-1", Some(TAB_SWAP)), ("6.12.0-2", Some(""))];
        tab_tree(&r, &kv, TAB_EL10);
        std::fs::write(r.join("generic"), "").unwrap();
        let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
        assert!(o.status.success(), "{sh:?}: {o:?}");
        assert_eq!(
            String::from_utf8_lossy(&o.stdout),
            format!("{first}{second}[--force][--kver][6.12.0-2]\n")
        );
        assert_eq!(String::from_utf8_lossy(&o.stderr), lost);
        // dracut's own failure is the step's, at the first run.
        let r = t.path().join(format!("fail{n}"));
        tab_tree(&r, &[("6.12.0-1", Some(TAB_SWAP))], TAB_EL10);
        std::fs::write(r.join("fail"), "").unwrap();
        let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
        assert_eq!(o.status.code(), Some(3), "{sh:?}: {o:?}");
        assert_eq!(String::from_utf8_lossy(&o.stdout), first);
        assert_eq!(String::from_utf8_lossy(&o.stderr), "");
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    }
}

/// Each run, the second and the fallback too, gets the restored image's
/// kernel modules, resume module and 95resume.conf, in all three scripts.
#[test]
fn dracut_crypttab_runs_keep_modules_and_resume() {
    let t = crate::testutil::TempDir::new("dracut-tab-keep");
    let bin = tab_fakes(t.path());
    let tmp = t.path().join("tmp");
    let (k, name) = ("6.12.0-1", "initramfs-6.12.0-1.img");
    for (n, sh) in shells().iter().enumerate() {
        for (i, (script, img)) in [
            (DRACUT_EACH_KERNEL_TAB, k),
            (DRACUT_ONE_IMAGE_TAB, name),
            (DRACUT_ONE_IMAGE_KEEP_MODE_TAB, name),
        ]
        .iter()
        .enumerate()
        {
            let r = t.path().join(format!("root{n}-{i}"));
            tab_tree(&r, &[(k, None), (name, None)], TAB_EL10);
            std::fs::remove_dir_all(r.join("lib/modules").join(name)).unwrap();
            std::fs::write(r.join("img").join(img), TAB_SWAP).unwrap();
            std::fs::write(
            r.join("listing"),
            format!("Image: x\ndracut modules:\ncrypt\nresume\n=====\n-rw-r--r-- 1 root root 9 Dec 12 18:02 lib/modules/{k}/kernel/x.ko\n"),
        )
        .unwrap();
            std::fs::write(r.join("resume"), " resume=/dev/mapper/luks-bbbb ").unwrap();
            std::fs::write(r.join("old"), "").unwrap();
            let (args, pre, to) = if *img == k {
                (String::new(), format!("[--kver][{k}]"), String::new())
            } else {
                (
                    format!("set -- {k} /boot/{name}; "),
                    String::new(),
                    format!("[/boot/{name}][{k}]"),
                )
            };
            let o = run_script_in(
                sh,
                &format!("{args}{}", tab_script(script)),
                &bin,
                &r,
                &tmp,
                None,
            );
            assert!(o.status.success(), "{sh:?}: {o:?}");
            let out = String::from_utf8_lossy(&o.stdout);
            let f = out
                .split_once("[--include][")
                .unwrap()
                .1
                .split_once(']')
                .unwrap()
                .0;
            assert!(f.starts_with(tmp.to_str().unwrap()), "{out}");
            let keep = format!(
                "[--force]{pre}[--add-drivers][ x][--add][resume][--include][{f}][/etc/cmdline.d/95resume.conf]"
            );
            assert_eq!(
                out,
                format!(
                    "{keep}{to}\n{keep}[--add-device][259:0][--add-device][259:4]{to}\n{keep}{to}\n"
                )
            );
            assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
        }
    }
}

/// Gentoo's one image, read by its path: the same.
#[test]
fn dracut_one_image_keeps_crypttab() {
    let t = crate::testutil::TempDir::new("dracut-tab-one");
    let bin = tab_fakes(t.path());
    let (k, img) = ("6.18.63-gentoo-dist", "/boot/initramfs-6.18.63.img");
    let script = format!("set -- {k} {img}; {}", tab_script(DRACUT_ONE_IMAGE_TAB));
    let tmp = t.path().join("tmp");
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    for (n, sh) in shells().iter().enumerate() {
        let r = t.path().join(format!("root{n}"));
        tab_tree(&r, &[("initramfs-6.18.63.img", Some(&both))], TAB_EL10);
        let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
        assert!(o.status.success(), "{sh:?}: {o:?}");
        assert_eq!(
            String::from_utf8_lossy(&o.stdout),
            format!(
                "[--force][{img}][{k}]\n[--force][--add-device][259:0][--add-device][259:4][{img}][{k}]\n"
            )
        );
        assert_eq!(
            std::fs::read_to_string(r.join("img/initramfs-6.18.63.img")).unwrap(),
            both
        );
        // The root's line alone: one run.
        let r = t.path().join(format!("alone{n}"));
        tab_tree(&r, &[("initramfs-6.18.63.img", Some(TAB_ROOT))], TAB_EL10);
        assert_eq!(
            String::from_utf8_lossy(&run_script_in(sh, &script, &bin, &r, &tmp, None).stdout),
            format!("[--force][{img}][{k}]\n")
        );
    }
}

/// `DRACUT_ONE_IMAGE_KEEP_MODE` run by sh over a fake tree: dracut (here
/// one that writes the image under its umask 077) leaves IMAGE 0600, and
/// the image gets back the mode and owner it had (0644 and this user's);
/// with no image before, dracut's mode stays; dracut's failure is the
/// script's, and then nothing is put back.  Everything else is
/// `DRACUT_ONE_IMAGE`'s, which this script holds whole.
#[test]
fn dracut_one_image_keeps_mode_and_owner() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let inner = DRACUT_ONE_IMAGE
        .strip_prefix("k=$1; i=$2; ")
        .and_then(|r| r.strip_suffix("exit \"$s\""))
        .unwrap();
    assert!(DRACUT_ONE_IMAGE_KEEP_MODE.contains(inner));
    let t = crate::testutil::TempDir::new("dracut-one-mode");
    let (r, k) = (t.path().join("root"), "6.18.63-gentoo-dist-bin");
    std::fs::create_dir_all(&r).unwrap();
    let boot = t.path().join("boot");
    std::fs::create_dir_all(&boot).unwrap();
    let img = boot.join(format!("initramfs-{k}.img"));
    std::fs::write(&img, "old").unwrap();
    std::fs::set_permissions(&img, std::fs::Permissions::from_mode(0o644)).unwrap();
    let dracut = "umask 077; for a; do i=$k; k=$a; done; rm -f \"$i\" && echo new > \"$i\"\n";
    let bin = fakes(
        t.path(),
        &[
            ("lsinitrd", "exit 1".to_string()),
            ("dracut", dracut.to_string()),
        ],
    );
    let tmp = t.path().join("tmp");
    let with =
        |i: &std::path::Path| format!("set -- {k} {}; {DRACUT_ONE_IMAGE_KEEP_MODE}", i.display());
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().mode() & 0o7777;
    let o = run_script(&with(&img), &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(std::fs::read_to_string(&img).unwrap(), "new\n");
    assert_eq!(mode(&img), 0o644);
    let (me, was) = (
        std::fs::metadata(&boot).unwrap(),
        std::fs::metadata(&img).unwrap(),
    );
    assert_eq!((was.uid(), was.gid()), (me.uid(), me.gid()));
    // A 0640 image stays 0640.
    std::fs::set_permissions(&img, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert!(
        run_script(&with(&img), &bin, &r, &tmp, None)
            .status
            .success()
    );
    assert_eq!(mode(&img), 0o640);
    // No image before: dracut's 0600.
    let new = boot.join("initramfs-new.img");
    assert!(
        run_script(&with(&new), &bin, &r, &tmp, None)
            .status
            .success()
    );
    assert_eq!(mode(&new), 0o600);
    // dracut fails: its status, and the image (its own now) as it left it.
    let failing =
        "umask 077; for a; do i=$k; k=$a; done; rm -f \"$i\" && echo half > \"$i\"; exit 3\n";
    let bin = fakes(
        t.path(),
        &[
            ("lsinitrd", "exit 1".to_string()),
            ("dracut", failing.to_string()),
        ],
    );
    let o = run_script(&with(&img), &bin, &r, &tmp, None);
    assert_eq!(o.status.code(), Some(3));
    assert_eq!(mode(&img), 0o600);
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
}

/// `DRACUT_ONE_IMAGE_KEEP_MODE_TAB`: each dracut writes the image under its
/// umask 077, and it gets back the mode and owner it had after the last:
/// after one run, after the second (the crypttab line the first lost), and
/// after the fallback (a dracut that refuses --add-device).  dracut failing,
/// at the first run or at all, is the script's failure, and nothing is put
/// back, as without a crypttab.
#[test]
fn dracut_one_image_keeps_crypttab_mode_and_owner() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().mode() & 0o7777;
    let t = crate::testutil::TempDir::new("dracut-tab-mode");
    let k = "6.18.63-gentoo-dist";
    let name = "initramfs-6.18.63.img";
    let both = format!("{TAB_ROOT}{TAB_SWAP}");
    let swap = "[--add-device][259:0][--add-device][259:4]";
    // dracut also writes the image the script names, and chown prints the
    // owner it's given.
    let tab = tab_fakes(t.path());
    let bin = fakes(
        t.path(),
        &[
            ("lsinitrd", format!("exec {tab}/lsinitrd \"$@\"")),
            (
                "dracut",
                format!(
                    "(umask 077; for a; do i=$z; z=$a; done; rm -f \"$i\"; echo new > \"$i\")\n\
                     if [ -e \"$R/fail2\" ]; then [ ! -e \"$R/ran\" ] || : > \"$R/fail\"; : > \"$R/ran\"; fi\n\
                     exec {tab}/dracut \"$@\""
                ),
            ),
            (
                "stat",
                format!(
                    "[ \"$1 $2\" != '-c %a %u:%g' ] || exec /usr/bin/stat \"$@\"; exec {tab}/stat \"$@\""
                ),
            ),
            (
                "chown",
                "echo \"chown $1\"; exec /usr/bin/chown \"$@\"".into(),
            ),
        ],
    );
    let tmp = t.path().join("tmp");
    // (what, the restored image's crypttab, a file in $R, its runs' extra
    // arguments, the status); the fallback's lost line is named.
    let cases: &[(&str, &str, &str, &[&str], i32)] = &[
        ("one run", TAB_ROOT, "", &[""], 0),
        ("two runs", &both, "", &["", swap], 0),
        ("fallback", &both, "old", &["", swap, ""], 0),
        ("no image crypttab", "", "", &[""], 0),
        ("dracut fails", &both, "fail", &[""], 3),
        (
            "only the first run works",
            &both,
            "fail2",
            &["", swap, ""],
            3,
        ),
    ];
    for (sh_n, sh) in shells().iter().enumerate() {
        for (i, (what, img_tab, file, runs, rc)) in cases.iter().enumerate() {
            for was in [0o644, 0o640] {
                let r = t.path().join(format!("root{sh_n}-{i}-{was:o}"));
                tab_tree(&r, &[(name, Some(img_tab))], TAB_EL10);
                if !file.is_empty() {
                    std::fs::write(r.join(file), "").unwrap();
                }
                let img = r.join(name);
                std::fs::write(&img, "old").unwrap();
                std::fs::set_permissions(&img, std::fs::Permissions::from_mode(was)).unwrap();
                let owner = std::fs::metadata(&img).unwrap();
                let i = img.display();
                let script = format!(
                    "set -- {k} {i}; {}",
                    tab_script(DRACUT_ONE_IMAGE_KEEP_MODE_TAB)
                );
                let o = run_script_in(sh, &script, &bin, &r, &tmp, None);
                assert_eq!(o.status.code(), Some(*rc), "{sh:?} {what}: {o:?}");
                let mut want: String = runs
                    .iter()
                    .map(|x| format!("[--force]{x}[{i}][{k}]\n"))
                    .collect();
                if *rc == 0 {
                    want += &format!("chown {}:{}\n", owner.uid(), owner.gid());
                }
                assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{sh:?} {what}");
                let err = String::from_utf8_lossy(&o.stderr);
                let lost = tab_warning(&i.to_string(), "luks-bbbb (/dev/disk/by-uuid/bbbb)");
                assert_eq!(
                    err.contains(&lost),
                    *what == "fallback",
                    "{sh:?} {what}: {err}"
                );
                assert_eq!(
                    err.contains("warning"),
                    *what == "fallback",
                    "{sh:?} {what}: {err}"
                );
                assert_eq!(
                    std::fs::read_to_string(&img).unwrap(),
                    "new\n",
                    "{sh:?} {what}"
                );
                assert_eq!(
                    mode(&img),
                    if *rc == 0 { was } else { 0o600 },
                    "{sh:?} {what}"
                );
                let now = std::fs::metadata(&img).unwrap();
                assert_eq!(
                    (now.uid(), now.gid()),
                    (owner.uid(), owner.gid()),
                    "{sh:?} {what}"
                );
                if *what == "two runs" {
                    assert_eq!(
                        std::fs::read_to_string(r.join("img").join(name)).unwrap(),
                        both,
                        "{sh:?}"
                    );
                }
            }
        }
    }
    // No image before: dracut's mode stays, and nothing is chowned.
    let r = t.path().join("none");
    tab_tree(&r, &[(name, None)], TAB_EL10);
    let img = r.join(name);
    let script = format!(
        "set -- {k} {}; {}",
        img.display(),
        tab_script(DRACUT_ONE_IMAGE_KEEP_MODE_TAB)
    );
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{o:?}");
    assert!(
        !String::from_utf8_lossy(&o.stdout).contains("chown"),
        "{o:?}"
    );
    assert_eq!(mode(&img), 0o600);
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
}

/// One source for the four one-image scripts: without a crypttab, what they
/// were before it; the crypttab ones hold the same mode and owner steps.
#[test]
fn dracut_one_image_scripts_share_their_parts() {
    let (pre, post) = (
        DRACUT_ONE_IMAGE_KEEP_MODE
            .split_once("l=$(lsinitrd")
            .unwrap()
            .0,
        DRACUT_ONE_IMAGE_KEEP_MODE
            .split_once("rm -f \"$f\"; ")
            .and_then(|(_, p)| p.strip_suffix("exit \"$s\""))
            .unwrap(),
    );
    assert!(pre.contains("stat -c '%a %u:%g'") && post.contains("chown"));
    let tab = DRACUT_ONE_IMAGE_KEEP_MODE_TAB;
    assert_eq!(
        (tab.matches(pre).count(), tab.matches(post).count()),
        (1, 1)
    );
    assert!(
        tab.find(pre) < tab.find("dracut --force") && tab.rfind("dracut --force") < tab.find(post)
    );
    assert_eq!(
        tab.replace(pre, "k=$1; i=$2; ").replace(post, ""),
        DRACUT_ONE_IMAGE_TAB
    );
}

/// `DRACUT_REBUILD_RESUME`: a drop-in adds the resume module while
/// dracut-rebuild runs when a host-only image had it (a fallback's
/// doesn't count), and is removed after; one already there stays.
#[test]
fn dracut_rebuild_keeps_resume() {
    let t = crate::testutil::TempDir::new("dracut-rebuild");
    let r = t.path().join("root");
    touch(
        &r,
        &[
            "boot/initramfs-linux.img".into(),
            "boot/initramfs-linux-fallback.img".into(),
            "etc/dracut.conf.d/.keep".into(),
        ],
    );
    let lsinitrd = "case $1 in *-fallback.img) printf 'dracut modules:\\nresume\\n====\\n' ;; *) cat \"$1.list\" ;; esac\n".to_string();
    let rebuild = "cat \"$R\"/etc/dracut.conf.d/*.conf 2>/dev/null; echo rebuilt\n".to_string();
    let bin = fakes(
        t.path(),
        &[("lsinitrd", lsinitrd.clone()), ("dracut-rebuild", rebuild)],
    );
    let script = DRACUT_REBUILD_RESUME
        .replace("/boot/", "$R/boot/")
        .replace("c=/etc/", "c=$R/etc/");
    let tmp = t.path().join("tmp");
    let conf = r.join("etc/dracut.conf.d/zz-bko-holt-resume.conf");
    std::fs::write(
        r.join("boot/initramfs-linux.img.list"),
        "dracut modules:\nsystemd\nresume\n=====\n",
    )
    .unwrap();
    let confd = r.join("etc/dracut.conf.d");
    let was = age(&confd);
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        "add_dracutmodules+=\" resume \"\nrebuilt\n"
    );
    assert!(!conf.exists());
    // dracut.conf.d's mtime is the one it had, and the reference file
    // is gone.
    assert_eq!(mtime(&confd), was);
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    // Only the fallback had it: nothing added.
    std::fs::write(
        r.join("boot/initramfs-linux.img.list"),
        "dracut modules:\nsystemd\n=====\n-rw-r--r-- 1 root root 1 Oct 19 06:31 resume\n",
    )
    .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run_script(&script, &bin, &r, &tmp, None).stdout),
        "rebuilt\n"
    );
    // A drop-in of that name already there is the system's: kept.
    std::fs::write(
        r.join("boot/initramfs-linux.img.list"),
        "dracut modules:\nresume\n=====\n",
    )
    .unwrap();
    std::fs::write(&conf, "# mine\n").unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run_script(&script, &bin, &r, &tmp, None).stdout),
        "# mine\nrebuilt\n"
    );
    assert!(conf.exists());
    // dracut-rebuild's failure is the script's.
    std::fs::remove_file(&conf).unwrap();
    let failing = fakes(
        t.path(),
        &[
            ("dracut-rebuild", "exit 4".into()),
            ("lsinitrd", lsinitrd.clone()),
        ],
    );
    let was = age(&confd);
    assert_eq!(
        run_script(&script, &failing, &r, &tmp, None).status.code(),
        Some(4)
    );
    assert!(!conf.exists());
    assert_eq!(mtime(&confd), was);
    // A TERM while dracut-rebuild runs: the drop-in still goes and the
    // mtime comes back (an EXIT trap, which dash runs on no fatal signal),
    // the status 143, in each shell.
    let killed = fakes(
        t.path(),
        &[
            (
                "dracut-rebuild",
                "cat \"$R\"/etc/dracut.conf.d/*.conf; kill -TERM $PPID; echo rebuilt".into(),
            ),
            ("lsinitrd", lsinitrd.clone()),
        ],
    );
    for sh in shells() {
        let was = age(&confd);
        let o = run_script_in(&sh, &script, &killed, &r, &tmp, None);
        assert_eq!(
            o.status.code(),
            Some(143),
            "{sh:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&o.stdout),
            "add_dracutmodules+=\" resume \"\nrebuilt\n",
            "{sh:?}"
        );
        assert!(!conf.exists(), "{sh:?}");
        assert_eq!(mtime(&confd), was, "{sh:?}");
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "{sh:?}");
    }
    // A TERM while the cleanup removes the drop-in (after it has marked
    // itself done): ignored, so the mtime still comes back; the run's
    // status is dracut-rebuild's.
    let in_cleanup = fakes(
        t.path(),
        &[
            ("dracut-rebuild", "cat \"$R\"/etc/dracut.conf.d/*.conf; echo rebuilt".into()),
            ("lsinitrd", lsinitrd),
            (
                "rm",
                "case $* in *zz-bko-holt-resume.conf) kill -TERM $PPID ;; esac; exec /bin/rm \"$@\"".into(),
            ),
        ],
    );
    for sh in shells() {
        let was = age(&confd);
        let o = run_script_in(&sh, &script, &in_cleanup, &r, &tmp, None);
        assert_eq!(
            o.status.code(),
            Some(0),
            "{sh:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&o.stdout),
            "add_dracutmodules+=\" resume \"\nrebuilt\n",
            "{sh:?}"
        );
        assert!(!conf.exists(), "{sh:?}");
        assert_eq!(mtime(&confd), was, "{sh:?}");
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "{sh:?}");
    }
}

/// `UPDATE_INITRAMFS_RESUME`: the resume device a restored image's
/// resume hook had picked (conf/conf.d/zz-resume-auto, in an early +
/// main image or a plain one) goes in conf.d while update-initramfs
/// runs, and is removed after.
#[test]
fn update_initramfs_keeps_the_auto_resume_device() {
    let t = crate::testutil::TempDir::new("initramfs-resume");
    let r = t.path().join("root");
    touch(
        &r,
        &[
            "boot/initrd.img-6.12.48+deb13-amd64".into(),
            "boot/initrd.img-6.12.57+deb13-amd64".into(),
            "etc/initramfs-tools/conf.d/.keep".into(),
        ],
    );
    // The older image's resume hook found no swap; the newer's did.
    // By the image's own name: the temporary directory's can hold "48".
    let unmk = "case ${1##*/} in *48*) x=$2/conf/conf.d; mkdir -p $x; echo 'RESUME=' > $x/zz-resume-auto ;; \
                    *57*) x=$2/main/conf/conf.d; mkdir -p $x $2/early; echo 'RESUME=UUID=bc000000-0000-4000-8000-000000000003' > $x/zz-resume-auto ;; esac\n".to_string();
    let update =
        "echo \"update-initramfs $*\"; cat \"$R\"/etc/initramfs-tools/conf.d/* 2>/dev/null; :\n"
            .to_string();
    let bin = fakes(
        t.path(),
        &[
            ("unmkinitramfs", unmk.clone()),
            ("update-initramfs", update.clone()),
        ],
    );
    let script = UPDATE_INITRAMFS_RESUME
        .replace("/boot/", "$R/boot/")
        .replace("c=/etc/", "c=$R/etc/");
    let tmp = t.path().join("tmp");
    let conf = r.join("etc/initramfs-tools/conf.d/zz-resume-auto");
    let confd = r.join("etc/initramfs-tools/conf.d");
    let was = age(&confd);
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        "update-initramfs -u -k all\nRESUME=UUID=bc000000-0000-4000-8000-000000000003\n"
    );
    assert!(!conf.exists());
    // conf.d's mtime is the one it had (t2h-20261118T2305-edbb).
    assert_eq!(mtime(&confd), was);
    assert_eq!(
        std::fs::read_dir(&tmp).unwrap().count(),
        0,
        "unmkinitramfs's directories and the reference file are removed"
    );
    // No image picked one: update-initramfs as it is.
    std::fs::remove_file(r.join("boot/initrd.img-6.12.57+deb13-amd64")).unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run_script(&script, &bin, &r, &tmp, None).stdout),
        "update-initramfs -u -k all\n"
    );
    // The system's own zz-resume-auto: kept, and not read again.
    std::fs::write(&conf, "RESUME=/dev/vda5\n").unwrap();
    assert_eq!(
        String::from_utf8_lossy(&run_script(&script, &bin, &r, &tmp, None).stdout),
        "update-initramfs -u -k all\nRESUME=/dev/vda5\n"
    );
    assert!(conf.exists());
    std::fs::remove_file(&conf).unwrap();
    // No unmkinitramfs (Chimera's initramfs-tools, say): as it is.
    let bare = fakes(t.path(), &[("update-initramfs", update)]);
    let o = run_script(&script, &bare, &r, &tmp, Some(&bare));
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    // update-initramfs's failure is the script's, the file removed.
    touch(&r, &["boot/initrd.img-6.12.57+deb13-amd64".into()]);
    let failing = fakes(
        t.path(),
        &[
            ("update-initramfs", "exit 5".into()),
            ("unmkinitramfs", unmk),
        ],
    );
    let was = age(&confd);
    assert_eq!(
        run_script(&script, &failing, &r, &tmp, None).status.code(),
        Some(5)
    );
    assert!(!conf.exists());
    assert_eq!(mtime(&confd), was);
}

/// `CRYPT_SWAPS_VIEW` over a fake tree ($R for the target, its
/// proc/swaps the rescue's with no swap on): each restored image is its
/// own cryptroot/crypttab (a fake unmkinitramfs copies it there), and
/// the fake update-initramfs does what cryptsetup's hook does with
/// /proc/swaps (get_resume_devno's own pipeline): the swap's line only
/// when the device that pipeline picks is its mapping, /dev/dm-7.  It
/// also writes in the target's /tmp, whose times are put back.  Linux
/// Lite 8.2 on g3, 2026-12-19.
#[test]
fn crypt_swaps_view_keeps_the_swaps_line() {
    let t = crate::testutil::TempDir::new("crypt-swaps");
    let r = t.path().join("root");
    let tmp = t.path().join("tmp");
    let boot = r.join("boot");
    std::fs::create_dir_all(&boot).unwrap();
    std::fs::create_dir_all(r.join("proc")).unwrap();
    let rtmp = r.join("tmp");
    std::fs::create_dir_all(&rtmp).unwrap();
    let rescue = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n";
    let swaps = r.join("proc/swaps");
    let both = "luks-root UUID=r none luks\nluks-swap UUID=s none luks\n";
    let image = boot.join("initrd.img-7.3.0-linuxlite");
    let log = r.join("log");
    let old = age(&rtmp);
    let reset = |crypttab: &str| {
        age(&rtmp);
        std::fs::write(&swaps, rescue).unwrap();
        std::fs::write(&image, crypttab).unwrap();
        let _ = std::fs::remove_file(&log);
    };
    // cryptsetup-initramfs's get_resume_devno, as it reads /proc/swaps.
    let hook = "touch \"$R/tmp/x\" && rm \"$R/tmp/x\"; \
                dev=$(grep ^/dev/ \"$R/proc/swaps\" | sort -rnk3 | head -n 1 | cut -d \" \" -f 1); \
                for i in \"$R\"/boot/initrd.img-*; do { echo 'luks-root UUID=r none luks'; \
                [ \"$dev\" = /dev/dm-7 ] && echo 'luks-swap UUID=s none luks'; } > \"$i\"; done";
    let update =
        format!("echo \"update-initramfs $*\"; grep '^/dev/' \"$R/proc/swaps\"; {hook}; :");
    let base = |update: String, extra: &[(&str, String)]| {
        let mut f: Vec<(&str, String)> = vec![
            ("chroot", "shift; exec \"$@\"".into()),
            (
                "unmkinitramfs",
                "mkdir -p \"$2/main/cryptroot\" && cp \"$1\" \"$2/main/cryptroot/crypttab\"".into(),
            ),
            (
                "readlink",
                "[ \"$1\" = -f ] || exit 9; case $2 in /dev/mapper/luks-swap) echo /dev/dm-7 ;; *) exit 1 ;; esac".into(),
            ),
            (
                "blockdev",
                "[ \"$1\" = --getsize64 ] && [ \"$2\" = /dev/dm-7 ] && echo 8589934592".into(),
            ),
            (
                "mount",
                "echo \"mount $*\" >> \"$R/log\"; [ \"$1\" = --bind ] && cp \"$3\" \"$3.orig\" && cp \"$2\" \"$3\"".into(),
            ),
            ("umount", "echo \"umount $*\" >> \"$R/log\"; mv \"$1.orig\" \"$1\"".into()),
            ("update-initramfs", update),
        ];
        for (n, b) in extra {
            f.retain(|(m, _)| m != n);
            f.push((n, b.clone()));
        }
        fakes(t.path(), &f)
    };
    let script = |names: &str| {
        format!(
            "set -- \"$R\" {names} -- chroot \"$R\" update-initramfs -u -k all; {}",
            CRYPT_SWAPS_VIEW.replace("/boot/", "$R/boot/")
        )
    };
    let out = |o: &std::process::Output| String::from_utf8_lossy(&o.stdout).into_owned();
    let err = |o: &std::process::Output| String::from_utf8_lossy(&o.stderr).into_owned();
    let clean = |what: &str| {
        assert_eq!(mtime(&rtmp), old, "{what}: the target's /tmp's mtime");
        assert_eq!(std::fs::read_to_string(&swaps).unwrap(), rescue, "{what}");
        assert!(!r.join("proc/swaps.orig").exists(), "{what}");
        assert_eq!(
            std::fs::read_dir(&tmp).unwrap().count(),
            0,
            "{what}: temporary files left"
        );
    };
    let bin = base(update.clone(), &[]);

    // (1) The restored image unlocks the swap, and has no zz-resume-auto:
    // update-initramfs sees the mapping in /proc/swaps, the remade image
    // keeps the line, and the view goes after.
    reset(both);
    let o = run_script(&script("luks-swap"), &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", err(&o));
    // The line as the kernel's swap_show writes it: the path padded with
    // spaces to column 40, a size under 10000000 KiB with two tabs after.
    assert_eq!(
        out(&o),
        format!(
            "luks-swap: a restored initramfs unlocks it (its cryptroot/crypttab has its line): the chroot's /proc/swaps shows /dev/dm-7 while the initramfs is remade\n\
             update-initramfs -u -k all\n{:<40}partition\t8388608\t\t0\t\t-2\n",
            "/dev/dm-7"
        )
    );
    assert_eq!(err(&o), "");
    assert_eq!(std::fs::read_to_string(&image).unwrap(), both);
    let l = std::fs::read_to_string(&log).unwrap();
    assert!(
        l.starts_with(&format!("mount --bind {}/", tmp.display())),
        "{l}"
    );
    assert!(
        l.ends_with(&format!(
            " {}\numount {}\n",
            swaps.display(),
            swaps.display()
        )),
        "{l}"
    );
    assert_eq!(l.lines().count(), 2, "{l}");
    clean("kept");
    // A swap of 10000000 KiB or more: one tab after its size, and the
    // hook still picks it.
    reset(both);
    let big = base(
        update.clone(),
        &[(
            "blockdev",
            "[ \"$1\" = --getsize64 ] && [ \"$2\" = /dev/dm-7 ] && echo 17179869184".into(),
        )],
    );
    let o = run_script(&script("luks-swap"), &big, &r, &tmp, None);
    assert!(o.status.success(), "{}", err(&o));
    assert!(
        out(&o).ends_with(&format!(
            "update-initramfs -u -k all\n{:<40}partition\t16777216\t0\t\t-2\n",
            "/dev/dm-7"
        )),
        "{}",
        out(&o)
    );
    assert_eq!(err(&o), "");
    assert_eq!(std::fs::read_to_string(&image).unwrap(), both);
    clean("big");
    // A crypttab name device-mapper escapes, in the plan's own script: its
    // mapping is found under the name its node has.
    for (name, node) in [
        ("\u{e9}change", r"\xc3\xa9change"),
        ("swap(1)", r"swap\x281\x29"),
    ] {
        let j = luks_swap("initramfs-tools", "");
        let old = "luks-c5c5c5c5-0000-4000-8000-000000000005";
        let j = swapped(
            &j,
            &format!(r#""crypttab": [{{"name": "{old}""#),
            &format!(r#""crypttab": [{{"name": "{name}""#),
        )
        .replace(old, &node.replace('\\', r"\\"));
        let b = built_from(&j, &[]);
        let view = b
            .stage(Stage::Boot)
            .iter()
            .find(|c| c.argv.get(5).is_some_and(|a| a == name))
            .unwrap_or_else(|| panic!("{name}: {}", text(b.stage(Stage::Boot))))
            .argv[2]
            .clone();
        let bin = base(
            update.replace("luks-swap", name),
            &[(
                "readlink",
                format!(
                    "[ \"$1\" = -f ] || exit 9; case $2 in '/dev/mapper/{node}') echo /dev/dm-7 ;; *) exit 1 ;; esac"
                ),
            )],
        );
        let lines = both.replace("luks-swap", name);
        for sh in shells() {
            reset(&lines);
            let script = format!(
                "set -- \"$R\" {} -- chroot \"$R\" update-initramfs -u -k all; {}",
                shell_quote(name),
                view.replace("/boot/", "$R/boot/")
            );
            let o = run_script_in(&sh, &script, &bin, &r, &tmp, None);
            assert!(o.status.success(), "{sh:?}: {}", err(&o));
            assert!(
                out(&o).starts_with(&format!("{name}: a restored initramfs unlocks it (its cryptroot/crypttab has its line): the chroot's /proc/swaps shows /dev/dm-7 ")),
                "{sh:?}: {}{}",
                out(&o),
                err(&o)
            );
            assert_eq!(err(&o), "", "{sh:?}");
            assert_eq!(std::fs::read_to_string(&image).unwrap(), lines);
            clean(name);
        }
    }

    // (2) No such line in the restored image: update-initramfs as it is,
    // no mount, nothing said; and a name load didn't give isn't looked at.
    for (old, names) in [
        ("luks-root UUID=r none luks\n", "luks-swap"),
        (both, "luks-other"),
    ] {
        reset(old);
        let o = run_script(&script(names), &bin, &r, &tmp, None);
        assert!(o.status.success(), "{}", err(&o));
        assert_eq!(out(&o), "update-initramfs -u -k all\n", "{names}");
        assert_eq!(err(&o), "", "{names}");
        assert!(!log.exists(), "{names}");
        clean(names);
    }
    // No unmkinitramfs in the chroot: as it is.
    reset(both);
    let bare = fakes(
        t.path(),
        &[
            ("chroot", "shift; exec \"$@\"".into()),
            ("update-initramfs", update.clone()),
        ],
    );
    for tool in [
        "sh", "awk", "grep", "mktemp", "rm", "cat", "touch", "sort", "head", "cut",
    ] {
        let at = ["/usr/bin", "/bin"]
            .iter()
            .map(|d| std::path::Path::new(d).join(tool))
            .find(|p| p.exists())
            .unwrap();
        std::os::unix::fs::symlink(at, std::path::Path::new(&bare).join(tool)).unwrap();
    }
    let o = run_script(&script("luks-swap"), &bare, &r, &tmp, Some(&bare));
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(out(&o), "update-initramfs -u -k all\n");
    clean("no unmkinitramfs");

    // The chroot's shell is stopped while it unpacks an image (a TERM):
    // the unpacked dir still goes; nothing read, so update-initramfs as
    // it is.
    reset(both);
    let cut = base(
        update.clone(),
        &[(
            "unmkinitramfs",
            "mkdir -p \"$2/main/cryptroot\" && cp \"$1\" \"$2/main/cryptroot/crypttab\" && kill -TERM $PPID".into(),
        )],
    );
    let o = run_script(&script("luks-swap"), &cut, &r, &tmp, None);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(out(&o), "update-initramfs -u -k all\n");
    assert!(!log.exists());
    clean("unpack stopped");

    // The mapping isn't open: a warning, no view.
    reset(both);
    let shut = base(update.clone(), &[("readlink", "exit 1".into())]);
    let o = run_script(&script("luks-swap"), &shut, &r, &tmp, None);
    assert!(o.status.success(), "{}", err(&o));
    assert_eq!(out(&o), "update-initramfs -u -k all\n");
    assert!(err(&o).starts_with("warning: luks-swap: a restored initramfs unlocks it, but /dev/mapper/luks-swap isn't open"), "{}", err(&o));
    assert!(!log.exists());
    clean("not open");

    // The hook leaves the line out all the same: a warning, status 0.
    reset(both);
    let deaf = base(
        "echo \"update-initramfs $*\"; for i in \"$R\"/boot/initrd.img-*; do echo 'luks-root UUID=r none luks' > \"$i\"; done".into(),
        &[],
    );
    let o = run_script(&script("luks-swap"), &deaf, &r, &tmp, None);
    assert!(o.status.success(), "{}", err(&o));
    assert!(
        err(&o).starts_with(
            "warning: luks-swap: no remade initramfs's cryptroot/crypttab has its line"
        ),
        "{}",
        err(&o)
    );
    clean("left out");

    // (3) update-initramfs's failure is the script's, the view taken away
    // and no check after it.
    reset(both);
    let failing = base(
        "grep -q '^/dev/dm-7' \"$R/proc/swaps\" || exit 9; exit 5".into(),
        &[],
    );
    let o = run_script(&script("luks-swap"), &failing, &r, &tmp, None);
    assert_eq!(o.status.code(), Some(5), "{}", err(&o));
    assert_eq!(err(&o), "");
    clean("failed");
    // A TERM while update-initramfs runs: the view still goes, status 143,
    // in each shell.
    let killed = base(
        "grep -q '^/dev/dm-7' \"$R/proc/swaps\" && echo saw; kill -TERM $PPID; echo built".into(),
        &[],
    );
    for sh in shells() {
        reset(both);
        let o = run_script_in(&sh, &script("luks-swap"), &killed, &r, &tmp, None);
        assert_eq!(o.status.code(), Some(143), "{sh:?}: {}", err(&o));
        assert!(out(&o).ends_with("saw\nbuilt\n"), "{sh:?}: {}", out(&o));
        assert!(
            std::fs::read_to_string(&log)
                .unwrap()
                .ends_with(&format!("umount {}\n", swaps.display())),
            "{sh:?}"
        );
        clean(&format!("{sh:?}"));
    }
    // The bind fails: the step fails before update-initramfs runs.
    reset(both);
    let unbound = base(update.clone(), &[("mount", "exit 32".into())]);
    let o = run_script(&script("luks-swap"), &unbound, &r, &tmp, None);
    assert_eq!(o.status.code(), Some(32), "{}", err(&o));
    assert!(!out(&o).contains("update-initramfs"), "{}", out(&o));
    clean("bind failed");
    // The view can't be taken away: the step fails, said, even when
    // update-initramfs succeeded.
    reset(both);
    let stuck = base(update.clone(), &[("umount", "exit 32".into())]);
    let o = run_script(&script("luks-swap"), &stuck, &r, &tmp, None);
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert!(
        err(&o).contains("/proc/swaps: the view of the swaps not taken away"),
        "{}",
        err(&o)
    );
    // (The fake mount's copy stays, as a real bind would.)
    std::fs::rename(r.join("proc/swaps.orig"), &swaps).unwrap();
    clean("stuck");
}

/// `KAOS_DRACUT` run by sh over a fake tree ($R for the chroot's /): linux's
/// pacman hook when the tree has it, else dracut into both named images for
/// the one kernel, only where linux's images and vmlinuz-linux are there;
/// either way both images must come out newer, with the restored image's
/// modules and resume module in a drop-in while they are made, and the
/// drop-in gone after, dracut.conf.d's mtime as it was.
#[test]
fn kaos_dracut_remakes_both_images() {
    let t = crate::testutil::TempDir::new("kaos-dracut");
    let r = t.path().join("root");
    let k = "6.18.9-1-bkotest";
    let (img, fb) = (
        r.join("boot/initramfs-linux.img"),
        r.join("boot/initramfs-linux-fallback.img"),
    );
    let vmlinuz = r.join("boot/vmlinuz-linux");
    let (etc, confd) = (r.join("etc"), r.join("etc/dracut.conf.d"));
    let conf = confd.join("zz-bko-holt-keep.conf");
    let script = KAOS_DRACUT
        .replace("/usr/share/", "$R/usr/share/")
        .replace("/boot/", "$R/boot/")
        .replace("/lib/modules", "$R/lib/modules")
        .replace("=/etc/", "=$R/etc/")
        .replace(" /etc", " $R/etc")
        .replace("\"/$p\"", "\"$R/$p\"");
    assert_eq!(script.matches("$R/etc").count(), 3, "{script}");
    let tmp = t.path().join("tmp");
    let old = |p: &std::path::Path| {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "old").unwrap();
        age(p);
    };
    // The restored image's listing: xfs still in the tree, gone.ko not;
    // dracut's resume module.  No 95resume.conf (--no-hostonly-cmdline).
    let listing = format!(
        "Image: /boot/initramfs-linux.img: 18M\n\
         dracut modules:\n\
         crypt\n\
         resume\n\
         ========================================================================\n\
         -rw-r--r--   1 root     root        17655 Oct 19 06:31 lib/modules/{k}/kernel/fs/xfs/xfs.ko.zst\n\
         -rw-r--r--   1 root     root        17655 Oct 19 06:31 lib/modules/{k}/kernel/drivers/gone.ko.zst\n\
         -rw-r--r--   1 root     root          512 Oct 19 06:31 usr/lib/dracut/hooks/resume\n\
         ========================================================================\n"
    );
    // Its 95resume.conf isn't even asked for (lsinitrd -f).
    let lsinitrd = |listing: &str| {
        format!(
            "[ \"$1\" = -f ] && {{ touch \"$R/asked-f\"; exit 1; }}\ncat <<'EOF'\n{listing}EOF\n"
        )
    };
    // dracut: its arguments and the drop-in printed, the image (the first
    // non-option argument) written.
    let dracut = "echo \"dracut $*\"; [ ! -e \"$R/etc/dracut.conf.d/zz-bko-holt-keep.conf\" ] || cat \"$R/etc/dracut.conf.d/zz-bko-holt-keep.conf\"; \
                  for a; do case $a in -*) ;; *) echo new > \"$a\"; exit 0 ;; esac; done\n"
        .to_string();
    let bin = fakes(
        t.path(),
        &[("dracut", dracut.clone()), ("lsinitrd", lsinitrd(&listing))],
    );
    // No hook script, one kernel (and an extramodules dir without kernel/).
    old(&img);
    old(&fb);
    old(&vmlinuz);
    std::fs::create_dir_all(&confd).unwrap();
    touch(
        &r,
        &[
            format!("lib/modules/{k}/kernel/fs/xfs/xfs.ko.zst"),
            "lib/modules/extramodules-6.18/x.ko".into(),
        ],
    );
    let dir_mtime = age(&confd);
    let keep = "add_drivers+=\" xfs \"\nadd_dracutmodules+=\" resume \"\n";
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(
        String::from_utf8_lossy(&o.stdout),
        format!(
            "dracut -f --no-hostonly-cmdline {i} --kver {k}\n{keep}dracut -f --no-hostonly --no-hostonly-cmdline {f} --kver {k}\n{keep}",
            i = img.display(),
            f = fb.display()
        )
    );
    assert_eq!(std::fs::read_to_string(&fb).unwrap(), "new\n");
    assert!(!conf.exists());
    assert_eq!(mtime(&confd), dir_mtime);
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    assert!(!r.join("asked-f").exists());
    // Without the hook, linux's files must all be there: no vmlinuz-linux
    // (or no fallback image, or no image) means these aren't the names,
    // and nothing is made.
    for gone in [&vmlinuz, &fb, &img] {
        old(&img);
        old(&fb);
        old(&vmlinuz);
        std::fs::remove_file(gone).unwrap();
        let o = run_script(&script, &bin, &r, &tmp, None);
        assert_eq!(o.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&o.stderr).contains(&format!("and no {}", gone.display())),
            "{}",
            String::from_utf8_lossy(&o.stderr)
        );
        assert_eq!(String::from_utf8_lossy(&o.stdout), "");
        assert!(!gone.exists());
        for x in [&img, &fb] {
            if x != gone {
                assert_eq!(std::fs::read_to_string(x).unwrap(), "old");
            }
        }
        assert!(!conf.exists());
        assert_eq!(mtime(&confd), dir_mtime);
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    }
    old(&img);
    old(&fb);
    old(&vmlinuz);
    // Two kernels and no hook: which one vmlinuz-linux is can't be told.
    old(&img);
    touch(&r, &["lib/modules/6.17.1-1/kernel/x.ko".into()]);
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert_eq!(o.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&o.stderr).contains("2 kernels with modules"));
    assert_eq!(std::fs::read_to_string(&img).unwrap(), "old");
    assert!(!conf.exists());
    // The hook script, as linux's package installs it: run, and nothing
    // else, with the drop-in there while it runs.
    let hook = r.join("usr/share/libalpm/scripts/dracut-install");
    std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
    let set_hook = |body: &str| {
        std::fs::write(&hook, format!("#!/bin/sh\n{body}\n")).unwrap();
        crate::testutil::executable(&hook);
    };
    set_hook(&format!(
        "echo hook; cat {c} 2>/dev/null; echo new > {i}; echo new > {f}",
        c = conf.display(),
        i = img.display(),
        f = fb.display()
    ));
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), format!("hook\n{keep}"));
    assert!(!conf.exists());
    assert_eq!(mtime(&confd), dir_mtime);
    // No dracut.conf.d: made for the drop-in, removed after, /etc's mtime
    // as it was.
    std::fs::remove_dir(&confd).unwrap();
    let etc_mtime = age(&etc);
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), format!("hook\n{keep}"));
    assert!(!confd.exists());
    assert_eq!(mtime(&etc), etc_mtime);
    std::fs::create_dir_all(&confd).unwrap();
    age(&confd);
    // An image lsinitrd can't read (or mkinitcpio's, without dracut): no
    // drop-in at all, dracut.conf.d untouched.
    let bare = fakes(
        t.path(),
        &[("dracut", dracut.clone()), ("lsinitrd", "exit 1".into())],
    );
    let o = run_script(&script, &bare, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "hook\n");
    assert_eq!(mtime(&confd), dir_mtime);
    // An administrator's drop-in of that name is left as it is.
    std::fs::write(&conf, "# theirs\n").unwrap();
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "hook\n# theirs\n");
    assert_eq!(std::fs::read_to_string(&conf).unwrap(), "# theirs\n");
    std::fs::remove_file(&conf).unwrap();
    age(&confd);
    // A dangling symlink of that name is someone's too: left, no drop-in.
    std::os::unix::fs::symlink("nowhere.conf", &conf).unwrap();
    age(&confd);
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "hook\n");
    assert!(
        conf.symlink_metadata()
            .is_ok_and(|m| m.file_type().is_symlink())
    );
    assert_eq!(mtime(&confd), dir_mtime);
    std::fs::remove_file(&conf).unwrap();
    // dracut.conf.d there but not a directory: no drop-in, nothing made
    // or changed, and the step goes on.
    std::fs::remove_dir(&confd).unwrap();
    std::fs::write(&confd, "not a dir\n").unwrap();
    let etc_mtime = age(&etc);
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(String::from_utf8_lossy(&o.stdout), "hook\n");
    assert_eq!(std::fs::read_to_string(&confd).unwrap(), "not a dir\n");
    assert_eq!(mtime(&etc), etc_mtime);
    std::fs::remove_file(&confd).unwrap();
    std::fs::create_dir_all(&confd).unwrap();
    age(&confd);
    // dracut sources the drop-in as bash: a module name outside
    // [A-Za-z0-9_-] (a quote here) fails the step before anything is
    // written or run.
    let bad = format!("lib/modules/{k}/kernel/fs/x\"y.ko.zst");
    touch(&r, std::slice::from_ref(&bad));
    let evil = fakes(
        t.path(),
        &[
            ("dracut", dracut.clone()),
            (
                "lsinitrd",
                lsinitrd(
                    &listing.replace(&format!("lib/modules/{k}/kernel/drivers/gone.ko.zst"), &bad),
                ),
            ),
        ],
    );
    old(&img);
    old(&fb);
    let o = run_script(&script, &evil, &r, &tmp, None);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("has a name outside [A-Za-z0-9_-]"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&o.stdout), "");
    assert_eq!(std::fs::read_to_string(&img).unwrap(), "old");
    assert!(!conf.exists());
    assert_eq!(mtime(&confd), dir_mtime);
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    std::fs::remove_file(r.join(&bad)).unwrap();
    // A TERM while the hook runs (the shell's own, after the hook): the
    // drop-in still goes and the mtimes come back, by the EXIT trap (dash
    // runs none on a fatal signal), the status 143; dracut.conf.d there,
    // or made for the drop-in; in each shell.
    set_hook(&format!(
        "echo hook; cat {c} 2>/dev/null; kill -TERM $PPID; echo new > {i}; echo new > {f}",
        c = conf.display(),
        i = img.display(),
        f = fb.display()
    ));
    for sh in shells() {
        for made in [false, true] {
            if made {
                std::fs::remove_dir(&confd).unwrap();
            }
            let (etc_mtime, dir_mtime) = (age(&etc), (!made).then(|| age(&confd)));
            let o = run_script_in(&sh, &script, &bin, &r, &tmp, None);
            assert_eq!(
                o.status.code(),
                Some(143),
                "{sh:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&o.stdout),
                format!("hook\n{keep}"),
                "{sh:?}"
            );
            assert!(!conf.exists(), "{sh:?}");
            assert_eq!(confd.exists(), !made, "{sh:?}");
            assert_eq!(dir_mtime.map(|_| mtime(&confd)), dir_mtime, "{sh:?}");
            assert_eq!(mtime(&etc), etc_mtime, "{sh:?}");
            assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "{sh:?}");
            std::fs::create_dir_all(&confd).unwrap();
        }
    }
    // A TERM while dracut.conf.d is made for the drop-in (before the
    // cleanup would know to remove it), or while the cleanup removes it
    // (after it has marked itself done): ignored, so dracut.conf.d still
    // goes and /etc gets its mtime back; the hook's run and status as
    // without it.
    set_hook(&format!(
        "echo hook; cat {c} 2>/dev/null; echo new > {i}; echo new > {f}",
        c = conf.display(),
        i = img.display(),
        f = fb.display()
    ));
    for tool in ["mkdir", "rmdir"] {
        let term = fakes(
            t.path(),
            &[
                ("dracut", dracut.clone()),
                ("lsinitrd", lsinitrd(&listing)),
                (tool, format!("kill -TERM $PPID; exec /bin/{tool} \"$@\"")),
            ],
        );
        for sh in shells() {
            std::fs::remove_dir(&confd).unwrap();
            let etc_mtime = age(&etc);
            let o = run_script_in(&sh, &script, &term, &r, &tmp, None);
            assert_eq!(
                o.status.code(),
                Some(0),
                "{tool} {sh:?}: {}",
                String::from_utf8_lossy(&o.stderr)
            );
            assert_eq!(
                String::from_utf8_lossy(&o.stdout),
                format!("hook\n{keep}"),
                "{tool} {sh:?}"
            );
            assert!(!confd.exists(), "{tool} {sh:?}");
            assert_eq!(mtime(&etc), etc_mtime, "{tool} {sh:?}");
            assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0, "{tool} {sh:?}");
            std::fs::create_dir_all(&confd).unwrap();
        }
    }
    age(&confd);
    // Its first dracut failed, its last didn't (the script's status is the
    // last command's): the old image is caught.
    old(&img);
    old(&fb);
    set_hook(&format!("false; echo new > {f}", f = fb.display()));
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains("initramfs-linux.img wasn't remade"),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    // The hook's own failure is the step's, and the drop-in still goes.
    set_hook("exit 5");
    let o = run_script(&script, &bin, &r, &tmp, None);
    assert_eq!(
        o.status.code(),
        Some(5),
        "{}",
        String::from_utf8_lossy(&o.stderr)
    );
    assert!(!conf.exists());
    assert_eq!(mtime(&confd), dir_mtime);
    assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
}

/// KaOS (docs/design/kaos.md): the initramfs remade by `KAOS_DRACUT`
/// (dracut or mkinitcpio, as the dump found it), not dracut's per-kernel
/// --kver loop; Limine kept as restored, and its NVRAM entry made again with
/// the source's label and `\limine\BOOTX64.EFI`.
#[test]
fn kaos_dracut_and_limine() {
    let plan = |generator: &str| {
        let j = sample::bios_mbr()
            .replace(r#""id": "debian", "version_id": "13""#, r#""id": "kaos""#)
            .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
            .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, r#""loader": {"name": "limine", "firmware": "uefi", "via_shim": false, "package": "limine"}"#)
            .replace(
                r#""efi": null,"#,
                &format!(
                    r#""efi": {{"boot_current": "0003", "boot_order": ["0003"], "entries": [{{"number": "0003", "description": "KaOS with Limine Bootloader", "file": "\\limine\\BOOTX64.EFI", "partition": {{"device": "vda1"}}}}]}},
                           "esps": [{{"device": "vda1", "mounted_at": "/boot", "contents": {{"files": []}}}}],
                           "initramfs": {{"generator": "{generator}"}}, "packages": {{"dracut": "110-1", "limine": "10.6.3-1"}},"#
                ),
            );
        let b = built_from(&j, &[]);
        (
            text(b.stage(Stage::Boot)),
            b.notes.join("\n"),
            b.problems.clone(),
        )
    };
    for generator in ["dracut", "mkinitcpio"] {
        let (t, n, p) = plan(generator);
        assert!(p.is_empty(), "{generator}: {p:?}");
        assert!(
            t.contains(&format!(
                "chroot /mnt/bko-target sh -c {}\n",
                shell_quote(KAOS_DRACUT)
            )),
            "{generator}: {t}"
        );
        assert!(
            !t.contains(&shell_quote(DRACUT_EACH_KERNEL))
                && !t.contains("mkinitcpio -P")
                && !t.contains("--regenerate-all")
                && !t.contains("grub"),
            "{generator}: {t}"
        );
        assert!(t.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'KaOS with Limine Bootloader' --loader '\\limine\\BOOTX64.EFI'\n"), "{t}");
        assert!(
            n.contains(
                "Limine: its EFI binary and limine.conf came back with the ESP; nothing to install"
            ),
            "{n}"
        );
    }
}

/// Audit mut-6: `UPDATE_INITRAMFS_RESUME` has no trap.  Stopped while
/// update-initramfs runs (bko-holt passes its SIGTERM or SIGHUP on to the
/// script's shell; power loss does the same), it leaves the zz-resume-auto
/// it made in the restored conf.d, and the boot stage run again takes it
/// for the system's own: the restored system keeps it.
#[test]
fn a_stopped_update_initramfs_leaves_no_resume_conf() {
    let t = crate::testutil::TempDir::new("initramfs-resume-stopped");
    let r = t.path().join("root");
    touch(
        &r,
        &[
            "boot/initrd.img-6.12.57+deb13-amd64".into(),
            "etc/initramfs-tools/conf.d/.keep".into(),
        ],
    );
    let unmk = "mkdir -p \"$2/conf/conf.d\"; echo 'RESUME=UUID=bc000000-0000-4000-8000-000000000003' > \"$2/conf/conf.d/zz-resume-auto\"".to_string();
    let script = UPDATE_INITRAMFS_RESUME
        .replace("/boot/", "$R/boot/")
        .replace("c=/etc/", "c=$R/etc/");
    let tmp = t.path().join("tmp");
    let conf = r.join("etc/initramfs-tools/conf.d/zz-resume-auto");
    let stopped = fakes(
        t.path(),
        &[
            ("unmkinitramfs", unmk.clone()),
            ("update-initramfs", "kill -TERM $PPID".into()),
        ],
    );
    let o = run_script(&script, &stopped, &r, &tmp, None);
    assert!(!o.status.success());
    // The boot stage run again, this time to its end.
    let fine = fakes(
        t.path(),
        &[("unmkinitramfs", unmk), ("update-initramfs", ":".into())],
    );
    let o = run_script(&script, &fine, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        !conf.exists(),
        "a resume conf the source didn't have stays: {:?}",
        std::fs::read_to_string(&conf)
    );
}

/// Audit mut-7: `DRACUT_REBUILD_RESUME` traps HUP, INT and TERM, but the
/// shell runs a trap only once dracut-rebuild has ended, and bko-holt
/// SIGKILLs it 10 s after passing the signal on (`TERM_GRACE`; power loss
/// is the same).  The drop-in stays, and the boot stage run again takes it
/// for the system's own.
#[test]
fn a_killed_dracut_rebuild_leaves_no_resume_drop_in() {
    let t = crate::testutil::TempDir::new("dracut-rebuild-killed");
    let r = t.path().join("root");
    touch(
        &r,
        &[
            "boot/initramfs-linux.img".into(),
            "etc/dracut.conf.d/.keep".into(),
        ],
    );
    let lsinitrd = "printf 'dracut modules:\\nresume\\n====\\n'".to_string();
    let script = DRACUT_REBUILD_RESUME
        .replace("/boot/", "$R/boot/")
        .replace("c=/etc/", "c=$R/etc/");
    let tmp = t.path().join("tmp");
    let conf = r.join("etc/dracut.conf.d/zz-bko-holt-resume.conf");
    let killed = fakes(
        t.path(),
        &[
            ("lsinitrd", lsinitrd.clone()),
            ("dracut-rebuild", "kill -KILL $PPID".into()),
        ],
    );
    let o = run_script(&script, &killed, &r, &tmp, None);
    assert!(!o.status.success());
    let fine = fakes(
        t.path(),
        &[("lsinitrd", lsinitrd), ("dracut-rebuild", ":".into())],
    );
    let o = run_script(&script, &fine, &r, &tmp, None);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    assert!(
        !conf.exists(),
        "a drop-in the source didn't have stays: {:?}",
        std::fs::read_to_string(&conf)
    );
}
