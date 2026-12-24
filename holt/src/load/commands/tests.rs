use super::*;
use crate::load::layout::{Layout, sample};

/// Fake programs for the boot stage's scripts run by sh: a directory of
/// sh scripts under DIR, for PATH.  Each file is written by a child
/// process, so that no fd of this one has it open for writing when
/// another test's thread forks (its exec would fail with ETXTBSY).
pub(crate) fn fakes(dir: &std::path::Path, fakes: &[(&str, String)]) -> String {
    use std::io::Write;
    static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let bin = dir.join(format!(
        "bin{}",
        N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    ));
    std::fs::create_dir_all(&bin).unwrap();
    for (name, body) in fakes {
        let mut c = std::process::Command::new("/bin/sh")
            .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
            .arg(bin.join(name))
            .stdin(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        c.stdin
            .take()
            .unwrap()
            .write_all(format!("#!/bin/sh\n{body}\n").as_bytes())
            .unwrap();
        assert!(c.wait().unwrap().success());
    }
    bin.display().to_string()
}

/// SCRIPT run by sh with BIN first on PATH (or PATH alone, when
/// given), $R for the chroot's / and TMPDIR for mktemp.
pub(crate) fn run_script(
    script: &str,
    bin: &str,
    root: &std::path::Path,
    tmp: &std::path::Path,
    path: Option<&str>,
) -> std::process::Output {
    run_script_in(&["/bin/sh"], script, bin, root, tmp, path)
}

/// The shells a script is tried in where the shell matters (traps): /bin/sh
/// (dash on Debian), and bash and busybox sh where they are installed.
fn shells() -> Vec<Vec<&'static str>> {
    let mut v = vec![vec!["/bin/sh"]];
    for sh in [vec!["bash"], vec!["busybox", "sh"]] {
        let ok = std::process::Command::new(sh[0])
            .args(&sh[1..])
            .args(["-c", "true"])
            .output()
            .is_ok_and(|o| o.status.success());
        if ok {
            v.push(sh);
        }
    }
    v
}

/// `run_script` by the shell SH (its program and arguments before -c).
fn run_script_in(
    sh: &[&str],
    script: &str,
    bin: &str,
    root: &std::path::Path,
    tmp: &std::path::Path,
    path: Option<&str>,
) -> std::process::Output {
    std::fs::create_dir_all(tmp).unwrap();
    std::process::Command::new(sh[0])
        .args(&sh[1..])
        .args(["-c", script])
        .env("R", root)
        .env("TMPDIR", tmp)
        .env(
            "PATH",
            path.map_or_else(|| format!("{bin}:/usr/bin:/bin"), str::to_string),
        )
        .output()
        .unwrap()
}

fn touch(root: &std::path::Path, files: &[String]) {
    for f in files {
        let p = root.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "").unwrap();
    }
}

/// Sets DIR's mtime to a fixed old one (as a restored tree's
/// directories have the source's), and returns it.
fn age(dir: &std::path::Path) -> std::time::SystemTime {
    let st = std::process::Command::new("touch")
        .args(["-t", "202001020304.05"])
        .arg(dir)
        .status()
        .unwrap();
    assert!(st.success());
    mtime(dir)
}

fn mtime(p: &std::path::Path) -> std::time::SystemTime {
    std::fs::metadata(p).unwrap().modified().unwrap()
}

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
        &[("dracut-rebuild", "exit 4".into()), ("lsinitrd", lsinitrd.clone())],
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
        assert_eq!(o.status.code(), Some(143), "{sh:?}: {}", String::from_utf8_lossy(&o.stderr));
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
        assert_eq!(o.status.code(), Some(0), "{sh:?}: {}", String::from_utf8_lossy(&o.stderr));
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

fn built(extra: &[&str]) -> Built {
    built_from(&sample::bios_mbr(), extra)
}

/// The builders' coded problems come back in their places among the
/// rest, which are `other`; their texts are the problems' own.
#[test]
fn coded_problems_keep_their_places() {
    let b = built_from(
        &sample::bios_mbr().replacen(
            r#""content": {"type": "ext4""#,
            r#""content": {"type": "minix""#,
            1,
        ),
        &["--new-uuids"],
    );
    let p = b.coded_problems();
    assert_eq!(p.texts(), b.problems);
    let what: Vec<&str> = p
        .iter()
        .filter(|x| x.code == ProblemCode::Unsupported)
        .filter_map(|x| x.str_field("what"))
        .collect();
    assert_eq!(what, ["--new-uuids", "minix"], "{p:?}");
    assert!(
        p.iter()
            .any(|x| x.text == "vda1: minix isn't a filesystem bko-holt load can make"),
        "{p:?}"
    );
    assert!(
        p.iter()
            .all(|x| x.code == ProblemCode::Unsupported || x.code == ProblemCode::Other),
        "{p:?}"
    );
    let n = b.coded_notes();
    assert_eq!(n.texts(), b.notes);
}

/// --reformat with either fit flag is refused, each text naming its flag
/// (a new type has no figures to resize from).
#[test]
fn reformat_refuses_either_fit() {
    let b = built(&["--reformat", "/=xfs", "--fit", "vda=fill"]);
    assert!(
        b.problems.iter().any(|p| p.starts_with("--reformat and --fit don't go together")),
        "{:?}",
        b.problems
    );
    assert!(!b.problems.iter().any(|p| p.contains("--fit-largest")), "{:?}", b.problems);
    let b = built(&["--reformat", "/=xfs", "--fit-largest", "10"]);
    assert!(
        b.problems.iter().any(|p| p.starts_with("--reformat and --fit-largest don't go together")),
        "{:?}",
        b.problems
    );
    let b = built(&["--fit", "vda=fill"]);
    assert!(!b.problems.iter().any(|p| p.contains("don't go together")), "{:?}", b.problems);
}

fn built_from(json: &str, extra: &[&str]) -> Built {
    let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let o = match crate::load::parse_args(&a).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdb".into())],
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

fn text(cmds: &[Cmd]) -> String {
    cmds.iter().map(Cmd::shell).collect()
}

/// -E resize= gives the source's reserved GDT blocks to the block: each
/// (block size, blocks, blocks a group, 64bit, reserved) here was made
/// by mke2fs 1.47.2 with this resize= and read back (cinqcent,
/// 2026-11-17).  With 1 KiB blocks the old + first data block asked for
/// one more (`BackShot2`'s fail-004: 127 made 128).
#[test]
fn mke2fs_resize_reserves_the_sources_gdt_blocks() {
    let cases: [(u64, u64, u64, bool, u64, u64); 7] = [
        (1024, 1_048_576, 8192, true, 127, 17_694_720),
        (1024, 1_048_576, 8192, false, 127, 34_340_864),
        (1024, 1_048_577, 8192, true, 100, 14_286_848),
        (1024, 1_056_769, 8192, false, 37, 11_010_048),
        (1024, 8193, 8192, false, 3, 1_048_576),
        (4096, 3_538_432, 32768, true, 261, 551_550_976),
        (2048, 500_001, 16384, true, 50, 26_738_688),
    ];
    for (bs, n, bpg, b64, r, want) in cases {
        let (feats, desc) = if b64 {
            (r#""resize_inode", "64bit""#, r#", "descriptor_size": 64"#)
        } else {
            (r#""resize_inode""#, "")
        };
        let c = crate::json::parse(&format!(
            r#"{{"type": "ext4", "block_size": {bs}, "blocks": {n}, "blocks_per_group": {bpg}, "reserved_gdt_blocks": {r}, "features": [{feats}]{desc}}}"#
        ))
        .unwrap();
        assert_eq!(resize_for(&c), Some(want), "{bs} {n} {bpg} {b64} {r}");
        assert!(
            mke2fs("/dev/x", &c)
                .iter()
                .any(|a| a.ends_with(&format!("resize={want}")))
        );
    }
    // None reserved, or no resize_inode: no resize= (mke2fs would take
    // the one as no request, or refuse it).
    let none = crate::json::parse(r#"{"block_size": 4096, "blocks": 32768, "blocks_per_group": 32768, "reserved_gdt_blocks": 0, "features": ["resize_inode"]}"#).unwrap();
    assert_eq!(resize_for(&none), None);
    let off = crate::json::parse(r#"{"block_size": 4096, "blocks": 32768, "blocks_per_group": 32768, "reserved_gdt_blocks": 7, "features": []}"#).unwrap();
    assert_eq!(resize_for(&off), None);
    // ext-audit 011: a crafted dump's blocks near 2^64: no resize= past
    // 2^64 blocks, and the size argument not wrapped round.
    let huge = crate::json::parse(&format!(
        r#"{{"type": "ext4", "block_size": 4096, "blocks": {}, "blocks_per_group": 32768, "reserved_gdt_blocks": 1024, "features": ["resize_inode"]}}"#,
        u64::MAX
    ))
    .unwrap();
    assert_eq!(resize_for(&huge), None);
    let a = mke2fs("/dev/x", &huge);
    assert!(!a.iter().any(|x| x.contains("resize=")), "{a:?}");
    assert_eq!(a.last().map(String::as_str), Some("73786976294838206460k"));
}

#[test]
fn mke2fs_reads_numbers_the_lenient_way() {
    // A number, decimal text and 0x-hex text all read; a sign after
    // "0x" doesn't (RustAudit1 H7-09: get_u64_lenient's rule).
    for (x, want) in [
        ("31", Some("stride=31")),
        ("\"31\"", Some("stride=31")),
        ("\"0x1f\"", Some("stride=31")),
        ("\"0x+1f\"", None),
        ("\"0X1f\"", None),
    ] {
        let c = crate::json::parse(&format!(r#"{{"type": "ext4", "raid_stride": {x}}}"#)).unwrap();
        let a = mke2fs("/dev/x", &c);
        assert_eq!(
            a.iter().position(|e| e == "-E").map(|i| a[i + 1].as_str()),
            want,
            "{x}: {a:?}"
        );
    }
}

#[test]
fn snapshot_paths() {
    assert_eq!(
        snapshot_path("latest", "/.snapshots/2/snapshot"),
        ("latest".into(), "/.snapshots/2/snapshot".into())
    );
    assert_eq!(
        snapshot_path("latest:/mnt/src", "/.snapshots/2/snapshot"),
        ("latest".into(), "/mnt/src/.snapshots/2/snapshot".into())
    );
    assert_eq!(
        snapshot_path("1a2b:/mnt/src/", "/"),
        ("1a2b".into(), "/mnt/src".into())
    );
    assert_eq!(
        snapshot_path("1a2b:/", "/home"),
        ("1a2b".into(), "/home".into())
    );
}

#[test]
fn shared_snapshots_whatever_the_stage() {
    // format without --repo plans what restore with it does.
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/tumbleweed/src.json"
    ))
    .unwrap();
    let fmt = |extra: &[&str]| {
        let b = built_from(&j, extra);
        text(b.stage(Stage::Format))
    };
    let a = fmt(&[]);
    assert_eq!(a, fmt(&["--repo", "/r", "--snapshot", "latest:/mnt/src"]));
    assert!(!a.contains(".snapshots/2/snapshot"), "{a}");
    assert!(
        fmt(&["--repo", "/r", "--btrfs-snapshots", "copy"]).contains("@/.snapshots/2/snapshot")
    );
    let r = text(
        built_from(&j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]).stage(Stage::Restore),
    );
    assert!(r.contains("latest:/mnt/src/.snapshots/2/snapshot "), "{r}");
    assert!(
        r.contains(&format!("--clone-from /mnt/src={RUN_DIR}/btrfs/")),
        "{r}"
    );
}

/// A layout's btrfs UUID is one word under `RUN_DIR/btrfs` in every
/// stage that mounts its top level: a `..` or `/` in it can't take the
/// mount out (ext-audit 002).  A real fsid stays as it is.
#[test]
fn btrfs_top_stays_under_run_dir() {
    assert_eq!(
        btrfs_top("b7b7b7b7-0000-4000-8000-000000000003"),
        format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003")
    );
    assert_eq!(
        btrfs_top("B7B7B7B7-0000-4000-8000-000000000003"),
        format!("{RUN_DIR}/btrfs/B7B7B7B7-0000-4000-8000-000000000003")
    );
    assert_eq!(btrfs_top("../../x"), format!("{RUN_DIR}/btrfs/.._.._x"));
    assert_eq!(btrfs_top(".."), format!("{RUN_DIR}/btrfs/fs"));
    assert_eq!(btrfs_top(""), format!("{RUN_DIR}/btrfs/fs"));
    let bad = "../../../etc";
    let safe = format!("{RUN_DIR}/btrfs/.._.._.._etc");
    let outside = |t: &str| t.contains("/btrfs/../") || t.contains(" /etc\n");
    // The format stage (its subvolumes) and the boot stage (the
    // top level's read-only flag, also under --only boot).
    let j = sample::bios_mbr()
        .replace("b7b7b7b7-0000-4000-8000-000000000003", bad)
        .replace(
            r#""path": "<FS_TREE>/@rootfs", "readonly": false"#,
            r#""path": "<FS_TREE>/@rootfs", "readonly": true"#,
        )
        .replace(
            r#""default_subvolume": {"id": 5}"#,
            r#""top_level": {"readonly": true}, "default_subvolume": {"id": 5}"#,
        );
    assert!(j.contains(r#""top_level": {"readonly": true}"#));
    for extra in [&[][..], &["--only", "boot"][..]] {
        let b = built_from(&j, extra);
        let f = text(b.stage(Stage::Format));
        assert!(
            f.contains(&format!("mkdir -p {safe}\n")) && !outside(&f),
            "{f}"
        );
        let bt = text(b.stage(Stage::Boot));
        assert!(
            bt.contains(&format!("btrfs property set -ts {safe} ro true")) && !outside(&bt),
            "{bt}"
        );
    }
    // The restore stage (shared snapshots).
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/tumbleweed/src.json"
    ))
    .unwrap()
    .replace("bc000000-0000-4000-8000-000000000004", bad);
    let r = text(
        built_from(&j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]).stage(Stage::Restore),
    );
    assert!(
        r.contains(&format!("--clone-from /mnt/src={safe}/")) && !outside(&r),
        "{r}"
    );
}

/// A healed restore (bko-stick-restore: a new disk in place of the one the
/// backup's machine had lost, the layout whole; Q41 ubuntu26-raid drop0):
/// the source's boot entry named the lost disk's ESP, by a PARTUUID no
/// disk of the layout has (its device null), and the ESP fstab mounts at
/// /boot/efi in its place, by a line the stick's healer marked
/// (`added_by_heal`), has no entry of its own.  The entry is made on that
/// ESP when grub-install writes its loader there (EFI/ubuntu's shim or
/// GRUB), first in the boot order as on a whole restore; of one PARTUUID
/// only, the first such entry's in the boot order.  Never without the
/// marker (a whole restore's device-null entries are as ever), never a
/// fallback, Windows's or another system's loader, nor on a degraded
/// build, nor beside an entry the source has for that ESP already.
#[test]
fn healed_restore_makes_the_lost_esps_entries_on_its_stand_in() {
    use crate::json::Value;
    let raid = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/ubuntu26-raid/src.json"
    ))
    .unwrap();
    let boot = |v: &Value| -> String {
        let l = Layout::from_json(v.clone()).unwrap();
        let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let m = Mapping {
            pairs: ["vda", "vdb", "vdc", "vdd"]
                .iter()
                .zip(["sda", "sdb", "sdc", "sdd"])
                .map(|(a, b)| ((*a).to_string(), b.to_string()))
                .collect(),
            ..Mapping::default()
        };
        let b = build(&l, &o, &m);
        format!("{}{}", text(b.stage(Stage::Boot)), b.notes.join("\n"))
    };
    let entry_index = |v: &Value, n: &str| -> usize {
        v.at(&["boot", "efi", "entries"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .position(|e| e.get("number").and_then(Value::as_str) == Some(n))
            .unwrap()
    };
    let boot_efi = |v: &mut Value, k: &str, x: Value| {
        for e in v.at_mut(&["storage", "fstab"]).unwrap().as_array_mut().unwrap() {
            if e.get("file").and_then(Value::as_str) == Some("/boot/efi") {
                e.put(k, x.clone());
            }
        }
    };
    // Entry NUMBER (a copy of 0009) for FILE on the ESP UUID, device null,
    // labelled DESC, put first in the boot order when FIRST, else last.
    let add = |v: &mut Value, number: &str, desc: &str, file: &str, uuid: &str, first: bool| {
        let i = entry_index(v, "0009");
        let entries = v.at_mut(&["boot", "efi", "entries"]).unwrap().as_array_mut().unwrap();
        let mut e = entries[i].clone();
        e.put("number", number);
        e.put("description", desc);
        e.put("file", file);
        let p = e.at_mut(&["partition"]).unwrap();
        p.put("device", Value::Null);
        p.put("uuid", uuid);
        entries.push(e);
        let order = v.at_mut(&["boot", "efi", "boot_order"]).unwrap().as_array_mut().unwrap();
        if first {
            order.insert(0, Value::Str(number.into()));
        } else {
            order.push(Value::Str(number.into()));
        }
    };
    // The healed layout: vda (the added disk) has a new ESP, with a new
    // PARTUUID, which fstab's /boot/efi resolves to by the healer's marked
    // line; the source's Ubuntu entry, 0009, names the lost one's, bc...02,
    // its device null; the dump lists nothing on the new one.
    let healed = |file: &str, marked: bool| -> Value {
        let mut v = crate::json::parse(&raid).unwrap();
        v.at_mut(&["storage", "disks", "0", "partitions", "0"])
            .unwrap()
            .put("uuid", "bc000000-0000-4000-8000-0000000000aa");
        let i = entry_index(&v, "0009").to_string();
        let e = v.at_mut(&["boot", "efi", "entries", &i]).unwrap();
        e.put("file", file);
        e.at_mut(&["partition"]).unwrap().put("device", Value::Null);
        v.at_mut(&["boot", "esps", "0"]).unwrap().put("device", "vdz1");
        if marked {
            boot_efi(&mut v, "added_by_heal", Value::Bool(true));
        }
        v
    };
    let create = |label: &str, file: &str| {
        format!(
            "efibootmgr --quiet --create --disk /dev/sda --part 1 --label {} --loader {}\n",
            shell_quote(label),
            shell_quote(file)
        )
    };
    let creates = |b: &str| b.matches("efibootmgr --quiet --create").count();
    let shim = "\\EFI\\ubuntu\\shimx64.efi";
    let lost = "bc000000-0000-4000-8000-000000000002";

    // A whole restore: as it was.
    let whole = boot(&crate::json::parse(&raid).unwrap());
    assert!(whole.contains(&create("Ubuntu", shim)) && creates(&whole) == 1, "{whole}");
    assert!(!whole.contains("which no disk of the backup has"), "{whole}");

    // Healed: grub-install writes EFI/ubuntu's shim and GRUB to /boot/efi
    // (vda1), so the entry is made there, as the whole restore's, and it
    // is the last made (the first in the boot order).
    let b = boot(&healed(shim, true));
    assert!(b.contains(&format!(" efi-dedupe /dev/sda 1 {}\n", shell_quote(shim))), "{b}");
    let last = b.rfind("efibootmgr --quiet --create").unwrap();
    assert!(b[last..].starts_with(&create("Ubuntu", shim)), "{b}");
    assert_eq!(creates(&b), 1, "{b}");
    assert!(
        b.contains(&format!("UEFI entry \"Ubuntu\" ({shim}) names the ESP {lost}, which no disk of the backup has: made on vda1, the ESP the stick's heal put on the disk it added (fstab's /boot/efi)")),
        "{b}"
    );
    // GRUB itself, grub-install's too.
    let grub = "\\EFI\\ubuntu\\grubx64.efi";
    assert!(boot(&healed(grub, true)).contains(&create("Ubuntu", grub)));

    // Without the healer's marker (a whole restore whose /boot/efi ESP has
    // no entry of its own, its source's device-null entries naming other
    // disks): nothing made, as ever.
    let b = boot(&healed(shim, false));
    assert_eq!(creates(&b), 0, "{b}");
    assert!(!b.contains("which no disk of the backup has"), "{b}");

    // Not a loader grub-install doesn't write there: the fallback
    // ("UEFI OS"), Windows's, another system's (its shim too), one below
    // EFI/ubuntu's own directory, even where the dump would list it.
    for f in [
        "\\EFI\\BOOT\\BOOTX64.EFI",
        "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
        "\\EFI\\debian\\shimx64.efi",
        "\\EFI\\debian\\grubx64.efi",
        "\\EFI\\ubuntu\\x\\grubx64.efi",
        "\\EFI\\ubuntu\\x\\shimx64.efi",
    ] {
        let b = boot(&healed(f, true));
        assert_eq!(creates(&b), 0, "{f}: {b}");
    }
    // Such stale device-null entries beside the lost ESP's: only its.
    let mut v = healed(shim, true);
    add(&mut v, "000A", "UEFI OS", "\\EFI\\BOOT\\BOOTX64.EFI", "bc000000-0000-4000-8000-0000000000c1", true);
    add(&mut v, "000B", "Windows Boot Manager", "\\EFI\\Microsoft\\Boot\\bootmgfw.efi", lost, false);
    add(&mut v, "000C", "debian", "\\EFI\\debian\\shimx64.efi", lost, false);
    let b = boot(&v);
    assert_eq!(creates(&b), 1, "{b}");
    assert!(b.contains(&create("Ubuntu", shim)), "{b}");

    // One PARTUUID only: an older install's entry for the same loader on
    // another ESP no disk has (later in the boot order) isn't made, and is
    // said; the lost ESP's own entries are.
    let mut v = healed(shim, true);
    add(&mut v, "000D", "elementary OS 8", shim, "bc000000-0000-4000-8000-0000000000d1", false);
    add(&mut v, "000E", "Ubuntu (grub)", grub, lost, false);
    let b = boot(&v);
    assert_eq!(creates(&b), 2, "{b}");
    assert!(b.contains(&create("Ubuntu", shim)) && b.contains(&create("Ubuntu (grub)", grub)), "{b}");
    assert!(!b.contains("--label 'elementary OS 8'"), "{b}");
    assert!(
        b.contains("UEFI entry \"elementary OS 8\" (\\EFI\\ubuntu\\shimx64.efi) names the ESP bc000000-0000-4000-8000-0000000000d1, which no disk of the backup has: not recreated (only the entries of bc000000-0000-4000-8000-000000000002, the first such ESP in the boot order, are made on vda1)"),
        "{b}"
    );
    // ... and the first in the boot order decides: put first, its ESP's
    // entry is the one made.
    let mut v = healed(shim, true);
    add(&mut v, "000D", "elementary OS 8", shim, "bc000000-0000-4000-8000-0000000000d1", true);
    let b = boot(&v);
    assert_eq!(creates(&b), 1, "{b}");
    assert!(b.contains(&create("elementary OS 8", shim)), "{b}");

    // Degraded: /boot/efi resolves to nothing (an ESP copy stands in, and
    // bko-stick-restore makes its entries): none made here.
    let mut v = healed(shim, true);
    boot_efi(&mut v, "resolves_to", Value::Null);
    assert_eq!(creates(&boot(&v)), 0);

    // Whole, marked or not, with one more entry for a disk not in the
    // backup by the same loader: the ESP has its own entry, so that one
    // isn't made.
    for marked in [false, true] {
        let mut v = crate::json::parse(&raid).unwrap();
        if marked {
            boot_efi(&mut v, "added_by_heal", Value::Bool(true));
        }
        add(&mut v, "000A", "Old Ubuntu", shim, "bc000000-0000-4000-8000-0000000000bb", true);
        let b = boot(&v);
        assert_eq!(creates(&b), 1, "{b}");
        assert!(b.contains(&create("Ubuntu", shim)) && !b.contains("Old Ubuntu"), "{b}");
    }
}

/// An md or LUKS name the layout gives is one word under /dev/md or
/// /dev/mapper and never an option: anything else is a problem, and no
/// step names its node (ext-audit 002, 005).
#[test]
fn md_and_luks_names_are_device_names() {
    let all = |b: &Built| {
        [
            Stage::Partition,
            Stage::Assemble,
            Stage::Format,
            Stage::Mount,
            Stage::Restore,
            Stage::Boot,
            Stage::Close,
        ]
        .iter()
        .map(|st| text(b.stage(*st)))
        .collect::<String>()
    };
    let raid = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/ubuntu26-raid/src.json"
    ))
    .unwrap();
    let refused = |b: &Built, what: &str| {
        b.problems
            .iter()
            .any(|p| p.contains(what) && p.contains("can't be its name"))
    };
    assert!(!refused(&built_from(&raid, &[]), "md array"));
    assert_eq!(raid.matches(r#""devname": null"#).count(), 1);
    for bad in ["../sda", "-x", "a/b", "."] {
        let j = raid.replace(r#""devname": null"#, &format!(r#""devname": "{bad}""#));
        let b = built_from(&j, &[]);
        assert!(refused(&b, "md array md0"), "{bad}: {:?}", b.problems);
        assert!(!all(&b).contains(&format!("/dev/md/{bad}")), "{bad}");
    }
    // Its homehost:name's tail when udev gave no MD_DEVNAME.
    let j = raid.replace("ubuntu-server:0", "ubuntu-server:-x");
    assert!(refused(&built_from(&j, &[]), "md array md0"));

    let luks = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/elementary8-luks/src.json"
    ))
    .unwrap();
    let b = built_from(&luks, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(all(&b).contains("cryptsetup open "), "the corpus changed");
    assert_eq!(luks.matches(r#""name": "cryptdata""#).count(), 1);
    for bad in ["-x", "a/b", "..", "--type=plain"] {
        let j = luks.replace(r#""name": "cryptdata""#, &format!(r#""name": "{bad}""#));
        let b = built_from(&j, &[]);
        assert!(refused(&b, "LUKS device dm-0"), "{bad}: {:?}", b.problems);
        let t = all(&b);
        assert!(
            !t.contains(&format!("/dev/mapper/{bad}"))
                && !t.contains(&format!(" {bad}\n"))
                && !t.contains("cryptsetup open "),
            "{bad}: {t}"
        );
    }
    // The dm name when crypttab has no entry for it.
    let j = luks
        .replace(r#""name": "cryptdata""#, r#""name": "other""#)
        .replace(
            r#""device": "UUID=bc000000-0000-4000-8000-000000000007""#,
            r#""device": "UUID=00000000-0000-4000-8000-000000000000""#,
        )
        .replace(r#""dm_name": "cryptdata""#, r#""dm_name": "-x""#);
    assert!(refused(&built_from(&j, &[]), "LUKS device dm-0"));
}

/// A pool or dataset has a name ZFS gives, a dataset's mount point and a
/// ZFS backup source stay under the target, and a zvol's node under
/// /dev/zvol: anything else is a problem, so nothing is wiped.  Blanks,
/// quotes and other letters in a mount point are the source's and stay.
#[test]
fn zfs_names_and_mount_points_stay_in_their_place() {
    let corpus = |name: &str| {
        std::fs::read_to_string(format!(
            "{}/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    let ours = |b: &Built| -> Vec<String> {
        b.problems
            .iter()
            .filter(|p| {
                p.contains("not a name ZFS")
                    || p.contains("isn't a safe")
                    || p.contains("not a device under /dev/zvol")
            })
            .cloned()
            .collect()
    };
    let ubuntu = corpus("ubuntu26-zfs");
    assert!(ours(&built_from(&ubuntu, &[])).is_empty());
    // Pools and datasets.
    for bad in ["-x", "1pool", "a@b", "a\\nb", "..", "\u{e9}"] {
        let j = ubuntu.replace(r#""name": "rpool""#, &format!(r#""name": "{bad}""#));
        let p = ours(&built_from(&j, &[]));
        assert!(
            p.iter().any(|p| p.starts_with("ZFS pool "))
                && p.iter().any(|p| p.starts_with("ZFS dataset ")),
            "{bad}: {p:?}"
        );
    }
    let var = r#""name": "rpool/ROOT/ubuntu_atq8qv/var""#;
    let ds = |to: &str| ubuntu.replacen(var, &format!(r#""name": "{to}""#), 1);
    assert_eq!(ubuntu.matches(var).count(), 1);
    for (to, n) in [
        ("rpool/my data", 0),
        ("rpool/-x", 0),
        ("rpool/../x", 1),
        ("rpool//x", 1),
        ("rpool/a'b", 1),
    ] {
        let p = ours(&built_from(&ds(to), &[]));
        assert_eq!(p.len(), n, "{to}: {p:?}");
    }
    let bootfs = r#""bootfs": "-""#;
    assert!(ubuntu.contains(bootfs), "the corpus changed");
    for (to, n) in [("rpool/ROOT/a b", 0), ("", 0), ("rpool/../x", 1)] {
        let j = ubuntu.replacen(bootfs, &format!(r#""bootfs": "{to}""#), 1);
        let p = ours(&built_from(&j, &[]));
        assert_eq!(p.len(), n, "{to}: {p:?}");
    }
    // Mount points: the column, and the property the new dataset gets.
    let word = |mp: &str| {
        let mp = Value::Str(mp.into()).compact();
        format!(r#""mountpoint": {{"value": {mp}, "source": "local"}}"#)
    };
    let set = |col: &str, props: &str| {
        let mut v = crate::json::parse(&ubuntu).unwrap();
        let Some(Value::Arr(a)) = v.at_mut(&["storage", "zfs", "tools", "datasets"]) else {
            unreachable!()
        };
        let d = a
            .iter_mut()
            .find(|d| d.get_str("name") == Some("rpool/ROOT/ubuntu_atq8qv/var"))
            .unwrap();
        *d.at_mut(&["mountpoint"]).unwrap() = Value::Str(col.into());
        *d.at_mut(&["properties"]).unwrap() = crate::json::parse(&format!("{{{props}}}")).unwrap();
        ours(&built_from(&v.pretty(), &[]))
    };
    for good in [
        "none",
        "legacy",
        "-",
        "/srv/my data",
        "/srv/it's",
        "/srv/M\u{fc}sik",
        "/srv/a..b/...",
    ] {
        assert_eq!(set(good, &word(good)), Vec::<String>::new(), "{good}");
    }
    let bad = "/srv/../../x";
    for (col, props) in [
        (bad, word("/srv")),
        ("/srv", word(bad)),
        (bad, word(bad)),
        // Whichever way the property comes into `zfs create`'s words.
        ("/srv", format!("{}, {}", word("/srv"), word(bad))),
        ("/srv", format!(r#""mountpoint={bad}": {{"value": ""}}"#)),
    ] {
        let p = set(col, &props);
        assert!(
            p.len() == 1 && p[0].contains("ubuntu_atq8qv/var: its mount point"),
            "{p:?}"
        );
    }
    // A zvol's link, which would be the node mkfs and cryptsetup write to;
    // udev has `+` for a blank there.
    let zvol = corpus("bs1-ubuntu2610-zfsenc");
    let link = r#""/dev/zvol/rpool/keystore""#;
    assert!(zvol.contains(link));
    assert!(ours(&built_from(&zvol, &[])).is_empty());
    let p = ours(&built_from(
        &zvol.replace(link, r#""/dev/zvol/rpool/../../sda""#),
        &[],
    ));
    assert!(
        p.len() == 1 && p[0].contains("not a device under /dev/zvol"),
        "{p:?}"
    );
    let p = ours(&built_from(
        &zvol.replace(link, r#""/dev/zvol/rpool/my+keystore""#),
        &[],
    ));
    assert!(p.is_empty(), "{p:?}");
    // Backup sources: a boot environment's (its dataset's name too) and a
    // legacy dataset's.
    let truenas = corpus("truenas25");
    assert!(ours(&built_from(&truenas, &[])).is_empty());
    let dev = r#""device": "boot-pool/ROOT/25.10.6/usr""#;
    assert_eq!(truenas.matches(dev).count(), 1);
    let p = ours(&built_from(&truenas.replace(dev, r#""device": "-x""#), &[]));
    assert!(
        p.len() == 1 && p[0].starts_with("ZFS dataset \"-x\": "),
        "{p:?}"
    );
    for (from, to) in [
        (
            r#""path": "/run/bko-be/25.10.6/usr""#,
            r#""path": "/run/bko-be/../../x""#,
        ),
        (r#""path": "/boot/grub""#, r#""path": "/../boot/grub""#),
    ] {
        assert_eq!(truenas.matches(from).count(), 1, "{from}");
        let p = ours(&built_from(&truenas.replace(from, to), &[]));
        assert!(
            p.len() == 1 && p[0].starts_with("the backup source "),
            "{from}: {p:?}"
        );
    }
}

/// A pool's ID in the layout goes into zpool's argv: one that isn't a
/// number is none, so the pool gets a new one, said in a note.
#[test]
fn a_pool_id_that_is_no_number_is_none() {
    let v = |t: &str| crate::json::parse(t).unwrap();
    assert_eq!(
        guid_text(Some(&v(r#""18446744073709551615""#))).as_deref(),
        Some("18446744073709551615")
    );
    assert_eq!(guid_text(Some(&v("777"))).as_deref(), Some("777"));
    for none in [
        r#""""#, r#""-""#, r#""-x""#, r#""77a""#, r#"" 7""#, "null", "-7",
    ] {
        assert_eq!(guid_text(Some(&v(none))), None, "{none}");
    }
}

/// An LV's node under /dev/mapper is its dm name only when that is one
/// word LVM's split gives back as its own VG: never `../sda` or another
/// VG's LV for mkfs and mount (ext-audit 002).
#[test]
fn lv_nodes_are_their_vgs_mapper_names() {
    let all = |b: &Built| {
        [Stage::Assemble, Stage::Format, Stage::Mount, Stage::Boot]
            .iter()
            .map(|st| text(b.stage(*st)))
            .collect::<String>()
    };
    let lvm = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/rocky10-lvm/src.json"
    ))
    .unwrap();
    let good = r#""dm_name": "rl_host--1-root""#;
    assert_eq!(lvm.matches(good).count(), 1);
    let b = built_from(&lvm, &[]);
    assert!(
        !b.problems.iter().any(|p| p.contains("logical volume")),
        "{:?}",
        b.problems
    );
    assert!(
        all(&b).contains("/dev/mapper/rl_host--1-root"),
        "the corpus changed"
    );
    for bad in [
        "../sda",
        "rl_host--1-../../sda",
        "-x",
        "rl-root",
        "rl_host-1-root",
        ".",
    ] {
        let j = lvm.replace(good, &format!(r#""dm_name": "{bad}""#));
        let b = built_from(&j, &[]);
        assert!(
            b.problems
                .iter()
                .any(|p| p.contains("logical volume dm-0") && p.contains("can't be its name")),
            "{bad}: {:?}",
            b.problems
        );
        assert!(!all(&b).contains(&format!("/dev/mapper/{bad}")), "{bad}");
    }
}

#[test]
fn mkfs_xfs_keeps_data_and_ag_size() {
    // rocky10-raid5's root: Anaconda's mkfs left it 3 MiB short of its LV.
    let c = crate::json::parse(r#"{"block_size":4096,"blocks":7333888,"ag_blocks":458368,"ag_count":16,"stripe_unit":128,"stripe_width":256}"#).unwrap();
    let a = mkfs_xfs("/dev/x", &c, None).join(" ");
    assert!(
        a.contains("-d size=30039605248,agsize=1877475328,sunit=1024,swidth=2048"),
        "{a}"
    );
    assert!(!a.contains("agcount"), "{a}");
    // Without the sizes, the AG count as before.
    let c = crate::json::parse(r#"{"block_size":4096,"ag_count":8}"#).unwrap();
    assert!(
        mkfs_xfs("/dev/x", &c, None)
            .join(" ")
            .contains("-d agcount=8")
    );
}

/// A small XFS (under 300 MiB, or with an internal log under 64 MiB:
/// docs/design/tinyhat.md) is made with fstests' variables, which mkfs.xfs
/// needs to make it at all; every other XFS's command is as it was.
#[test]
fn mkfs_xfs_small_ones_behind_the_test_variables() {
    let xfs = |blocks: u64, log: u64| {
        crate::json::parse(&format!(
            r#"{{"block_size":4096,"blocks":{blocks},"ag_blocks":{},"log_blocks":{log},"label":"X"}}"#,
            blocks / 4
        ))
        .unwrap()
    };
    let env = [
        "env",
        "TEST_DIR=1",
        "TEST_DEV=1",
        "QA_CHECK_FS=xfs",
        "mkfs.xfs",
    ];
    for (what, c, logdev, want) in [
        // Tiny Hat's TINYHAT: 716 MiB, a 4 MiB log.
        ("TINYHAT", xfs(183_296, 1024), None, true),
        // THDATA: 7.3 GiB, a 16 MiB log; and 64 MiB, the least persist makes.
        ("THDATA", xfs(1_918_720, 4096), None, true),
        ("THDATA 64 MiB", xfs(16_384, 4096), None, true),
        // 200 MiB with a 64 MiB log: the size alone.
        ("small", xfs(51_200, 16_384), None, true),
        // Exactly the minimums, and a big one: as before.
        ("300 MiB, 64 MiB log", xfs(76_800, 16_384), None, false),
        ("rocky10 /", xfs(3_407_616, 16_384), None, false),
        // An external log isn't the -l size= mkfs is given.
        ("external log", xfs(3_407_616, 1024), Some("/dev/y"), false),
    ] {
        let a = mkfs_xfs("/dev/x", &c, logdev);
        if want {
            assert_eq!(a[..5], env, "{what}: {a:?}");
        } else {
            assert_eq!(a[0], "mkfs.xfs", "{what}: {a:?}");
            assert!(!a.iter().any(|w| w.contains("TEST_")), "{what}: {a:?}");
        }
        assert_eq!(a.last().map(String::as_str), Some("/dev/x"));
    }
    // Without its sizes (--reformat's xfs, the kernel check's scratch
    // image): as before.
    let c = crate::json::parse(r#"{"block_size":4096,"ag_count":8}"#).unwrap();
    assert_eq!(mkfs_xfs("/dev/x", &c, None)[0], "mkfs.xfs");
    // The plan's program is mkfs.xfs, through env.
    let cmd = Cmd::new(
        &mkfs_xfs("/dev/x", &xfs(183_296, 1024), None)
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>(),
    );
    assert_eq!(
        crate::load::jsonout::program_of(&cmd).as_deref(),
        Some("mkfs.xfs")
    );
}

/// One allocation group bigger than its filesystem (`xfs_group_past_fs`,
/// the user's decision of 2026-12-23) is made the filesystem's size:
/// agsize= is size=, to the byte, behind fstests' variables as every XFS of
/// one group is (mkfs.xfs 6.13.0 refuses one group without them, whatever
/// its log: "Filesystem must have at least 2 superblocks for redundancy!").
/// More groups than one, or none named, keep the dump's AG size (sizes.rs
/// refuses them), and an XFS of more groups is made as before.
#[test]
fn mkfs_xfs_makes_one_group_bigger_than_its_filesystem_its_size() {
    // chimera's 13 GiB root as COUNT groups of AG blocks each.
    let xfs = |count: &str, ag: u64| {
        crate::json::parse(&format!(
            r#"{{"block_size":4096,"blocks":3407616,"ag_count":{count},"ag_blocks":{ag},"log_blocks":16384,"stripe_unit":0,"stripe_width":0}}"#
        ))
        .unwrap()
    };
    let env = ["env", "TEST_DIR=1", "TEST_DEV=1", "QA_CHECK_FS=xfs", "mkfs.xfs"];
    let data = |a: &[String]| {
        let i = a.iter().position(|w| w == "-d").expect("-d");
        a[i + 1].clone()
    };
    // One group of 14 GiB: made one of the filesystem's 13 GiB, exactly.
    let past = xfs("1", 3_670_016);
    assert_eq!(xfs_group_past_fs(&past), Some((3_670_016, 3_407_616, 4096)));
    let a = mkfs_xfs("/dev/x", &past, None);
    assert_eq!(a[..5], env, "{a:?}");
    assert_eq!(data(&a), "size=13957595136,agsize=13957595136");
    // So it is the command of one group the filesystem's own size; a
    // count spelled as text is the same count.
    assert_eq!(xfs_group_past_fs(&xfs("1", 3_407_616)), None);
    assert_eq!(mkfs_xfs("/dev/x", &xfs("1", 3_407_616), None), a);
    assert_eq!(mkfs_xfs("/dev/x", &xfs(r#""1""#, 3_670_016), None), a);
    // Its log elsewhere: one group still needs the variables.
    assert_eq!(mkfs_xfs("/dev/x", &past, Some("/dev/y"))[..5], env);
    // More groups than one, or none named: the dump's AG size, unclamped.
    for count in ["4", "null"] {
        let c = xfs(count, 3_670_016);
        assert_eq!(xfs_group_past_fs(&c), None, "{count}");
        assert_eq!(data(&mkfs_xfs("/dev/x", &c, None)), "size=13957595136,agsize=15032385536", "{count}");
    }
    // Its own four groups: as before, without the variables.
    let a = mkfs_xfs("/dev/x", &xfs("4", 851_904), None);
    assert_eq!(a[0], "mkfs.xfs", "{a:?}");
    assert_eq!(data(&a), "size=13957595136,agsize=3489398784");
    // agcount=1 alone (no sizes) is one group too; agcount=8 isn't.
    let one = crate::json::parse(r#"{"block_size":4096,"ag_count":1}"#).unwrap();
    let a = mkfs_xfs("/dev/x", &one, None);
    assert!(a[..5] == env && data(&a) == "agcount=1", "{a:?}");
}

/// tests/fixtures/chimera-xfs-ag-past-fs.json: chimera's dump (the corpus's)
/// with its root XFS, vda3, one 14 GiB allocation group over its 13 GiB, as
/// a superblock whose dblocks was written smaller by hand gives it.  It is
/// no problem; its plan makes the group the filesystem's size, with a note
/// that names the source's 14 GiB, and is otherwise the plan of the same
/// XFS as one group of its own size.  As four groups, or none named, it is
/// refused as before.
#[test]
fn an_xfs_group_bigger_than_its_filesystem_is_made_its_size() {
    let past = include_str!("../../../tests/fixtures/chimera-xfs-ag-past-fs.json");
    let ag = r#""ag_blocks": 3670016"#;
    assert_eq!(past.matches(ag).count(), 1);
    assert!(crate::load::sizes::problems(&crate::json::parse(past).unwrap()).is_empty());
    let b = built_from(past, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let format = text(b.stage(Stage::Format));
    let mkfs: Vec<&str> = format.lines().filter(|l| l.contains("mkfs.xfs")).collect();
    assert_eq!(mkfs.len(), 1, "{format}");
    assert!(
        mkfs[0].starts_with("env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs ")
            && mkfs[0].contains(" -d size=13957595136,agsize=13957595136 ")
            && mkfs[0].ends_with(" /dev/vdb3"),
        "{}",
        mkfs[0]
    );
    let note = "vda3: its XFS is one allocation group of 14 GiB (3670016 blocks) in the dump, more than the filesystem itself, 13 GiB (3407616 blocks); mkfs.xfs makes no group bigger than its filesystem, so the group is made 13 GiB: the restored XFS's ag_blocks is 3407616, not the source's 3670016";
    assert_eq!(b.notes.iter().filter(|n| *n == note).count(), 1, "{:?}", b.notes);
    // One group the filesystem's own size: every stage the same, and the
    // notes but that one.
    let own = built_from(&past.replacen(ag, r#""ag_blocks": 3407616"#, 1), &[]);
    let all = |b: &Built| b.stages.iter().map(|(s, c)| format!("{s:?}\n{}", text(c))).collect::<String>();
    assert_eq!(all(&own), all(&b));
    let others: Vec<&String> = b.notes.iter().filter(|n| *n != note).collect();
    assert_eq!(own.notes.iter().collect::<Vec<_>>(), others);
    // Four groups (chimera's own count), or none named: refused as before.
    for count in [r#""ag_count": 4"#, r#""ag_count": null"#] {
        let v = crate::json::parse(&past.replacen(r#""ag_count": 1"#, count, 1)).unwrap();
        let p = crate::load::sizes::problems(&v);
        assert_eq!(p.len(), 1, "{count}: {p:?}");
        assert!(
            p[0].starts_with("vda3: the dump's xfs has ag_blocks 3670016, more than its blocks 3407616: mkfs.xfs makes no such XFS"),
            "{count}: {}",
            p[0]
        );
    }
}

/// One group bigger than its filesystem is made its size only up to 1 TiB
/// (`XFS_AG_MAX_BYTES`; F1 of the review of a2d4dc7c5): past it the
/// superblock is damaged (the kernel's check refuses it), and mkfs.xfs
/// would refuse the agsize after the wipe once the filesystem is 1 TiB or
/// more.  Within it the filesystem, smaller, is an agsize mkfs.xfs takes:
/// (2^40 - 1) >> the block size's log at most.
#[test]
fn an_xfs_group_past_1_tib_isnt_made_its_filesystems_size() {
    let xfs = |b: u64, n: u64, ag: u64| {
        crate::json::parse(&format!(
            r#"{{"block_size":{b},"blocks":{n},"ag_count":1,"ag_blocks":{ag},"log_blocks":16384}}"#
        ))
        .unwrap()
    };
    let data = |a: &[String]| {
        let i = a.iter().position(|w| w == "-d").expect("-d");
        a[i + 1].clone()
    };
    for b in [1024, 4096, 65536] {
        let tib = (1u64 << 40) / b;
        // A group of 1 TiB exactly, over a filesystem a block short of it.
        let c = xfs(b, tib - 1, tib);
        assert_eq!(xfs_group_past_fs(&c), Some((tib, tib - 1, b)), "{b}");
        assert_eq!(xfs_made(&c), Some(XfsMade { groups: 1, blocks: tib - 1, ag: tib - 1 }), "{b}");
        let size = (tib - 1) * b;
        assert_eq!(data(&mkfs_xfs("/dev/x", &c, None)), format!("size={size},agsize={size}"), "{b}");
        // A block more: past 1 TiB, damaged, not made.
        assert_eq!(xfs_group_past_fs(&xfs(b, tib - 1, tib + 1)), None, "{b}");
        assert_eq!(xfs_made(&xfs(b, tib - 1, tib + 1)), None, "{b}");
        // The two the review names: a filesystem of 1 TiB or more, and a
        // 2 TiB group over 32 MiB.
        assert_eq!(xfs_group_past_fs(&xfs(b, tib, tib + 256)), None, "{b}");
        assert_eq!(xfs_group_past_fs(&xfs(b, (32 << 20) / b, 2 * tib)), None, "{b}");
    }
    // The most a superblock's be32 gives, at 4 KiB: 16 TiB.
    assert_eq!(xfs_group_past_fs(&xfs(4096, 8192, u64::from(u32::MAX))), None);
    // Not one either where the block size is past every product.
    assert_eq!(xfs_group_past_fs(&xfs(u64::MAX, 1, 2)), None);
}

/// What mkfs.xfs makes of size= and agsize= (`xfs_made`; F3 of the review
/// of a2d4dc7c5): a last group under 16 MiB, as `xfs_growfs` leaves, is left
/// out, with its blocks (mkfs.xfs 6.13.0 and 6.18.0, at 1, 4 and 64 KiB).
/// So one whole group and such a stub is one group, which mkfs.xfs makes
/// only behind fstests' variables ("Filesystem must have at least 2
/// superblocks for redundancy!" without them, after the wipe, for 1034 MiB
/// in 1 GiB groups with a 64 MiB log): `mkfs_xfs` sets them only for its
/// size or log, as before, and `xfs_one_group_left` names the rest, which
/// the plan refuses.
#[test]
fn mkfs_xfs_leaves_out_a_last_group_under_16_mib_as_mkfs_xfs_does() {
    let with_log = |n: u64, ag: u64, log: u64| {
        crate::json::parse(&format!(
            r#"{{"block_size":4096,"blocks":{n},"ag_count":{},"ag_blocks":{ag},"log_blocks":{log},"stripe_unit":0,"stripe_width":0}}"#,
            n.div_ceil(ag)
        ))
        .unwrap()
    };
    let xfs = |n: u64, ag: u64| with_log(n, ag, 16384);
    let made = |groups, blocks, ag| Some(XfsMade { groups, blocks, ag });
    let gib = 262_144; // 1 GiB of 4 KiB blocks
    // 1034 MiB: one group of 1024 MiB, which mkfs.xfs refuses without the
    // variables, and nothing here sets them.
    let one = xfs(gib + 2560, gib);
    assert_eq!(xfs_made(&one), made(1, gib, gib));
    assert_eq!(mkfs_xfs("/dev/x", &one, None)[0], "mkfs.xfs");
    assert_eq!(xfs_one_group_left(&one, None), made(1, gib, gib));
    // Its log on a device of its own: the same.
    assert_eq!(xfs_one_group_left(&one, Some("/dev/y")), made(1, gib, gib));
    // A log under 64 MiB sets them, and mkfs.xfs makes the one group.
    let small = with_log(gib + 2560, gib, 2560);
    let cmd = mkfs_xfs("/dev/x", &small, None);
    assert_eq!(cmd[..5], ["env", "TEST_DIR=1", "TEST_DEV=1", "QA_CHECK_FS=xfs", "mkfs.xfs"], "{cmd:?}");
    assert_eq!(xfs_one_group_left(&small, None), None);
    // 2058 MiB: two of 1 GiB, 2048 MiB, made as before (no variables).
    let two = xfs(2 * gib + 2560, gib);
    assert_eq!(xfs_made(&two), made(2, 2 * gib, gib));
    assert_eq!(mkfs_xfs("/dev/x", &two, None)[0], "mkfs.xfs");
    assert_eq!(xfs_one_group_left(&two, None), None);
    // 16 MiB exactly is a group; a block less isn't.
    assert_eq!(xfs_made(&xfs(gib + 4096, gib)), made(2, gib + 4096, gib));
    assert_eq!(xfs_made(&xfs(gib + 4095, gib)), made(1, gib, gib));
    assert_eq!(mkfs_xfs("/dev/x", &xfs(gib + 4096, gib), None)[0], "mkfs.xfs");
    assert_eq!(xfs_one_group_left(&xfs(gib + 4096, gib), None), None);
    // One group bigger than its filesystem is made its size, behind them.
    assert_eq!(xfs_one_group_left(&with_log(gib, 2 * gib, 16384), None), None);
    // Whole groups, and the least growfs leaves (64 blocks).
    assert_eq!(xfs_made(&xfs(4 * gib, gib)), made(4, 4 * gib, gib));
    assert_eq!(xfs_made(&xfs(3 * gib + 64, gib)), made(3, 3 * gib, gib));
    // At 1 KiB, 16 MiB is 16384 blocks.
    let kib = |n: u64| crate::json::parse(&format!(r#"{{"block_size":1024,"blocks":{n},"ag_blocks":1048576}}"#)).unwrap();
    assert_eq!(xfs_made(&kib(1_064_959)), made(1, 1_048_576, 1_048_576));
    assert_eq!(xfs_made(&kib(1_064_960)), made(2, 1_064_960, 1_048_576));
    // One group past its filesystem: made the filesystem's size.
    let past = crate::json::parse(r#"{"block_size":4096,"blocks":4096,"ag_count":1,"ag_blocks":8192}"#).unwrap();
    assert_eq!(xfs_made(&past), made(1, 4096, 4096));
    // Nothing known of what mkfs.xfs makes: no sizes, or a group past more
    // than one.
    for c in [
        r#"{"block_size":4096,"ag_count":1}"#,
        r#"{"block_size":4096,"blocks":4096}"#,
        r#"{"block_size":0,"blocks":4096,"ag_blocks":4096}"#,
        r#"{"block_size":4096,"blocks":4096,"ag_count":2,"ag_blocks":8192}"#,
    ] {
        assert_eq!(xfs_made(&crate::json::parse(c).unwrap()), None, "{c}");
    }
}

/// 300 MiB is mkfs.xfs's least for the size it makes, without the last group
/// that it leaves out (F3 of 904f1d11's review): 305 MiB in groups of 99 MiB
/// is 297 MiB, made behind fstests' variables, and 313 MiB, 303 of them
/// made, without.  One group left of 296 MiB is made behind them too, no
/// longer refused; one of 300 MiB is as before.
#[test]
fn an_xfs_that_falls_under_300_mib_gets_fstests_variables() {
    let mib = 256; // of 4 KiB blocks
    for (blocks, ag, made, env, refused) in [
        (305 * mib, 99 * mib, 297 * mib, true, false),
        (313 * mib, 101 * mib, 303 * mib, false, false),
        (310 * mib, 100 * mib, 300 * mib, false, false),
        (299 * mib, 75 * mib, 299 * mib, true, false),
        (304 * mib, 296 * mib, 296 * mib, true, false),
        (308 * mib, 300 * mib, 300 * mib, false, true),
    ] {
        let c = crate::json::parse(&format!(
            r#"{{"block_size":4096,"blocks":{blocks},"ag_count":{},"ag_blocks":{ag},"log_blocks":16384,"stripe_unit":0,"stripe_width":0}}"#,
            u64::div_ceil(blocks, ag)
        ))
        .unwrap();
        assert_eq!(xfs_made(&c).map(|m| m.blocks), Some(made), "{blocks}/{ag}");
        for logdev in [None, Some("/dev/y")] {
            let cmd = mkfs_xfs("/dev/x", &c, logdev);
            assert_eq!(cmd[..4] == XFS_TEST_ENV, env, "{blocks}/{ag}: {cmd:?}");
            // The dump's size: mkfs.xfs leaves the group out itself.
            assert!(cmd.join(" ").contains(&format!(" -d size={},agsize={}", blocks * 4096, ag * 4096)), "{cmd:?}");
            assert_eq!(xfs_one_group_left(&c, logdev).is_some(), refused, "{blocks}/{ag}");
        }
    }
}

/// The room mkfs.xfs leaves an internal log (`xfs_log_room`; F2 of the
/// review of a2d4dc7c5), against the figures mkfs.xfs 6.13.0 and 6.18.0
/// gave (dry runs, and real runs for the short last group): the most each
/// took, one more refused.
#[test]
fn xfs_log_room_is_mkfs_xfs_own() {
    let room = |b: u64, sect: u64, inode: u64, feats: &str, n: u64, ag: u64, su: u64| {
        let c = crate::json::parse(&format!(
            r#"{{"block_size":{b},"sector_size":{sect},"inode_size":{inode},"blocks":{n},"ag_blocks":{ag},"stripe_unit":{su},"stripe_width":{},"features":[{feats}]}}"#,
            2 * su
        ))
        .unwrap();
        xfs_log_room(&c).expect("a room")
    };
    let v5 = r#""crc","finobt","reflink","sparse""#;
    let rmap = r#""crc","finobt","rmapbt","reflink","sparse""#;
    // One group of 16 MiB at 4 KiB, its log in group 0: "internal log size
    // 4060 too large, must be less than 4053".
    let r = room(4096, 512, 512, v5, 4096, 4096, 0);
    assert_eq!((r.group, r.group_blocks, r.room), (0, 4096, 4053));
    assert_eq!(room(4096, 512, 512, rmap, 4096, 4096, 0).room, 4052);
    // A 1 MiB stripe unit: twice it for the root inode chunk ("must be less
    // than 3573"); 256 KiB, 128 blocks of a 64 MiB group.
    assert_eq!(room(4096, 512, 512, v5, 4096, 4096, 256).room, 3573);
    assert_eq!(room(4096, 512, 512, v5, 16384, 16384, 64).room, 16245);
    // 4 KiB sectors: 3 blocks more of headers ("max log size 4082" before
    // the root chunk's 32).
    assert_eq!(room(4096, 4096, 512, v5, 4096, 4096, 0).room, 4050);
    // Bigger inodes, a bigger root chunk: 1024 and 2048 bytes in 32 MiB.
    assert_eq!(room(4096, 512, 1024, v5, 8192, 8192, 0).room, 8117);
    assert_eq!(room(4096, 512, 2048, v5, 8192, 8192, 0).room, 8053);
    // In group 1 of 3 (64 MiB groups) or 2 of 4: no root chunk.
    let r = room(4096, 512, 512, v5, 3 * 16384, 16384, 0);
    assert_eq!((r.group, r.group_blocks, r.room, r.fits), (1, 16384, 16373, 16378));
    assert_eq!(room(4096, 512, 512, rmap, 4 * 16384, 16384, 0).room, 16372);
    // v4 (no crc): 256-byte inodes by default, and no btree roots more.
    let v4 = |b: u64, n: u64, ag: u64| {
        xfs_log_room(&crate::json::parse(&format!(r#"{{"block_size":{b},"blocks":{n},"ag_blocks":{ag}}}"#)).unwrap()).expect("a room").room
    };
    assert_eq!(v4(4096, 4096, 4096), 4071);
    assert_eq!(v4(4096, 2 * 16384, 16384), 16375);
    assert_eq!(v4(1024, 16384, 16384), 16310);
    // 64 KiB blocks: 64 inodes of 1024 bytes are a block.
    assert_eq!(room(65536, 512, 1024, r#""crc""#, 4096, 4096, 0).room, 4083);
    assert_eq!(room(65536, 512, 1024, r#""crc""#, 3 * 4096, 4096, 0).room, 4087);
    // The short last group of two holds the log: past its headers, 6
    // blocks here (7 with rmapbt), mkfs.xfs fails writing it ("Metadata
    // corruption detected ... xfs_agf").
    let r = room(4096, 512, 512, v5, 16384 + 5120, 16384, 0);
    assert_eq!((r.group, r.group_blocks, r.room, r.fits), (1, 5120, 16373, 5114));
    assert_eq!(room(4096, 512, 512, rmap, 8192 + 4096, 8192, 0).fits, 4089);
    // A group mkfs.xfs rounds to the stripe unit isn't the one it makes.
    let c = crate::json::parse(r#"{"block_size":4096,"blocks":36000,"ag_blocks":12000,"stripe_unit":64,"stripe_width":128}"#).unwrap();
    assert_eq!(xfs_log_room(&c), None);
}

/// tests/fixtures/chimera-xfs-ag-past-fs.json's root XFS, vda3 (13 GiB,
/// 3407616 blocks), as one or two whole groups and a 10 MiB group after
/// them, as `xfs_growfs` leaves it (F3 of the review of a2d4dc7c5): the plan
/// says mkfs.xfs leaves that group out.  The one whole group left mkfs.xfs
/// makes only behind fstests' variables: where its log under 64 MiB sets
/// them, the plan says so; where nothing does, mkfs.xfs would refuse it
/// after the wipe, and the plan refuses it (`xfs_short_last_group`).
#[test]
fn an_xfs_last_group_under_16_mib_is_said_to_be_left_out_or_refused() {
    let past = include_str!("../../../tests/fixtures/chimera-xfs-ag-past-fs.json");
    let with = |count: u64, ag: u64, log: u64| {
        past.replacen(r#""ag_count": 1"#, &format!(r#""ag_count": {count}"#), 1)
            .replacen(r#""ag_blocks": 3670016"#, &format!(r#""ag_blocks": {ag}"#), 1)
            .replacen(r#""log_blocks": 16384"#, &format!(r#""log_blocks": {log}"#), 1)
    };
    let stub = "vda3: its XFS ends in an allocation group of 10 MiB (2560 blocks), under the 16 MiB mkfs.xfs makes a group of (xfs_growfs leaves one, growing or shrinking a filesystem in place); mkfs.xfs leaves it out";
    for (count, ag, log, env, note) in [
        (2, 3_405_056, 2560, true, "so the restored XFS is 13 GiB (3405056 blocks) in one group, not the source's 13 GiB (3407616 blocks) in 2 groups"),
        (3, 1_702_528, 16384, false, "so the restored XFS is 13 GiB (3405056 blocks) in 2 groups, not the source's 13 GiB (3407616 blocks) in 3 groups"),
    ] {
        let json = with(count, ag, log);
        assert!(crate::load::sizes::problems(&crate::json::parse(&json).unwrap()).is_empty(), "{count}");
        let b = built_from(&json, &[]);
        assert!(b.problems.is_empty(), "{count}: {:?}", b.problems);
        let note = format!("{stub}, {note}");
        assert_eq!(b.notes.iter().filter(|n| **n == note).count(), 1, "{count}: {:?}", b.notes);
        let format = text(b.stage(Stage::Format));
        let mkfs: Vec<&str> = format.lines().filter(|l| l.contains("mkfs.xfs")).collect();
        assert_eq!(mkfs.len(), 1, "{format}");
        assert_eq!(mkfs[0].starts_with("env TEST_DIR=1 TEST_DEV=1 QA_CHECK_FS=xfs mkfs.xfs "), env, "{}", mkfs[0]);
        // The dump's size: mkfs.xfs leaves the group out itself.
        assert!(mkfs[0].contains(&format!(" -d size=13957595136,agsize={} ", ag * 4096)), "{}", mkfs[0]);
    }
    // One whole group left, and its 64 MiB log sets no variables.
    let b = built_from(&with(2, 3_405_056, 16384), &[]);
    let coded = b.coded_problems();
    let refused: Vec<_> = coded.iter().collect();
    assert_eq!(refused.len(), 1, "{:?}", b.problems);
    assert_eq!((refused[0].code, refused[0].str_field("what")), (ProblemCode::Unsupported, Some("xfs_short_last_group")));
    assert_eq!(
        refused[0].text,
        format!("{stub}, and refuses the one group of 13 GiB (3405056 blocks) left (\"Filesystem must have at least 2 superblocks for redundancy!\") once the disk is wiped: bko-holt load can't make this XFS, so it can't restore this filesystem")
    );
    assert!(!b.notes.iter().any(|n| n.contains("mkfs.xfs leaves it out")), "{:?}", b.notes);
    // A last group of 16 MiB is made: no note.
    let b = built_from(&with(3, (3_407_616 - 4096) / 2, 16384), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(!b.notes.iter().any(|n| n.contains("mkfs.xfs leaves it out")), "{:?}", b.notes);
}

/// PCLinuxOS's ESP (mkfs.vfat of dosfstools 3.0.28) has a FAT of 571
/// sectors, 8 to a cluster, which mkfs.fat 4.2 makes 576 without `-a`;
/// every other ESP's FAT is whole clusters, and gets no `-a`.
#[test]
fn mkfs_fat_keeps_an_unaligned_fat() {
    let esp = |fat: u32, spc: u32| {
        let c = format!(
            r#"{{"fat_bits":32,"uuid":"A99C-C32B","bytes_per_sector":512,"sectors_per_cluster":{spc},"fats":2,"fat_sectors":{fat},"reserved_sectors":32,"hidden_sectors":4096,"media":"0xf8"}}"#
        );
        mkfs_fat("/dev/sdq1", &crate::json::parse(&c).unwrap()).join(" ")
    };
    assert_eq!(
        esp(571, 8),
        "mkfs.fat -a -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 4096 -M 0xf8 /dev/sdq1"
    );
    for (fat, spc) in [(576, 8), (561, 1), (8066, 1)] {
        assert!(!esp(fat, spc).contains(" -a "), "{fat} {spc}");
    }
}

/// Tiny Hat's ESP (TH6): mkfs.fat in a 16 MiB image file, 32768 sectors,
/// which mkfs.fat 4.2 on a disk of 63-sector tracks (a QEMU disk) made
/// 32760 (520 tracks) without `-g`.  A FAT whose count isn't whole 63-sector
/// tracks is told a geometry dividing it, mkfs.fat's own for an image file
/// where that one does (2/32 here, as the source's boot sector has it);
/// one of whole 63-sector tracks, or with no count, gets no `-g`, as before.
#[test]
fn mkfs_fat_keeps_a_sector_count_of_part_tracks() {
    let fat = |total: Option<u64>, bps: u64| {
        let t = total.map_or(String::new(), |t| format!(r#","total_sectors":{t}"#));
        let c = format!(
            r#"{{"fat_bits":16,"uuid":"1234-ABCD","bytes_per_sector":{bps},"sectors_per_cluster":4,"fats":2,"fat_sectors":32,"reserved_sectors":4,"root_entries":512,"hidden_sectors":0,"media":"0xf8"{t}}}"#
        );
        mkfs_fat("/dev/vdb1", &crate::json::parse(&c).unwrap()).join(" ")
    };
    assert_eq!(
        fat(Some(32_768), 512),
        "mkfs.fat -F 16 -i 1234ABCD -S 512 -s 4 -f 2 -R 4 -r 512 -h 0 -g 2/32 -M 0xf8 /dev/vdb1"
    );
    // Whole 63-sector tracks (QEMU's disks' ESPs), or no count: no -g.
    for t in [Some(32_760), Some(1_048_572), None] {
        assert!(!fat(t, 512).contains(" -g "), "{t:?}");
    }
    let g = |t: u64, bps: u64| {
        let f = fat(Some(t), bps);
        let w: Vec<&str> = f.split(' ').collect();
        let i = w.iter().position(|&x| x == "-g").unwrap_or_else(|| panic!("{f}"));
        w[i + 1].to_string()
    };
    // mkfs.fat's own geometry for an image file of that size, where its
    // sectors per track divide the count (seen with mkfs.fat 4.2).
    assert_eq!(g(4_096, 512), "2/16"); // 2 MiB
    assert_eq!(g(71_680, 512), "8/32"); // 35 MiB
    assert_eq!(g(524_288, 512), "16/32"); // 256 MiB
    // Else Linux's 64/32, where 32 divides it (the Thinkpad's NVMe ESPs).
    assert_eq!(g(1_048_576, 512), "64/32"); // 512 MiB: 32/63 by the table
    assert_eq!(g(2_201_600, 512), "64/32"); // bs1-ubuntu2610-zfsenc's
    assert_eq!(g(16_777_216, 512), "64/32"); // 8 GiB: 255/63 by the table
    // Else the largest sectors per track up to 63 that divide it.
    assert_eq!(g(1_000_005, 512), "16/15"); // 3 x 5 x 163 x 409
    assert_eq!(g(32_755, 512), "2/5"); // 5 x 6551
    assert_eq!(g(2_053, 512), "2/1"); // a prime
    // The table counts bytes: 4096-byte sectors make a bigger disk.
    assert_eq!(g(4_096, 4_096), "2/32"); // 16 MiB
    for t in [4_096_u64, 32_768, 71_680, 524_288, 1_048_576, 1_228_672, 1_000_005, 32_755, 2_053] {
        let s: u64 = g(t, 512).split_once('/').unwrap().1.parse().unwrap();
        assert!(s <= 63 && t % s == 0, "{t}: {s}");
    }
}
/// F5 (the user's decision of 2026-12-16): a FAT of whole 63-sector tracks
/// (made on a QEMU disk) restored onto an NVMe target, which reports 64/32,
/// is told 63 sectors to a track, so mkfs.fat rounds its partition down to
/// the source's count instead of filling it; on other targets it is told
/// nothing, as before.  Its heads are mkfs.fat's own for that size where
/// those have 63-sector tracks, else 255.  A count of part 63-sector tracks
/// gets the same -g on NVMe as anywhere.
#[test]
fn mkfs_fat_keeps_whole_63_sector_tracks_on_nvme() {
    let fat = |total: Option<u64>, dev: &str| {
        let t = total.map_or(String::new(), |t| format!(r#","total_sectors":{t}"#));
        let c = format!(
            r#"{{"fat_bits":32,"uuid":"1234-ABCD","bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"fat_sectors":1024,"reserved_sectors":32,"hidden_sectors":2048,"media":"0xf8"{t}}}"#
        );
        mkfs_fat(dev, &crate::json::parse(&c).unwrap()).join(" ")
    };
    let g = |t: u64, dev: &str| {
        let f = fat(Some(t), dev);
        let w: Vec<&str> = f.split(' ').collect();
        w.iter().position(|&x| x == "-g").map(|i| w[i + 1].to_string())
    };
    assert_eq!(
        fat(Some(1_048_572), "/dev/nvme0n1p1"),
        "mkfs.fat -F 32 -i 1234ABCD -S 512 -s 8 -f 2 -R 32 -h 2048 -g 32/63 -M 0xf8 /dev/nvme0n1p1"
    );
    // 63-sector tracks on NVMe: mkfs.fat's heads for the size where its
    // table has 63 sectors to a track (256 MiB to 4032 MiB), else 255.
    assert_eq!(g(1_048_572, "/dev/nvme1n1p3").as_deref(), Some("32/63")); // 512 MiB
    assert_eq!(g(614_376, "/dev/nvme0n1p1").as_deref(), Some("16/63")); // 300 MiB
    assert_eq!(g(32_760, "/dev/nvme0n1p1").as_deref(), Some("255/63")); // 16 MiB
    assert_eq!(g(16_777_152, "/dev/nvme0n1p1").as_deref(), Some("255/63")); // 8 GiB
    assert_eq!(g(1_050_624 / 2016 * 2016, "/dev/nvme0n1p1").as_deref(), Some("32/63")); // whole 32- and 63-sector tracks
    // Elsewhere, as before: no -g, the target's own geometry.
    for dev in ["/dev/sdq1", "/dev/vdb1", "/dev/md127", "/dev/mapper/nvme0n1p1", "/dev/nvme-fabrics"] {
        assert_eq!(g(1_048_572, dev), None, "{dev}");
    }
    // No count: nothing on any target.
    assert!(!fat(None, "/dev/nvme0n1p1").contains(" -g "));
    // Part 63-sector tracks: the same -g on NVMe as on any other target.
    for t in [32_768_u64, 1_048_576, 1_000_005] {
        assert_eq!(g(t, "/dev/nvme0n1p1"), g(t, "/dev/sdq1"), "{t}");
        assert!(g(t, "/dev/nvme0n1p1").is_some(), "{t}");
    }
    // What mkfs.fat makes of the partition: whole tracks of the -g's sectors
    // (or 32, the NVMe's, with none), the source's count when it is told 63.
    for (t, part) in [(1_048_572_u64, 1_048_576_u64), (614_376, 614_400), (32_760, 32_768)] {
        let spt: u64 = g(t, "/dev/nvme0n1p1").unwrap().split_once('/').unwrap().1.parse().unwrap();
        assert_eq!(part / spt * spt, t, "{t}");
        assert_ne!(part / 32 * 32, t, "{t}: without -g it fills the partition");
    }
}

/// The review of F5 (2026-12-16): a dump that has the source FAT's own
/// geometry (its boot sector's heads and sectors per track) gives mkfs.fat
/// that, on every target (NVMe, eMMC, virtio, SCSI alike), so the FAT has
/// the source's sector count and boot sector whatever the target reports.
/// A count that isn't whole tracks of it (made by another tool) keeps the
/// count: the source's heads, the sectors per track the older rule picks.
/// An older dump, without them: as before.
#[test]
fn mkfs_fat_takes_the_sources_geometry() {
    let fat = |total: u64, geo: Option<(u64, u64)>, dev: &str| {
        let g = geo.map_or(String::new(), |(h, s)| format!(r#","heads":{h},"sectors_per_track":{s}"#));
        let c = format!(
            r#"{{"fat_bits":32,"uuid":"1234-ABCD","bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"fat_sectors":1024,"reserved_sectors":32,"hidden_sectors":2048,"media":"0xf8","total_sectors":{total}{g}}}"#
        );
        mkfs_fat(dev, &crate::json::parse(&c).unwrap()).join(" ")
    };
    let g = |total: u64, geo: Option<(u64, u64)>, dev: &str| {
        let f = fat(total, geo, dev);
        let w: Vec<&str> = f.split(' ').collect();
        w.iter().position(|&x| x == "-g").map(|i| w[i + 1].to_string())
    };
    let targets = ["/dev/nvme0n1p1", "/dev/mmcblk0p1", "/dev/vda1", "/dev/sdq1", "/dev/md127"];
    assert_eq!(
        fat(1_562_589, Some((255, 63)), "/dev/mmcblk0p1"),
        "mkfs.fat -F 32 -i 1234ABCD -S 512 -s 8 -f 2 -R 32 -h 2048 -g 255/63 -M 0xf8 /dev/mmcblk0p1"
    );
    for dev in targets {
        // ubuntu26-luks's ESP (a QEMU disk's, 255/63), on any target.
        assert_eq!(g(1_562_589, Some((255, 63)), dev).as_deref(), Some("255/63"), "{dev}");
        // 63-sector tracks with another tool's heads.
        assert_eq!(g(614_376, Some((16, 63)), dev).as_deref(), Some("16/63"), "{dev}");
        // Made on an NVMe disk (64/32): whole 32-sector tracks, the
        // partition's whole MiB, and so on another target too.
        assert_eq!(g(1_562_624, Some((64, 32)), dev).as_deref(), Some("64/32"), "{dev}");
        // An eMMC's or an SD card's (4/16).
        assert_eq!(g(524_288, Some((4, 16)), dev).as_deref(), Some("4/16"), "{dev}");
        // Not whole tracks of its own geometry (no mkfs.fat's): its count
        // kept, its heads with the sectors per track the old rule picks.
        assert_eq!(g(1_000_005, Some((255, 63)), dev).as_deref(), Some("255/15"), "{dev}");
        assert_eq!(g(1_048_572, Some((128, 32)), dev).as_deref(), Some("128/63"), "{dev}");
        // A zero geometry is none: as an older dump.
        assert_eq!(g(1_048_572, Some((0, 0)), dev), g(1_048_572, None, dev), "{dev}");
        assert_eq!(g(32_768, Some((0, 63)), dev), g(32_768, None, dev), "{dev}");
    }
    // What mkfs.fat makes of the partition (whole tracks of the -g's
    // sectors): the source's count wherever the source's count is whole
    // tracks of its own geometry.
    for (t, geo, part) in [
        (1_562_589_u64, (255, 63), 1_562_624_u64),
        (1_562_624, (64, 32), 1_562_624),
        (614_376, (16, 63), 614_400),
    ] {
        for dev in targets {
            let spt: u64 = g(t, Some(geo), dev).unwrap().split_once('/').unwrap().1.parse().unwrap();
            assert_eq!(part / spt * spt, t, "{t} {dev}");
        }
    }
    // An older dump (no heads, no sectors per track): as before, no -g for
    // whole 63-sector tracks but on NVMe.
    assert_eq!(g(1_562_589, None, "/dev/nvme0n1p1").as_deref(), Some("32/63"));
    for dev in ["/dev/mmcblk0p1", "/dev/vda1", "/dev/sdq1"] {
        assert_eq!(g(1_562_589, None, dev), None, "{dev}");
        assert_eq!(g(32_768, None, dev).as_deref(), Some("2/32"), "{dev}");
    }
}

/// HoltTest2 holt:pclinuxos (2026-12-17): PCLinuxOS's ESP (dosfstools
/// 3.0.28's, unaligned: 571 FAT sectors, 8 to a cluster) has 16/63 and
/// 585728 sectors, no whole 63-sector tracks.  It takes `-a`, and with it
/// mkfs.fat 4.2 rounds nothing to whole tracks, so it is told the source's
/// 16/63 (not 16/32): the source's count and boot sector alike.
#[test]
fn mkfs_fat_unaligned_takes_the_sources_geometry() {
    let c = r#"{"fat_bits":32,"uuid":"A99C-C32B","bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"fat_sectors":571,"reserved_sectors":32,"hidden_sectors":4096,"media":"0xf8","total_sectors":585728,"heads":16,"sectors_per_track":63}"#;
    for dev in ["/dev/vdb1", "/dev/nvme0n1p1", "/dev/mmcblk0p1", "/dev/sdq1"] {
        assert_eq!(
            mkfs_fat(dev, &crate::json::parse(c).unwrap()).join(" "),
            format!("mkfs.fat -a -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 4096 -g 16/63 -M 0xf8 {dev}")
        );
    }
    // Aligned (its FAT whole clusters), the same count isn't whole tracks
    // of 63 and mkfs.fat would round it down: as before, 16/32.
    let aligned = c.replace(r#""fat_sectors":571"#, r#""fat_sectors":576"#);
    assert_eq!(
        mkfs_fat("/dev/vdb1", &crate::json::parse(&aligned).unwrap()).join(" "),
        "mkfs.fat -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 4096 -g 16/32 -M 0xf8 /dev/vdb1"
    );
}

/// The review of the whole-disk FAT (V1, 2026-12-23): a FAT on a whole disk
/// is told its size in KiB, and mkfs.fat 4.2 adds the disk's own odd
/// 512-byte sector to it (and, without `-a`, rounds down to whole tracks),
/// so the size it is told comes out as the source's `total_sectors` on
/// that disk, never past it.  Rounded up (as before), a FAT of 1000003
/// sectors made with `-a` came out 1000005 on a disk of 1000003.  Where no
/// size can give the count, the plan says so.  The sizes and what
/// dosfstools 4.2 makes of them were checked on image files on Bigfoot.
#[test]
fn mkfs_fat_on_a_whole_disk_has_the_sources_count() {
    let kib = |total: u64, fat: u64, geo: &str, disk: Option<u64>| {
        let c = format!(
            r#"{{"fat_bits":32,"bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"fat_sectors":{fat},"reserved_sectors":32,"hidden_sectors":0,"total_sectors":{total}{geo},"mbr":{{"disk_signature":"5a3cf017","entries":[]}}}}"#
        );
        let c = crate::json::parse(&c).unwrap();
        mkfs_fat_on("/dev/sdr", &c, disk.map(|d| d * 512)).map(|a| {
            assert_eq!(a[..2], ["mkfs.fat", "-I"], "{a:?}");
            let at = a.iter().position(|x| x == "/dev/sdr").unwrap();
            assert_eq!(a.len(), at + 2, "{a:?}");
            a[at + 1].parse::<u64>().unwrap()
        })
    };
    let geo = r#","heads":16,"sectors_per_track":63"#;
    // Unaligned (-a, its FAT no whole clusters): nothing rounded.  1000003
    // sectors: 500001 KiB and the disk's odd sector, on a disk with one.
    for disk in [None, Some(1_000_003), Some(2_000_001)] {
        assert_eq!(kib(1_000_003, 1023, geo, disk), Ok(500_001), "{disk:?}");
    }
    assert_eq!(kib(1_000_004, 1023, geo, Some(2_000_000)), Ok(500_002));
    // On a disk with no odd sector it is 1000002 or 1000004, never 1000003.
    let e = kib(1_000_003, 1023, geo, Some(2_000_000)).unwrap_err();
    assert!(e.contains("1000002 or 1000004 sectors, not 1000003"), "{e}");
    assert!(kib(1_000_004, 1023, geo, Some(2_000_001)).is_err());
    // Aligned, of whole 63-sector tracks: one sector more where the disk
    // has no odd one, which mkfs.fat rounds off again.
    assert_eq!(kib(999_999, 1024, geo, Some(999_999)), Ok(499_999));
    assert_eq!(kib(999_999, 1024, geo, Some(2_000_000)), Ok(500_000));
    assert_eq!(kib(999_999, 1024, geo, Some(2_000_001)), Ok(499_999));
    // A prime count, no geometry in the dump: 1 sector to a track, which
    // rounds nothing off.
    assert_eq!(kib(1_000_003, 1024, "", Some(1_000_003)), Ok(500_001));
    assert!(kib(1_000_003, 1024, "", Some(2_000_000)).is_err());
    // A disk smaller than the FAT.
    assert!(kib(1_000_003, 1023, geo, Some(999_999)).is_err());
    // A FAT in a partition is told no size.
    let part = r#"{"fat_bits":32,"bytes_per_sector":512,"sectors_per_cluster":8,"fat_sectors":1023,"total_sectors":1000003}"#;
    let a = mkfs_fat_on("/dev/sdr1", &crate::json::parse(part).unwrap(), Some(1 << 40)).unwrap();
    assert_eq!(a.last().map(String::as_str), Some("/dev/sdr1"));
}

/// OG4 C-LOAD (H7-09's -M, Linux): a FAT's media byte other than 0xf8 goes
/// to mkfs.fat as the source's, in the spellings dump writes (0x-hex text,
/// as the corpus's three 0xf0 BSD ESPs have it) and as a plain number.
#[test]
fn mkfs_fat_keeps_a_non_default_media_byte() {
    let m = |media: &str| {
        let c = format!(
            r#"{{"fat_bits":32,"uuid":"A99C-C32B","bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"reserved_sectors":32,"hidden_sectors":2048{media}}}"#
        );
        mkfs_fat("/dev/sdq1", &crate::json::parse(&c).unwrap()).join(" ")
    };
    let base = "mkfs.fat -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 2048";
    for (media, flag) in [
        (r#","media":"0xf0""#, " -M 0xf0"),
        (r#","media":"0xf9""#, " -M 0xf9"),
        (r#","media":"0xff""#, " -M 0xff"),
        (r#","media":"0xf8""#, " -M 0xf8"),
        // A number is the byte as well.
        (r#","media":240"#, " -M 0xf0"),
        (r#","media":"240""#, " -M 0xf0"),
    ] {
        assert_eq!(m(media), format!("{base}{flag} /dev/sdq1"), "{media}");
    }
    // Malformed values keep today's behaviour (documented, not changed):
    // whatever `get_u64_lenient` reads is passed on as two hex digits or
    // more, a media byte mkfs.fat itself refuses outside 0xf0 and
    // 0xf8..=0xff ("0x1" is -M 0x01, 1000 is -M 0x3e8), and what it
    // doesn't read (bare hex "f0", "0xzz", "", a negative, a fraction,
    // none) gives no -M, so mkfs.fat's own 0xf8.
    for (media, flag) in [
        (r#","media":"0x1""#, " -M 0x01"),
        (r#","media":1"#, " -M 0x01"),
        (r#","media":1000"#, " -M 0x3e8"),
        (r#","media":"f0""#, ""),
        (r#","media":"0xzz""#, ""),
        (r#","media":"""#, ""),
        (r#","media":-16"#, ""),
        (r#","media":240.5"#, ""),
        (r#","media":null"#, ""),
        ("", ""),
    ] {
        assert_eq!(m(media), format!("{base}{flag} /dev/sdq1"), "{media}");
    }
}

/// Audit 2026-12-14 fit-3: a filesystem smaller than its partition (`btrfs
/// filesystem resize -8G /`, or one mkfs was given a size) isn't made filling
/// it: its mkfs, or a step after it, is given the dump's size.
#[test]
#[ignore = "fit-3: a filesystem smaller than its partition is made filling it"]
fn a_filesystem_smaller_than_its_partition_is_made_at_its_size() {
    let mut wrong = vec![];
    // (the corpus dump, the filesystem, its mkfs, the dump's figures as they
    // are and made smaller, the smaller size in bytes)
    let cases: [(&str, &str, &str, &[(&str, &str)], u64); 3] = [
        (
            "microos",
            "btrfs",
            "mkfs.btrfs",
            &[("25745666048", "17155731456")],
            17_155_731_456,
        ),
        (
            "aerynos",
            "FAT",
            "mkfs.fat",
            &[
                (r#""total_sectors": 2097144"#, r#""total_sectors": 1048572"#),
                (r#""size_bytes": 1073737728"#, r#""size_bytes": 536868864"#),
            ],
            536_868_864,
        ),
        (
            "aerynos",
            "f2fs",
            "mkfs.f2fs",
            &[
                (r#""blocks": 3407360"#, r#""blocks": 2097152"#),
                (r#""size_bytes": 13956546560"#, r#""size_bytes": 8589934592"#),
            ],
            8_589_934_592,
        ),
    ];
    for (corpus, what, mkfs, smaller, bytes) in cases {
        let mut j = std::fs::read_to_string(format!(
            "{}/tests/corpus/{corpus}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        for (from, to) in smaller {
            assert!(j.contains(from), "{corpus}: {from}");
            j = j.replace(from, to);
        }
        let b = built_from(&j, &[]);
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        let after: Vec<&Cmd> = [Stage::Format, Stage::Mount, Stage::Restore, Stage::Boot]
            .iter()
            .flat_map(|&s| b.stage(s))
            .collect();
        let made = after
            .iter()
            .find(|c| c.argv.first().is_some_and(|a| a == mkfs))
            .unwrap_or_else(|| panic!("{what}: no {mkfs}"));
        // The size as bytes, KiB (mkfs.fat's blocks), 512-byte or 4 KiB
        // sectors (mkfs.f2fs's), bare, with K, or as --byte-count=N.
        let sizes: Vec<String> = [bytes, bytes / 1024, bytes / 512, bytes / 4096]
            .iter()
            .map(u64::to_string)
            .chain([format!("{}K", bytes / 1024)])
            .collect();
        let given = after.iter().flat_map(|c| &c.argv).any(|a| {
            let a = a.strip_prefix("--byte-count=").unwrap_or(a);
            sizes.iter().any(|s| s == a)
        });
        if !given {
            wrong.push(format!(
                "{what} of {bytes} bytes, smaller than its partition: nothing gives it that size: {}",
                made.shell().trim_end()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// OG4 C-LOAD: an ESP the dump keeps as its bytes (`esp_image`: alpinebsd's,
/// media 0xf0) is written whole with the partition table, its BPB's media
/// byte with it, so no mkfs.fat or newfs_msdos runs on it and nothing
/// else in the plan names the byte.
#[test]
fn an_imaged_esp_keeps_its_media_byte_and_is_never_formatted() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/alpinebsd/src.json"
    ))
    .unwrap();
    assert!(
        j.contains(r#""media": "0xf0""#) && j.contains(r#""esp_image""#),
        "the corpus changed"
    );
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let b = build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("ld0".into(), "sdq".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Boot,
    ]
    .iter()
    .map(|st| text(b.stage(*st)))
    .collect();
    for mkfs in [
        "mkfs.fat",
        "mkfs.vfat",
        "newfs_msdos",
        "mkdosfs",
        " -M 0x",
        " -m 0x",
    ] {
        assert!(!all.contains(mkfs), "{mkfs}: {all}");
    }
    assert!(
        text(b.stage(Stage::Partition)).contains(" write-table "),
        "{all}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n == "dk0: the ESP, written as the source's with the partition table"),
        "{:?}",
        b.notes
    );
}

/// OG4 C-LOAD (4Kn): debian13-stack's two disks (ESP, md raid1 /boot, md
/// raid1 under LUKS2 under LVM: ext4, xfs, swap) as a 4Kn machine has
/// them: 4096-byte logical sectors on the disks, the arrays and the
/// mappings, every LBA a disk's in 4096-byte units (the corpus's divided by
/// 8), the ESP's FAT of 4096-byte sectors, LUKS2's segment and XFS's
/// sectors 4096.  What load makes matches: sfdisk's sector-size and
/// 4096-unit starts, the zeroing in 4096-byte blocks, mkfs.fat -S 4096 with
/// its start in those sectors, LUKS2 --sector-size=4096 (its --offset in
/// cryptsetup's 512-byte units, as always), mdadm's data offset in bytes,
/// LVM's pe_start in LVM's 512-byte units, mkfs.xfs -s size=4096, and
/// mke2fs's, mkswap's own sizes, none of them in 512-byte counts.
#[test]
fn a_4kn_layout_makes_what_the_source_had() {
    fn set<S: AsRef<str>>(v: &mut Value, path: &[S], to: Value) {
        let Some((k, rest)) = path.split_first() else {
            *v = to;
            return;
        };
        let k = k.as_ref();
        match v {
            Value::Arr(a) => set(&mut a[k.parse::<usize>().unwrap()], rest, to),
            Value::Obj(o) => match o.iter_mut().find(|(n, _)| n == k) {
                Some((_, x)) => set(x, rest, to),
                None => {
                    o.push((k.to_string(), Value::Null));
                    set(&mut o.last_mut().unwrap().1, rest, to);
                }
            },
            _ => panic!("no {k}"),
        }
    }
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-stack/src.json"
    ))
    .unwrap();
    let mut v = crate::json::parse(&j).unwrap();
    let total = 12 * (1u64 << 30) / 4096;
    for d in 0..2 {
        let ds = d.to_string();
        let disk = |k: &[&str]| -> Vec<String> {
            ["storage", "disks", ds.as_str()]
                .iter()
                .chain(k)
                .map(ToString::to_string)
                .collect()
        };
        set(&mut v, &disk(&["logical_sector_size"]), 4096u64.into());
        set(&mut v, &disk(&["physical_sector_size"]), 4096u64.into());
        for (k, x) in [
            ("sector_size", 4096),
            ("first_usable_lba", 256),
            ("last_usable_lba", total - 6),
            ("backup_lba", total - 1),
        ] {
            set(&mut v, &disk(&["partition_table", k]), x.into());
        }
        set(
            &mut v,
            &disk(&[
                "partition_table",
                "protective_mbr",
                "entries",
                "0",
                "sectors",
            ]),
            (total - 1).into(),
        );
        for p in 0..3 {
            let ps = p.to_string();
            let at = |k: &str| disk(&["partitions", ps.as_str(), k]);
            let n = |k: &str| {
                let p = at(k);
                let p: Vec<&str> = p.iter().map(String::as_str).collect();
                v.at(&p).and_then(Value::as_u64).unwrap()
            };
            let (start, sectors) = (n("start_lba") / 8, n("sectors") / 8);
            set(&mut v, &at("start_lba"), start.into());
            set(&mut v, &at("sectors"), sectors.into());
            set(&mut v, &at("end_lba"), (start + sectors - 1).into());
        }
        // The ESP's FAT32 as mkfs.fat makes it on 4096-byte sectors: one a
        // cluster, its sector counts an eighth, its start in them, its size
        // whole 63-sector tracks of them (the corpus's debian13-4kn: 2080
        // tracks of its 131072-sector partition).
        let esp = |k: &str| disk(&["partitions", "0", "content", k]);
        for (k, x) in [
            ("bytes_per_sector", 4096u64),
            ("sectors_per_cluster", 1),
            ("fat_sectors", 128),
            ("total_sectors", 131_040),
            ("hidden_sectors", 256),
        ] {
            set(&mut v, &esp(k), x.into());
        }
    }
    for m in 0..2 {
        set(
            &mut v,
            &[
                "storage",
                "md_arrays",
                m.to_string().as_str(),
                "logical_sector_size",
            ],
            4096u64.into(),
        );
        set(
            &mut v,
            &[
                "storage",
                "md_arrays",
                m.to_string().as_str(),
                "physical_sector_size",
            ],
            4096u64.into(),
        );
    }
    set(
        &mut v,
        &[
            "storage",
            "md_arrays",
            "1",
            "content",
            "segments",
            "0",
            "sector_size",
        ],
        4096u64.into(),
    );
    for d in 0..4 {
        set(
            &mut v,
            &[
                "storage",
                "dm_devices",
                d.to_string().as_str(),
                "logical_sector_size",
            ],
            4096u64.into(),
        );
    }
    set(
        &mut v,
        &["storage", "dm_devices", "2", "content", "sector_size"],
        4096u64.into(),
    );
    let l = Layout::from_json(v).unwrap();
    assert_eq!(
        (l.disks[0].sector_size, l.disks[0].parts[0].start_lba),
        (4096, 256)
    );
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let b = build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "sdq".into()), ("vdb".into(), "sdr".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let part = text(b.stage(Stage::Partition));
    let asm = text(b.stage(Stage::Assemble));
    let fmt = text(b.stage(Stage::Format));
    for want in [
        "sector-size: 4096\n",
        "first-lba: 256\n",
        &format!("last-lba: {}\n", total - 6),
        "/dev/sdq1 : start=256, size=131072, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
        "/dev/sdq2 : start=131328, size=262144, ",
        "/dev/sdq3 : start=393472, size=2752000, ",
        "/dev/sdr3 : start=393472, size=2752000, ",
        // The zeroing: 4 MiB is 1024 of its sectors, 1 MiB 256.
        "(blocks of 4096 bytes, at their start= sectors)",
        "dd if=/dev/zero of=/dev/sdq bs=4096 seek=256 count=1024 conv=fsync\n",
        "dd if=/dev/zero of=/dev/sdq bs=4096 seek=131072 count=256 conv=fsync\n",
    ] {
        assert!(part.contains(want), "{want}\n{part}");
    }
    assert!(!part.contains("bs=512 seek=2048 "), "{part}");
    for want in [
        "--data-offset=2048K --bitmap=none /dev/sdq2 /dev/sdr2\n",
        "--data-offset=9216K --bitmap=none /dev/sdq3 /dev/sdr3\n",
        "cryptsetup luksFormat --batch-mode --type=luks2 --cipher=aes-xts-plain64 --key-size=512 --sector-size=4096 --offset=32768 ",
        "\t\t\tpe_start = 2048\n",
    ] {
        assert!(asm.contains(want), "{want}\n{asm}");
    }
    for want in [
        "mkfs.fat -F 32 -i BC000001 -S 4096 -s 1 -f 2 -R 32 -h 256 -M 0xf8 /dev/sdq1\n",
        "mkfs.fat -F 32 -i BC000002 -S 4096 -s 1 -f 2 -R 32 -h 256 -M 0xf8 /dev/sdr1\n",
        " -b 4096 -I 256 -N 65408 -g 32768 ",
        " -b size=4096 -s size=4096 -d size=2147483648,agsize=536870912 ",
        "mkswap -U bc000000-0000-4000-8000-000000000015 --pagesize 4096 /dev/mapper/host--1--vg-swap_1\n",
    ] {
        assert!(fmt.contains(want), "{want}\n{fmt}");
    }
    assert!(
        !fmt.contains(" -S 512 ") && !fmt.contains("-s size=512 "),
        "{fmt}"
    );
}

/// Every feature xfsprogs 6.18 knows is named, on or off: Rocky 10's XFS
/// has no exchange or parent, which 6.18 turns on by default; and the
/// source's imaxpct, as an inode option.
#[test]
fn mkfs_xfs_names_every_feature() {
    let rocky = r#"{"type":"xfs","uuid":"u1","block_size":4096,"inode_size":512,"dir_block_size":4096,"imax_pct":25,
            "features":["lazysbcount","attr2","projid32bit","crc","finobt","rmapbt","reflink","inobtcount","ftype","sparse","bigtime","nrext64"]}"#;
    let a = mkfs_xfs("/dev/sdq3", &crate::json::parse(rocky).unwrap(), None).join(" ");
    assert_eq!(
        a,
        "mkfs.xfs -f -m crc=1,finobt=1,rmapbt=1,reflink=1,inobtcount=1,bigtime=1,uuid=u1,metadir=0 -i sparse=1,nrext64=1,size=512,exchange=0,maxpct=25 -n ftype=1,size=4096,parent=0 -b size=4096 -l lazy-count=1 /dev/sdq3"
    );
    // Fedora 44's has both; a metadir one, and no imaxpct recorded.
    let fedora = r#"{"features":["crc","ftype","exchange","parent","metadir"]}"#;
    let a = mkfs_xfs("/dev/x", &crate::json::parse(fedora).unwrap(), None).join(" ");
    assert!(
        a.contains("bigtime=0,metadir=1 -i sparse=0,nrext64=0,exchange=1 -n ftype=1,parent=1 "),
        "{a}"
    );
    assert!(!a.contains("maxpct"), "{a}");
}

/// A legacy pool (version 28) is made at its version, with no feature@
/// words; a feature-flags pool's command is as before, its version (`-`
/// or 5000) never named.
#[test]
fn legacy_pool_keeps_its_version() {
    fn set(v: &mut Value, path: &[&str], to: Value) {
        let Some((k, rest)) = path.split_first() else {
            *v = to;
            return;
        };
        match v {
            Value::Arr(a) => set(&mut a[k.parse::<usize>().unwrap()], rest, to),
            Value::Obj(o) => match o.iter_mut().find(|(n, _)| n == k) {
                Some((_, x)) => set(x, rest, to),
                None => {
                    o.push((k.to_string(), Value::Null));
                    set(&mut o.last_mut().unwrap().1, rest, to);
                }
            },
            _ => panic!("no {k}"),
        }
    }
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-zfs/src.json"
    ))
    .unwrap();
    let create = |v: &Value| {
        let t = text(built_from(&v.compact(), &[]).stage(Stage::Assemble));
        t.lines()
            .find(|l| l.contains("zpool create "))
            .unwrap_or_else(|| panic!("no zpool create in\n{t}"))
            .to_string()
    };
    let src = crate::json::parse(&j).unwrap();
    let pool = ["storage", "zfs", "tools", "imported_pools", "0"];
    let at = |k: &[&'static str]| -> Vec<&'static str> { pool.iter().chain(k).copied().collect() };
    let before = create(&src);
    assert!(
        before.contains("-o feature@async_destroy=enabled ") && !before.contains("version="),
        "{before}"
    );
    let mut v5000 = src.clone();
    set(&mut v5000, &at(&["properties", "version"]), "5000".into());
    assert_eq!(create(&v5000), before);
    // v28, its features listed (as zpool get lists them) and the version
    // set locally too: named once.
    for path in [
        &["properties", "version"][..],
        &["local_properties", "version"],
    ] {
        let mut v28 = src.clone();
        set(&mut v28, &at(path), "28".into());
        let a = create(&v28);
        assert_eq!(a.matches("version=").count(), 1, "{a}");
        assert!(
            a.contains(" -o version=28 ") && !a.contains("feature@"),
            "{a}"
        );
        assert_eq!(
            a.replace(" -o version=28", ""),
            before.split(" -o feature@").next().unwrap().to_string()
                + &before[before.find(" -O ").unwrap()..]
        );
    }
    let mut v28 = src.clone();
    set(&mut v28, &at(&["properties", "version"]), 28u64.into());
    assert!(create(&v28).contains(" -o version=28 "));
}

/// The review of F6 (illumos' min-ashift): a pool whose ashift property is
/// 0 (automatic) is made under the least ashift its vdevs' labels have:
/// Linux's zfs_vdev_min_auto_ashift, FreeBSD's vfs.zfs.vdev.min_auto_ashift (the
/// old vfs.zfs.min_auto_ashift where that isn't: its use warns on the console).
/// illumos' ZFS has no such setting (its vdevs take their disks'), so its
/// plan wrote Linux's /sys path, which isn't there: now nothing, and a note
/// where the source's ashift was more than 9.
#[test]
fn zfs_least_ashift_by_system() {
    fn obj<'a>(v: &'a mut Value, path: &[&str]) -> &'a mut Vec<(String, Value)> {
        let mut v = v;
        for k in path {
            v = match v {
                Value::Arr(a) => &mut a[k.parse::<usize>().unwrap()],
                Value::Obj(o) => &mut o.iter_mut().find(|(n, _)| n == k).unwrap().1,
                _ => panic!("no {k}"),
            };
        }
        match v {
            Value::Obj(o) => o,
            _ => panic!("not an object"),
        }
    }
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-zfs/src.json"
    ))
    .unwrap();
    let src = crate::json::parse(&j).unwrap();
    let plan = |family: Option<&str>, ashift: u64| {
        let mut v = src.clone();
        let pool = ["storage", "zfs", "tools", "imported_pools", "0"];
        obj(&mut v, &[&pool[..], &["local_properties"]].concat()).retain(|(k, _)| k != "ashift");
        let props = obj(&mut v, &[&pool[..], &["properties"]].concat());
        props.retain(|(k, _)| k != "ashift");
        props.push(("ashift".into(), "0".into()));
        let vdev = obj(&mut v, &["storage", "zfs", "pools_from_labels", "0", "top_level_vdevs", "0"]);
        vdev.retain(|(k, _)| k != "ashift");
        vdev.push(("ashift".into(), ashift.into()));
        if let Some(f) = family {
            obj(&mut v, &["os"]).push(("family".into(), f.into()));
        }
        let b = built_from(&v.compact(), &[]);
        let asm = text(b.stage(Stage::Assemble));
        let create = asm
            .lines()
            .find(|l| l.contains("zpool create "))
            .unwrap_or_else(|| panic!("{family:?}: {asm}"))
            .to_string();
        (create, b.notes.join("\n"))
    };
    let (linux, _) = plan(None, 12);
    assert!(
        linux.contains("old=$(cat /sys/module/zfs/parameters/zfs_vdev_min_auto_ashift); echo 12 > /sys/module/zfs/parameters/zfs_vdev_min_auto_ashift"),
        "{linux}"
    );
    let (freebsd, _) = plan(Some("freebsd"), 12);
    assert!(
        freebsd.contains("ak=vfs.zfs.vdev.min_auto_ashift; sysctl -n $ak >/dev/null 2>&1 || ak=vfs.zfs.min_auto_ashift; old=$(sysctl -n $ak); sysctl $ak=12 >/dev/null"),
        "{freebsd}"
    );
    assert!(
        freebsd.contains(r#"[ -z "$ak" ] || sysctl $ak=$old >/dev/null"#),
        "{freebsd}"
    );
    assert!(!freebsd.contains("/sys/"), "{freebsd}");
    for (ashift, note) in [(9, false), (12, true)] {
        let (illumos, notes) = plan(Some("illumos"), ashift);
        assert!(!illumos.contains("ashift"), "{illumos}");
        assert!(illumos.starts_with("zpool create "), "{illumos}");
        assert_eq!(
            notes.contains(&format!("the source's vdevs have ashift {ashift}, its pool property 0 (automatic); this system's ZFS has no least ashift to set")),
            note,
            "{ashift}: {notes}"
        );
    }
}

/// F6 (the user's decision of 2026-12-16): the restored pool is made, and
/// imported again by the open stage, under the source's hostid (its label's
/// in the dump), spl's put back after, so every label it writes, its
/// export's too, carries the source's hostid, not the rescue system's.  A
/// label without one (or with one of more than 32 bits): as before.
#[test]
fn zfs_pool_made_and_imported_under_the_source_hostid() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-zfs/src.json"
    ))
    .unwrap();
    let src = crate::json::parse(&j).unwrap();
    let h = src
        .at(&["storage", "zfs", "pools_from_labels", "0", "hostid"])
        .and_then(Value::as_u64)
        .unwrap();
    let param = "/sys/module/spl/parameters/spl_hostid";
    let set = format!("{{ echo {h} > {param}; }} 2>/dev/null");
    let back = format!(r#"pb; exit $s"#);
    let b = built_from(&j, &[]);
    let asm = text(b.stage(Stage::Assemble));
    let create = asm.lines().find(|l| l.contains("zpool create ")).expect(&asm);
    let (i, c, k) = (
        create.find(&set).expect(create),
        create.find("zpool create ").unwrap(),
        create.find(&back).expect(create),
    );
    assert!(create.starts_with("sh -c 'ho=; pb() { "), "{create}");
    assert!(create.contains(&format!(r#"[ -z "$ho" ] || {{ echo "$ho" > {param}; }} 2>/dev/null || echo "warning: spl_hostid can not be put back"#)), "{create}");
    assert!(i < c && c < k && create.ends_with("; exit $s'"), "{create}");
    assert!(create.contains(" 9>&-; s=$?; pb; exit $s'"), "{create}");
    assert!(asm.contains(&format!("under the source's hostid 0x{h:08x}")), "{asm}");
    let open = text(b.stage(Stage::Open));
    let import = open.lines().find(|l| l.contains("zpool import ")).expect(&open);
    let (i, c, k) = (
        import.find(&set).expect(import),
        import.find("zpool import ").unwrap(),
        import.find(&back).expect(import),
    );
    assert!(import.contains(">/dev/null 2>&1 && exit 0; ho=; pb() { "), "{import}");
    assert!(i < c && c < k && import.ends_with(" 9>&-; s=$?; pb; exit $s'"), "{import}");
    assert!(b.stage(Stage::Assemble).iter().chain(b.stage(Stage::Open)).any(|c| c.warns));
    // No hostid in the label, or one spl can't hold: no spl_hostid anywhere.
    for to in [Value::Null, Value::from(1u64 << 32)] {
        let mut v = src.clone();
        if let Some(Value::Obj(o)) = v
            .get_mut("storage")
            .and_then(|s| s.get_mut("zfs"))
            .and_then(|z| z.get_mut("pools_from_labels"))
            .and_then(|p| match p {
                Value::Arr(a) => a.first_mut(),
                _ => None,
            })
        {
            o.retain(|(k, _)| k != "hostid");
            o.push(("hostid".into(), to.clone()));
        }
        let b = built_from(&v.compact(), &[]);
        let all = text(b.stage(Stage::Assemble)) + &text(b.stage(Stage::Open)) + &text(b.stage(Stage::Close));
        assert!(!all.contains("spl_hostid"), "{to:?}: {all}");
        assert!(all.lines().any(|l| l.starts_with("zpool create ")), "{all}");
    }
}

/// F6's spl_hostid, put back however the shell that set it ends (the
/// review of 2026-12-16): the script `under_hostid` makes traps SIGHUP,
/// SIGINT and SIGTERM (load passes its SIGTERM and SIGHUP to the shell
/// alone; a Ctrl-C reaches the group) and its own exit, puts the value
/// back once, after the command, keeping the command's status (128 + the
/// signal's number when one stopped it), warns when the put-back fails,
/// loads spl first, and holds a lock from the save to the put-back, which
/// the command doesn't hold.
#[test]
fn hostid_script_puts_spl_hostid_back() {
    let s = under_hostid(0x1234_5678, &["X=1".into()], "zpool create p d", &["Y=2".into()]);
    let p = "/sys/module/spl/parameters/spl_hostid";
    let at = |w: &str| s.find(w).unwrap_or_else(|| panic!("{w}: {s}"));
    // The put-back: the traps cleared and the signals ignored first, then
    // the value (a warning when it can't be written), then POST's.
    assert!(s.starts_with(r#"ho=; pb() { trap "" HUP INT TERM; trap - EXIT; [ -z "$ho" ] || { echo "$ho" > "#), "{s}");
    assert!(at(r#"2>/dev/null || echo "warning: spl_hostid can not be put back to $ho"#) < at("; Y=2; }; "));
    for w in [r#"trap pb EXIT; "#, r#"trap "pb; exit 129" HUP; "#, r#"trap "pb; exit 130" INT; "#, r#"trap "pb; exit 143" TERM; "#] {
        assert!(at(w) < at("flock 9"), "{w}: {s}");
    }
    // The lock, then spl, then the save and set, PRE, the command without
    // the lock's descriptor, and the put-back with its status.
    let order = [
        "exec 9>>/run/bko-holt-spl-hostid.lock; flock 9; fi; ",
        &format!("[ -e {p} ] || modprobe -q zfs 2>/dev/null; "),
        &format!("ho=$(cat {p} 2>/dev/null) && {{ echo 305419896 > {p}; }} 2>/dev/null || {{ ho=; echo \"warning: spl_hostid can not be set to the source hostid 0x12345678"),
        "; X=1; zpool create p d 9>&-; s=$?; pb; exit $s",
    ];
    for w in order.windows(2) {
        assert!(at(w[0]) < at(w[1]), "{w:?}: {s}");
    }
    assert!(s.ends_with("; X=1; zpool create p d 9>&-; s=$?; pb; exit $s"), "{s}");
}

/// `hostid_script` run by sh, with a parameter file of its own: put back
/// after the command (its status kept), after a SIGTERM to the shell alone
/// (143, once the command has ended), with a warning when the file can't be
/// written; and two at once take turns, so the second saves the first
/// value, not the first one's hostid.
#[test]
fn hostid_script_run_puts_the_value_back() {
    use std::process::{Command, Stdio};
    let t = crate::testutil::TempDir::new("hostid-script");
    let d = t.path();
    let param = d.join("spl_hostid");
    let (pp, lock) = (param.to_str().unwrap(), d.join("lock"));
    let read = || std::fs::read_to_string(&param).unwrap().trim().to_string();
    let start = |h: u64, cmd: &str| {
        Command::new("sh")
            .args(["-c", &hostid_script(pp, lock.to_str().unwrap(), h, &[], cmd, &[])])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let wait_for = |want: &str| {
        let t0 = std::time::Instant::now();
        while read() != want {
            assert!(t0.elapsed() < std::time::Duration::from_secs(20), "{want}: {}", read());
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    // Its end: the command saw the source's, then the value before is back.
    std::fs::write(&param, "7\n").unwrap();
    let seen = d.join("seen");
    let o = start(111, &format!("cat {pp} > {}; false", seen.display())).wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert_eq!((std::fs::read_to_string(&seen).unwrap().trim(), read().as_str()), ("111", "7"));
    // A SIGTERM to the shell alone, while the command runs.
    let c = start(222, "sleep 1");
    wait_for("222");
    assert!(crate::sys::send_signal(i32::try_from(c.id()).unwrap(), crate::sys::SIGTERM));
    let o = c.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(143), "{}", String::from_utf8_lossy(&o.stderr));
    assert_eq!(read(), "7");
    // A put-back that can't be written: a warning (the command's status).
    // (A directory in its place: no write there, not even root's.)
    let o = start(333, &format!("rm {pp} && mkdir {pp}")).wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(0));
    let err = String::from_utf8_lossy(&o.stderr);
    assert!(err.contains("warning: spl_hostid can not be put back to 7, so "), "{err}");
    std::fs::remove_dir(&param).unwrap();
    // Two at once, where flock is: the second waits for the first's put-back.
    let have_flock = Command::new("sh")
        .args(["-c", "command -v flock"])
        .stdout(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !have_flock {
        return;
    }
    std::fs::write(&param, "7\n").unwrap();
    let a = start(444, "sleep 1");
    wait_for("444");
    // Without the lock, B would save A's 444 and put it back last.
    let b = start(555, "sleep 1.5");
    assert_eq!(a.wait_with_output().unwrap().status.code(), Some(0));
    assert_eq!(b.wait_with_output().unwrap().status.code(), Some(0));
    assert_eq!(read(), "7");
}

#[test]
fn bootloader_id_comes_from_the_layouts_own_disks() {
    let id_of = |efi: &str, esps: &str| {
        let j = sample::bios_mbr()
            .replace(
                r#""firmware": {"mode": "bios"}"#,
                r#""firmware": {"mode": "uefi"}"#,
            )
            .replace(r#""firmware": "bios""#, r#""firmware": "uefi""#)
            .replace(
                r#""efi": null,"#,
                &format!(r#""efi": {efi}, "esps": {esps},"#),
            );
        let t = text(built_from(&j, &[]).stage(Stage::Boot));
        let at = t.find("--bootloader-id=").expect(&t) + "--bootloader-id=".len();
        t[at..].split_whitespace().next().unwrap().to_string()
    };
    let win = r#"{"number": "0000", "description": "Windows", "file": "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"}"#;
    let zorin = r#"{"number": "0002", "description": "Zorin", "file": "\\EFI\\zorin\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    let ubuntu = r#"{"number": "0003", "description": "Ubuntu", "file": "\\EFI\\ubuntu\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    // A stale entry listed first, on no disk of the layout.
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{win}, {ubuntu}], "boot_order": ["0000", "0003"]}}"#),
            "[]"
        ),
        "ubuntu"
    );
    // The entry that booted beats BootOrder and the listing.
    assert_eq!(
        id_of(
            &format!(
                r#"{{"entries": [{zorin}, {ubuntu}], "boot_current": "0003", "boot_order": ["0002", "0003"]}}"#
            ),
            "[]"
        ),
        "ubuntu"
    );
    // Then BootOrder.
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{zorin}, {ubuntu}], "boot_order": ["0003", "0002"]}}"#),
            "[]"
        ),
        "ubuntu"
    );
    // Nothing on the layout's disks: what's on the ESP.
    let esps = r#"[{"contents": {"files": [{"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/ubuntu/shimx64.efi"}]}}]"#;
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{win}], "boot_order": ["0000"]}}"#),
            esps
        ),
        "ubuntu"
    );
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{win}], "boot_order": ["0000"]}}"#),
            "[]"
        ),
        "debian"
    );
    // The source's spelling, from the entry or the ESP (BigLinux's);
    // EFI and BOOT still matched without case.
    let big = r#"{"number": "0004", "description": "BigLinux", "file": "\\EFI\\BigLinux\\grubx64.efi", "partition": {"device": "vda1"}}"#;
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{big}], "boot_order": ["0004"]}}"#),
            "[]"
        ),
        "BigLinux"
    );
    let esps = r#"[{"contents": {"files": [{"path": "efi/Boot/bootx64.efi"}, {"path": "efi/BigLinux/grubx64.efi"}]}}]"#;
    assert_eq!(
        id_of(
            &format!(r#"{{"entries": [{win}], "boot_order": ["0000"]}}"#),
            esps
        ),
        "BigLinux"
    );
    // elementary OS (docs/design/elementary.md): distinst maps "elementary
    // OS" to ubuntu, so the entry it labels "elementary OS 8" is shim in
    // EFI/ubuntu.
    let elementary = r#"{"number": "0001", "description": "elementary OS 8", "file": "\\EFI\\ubuntu\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    assert_eq!(
        id_of(
            &format!(
                r#"{{"entries": [{win}, {elementary}], "boot_current": "0001", "boot_order": ["0000", "0001"]}}"#
            ),
            "[]"
        ),
        "ubuntu"
    );
}

/// No NVRAM entry on the layout's disks and several ESP directories
/// holding the loader (docs/design/sparky.md): the one Calamares's
/// GRUB_DISTRIBUTOR (with a space, '/', '(' or ')', mapped as its
/// efi_label does) names, else the
/// one the os-release ID names, else the one GRUB_DISTRIBUTOR's first word
/// names (a value without $ or backtick), else, of those the fallback
/// loader is a copy of (when it is of any), one other than "debian" that
/// holds the same image (esp_inventory's same_as), else the first; spelled
/// as the ESP spells it.  Never another system's directory when the
/// source's is named, even a stale one of its own winning (user,
/// 2026-12-13).  One directory is taken whatever the rest says.
#[test]
fn bootloader_id_of_several_esp_dirs() {
    // BOOT_ON_ROOT: the sample's /boot a /srv, so GRUB reads /boot from /.
    let json_of = |os: &str, distributor: Option<&str>, files: &str, boot_on_root: bool| {
        let dg = distributor
            .map(|d| format!(r#", "default_grub": {{"GRUB_DISTRIBUTOR": "{d}"}}"#))
            .unwrap_or_default();
        // A VERSION_ID the load supports for each.
        let ver = match os {
            "debian" => "13",
            "sparky" => "8",
            "linuxmint" => "22",
            "ubuntu" => "24.04",
            "fedora" => "44",
            "kali" => "2026.1",
            _ => "",
        };
        let j = sample::bios_mbr()
            .replace(
                r#""os": {"id": "debian", "version_id": "13"}"#,
                &format!(r#""os": {{"id": "{os}", "version_id": "{ver}"}}"#),
            )
            .replace(
                r#""firmware": {"mode": "bios"}"#,
                r#""firmware": {"mode": "uefi"}"#,
            )
            .replace(r#""firmware": "bios""#, r#""firmware": "uefi""#)
            .replace(
                r#""efi": null,"#,
                &format!(r#""efi": {{"entries": []}}, "esps": [{{"contents": {{"files": [{files}]}}}}],"#),
            )
            .replace(
                r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#,
                &format!(r#""grub": {{"debconf": {{"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}{dg}}}"#),
            );
        if boot_on_root {
            j.replace(r#""file": "/boot""#, r#""file": "/srv""#)
        } else {
            j
        }
    };
    let built_of =
        |os: &str, distributor: Option<&str>, files: &str, extra: &[&str], boot_on_root: bool| {
            built_from(&json_of(os, distributor, files, boot_on_root), extra)
        };
    let boot_of = |os: &str, distributor: Option<&str>, files: &str| {
        text(built_of(os, distributor, files, &[], false).stage(Stage::Boot))
    };
    let id_of = |os: &str, distributor: Option<&str>, files: &str| {
        let t = boot_of(os, distributor, files);
        let at = t.find("--bootloader-id=").expect(&t) + "--bootloader-id=".len();
        t[at..].split_whitespace().next().unwrap().to_string()
    };
    // The plan's notes, with no --reformat.
    let notes_of = |os: &str, distributor: Option<&str>, files: &str| {
        built_of(os, distributor, files, &[], false)
            .notes
            .join("\n")
    };
    let unrenewed = |other: &str| {
        format!(
            "the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/{other}'s loader, not renewed"
        )
    };
    let lsb = Some("`lsb_release -i -s 2> /dev/null || echo Debian`");
    // SparkyLinux: securebootfix's EFI/debian a copy of EFI/sparky, listed
    // first (Sys::list is case-sensitive), the fallback a copy of GRUB.
    // Its ID names EFI/sparky, spelled as the ESP spells it (Calamares
    // passed --bootloader-id=Sparky: the same directory on FAT), whatever
    // the fallback is a copy of.
    let sparky = r#"{"path": "EFI/boot/bootx64.efi", "same_as": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/grubx64.efi", "same_as": "EFI/boot/bootx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/sparky/shimx64.efi"},
        {"path": "EFI/sparky/grubx64.efi", "same_as": "EFI/boot/bootx64.efi"},
        {"path": "EFI/sparky/shimx64.efi", "same_as": "EFI/debian/shimx64.efi"}"#;
    assert_eq!(id_of("sparky", Some("Sparky"), sparky), "sparky");
    assert_eq!(id_of("sparky", Some("sparky linux"), sparky), "sparky");
    assert_eq!(id_of("sparky", lsb, sparky), "sparky");
    assert_eq!(id_of("sparky", None, sparky), "sparky");
    // The fallback a copy of GRUB in EFI/sparky too: nothing said.
    assert!(!notes_of("sparky", lsb, sparky).contains("booting fallback"));
    let sparky_deb_fb = sparky.replace(
        r#"{"path": "EFI/sparky/grubx64.efi", "same_as": "EFI/boot/bootx64.efi"}"#,
        r#"{"path": "EFI/sparky/grubx64.efi"}"#,
    );
    assert_eq!(id_of("sparky", lsb, &sparky_deb_fb), "sparky");
    // The fallback a copy of EFI/debian's GRUB alone: said, not renewed.
    let n = notes_of("sparky", lsb, &sparky_deb_fb);
    assert!(n.contains(&unrenewed("debian")), "{n}");
    // An ID naming neither: GRUB_DISTRIBUTOR's, else not "debian" (the
    // same image), as the ESP spells them.
    assert_eq!(id_of("linuxmint", Some("Sparky"), sparky), "sparky");
    assert_eq!(id_of("linuxmint", lsb, sparky), "sparky");
    // The same layout with the fallback a copy of EFI/debian's GRUB alone:
    // the fallback's directory (step 3), not the one holding EFI/debian's
    // image (step 5, which would say "sparky").
    assert_eq!(id_of("linuxmint", lsb, &sparky_deb_fb), "debian");
    // The os-release ID matched without case, whatever the dump's order:
    // EFI/Sparky (another image) over EFI/debian listed first.
    let sparky_upper = r#"{"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/Sparky/grubx64.efi"}"#;
    assert_eq!(id_of("sparky", lsb, sparky_upper), "Sparky");
    // A Debian install: EFI/debian alone, or with the fallback copy.
    let debian = r#"{"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/debian/shimx64.efi"}"#;
    assert_eq!(id_of("debian", lsb, debian), "debian");
    assert_eq!(id_of("debian", Some("Sparky"), debian), "debian");
    let debian_boot = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"},
        {"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}"#;
    assert_eq!(id_of("debian", lsb, debian_boot), "debian");
    // Debian beside a derivative using Debian's signed shim (Kali's
    // EFI/kali, the shims byte copies, its own GRUB; GRUB_DISTRIBUTOR as
    // Kali's runs the shell): each its own, the fallback a copy of the
    // shim or not.  Debian's GRUB is never written into EFI/kali.
    let kali = r#"{"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/kali/shimx64.efi"},
        {"path": "EFI/kali/grubx64.efi"},
        {"path": "EFI/kali/shimx64.efi", "same_as": "EFI/debian/shimx64.efi"}"#;
    let kali_boot = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"},
        {"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/kali/grubx64.efi"},
        {"path": "EFI/kali/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}"#;
    let filtered = Some("( . /etc/os-release && echo ${NAME} )");
    // The fallback a copy of Debian's GRUB alone: each still its own.
    let kali_deb_boot = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/kali/shimx64.efi"},
        {"path": "EFI/kali/grubx64.efi"},
        {"path": "EFI/kali/shimx64.efi", "same_as": "EFI/debian/shimx64.efi"}"#;
    for files in [kali, kali_boot, kali_deb_boot] {
        assert_eq!(id_of("debian", filtered, files), "debian");
        assert_eq!(id_of("debian", lsb, files), "debian");
        assert_eq!(id_of("kali", filtered, files), "kali");
    }
    // Arch installed with --bootloader-id=GRUB, its GRUB also copied to
    // EFI/BOOT, beside a leftover EFI/arch, GRUB_DISTRIBUTOR="Arch", the
    // fallback a copy of EFI/GRUB's image: the ID's, the stale "arch", and the booting
    // fallback is not renewed, which the plan says.  The price of the
    // user's rule (2026-12-13): never another system's directory, so a
    // directory the ID names is taken over the one the fallback copies,
    // which can be another system's on a shared ESP (below).
    let arch = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/GRUB/grubx64.efi"},
        {"path": "EFI/GRUB/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/arch/grubx64.efi"}"#;
    assert_eq!(id_of("arch", Some("Arch"), arch), "arch");
    let t = boot_of("arch", Some("Arch"), arch);
    assert!(!t.contains("EFI/BOOT/BOOTX64.EFI"), "{t}");
    assert!(!t.contains("EFI/GRUB"), "{t}");
    let n = notes_of("arch", Some("Arch"), arch);
    assert!(n.contains(&unrenewed("GRUB")), "{n}");
    // With --reformat of the filesystem GRUB reads /boot from (the
    // sample's /boot made a /srv, so /), also a problem; of another (that
    // /srv), the note alone; with --removable, neither (the source's GRUB
    // is written to the fallback path).
    let reformat_problem = "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/GRUB's GRUB, not renewed";
    let said = |extra: &[&str]| {
        let b = built_of("arch", Some("Arch"), arch, extra, true);
        (b.problems.join("\n"), b.notes.join("\n"))
    };
    let (p, n) = said(&["--reformat", "/=ext4"]);
    assert!(
        p.contains(reformat_problem) && n.contains(&unrenewed("GRUB")),
        "{p}\n{n}"
    );
    let (p, n) = said(&["--reformat", "/srv=xfs"]);
    assert!(
        !p.contains("booting fallback") && n.contains(&unrenewed("GRUB")),
        "{p}\n{n}"
    );
    let (p, n) = said(&["--reformat", "/=ext4", "--removable"]);
    assert!(
        !p.contains("booting fallback") && !n.contains("booting fallback"),
        "{p}\n{n}"
    );
    assert!(!said(&[]).0.contains("booting fallback"));
    // The layout not saying which device / is on (no resolves_to, as a
    // gpt-auto root's): any --reformat is taken to reach it.
    let unresolved = json_of("arch", Some("Arch"), arch, true).replacen(
        r#""file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3""#,
        r#""file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0"#,
        1,
    );
    assert!(!unresolved.contains(r#""resolves_to": "vda3""#));
    let p = built_from(&unresolved, &["--reformat", "/srv=xfs"])
        .problems
        .join("\n");
    assert!(p.contains(reformat_problem), "{p}");
    // A boot entry on the layout's disks names GRUB's directory: the
    // fallback, whatever it copies, is nobody's question here (no note,
    // no problem, even under --reformat).
    let entry = r#""efi": {"entries": [{"number": "0001", "description": "Arch", "file": "\\EFI\\arch\\grubx64.efi", "partition": {"device": "vda1"}}], "boot_order": ["0001"]}"#;
    let with_entry =
        json_of("arch", Some("Arch"), arch, true).replacen(r#""efi": {"entries": []}"#, entry, 1);
    assert!(with_entry.contains(entry));
    let b = built_from(&with_entry, &["--reformat", "/=ext4"]);
    let (p, n) = (b.problems.join("\n"), b.notes.join("\n"));
    assert!(
        !p.contains("booting fallback") && !n.contains("booting fallback"),
        "{p}\n{n}"
    );
    assert!(text(b.stage(Stage::Boot)).contains("--bootloader-id=arch"));
    // Without that fallback, the same, and nothing said.
    let arch_no_fb = r#"{"path": "EFI/GRUB/grubx64.efi"}, {"path": "EFI/arch/grubx64.efi"}"#;
    assert_eq!(id_of("arch", Some("Arch"), arch_no_fb), "arch");
    assert!(!notes_of("arch", Some("Arch"), arch_no_fb).contains("booting fallback"));
    // Arch installed with grub-install --removable alone: its GRUB only at
    // EFI/BOOT/BOOTX64.EFI, a stale EFI/arch the single candidate.  The
    // fallback, a copy of no found directory's loader, is left as restored
    // (`renew`'s compare finds it unlike EFI/arch's GRUB): under a
    // --reformat reaching GRUB's filesystem, said, never a problem; nothing
    // without --reformat or with --removable.
    let removable_only = r#"{"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/arch/grubx64.efi"}"#;
    let left = "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is no copy of EFI/arch's loader and is left as restored; if it is this system's GRUB it reads /boot only as the old filesystem type: give --removable to put this system's GRUB there";
    let said_of = |files: &str, extra: &[&str]| {
        let b = built_of("arch", Some("Arch"), files, extra, true);
        (b.problems.join("\n"), b.notes.join("\n"))
    };
    let (p, n) = said_of(removable_only, &["--reformat", "/=ext4"]);
    assert!(
        n.contains(left) && !p.contains("booting fallback"),
        "{p}\n{n}"
    );
    assert_eq!(id_of("arch", Some("Arch"), removable_only), "arch");
    let (p, n) = said_of(removable_only, &[]);
    assert!(
        !p.contains("booting fallback") && !n.contains("booting fallback"),
        "{p}\n{n}"
    );
    let (p, n) = said_of(removable_only, &["--reformat", "/srv=xfs"]);
    assert!(!n.contains("is no copy of"), "{p}\n{n}");
    let (p, n) = said_of(removable_only, &["--reformat", "/=ext4", "--removable"]);
    assert!(
        !p.contains("booting fallback") && !n.contains("booting fallback"),
        "{p}\n{n}"
    );
    // No directory found at all: GRUB goes to EFI/debian, the same said.
    let (_, n) = said_of(
        r#"{"path": "EFI/BOOT/BOOTX64.EFI"}"#,
        &["--reformat", "/=ext4"],
    );
    assert!(
        n.contains(&left.replace("EFI/arch's", "EFI/debian's")),
        "{n}"
    );
    // Windows's fallback (a copy of bootmgfw.efi, either way round): its
    // own, nothing said.
    for win in [
        r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/Microsoft/Boot/bootmgfw.efi"},
        {"path": "EFI/Microsoft/Boot/bootmgfw.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/arch/grubx64.efi"}"#,
        r#"{"path": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/Microsoft/Boot/bootmgfw.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/arch/grubx64.efi"}"#,
    ] {
        let (p, n) = said_of(win, &["--reformat", "/=ext4"]);
        assert!(
            !p.contains("booting fallback") && !n.contains("booting fallback"),
            "{p}\n{n}"
        );
    }
    // pearOS NiceC0re (ID arch; Calamares's GRUB_DISTRIBUTOR 'pearOS
    // NiceC0re' and --bootloader-id=pearOS_NiceC0re) beside a real Arch's
    // EFI/arch: its own directory, as the ESP spells it, though the ID
    // names Arch's.  Arch's own GRUB_DISTRIBUTOR (one word) beside
    // pearOS's: Arch's.
    let pear = r#"{"path": "EFI/arch/grubx64.efi"}, {"path": "EFI/pearOS_NiceC0re/grubx64.efi"}"#;
    assert_eq!(
        id_of("arch", Some("pearOS NiceC0re"), pear),
        "pearOS_NiceC0re"
    );
    // Matched without case, spelled as the ESP spells it.
    let pear_low = pear.replace("pearOS_NiceC0re", "pearos_nicec0re");
    assert_eq!(
        id_of("arch", Some("pearOS NiceC0re"), &pear_low),
        "pearos_nicec0re"
    );
    // Calamares's efi_label maps char by char: two spaces and a trailing
    // one would have made EFI/pearOS__NiceC0re_, so the EFI/pearOS_NiceC0re
    // beside it is not that name, and the ID's step decides ("arch").
    assert_eq!(id_of("arch", Some("pearOS  NiceC0re "), pear), "arch");
    // '/', '(' and ')' made '-', '_' and '_', as efi_label does.
    let parens = r#"{"path": "EFI/arch/grubx64.efi"}, {"path": "EFI/Foo_Lx__x-y_/grubx64.efi"}"#;
    assert_eq!(id_of("arch", Some("Foo Lx (x/y)"), parens), "Foo_Lx__x-y_");
    assert_eq!(id_of("arch", Some("Arch"), pear), "arch");
    // Only a literal value: one the shell computes is not guessed at.
    assert_eq!(id_of("arch", Some("pearOS $(echo NiceC0re)"), pear), "arch");
    // Debian beside another system's different GRUB or shim, whether that
    // sorts first or not and whether the fallback is a copy of Debian's
    // loader, of the other's, or of neither: always Debian's.  Debian's
    // GRUB is never written into the other system's directory; a fallback
    // that is the other's is left, and said.  Arch's fallback is a copy
    // of its GRUB (Arch ships no shim), Zorin's of its shim.
    for (other, their_loader) in [("arch", "grubx64.efi"), ("zorin", "shimx64.efi")] {
        let shared = format!(
            r#"{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"}},
            {{"path": "EFI/{other}/grubx64.efi"}},
            {{"path": "EFI/debian/grubx64.efi"}},
            {{"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}}"#
        );
        assert_eq!(id_of("debian", lsb, &shared), "debian");
        assert!(!notes_of("debian", lsb, &shared).contains("booting fallback"));
        let theirs = if their_loader == "shimx64.efi" {
            format!(
                r#"{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/{other}/shimx64.efi"}},
                {{"path": "EFI/debian/grubx64.efi"}},
                {{"path": "EFI/debian/shimx64.efi"}},
                {{"path": "EFI/{other}/grubx64.efi"}},
                {{"path": "EFI/{other}/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}}"#
            )
        } else {
            format!(
                r#"{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/{other}/grubx64.efi"}},
                {{"path": "EFI/debian/grubx64.efi"}},
                {{"path": "EFI/debian/shimx64.efi"}},
                {{"path": "EFI/{other}/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}}"#
            )
        };
        assert_eq!(id_of("debian", lsb, &theirs), "debian");
        let n = notes_of("debian", lsb, &theirs);
        assert!(n.contains(&unrenewed(other)), "{n}");
        // With --reformat of the filesystem GRUB reads /boot from: a
        // fallback that is the other's shim is said only (no problem, whose
        // only escape, --removable, would overwrite it); one that is the
        // other's GRUB is a problem too, since it may as well be this
        // system's own (Arch's is the false positive of the open item in
        // docs/design/sparky.md).
        let b = built_of("debian", lsb, &theirs, &["--reformat", "/=btrfs"], true);
        let (p, n) = (b.problems.join("\n"), b.notes.join("\n"));
        assert!(n.contains(&unrenewed(other)), "{n}");
        assert_eq!(
            p.contains(&format!(
                "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/{other}'s GRUB, not renewed"
            )),
            their_loader == "grubx64.efi",
            "{p}"
        );
        assert!(!n.contains("is no copy of"), "{n}");
        let no_fb = format!(
            r#"{{"path": "EFI/{other}/grubx64.efi"}}, {{"path": "EFI/debian/grubx64.efi"}}"#
        );
        assert_eq!(id_of("debian", lsb, &no_fb), "debian");
    }
    // Ubuntu's grub-install writes the fallback by default, but is told not
    // to over another directory's loader (--no-extra-removable): the plan
    // says what Debian's does, not renewed, and a --reformat that reaches
    // GRUB's filesystem is refused alike.  A fallback that is a copy of
    // nothing found is written as ever: from 2.12 on (by grub2-common's
    // version), nothing says it is left as restored.
    let ubuntu_beside = |fb: &str| {
        format!(
            r#"{{"path": "EFI/BOOT/BOOTX64.EFI"{fb}}}, {{"path": "EFI/arch/grubx64.efi"}}, {{"path": "EFI/ubuntu/grubx64.efi"}}, {{"path": "EFI/ubuntu/shimx64.efi"}}"#
        )
    };
    let with_grub = |files: &str, version: &str, extra: &[&str]| {
        let j = json_of("ubuntu", lsb, files, true).replacen(
            r#""efi": {"entries": []}"#,
            &format!(r#""packages": {{"grub2-common": "{version}"}}, "efi": {{"entries": []}}"#),
            1,
        );
        assert!(j.contains(version));
        let b = built_from(&j, extra);
        (
            b.problems.join("\n"),
            b.notes.join("\n"),
            text(b.stage(Stage::Boot)),
        )
    };
    let refused =
        "--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/arch's GRUB, ";
    let arch_fb = ubuntu_beside(r#", "same_as": "EFI/arch/grubx64.efi""#);
    let lone_fb = ubuntu_beside("");
    let reformat: &[&str] = &["--reformat", "/=ext4"];
    let plain = "\nchroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n";
    let kept = "--bootloader-id=ubuntu --no-nvram\n";
    for (v, ubuntus) in [
        ("2.12-1ubuntu7.3", true),
        ("2.14-2ubuntu2.1", true),
        ("2.06-2ubuntu7.2", true),
        ("2.12-9+deb13u2", false),
    ] {
        let (p, n, t) = with_grub(&arch_fb, v, &[]);
        assert!(
            n.contains(&unrenewed("arch")) && !n.contains("overwritten") && !p.contains("fallback"),
            "{p}\n{n}"
        );
        assert_eq!(t.contains("--no-extra-removable"), ubuntus, "{t}");
        assert_eq!(t.contains(plain), !ubuntus, "{t}");
        assert!(t.contains(kept), "{t}");
        let (p, n, _) = with_grub(&arch_fb, v, reformat);
        assert!(
            n.contains(&unrenewed("arch")) && p.contains(&format!("{refused}not renewed")),
            "{p}\n{n}"
        );
        let (p, n, t) = with_grub(&lone_fb, v, reformat);
        assert!(!p.contains("fallback"), "{p}");
        // Ubuntu's before 2.12, and Debian's: said to be left.
        assert_eq!(
            n.contains("left as restored"),
            !(v.starts_with("2.12-1ubuntu") || v.starts_with("2.14")),
            "{n}"
        );
        assert!(t.contains(plain), "{t}");
    }
    // Ubuntu beside Fedora: the ID's, though EFI/fedora comes first.
    let ubuntu = r#"{"path": "EFI/fedora/shimx64.efi"}, {"path": "EFI/ubuntu/shimx64.efi"}"#;
    assert_eq!(id_of("ubuntu", lsb, ubuntu), "ubuntu");
    // Linux Mint (ID linuxmint, GRUB_DISTRIBUTOR by lsb_release) in
    // EFI/ubuntu beside Debian's EFI/debian, different images: the
    // directory the booting fallback is a copy of (step 3); with no
    // fallback copy, the first, "debian" (the open item in
    // docs/design/sparky.md).
    let mint = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/ubuntu/shimx64.efi"},
        {"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi"},
        {"path": "EFI/ubuntu/grubx64.efi"},
        {"path": "EFI/ubuntu/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}"#;
    assert_eq!(id_of("linuxmint", lsb, mint), "ubuntu");
    let mint_no_fb = r#"{"path": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/shimx64.efi"},
        {"path": "EFI/ubuntu/grubx64.efi"},
        {"path": "EFI/ubuntu/shimx64.efi"}"#;
    assert_eq!(id_of("linuxmint", lsb, mint_no_fb), "debian");
    // EndeavourOS: its ID over GRUB_DISTRIBUTOR's 'Arch' (a leftover
    // EFI/arch beside it).
    let endeavour = r#"{"path": "EFI/arch/grubx64.efi"}, {"path": "EFI/endeavouros/grubx64.efi"}"#;
    assert_eq!(id_of("endeavouros", Some("Arch"), endeavour), "endeavouros");
    // The same with the fallback a copy of EFI/arch's GRUB: still its own.
    let endeavour_fb = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/arch/grubx64.efi"},
        {"path": "EFI/arch/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/endeavouros/grubx64.efi"}"#;
    assert_eq!(
        id_of("endeavouros", Some("Arch"), endeavour_fb),
        "endeavouros"
    );
    // Beside another system's different GRUB, with no ID naming either,
    // GRUB_DISTRIBUTOR's first word (the ESP's spelling), else the first.
    let two = r#"{"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/other/grubx64.efi"}"#;
    assert_eq!(id_of("linuxmint", Some("Other"), two), "other");
    assert_eq!(id_of("linuxmint", Some("Other Linux"), two), "other");
    assert_eq!(id_of("linuxmint", None, two), "debian");
    // GRUB_DISTRIBUTOR's directory is not hidden by a fallback that is a
    // copy of another system's loader.
    let two_fb = r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/grubx64.efi"},
        {"path": "EFI/debian/grubx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/other/grubx64.efi"}"#;
    assert_eq!(id_of("linuxmint", Some("Other"), two_fb), "other");
    // A Debian ID ranks above GRUB_DISTRIBUTOR's first word (the previous
    // rule gave "Other" here; EndeavourOS's 'Arch' shows GRUB_DISTRIBUTOR
    // can be a parent's).
    assert_eq!(id_of("debian", Some("Other"), two), "debian");
    // Two non-Debian directories, nothing to choose by: the first.
    let neither = r#"{"path": "EFI/one/grubx64.efi"}, {"path": "EFI/two/grubx64.efi", "same_as": "EFI/one/grubx64.efi"}"#;
    assert_eq!(id_of("debian", Some("Debian"), neither), "one");
    // A distributor computed by the shell is not guessed at, even where
    // its first word is literal.
    assert_eq!(id_of("fedora", Some("Two"), neither), "two");
    assert_eq!(
        id_of("fedora", Some("Two $(cat /etc/edition)"), neither),
        "one"
    );
    assert_eq!(
        id_of("fedora", Some("Two `cat /etc/edition`"), neither),
        "one"
    );
}

#[test]
fn systemd_boot_through_shim_keeps_the_esp() {
    let boot = |via_shim: bool| {
        let j = sample::bios_mbr()
            .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
            .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, &format!(r#""loader": {{"name": "systemd-boot", "firmware": "uefi", "via_shim": {via_shim}}}"#));
        let b = built_from(&j, &[]);
        (text(b.stage(Stage::Boot)), b.notes.join("\n"))
    };
    let (t, n) = boot(true);
    assert!(!t.contains("bootctl"), "{t}");
    assert!(n.contains("systemd-boot through shim"), "{n}");
    let (t, _) = boot(false);
    assert!(
        t.contains("chroot /mnt/bko-target bootctl install --no-variables\n"),
        "{t}"
    );
    // bootctl writes /etc/kernel/entry-token: relabelled, when it's there.
    assert!(t.contains(r#"[ ! -d /etc/kernel ] || set -- /etc/kernel; setfiles "$f" /boot /var/log/bko-holt "$@";"#), "{t}");
}

/// Pop!_OS (systemd-boot and kernelstub, no shim): its loader.conf's `default
/// Pop_OS-current` came back with the ESP, and only `bootctl install`, which
/// leaves a loader.conf that's there alone (systemd's `install_loader_config`),
/// is run on it.  No other command from the boot stage on names loader.conf,
/// the loader directory or kernelstub, nor /boot/efi but for the `SELinux`
/// label of its mount point.  (What runs inside a command isn't seen here:
/// `bko-holt rewrite` with `--reformat`, which edits the entries and not
/// loader.conf, and the restored system's own initramfs hooks, kernelstub's.)
#[test]
fn pop_boot_stage_leaves_loader_conf_alone() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pop24/src.json"
    ))
    .unwrap();
    let v = crate::json::parse(&j).unwrap();
    assert_eq!(
        v.at(&["boot", "systemd_boot", "loader_conf", "default"])
            .and_then(Value::as_str),
        Some("Pop_OS-current"),
        "the corpus changed"
    );
    for extra in [
        &[][..],
        &["--removable"],
        &["--no-nvram"],
        &["--reformat", "/=xfs"],
    ] {
        let b = built_from(&j, extra);
        assert!(b.problems.is_empty(), "{extra:?}: {:?}", b.problems);
        let cmds: Vec<&Cmd> = b
            .stage(Stage::Boot)
            .iter()
            .chain(b.stage(Stage::Close))
            .collect();
        let bootctl: Vec<&[String]> = cmds
            .iter()
            .filter(|c| c.shell().contains("bootctl"))
            .map(|c| c.argv.as_slice())
            .collect();
        assert_eq!(
            bootctl,
            [[
                "chroot",
                "/mnt/bko-target",
                "bootctl",
                "install",
                "--no-variables"
            ]],
            "{extra:?}"
        );
        let mut named: Vec<&Cmd> = Vec::new();
        for c in cmds {
            let s = c.shell().to_ascii_lowercase();
            assert!(
                !["loader.conf", "loader/", "/loader", "kernelstub"]
                    .iter()
                    .any(|x| s.contains(x)),
                "{extra:?}: {s}"
            );
            assert!(c.write.is_none(), "{extra:?}: {s}");
            if s.contains("boot/efi") {
                named.push(c);
            }
        }
        assert!(
            named.len() == 1
                && named[0].argv[4].starts_with(SELINUX_SETFILES_GATE)
                && named[0].argv[4].contains(r#"setfiles -r "$r" "$f" "$r"/boot/efi; "#),
            "{extra:?}: {}",
            named.iter().map(|c| c.shell()).collect::<String>()
        );
    }
}

/// The mount points the mount stage made, hidden from the restore under
/// their mounts (`BackShot1`, Leap 16: `unlabeled_t` /usr/local and /var at
/// early boot): each filesystem holding some is bound alone under
/// RUN_DIR/mount-points, and setfiles -r labels them at their logical
/// paths, nested ones (/var/lib/x on /var) from /var's bind; none on a
/// filesystem without xattrs, nor under the chroot's own /run.
#[test]
fn mount_points_under_mounts_are_labelled() {
    let script = |boot_ty: &str| {
        let sub = |file: &str, vol: &str| {
            format!(
                r#"{{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "{file}", "type": "btrfs", "options": "subvol={vol}", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            )
        };
        let extra = [
            sub("/var/lib/x", "@x"),
            sub("/usr/local", "@usr_local"),
            sub("/var", "@var"),
            sub("/boot/grub", "@grub"),
            sub("/run/x", "@run_x"),
        ]
        .concat();
        let j = sample::bios_mbr()
            .replace(
                r#""file": "/boot", "type": "ext4""#,
                &format!(r#""file": "/boot", "type": "{boot_ty}""#),
            )
            .replace(r#""fstab": ["#, &format!(r#""fstab": [{extra}"#));
        let b = built_from(&j, &[]);
        let c = b
            .stage(Stage::Boot)
            .iter()
            .find(|c| c.argv.last().is_some_and(|a| a.contains("/mount-points")))
            .cloned();
        let umount = b.stage(Stage::Boot).iter().position(|c| {
            c.argv
                .starts_with(&["umount".to_string(), "--recursive".to_string()])
        });
        let at = b
            .stage(Stage::Boot)
            .iter()
            .position(|c| c.argv.last().is_some_and(|a| a.contains("/mount-points")));
        assert!(at < umount, "labelled while /proc and /run are still bound");
        let c = c.expect("a mount point label command");
        assert_eq!(c.argv[..4], ["chroot", "/mnt/bko-target", "sh", "-c"]);
        c.argv[4].clone()
    };
    let s = script("ext4");
    assert!(s.starts_with(SELINUX_SETFILES_GATE), "{s}");
    let want = format!(
        "r={RUN_DIR}/mount-points; {}",
        concat!(
            r#"mkdir -p "$r" && mount --bind / "$r" || exit 1; setfiles -r "$r" "$f" "$r"/boot "$r"/usr/local "$r"/var; s=$?; umount "$r"; [ $s = 0 ] || exit $s"#,
            r#"; mkdir -p "$r"/boot && mount --bind /boot "$r"/boot || exit 1; setfiles -r "$r" "$f" "$r"/boot/grub; s=$?; umount "$r"/boot; [ $s = 0 ] || exit $s"#,
            r#"; mkdir -p "$r"/var && mount --bind /var "$r"/var || exit 1; setfiles -r "$r" "$f" "$r"/var/lib/x; s=$?; umount "$r"/var; [ $s = 0 ] || exit $s"#,
        )
    );
    assert!(s.ends_with(&want), "{s}");
    assert!(
        !s.contains("--rbind") && !s.contains(" -R") && !s.contains("/run/x"),
        "{s}"
    );
    // /boot an ESP (vfat): /boot itself is labelled on /, nothing under it.
    let s = script("vfat");
    assert!(
        s.contains(r#"setfiles -r "$r" "$f" "$r"/boot "$r"/usr/local "$r"/var;"#)
            && !s.contains("/boot/grub")
            && !s.contains("mount --bind /boot"),
        "{s}"
    );
}

/// FAT's local-time stamps (`BackShot1` artix-20261123-102328: Artix's
/// hwclock --systz left `sys_tz` at -60, and boot/intel-ucode.img came
/// back an hour early): the dump's `sys_tz` as `time_offset`=, or the
/// source mount's own `tz=/time_offset`=, never over fstab's own.
#[test]
fn fat_time_options() {
    assert_eq!(fat_time_option("defaults", None, None), None);
    assert_eq!(
        fat_time_option("defaults", None, Some(0)).as_deref(),
        Some("tz=UTC")
    );
    assert_eq!(
        fat_time_option("umask=0077", None, Some(-60)).as_deref(),
        Some("time_offset=60")
    );
    assert_eq!(
        fat_time_option(
            "defaults",
            Some("rw,relatime,rw,fmask=0022,dmask=0022,codepage=437"),
            Some(300)
        )
        .as_deref(),
        Some("time_offset=-300")
    );
    assert_eq!(
        fat_time_option(
            "defaults",
            Some("rw,relatime,rw,fmask=0022,tz=UTC,errors=remount-ro"),
            Some(-60)
        )
        .as_deref(),
        Some("tz=UTC")
    );
    assert_eq!(
        fat_time_option(
            "defaults",
            Some("rw,relatime,rw,time_offset=-120,errors=remount-ro"),
            None
        )
        .as_deref(),
        Some("time_offset=-120")
    );
    assert_eq!(
        fat_time_option("umask=0077,tz=UTC", Some("rw,tz=UTC"), Some(-60)),
        None
    );
    assert_eq!(fat_time_option("time_offset=30", None, Some(-60)), None);
    // More than a day: vfat would refuse the mount.
    assert_eq!(fat_time_option("defaults", None, Some(-1500)), None);

    // fstab's type for /boot, the source's running /boot's fstype.
    let plan_ty = |ty: &str, live_ty: &str, sys_tz: Option<i64>, live: &str| {
        let mut j = sample::bios_mbr()
            .replace(r#""file": "/boot", "type": "ext4", "options": "defaults""#, &format!(r#""file": "/boot", "type": "{ty}", "options": "umask=0077""#))
            .replace(r#""mounts": [],"#, &format!(r#""mounts": [{{"target": "/boot", "source": "/dev/vda1", "fstype": "{live_ty}", "root": "/", "options": "rw,relatime", "super_options": "{live}"}}],"#));
        if let Some(m) = sys_tz {
            j = j.replace(
                r#""crypttab": null,"#,
                &format!(r#""crypttab": null, "sys_tz_minuteswest": {m},"#),
            );
        }
        let b = built_from(&j, &[]);
        let c = b
            .stage(Stage::Mount)
            .iter()
            .find(|c| {
                c.argv.first().map(String::as_str) == Some("mount")
                    && c.argv.last().map(String::as_str) == Some("/mnt/bko-target/boot")
            })
            .cloned()
            .expect("the /boot mount");
        (c.argv[2..5].join(" "), c.why.unwrap_or_default())
    };
    let plan = |sys_tz: Option<i64>, live: &str| plan_ty("vfat", "vfat", sys_tz, live);
    let plain = "rw,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro";
    assert_eq!(plan(None, plain).0, "vfat -o umask=0077");
    let (o, why) = plan(Some(0), plain);
    assert_eq!(o, "vfat -o umask=0077,tz=UTC");
    assert!(
        why.contains("whatever the rescue's kernel time zone"),
        "{why}"
    );
    let (o, why) = plan(Some(-60), plain);
    assert_eq!(o, "vfat -o umask=0077,time_offset=60");
    assert!(why.contains("sys_tz tz_minuteswest -60"), "{why}");
    assert_eq!(
        plan(Some(300), plain).0,
        "vfat -o umask=0077,time_offset=-300"
    );
    let (o, why) = plan(Some(-60), "rw,fmask=0022,tz=UTC");
    assert_eq!(o, "vfat -o umask=0077,tz=UTC");
    assert!(why.contains("as the source's /boot was mounted"), "{why}");
    assert_eq!(
        plan(None, "rw,time_offset=120").0,
        "vfat -o umask=0077,time_offset=120"
    );
    // fstab's auto: by what the source had mounted there.
    assert_eq!(
        plan_ty("auto", "vfat", Some(-60), plain).0,
        "auto -o umask=0077,time_offset=60"
    );
    assert_eq!(
        plan_ty("auto", "ext4", Some(-60), "rw").0,
        "auto -o umask=0077"
    );
    assert_eq!(
        plan_ty("ext4", "ext4", Some(-60), "rw").0,
        "ext4 -o umask=0077"
    );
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
    let (img, fb) = (r.join("boot/initramfs-linux.img"), r.join("boot/initramfs-linux-fallback.img"));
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
    let lsinitrd = |listing: &str| format!("[ \"$1\" = -f ] && {{ touch \"$R/asked-f\"; exit 1; }}\ncat <<'EOF'\n{listing}EOF\n");
    // dracut: its arguments and the drop-in printed, the image (the first
    // non-option argument) written.
    let dracut = "echo \"dracut $*\"; [ ! -e \"$R/etc/dracut.conf.d/zz-bko-holt-keep.conf\" ] || cat \"$R/etc/dracut.conf.d/zz-bko-holt-keep.conf\"; \
                  for a; do case $a in -*) ;; *) echo new > \"$a\"; exit 0 ;; esac; done\n"
        .to_string();
    let bin = fakes(t.path(), &[("dracut", dracut.clone()), ("lsinitrd", lsinitrd(&listing))]);
    // No hook script, one kernel (and an extramodules dir without kernel/).
    old(&img);
    old(&fb);
    old(&vmlinuz);
    std::fs::create_dir_all(&confd).unwrap();
    touch(&r, &[format!("lib/modules/{k}/kernel/fs/xfs/xfs.ko.zst"), "lib/modules/extramodules-6.18/x.ko".into()]);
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
        let st = std::process::Command::new("chmod").args(["755"]).arg(&hook).status().unwrap();
        assert!(st.success());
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
    let bare = fakes(t.path(), &[("dracut", dracut.clone()), ("lsinitrd", "exit 1".into())]);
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
    assert!(conf.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink()));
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
        &[("dracut", dracut.clone()), ("lsinitrd", lsinitrd(&listing.replace(&format!("lib/modules/{k}/kernel/drivers/gone.ko.zst"), &bad)))],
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
            assert_eq!(o.status.code(), Some(143), "{sh:?}: {}", String::from_utf8_lossy(&o.stderr));
            assert_eq!(String::from_utf8_lossy(&o.stdout), format!("hook\n{keep}"), "{sh:?}");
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
            assert_eq!(o.status.code(), Some(0), "{tool} {sh:?}: {}", String::from_utf8_lossy(&o.stderr));
            assert_eq!(String::from_utf8_lossy(&o.stdout), format!("hook\n{keep}"), "{tool} {sh:?}");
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
    assert_eq!(run_script(&script, &bin, &r, &tmp, None).status.code(), Some(5));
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
        (text(b.stage(Stage::Boot)), b.notes.join("\n"), b.problems.clone())
    };
    for generator in ["dracut", "mkinitcpio"] {
        let (t, n, p) = plan(generator);
        assert!(p.is_empty(), "{generator}: {p:?}");
        assert!(
            t.contains(&format!("chroot /mnt/bko-target sh -c {}\n", shell_quote(KAOS_DRACUT))),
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
        assert!(n.contains("Limine: its EFI binary and limine.conf came back with the ESP; nothing to install"), "{n}");
    }
}

/// `PikaOS` (docs/design/pikaos.md): booster's image remade for each
/// kernel; rEFInd kept as restored, with only its boot entry made, and
/// `refind_linux.conf`'s UUIDs checked against the layout.
#[test]
fn pikaos_booster_and_refind() {
    let plan = |via_shim: bool, options: &str| {
        let j = sample::bios_mbr()
            .replace(r#""id": "debian", "version_id": "13""#, r#""id": "pika", "version_id": "4""#)
            .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
            .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, &format!(r#""loader": {{"name": "refind", "firmware": "uefi", "via_shim": {via_shim}, "package": "refind"}}"#))
            .replace(
                r#""efi": null,"#,
                &format!(
                    r#""efi": {{"boot_current": "0001", "boot_order": ["0001"], "entries": [{{"number": "0001", "description": "rEFInd Boot Manager", "file": "\\EFI\\refind\\refind_x64.efi", "partition": {{"device": "vda1"}}}}]}},
                           "esps": [{{"device": "vda1", "mounted_at": "/boot/efi", "contents": {{"files": [{{"path": "EFI/refind/refind_x64.efi"}}, {{"path": "EFI/BOOT/bootx64.efi"}}]}}}}],
                           "initramfs": {{"generator": "booster", "booster": {{"conf": "/etc/booster.yaml", "universal": false}}}}, "packages": {{"booster": "0.12.1", "refind": "0.14.2"}},
                           "refind": {{"linux_conf": {{"path": "/boot/refind_linux.conf", "lines": [{{"title": "Boot with standard options", "options": "{options}"}}]}}}},"#
                ),
            );
        let b = built_from(&j, &[]);
        (
            text(b.stage(Stage::Boot)),
            b.notes.join("\n"),
            b.problems.clone(),
        )
    };
    let good = "nowatchdog rootflags=rw,relatime root=UUID=b7b7b7b7-0000-4000-8000-000000000003 quiet splash ---";
    let (t, n, p) = plan(false, good);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(t.matches("booster build").count(), 1, "{t}");
    assert!(t.contains(r#"chroot /mnt/bko-target sh -c 'n=0; for k in /lib/modules/*; do [ -d "$k/kernel" ] || continue; k=${k##*/}; booster build --force --kernel-version "$k" "/boot/booster.img-$k" || exit; n=$((n + 1)); done; [ "$n" -gt 0 ]'"#), "{t}");
    assert!(
        !t.contains("update-initramfs") && !t.contains("refind-install") && !t.contains("grub"),
        "{t}"
    );
    assert!(t.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'rEFInd Boot Manager' --loader '\\EFI\\refind\\refind_x64.efi'\n"), "{t}");
    assert!(n.contains("rEFInd: its EFI files, drivers, theme and refind.conf came back with the ESP, and refind_linux.conf with /boot; nothing to install"), "{n}");
    // A UUID the layout doesn't make, as root= and as the LUKS one.
    let (_, _, p) = plan(
        false,
        "rd.luks.name=1111aaaa-2222-4333-8444-555566667777=crypt_root rd.luks.options=discard root=UUID=DEADBEEF-0000-4000-8000-000000000009 quiet",
    );
    assert_eq!(
        p,
        vec![
            "rEFInd: /boot/refind_linux.conf has rd.luks.name=1111aaaa-2222-4333-8444-555566667777, which no filesystem or LUKS container in the layout has; the restored system couldn't find it at boot",
            "rEFInd: /boot/refind_linux.conf has root=DEADBEEF-0000-4000-8000-000000000009, which no filesystem or LUKS container in the layout has; the restored system couldn't find it at boot",
        ]
    );
    // The same UUID in another case is the same UUID; LUKS's by UUID= too.
    let (_, _, p) = plan(
        false,
        "rd.luks.name=UUID=5E5E5E5E-0000-4000-8000-000000000002=crypt_root root=UUID=B7B7B7B7-0000-4000-8000-000000000003",
    );
    assert!(p.is_empty(), "{p:?}");
    // Through shim: refused by name, nothing kept quietly.
    let (_, n, p) = plan(true, good);
    assert_eq!(
        p,
        vec![
            "rEFInd through shim (Secure Boot): bko-holt load keeps only an unsigned rEFInd's files, and doesn't support it"
        ]
    );
    assert!(!n.contains("rEFInd: its EFI files"), "{n}");
}

/// NixOS on UEFI (`BackShot1`'s Thinkpad, NixOS 26.05): bootctl and
/// grub-install are only on PATH through /run/current-system, which the
/// chroot hasn't; the ESP came back with the loader, its entries and
/// every generation's files.  Only the NVRAM entry is made.
#[test]
fn nixos_uefi_runs_nothing_in_the_chroot() {
    let plan = |loader: &str, file: &str, esp_files: &str, extra: &[&str]| {
        let j = sample::bios_mbr()
            .replace(r#""id": "debian", "version_id": "13""#, r#""id": "nixos", "version_id": "26.05""#)
            .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
            .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, &format!(r#""loader": {{"name": "{loader}", "firmware": "uefi", "via_shim": false}}"#))
            .replace(r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#, r#""grub": {"dir": "/boot/grub", "debconf": null}"#)
            .replace(
                r#""efi": null,"#,
                &format!(
                    r#""efi": {{"boot_current": "0001", "boot_order": ["0001"], "entries": [{{"number": "0001", "description": "Linux Boot Manager", "file": "{}", "partition": {{"device": "vda1"}}}}]}},
                           "esps": [{{"device": "vda1", "mounted_at": "/boot", "contents": {{"files": [{esp_files}]}}}}],"#,
                    file.replace('\\', "\\\\")
                ),
            );
        let b = built_from(&j, extra);
        (
            text(b.stage(Stage::Boot)),
            b.notes.join("\n"),
            b.problems.clone(),
        )
    };
    let sd_files = r#"{"path": "EFI/systemd/systemd-bootx64.efi"}, {"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "loader/loader.conf"}, {"path": "loader/entries/nixos-generation-1.conf"}"#;
    let (t, n, p) = plan(
        "systemd-boot",
        r"\EFI\systemd\systemd-bootx64.efi",
        sd_files,
        &[],
    );
    assert!(p.is_empty(), "{p:?}");
    assert!(
        !t.contains("bootctl") && !t.contains("gen-systemd-boot") && !t.contains("kernel-install"),
        "{t}"
    );
    assert!(
        !t.lines()
            .any(|l| l.starts_with("chroot ") || l.contains("; chroot ")),
        "{t}"
    );
    assert!(t.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Linux Boot Manager' --loader '\\EFI\\systemd\\systemd-bootx64.efi'\n"), "{t}");
    assert!(n.contains("NixOS: systemd-boot, its loader entries and every generation's kernel and initrd came back with the ESP; only the boot entry is made"), "{n}");
    assert!(!n.contains("/boot/kernels"), "{n}");
    assert!(!t.contains("BOOTX64"), "{t}");
    // --removable: the fallback copy, made outside the chroot unless there.
    let (t, _, _) = plan(
        "systemd-boot",
        r"\EFI\systemd\systemd-bootx64.efi",
        sd_files,
        &["--removable"],
    );
    assert!(t.contains("[ -e /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI ] || { mkdir -p /mnt/bko-target/boot/EFI/BOOT && cp /mnt/bko-target/boot/EFI/systemd/systemd-bootx64.efi /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI; }"), "{t}");
    // --no-nvram: no entry either.
    let (t, _, _) = plan(
        "systemd-boot",
        r"\EFI\systemd\systemd-bootx64.efi",
        sd_files,
        &["--no-nvram"],
    );
    assert!(!t.contains("efibootmgr"), "{t}");
    // UEFI GRUB: neither grub-install nor grub-mkconfig.
    let grub_files = r#"{"path": "EFI/NixOS-boot/grubx64.efi"}"#;
    let (t, n, p) = plan(
        "grub",
        r"\EFI\NixOS-boot\grubx64.efi",
        grub_files,
        &["--removable"],
    );
    assert!(p.is_empty(), "{p:?}");
    assert!(
        !t.contains("grub-install") && !t.contains("grub-mkconfig") && !t.contains("update-grub"),
        "{t}"
    );
    assert!(
        !t.lines()
            .any(|l| l.starts_with("chroot ") || l.contains("; chroot ")),
        "{t}"
    );
    assert!(
        t.contains("--label 'Linux Boot Manager' --loader '\\EFI\\NixOS-boot\\grubx64.efi'\n"),
        "{t}"
    );
    assert!(t.contains("cp /mnt/bko-target/boot/EFI/NixOS-boot/grubx64.efi /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI"), "{t}");
    assert!(
        n.contains("NixOS: UEFI GRUB's EFI image and grub.cfg came back"),
        "{n}"
    );
}

/// GRUB's environment block in btrfs's reserved area (openSUSE's
/// `env_block=512+1)`: written again after mkfs.btrfs, the source's
/// variables in it, to the device that had it; none when the dump has
/// none.
#[test]
fn btrfs_grub_env_block() {
    let j = sample::bios_mbr().replace(r#""content": {"type": "btrfs", "usage": "filesystem","#, r#""content": {"type": "btrfs", "usage": "filesystem", "grub_env_block": {"next_entry": "1"},"#);
    assert_ne!(j, sample::bios_mbr());
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let block = format!(
        "# GRUB Environment Block\nnext_entry=1\n{}",
        "#".repeat(512 - 38)
    );
    let dd = format!(
        "# GRUB's environment block in btrfs's reserved area (grubenv's env_block=512+1), as the source's: mkfs.btrfs zeroed it\n\
                          dd of=/dev/vdb3 bs=512 seek=512 count=1 iflag=fullblock conv=notrunc,fsync status=none <<'EOF'\n{block}\nEOF\n"
    );
    let at = f.find(&dd).unwrap_or_else(|| panic!("{f}"));
    assert!(
        f.find("mkfs.btrfs").unwrap() < at && at < f.find("subvolume create").unwrap_or(usize::MAX),
        "{f}"
    );
    let c = b
        .stage(Stage::Format)
        .iter()
        .find(|c| {
            c.argv.first().is_some_and(|a| a == "dd") && c.argv.iter().any(|a| a == "seek=512")
        })
        .unwrap();
    assert_eq!(c.stdin.as_deref().map(str::len), Some(512));
    // An empty one: the signature and padding.
    let e = grub_env_block("/dev/vdb3", &crate::json::parse("{}").unwrap()).unwrap();
    assert_eq!(
        e.stdin.unwrap(),
        format!("# GRUB Environment Block\n{}", "#".repeat(512 - 25))
    );
    // More than a sector: refused by name.
    let big = crate::json::parse(&format!(r#"{{"x": "{}"}}"#, "y".repeat(600))).unwrap();
    assert!(
        grub_env_block("/dev/vdb3", &big)
            .unwrap_err()
            .contains("more than its 512")
    );
    // None in the dump: nothing written.
    assert!(!text(built(&[]).stage(Stage::Format)).contains("seek=512"));
}

/// The resume device kept where the boot stage remakes the initramfs
/// with a generator that picks it from this machine's swap: an
/// initramfs-tools source with RESUME unset or auto and a swap device,
/// and `EndeavourOS`'s dracut-rebuild with one.
#[test]
fn initramfs_resume_kept() {
    let it = |extra: &str| {
        sample::bios_mbr().replace(
            r#""efi": null,"#,
            &format!(r#""efi": null, "initramfs": {{"generator": "initramfs-tools"{extra}}},"#),
        )
    };
    let wrapped = format!(
        "chroot /mnt/bko-target sh -c {}\n",
        shell_quote(UPDATE_INITRAMFS_RESUME)
    );
    let plain = "chroot /mnt/bko-target update-initramfs -u -k all\n";
    for (extra, want) in [
        ("", &wrapped),
        (r#", "resume": null"#, &wrapped),
        (r#", "resume": "auto""#, &wrapped),
        (
            r#", "resume": "UUID=5e5e5e5e-0000-4000-8000-000000000002""#,
            &plain.to_string(),
        ),
        (r#", "resume": "none""#, &plain.to_string()),
    ] {
        let bt = text(built_from(&it(extra), &[]).stage(Stage::Boot));
        assert!(bt.contains(want.as_str()), "{extra}: {bt}");
    }
    // A swap file, or no swap: nothing for the hook to pick.
    let file = it("").replace(
        r#""spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none""#,
        r#""spec": "/swap.img", "file": "none""#,
    );
    assert!(text(built_from(&file, &[]).stage(Stage::Boot)).contains(plain));
    let eos = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "endeavouros""#)
        .replace(r#""efi": null,"#, r#""efi": null, "initramfs": {"generator": "dracut"}, "packages": {"eos-dracut": "1.7-1"},"#);
    assert!(
        text(built_from(&eos, &[]).stage(Stage::Boot)).contains(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(DRACUT_REBUILD_RESUME)
        ))
    );
    let eos = eos.replace(
        r#""spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none""#,
        r#""spec": "/swap/swapfile", "file": "none""#,
    );
    assert!(
        text(built_from(&eos, &[]).stage(Stage::Boot))
            .contains("chroot /mnt/bko-target dracut-rebuild\n")
    );
}

/// `luks_keyfile` with the swap in a LUKS1 container of its own, in
/// crypttab as Calamares names it (Linux Lite 8.2's layout), and
/// initramfs-tools's generator (EXTRA after it).
fn luks_swap(generator: &str, extra: &str) -> String {
    let swap = r#"{"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#;
    let name = "luks-c5c5c5c5-0000-4000-8000-000000000005";
    let j = sample::luks_keyfile()
        .replacen(
            swap,
            r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "c5c5c5c5-0000-4000-8000-000000000005", "label": null, "version": "1"}"#,
            1,
        )
        .replacen(
            r#""dm_devices": ["#,
            &format!(
                r#""dm_devices": [{{"name": "dm-2", "kind": "dm", "size_bytes": 1997586432, "slaves": ["vda2"], "holders": [], "content": {swap},
                   "dm": {{"dm_name": "{name}", "mapper_path": "/dev/mapper/{name}", "target": "crypt", "crypt_type": "LUKS1"}}}},"#
            ),
            1,
        )
        .replacen(
            r#""crypttab": ["#,
            &format!(
                r#""crypttab": [{{"name": "{name}", "device": "UUID=c5c5c5c5-0000-4000-8000-000000000005", "key_file": null, "options": ["luks"], "resolves_to": "vda2"}}, "#
            ),
            1,
        )
        .replacen(
            r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
            &format!(
                r#"{{"spec": "/dev/mapper/{name}", "file": "none", "type": "swap", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "dm-2"}}"#
            ),
            1,
        )
        .replacen(
            r#""efi": null,"#,
            &format!(r#""efi": null, "initramfs": {{"generator": "{generator}"{extra}}},"#),
            1,
        );
    assert_eq!(j.matches(name).count(), 4, "{j}");
    j
}

/// An initramfs-tools source whose swap is in a LUKS container of its own
/// (Linux Lite 8.2 on g3, 2026-12-19): the boot stage's update-initramfs
/// runs inside `CRYPT_SWAPS_VIEW`, given the container's crypttab name,
/// with or without `UPDATE_INITRAMFS_RESUME`; the plan says why.  No such
/// container, or another generator: the command as it was.
#[test]
fn initramfs_tools_keeps_a_luks_swaps_line() {
    let name = "luks-c5c5c5c5-0000-4000-8000-000000000005";
    let view = |inner: &str| {
        format!(
            "sh -c {} sh /mnt/bko-target {name} -- {inner}\n",
            shell_quote(CRYPT_SWAPS_VIEW)
        )
    };
    let resume = format!(
        "chroot /mnt/bko-target sh -c {}",
        shell_quote(UPDATE_INITRAMFS_RESUME)
    );
    let plain = "chroot /mnt/bko-target update-initramfs -u -k all";
    for (extra, inner) in [
        ("", resume.as_str()),
        (r#", "resume": "auto""#, resume.as_str()),
        (r#", "resume": "none""#, plain),
        (
            r#", "resume": "UUID=5e5e5e5e-0000-4000-8000-000000000002""#,
            plain,
        ),
    ] {
        let b = built_from(&luks_swap("initramfs-tools", extra), &[]);
        let bt = text(b.stage(Stage::Boot));
        let want = view(inner);
        let at = bt.find(&want).unwrap_or_else(|| panic!("{extra}: {bt}"));
        assert!(
            bt[..at].ends_with("# a remade image set without that line is a warning\n"),
            "{extra}: {bt}"
        );
        assert!(
            bt.contains(&format!("# initramfs-tools: {name} (LUKS, a swap, in crypttab): cryptsetup's hook gives an image the resume device's line in cryptroot/crypttab, from RESUME, else from /proc/swaps")),
            "{bt}"
        );
        // Once, and its warnings reach the terminal.
        assert_eq!(bt.matches("update-initramfs -u -k all").count(), 1, "{bt}");
        let c = b
            .stage(Stage::Boot)
            .iter()
            .find(|c| c.argv.get(2).is_some_and(|a| a == CRYPT_SWAPS_VIEW))
            .unwrap();
        assert!(c.warns);
        assert!(!c.key_step);
    }
    // No LUKS swap: the commands are today's (initramfs_resume_kept).
    let keyfile = sample::luks_keyfile().replacen(
        r#""efi": null,"#,
        r#""efi": null, "initramfs": {"generator": "initramfs-tools"},"#,
        1,
    );
    let bt = text(built_from(&keyfile, &[]).stage(Stage::Boot));
    assert!(bt.contains(&format!("{resume}\n")), "{bt}");
    assert!(!bt.contains("CRYPT") && !bt.contains("/proc/swaps"), "{bt}");
    // The swap LV of LVM on LUKS: its container is the PV's, not a swap.
    let lvm = sample::fittable_lvm(true).replacen(
        r#""efi": null,"#,
        r#""efi": null, "initramfs": {"generator": "initramfs-tools"},"#,
        1,
    );
    assert!(!text(built_from(&lvm, &[]).stage(Stage::Boot)).contains("/proc/swaps"));
    // dracut's hosts don't run cryptsetup's hook.
    for g in ["dracut", "booster", "mkinitcpio"] {
        let bt = text(built_from(&luks_swap(g, ""), &[]).stage(Stage::Boot));
        assert!(!bt.contains("/proc/swaps"), "{g}: {bt}");
    }
}

#[test]
fn partition_script() {
    let b = built(&[]);
    let t = text(b.stage(Stage::Partition));
    assert!(t.contains("wipefs --all /dev/vdb\n"), "{t}");
    assert!(t.contains("label: dos\nlabel-id: 0x1f2e3d4c\n"), "{t}");
    assert!(
        t.contains("/dev/vdb1 : start=2048, size=1953792, type=83, bootable\n"),
        "{t}"
    );
    assert!(
        t.contains("/dev/vdb3 : start=5861376, size=27693056, type=83\n"),
        "{t}"
    );
    assert!(t.ends_with("udevadm settle\n"));
}

/// The (seek, count) in sectors of each dd of `dev` the commands make.
fn dds(cmds: &[Cmd], dev: &str) -> Vec<(u64, u64)> {
    let arg = |c: &Cmd, k: &str| {
        c.argv
            .iter()
            .find_map(|a| a.strip_prefix(k))
            .map(|v| v.parse::<u64>().unwrap())
    };
    cmds.iter()
        .filter(|c| {
            c.argv.first().map(String::as_str) == Some("dd")
                && c.argv.contains(&format!("of={dev}"))
        })
        .map(|c| (arg(c, "seek=").unwrap_or(0), arg(c, "count=").unwrap()))
        .collect()
}

/// The disk's first 4 MiB and last 1 MiB, then each new partition's,
/// all after wipefs (whose `O_EXCL` open refuses a busy disk) and before
/// sfdisk writes the table, so nothing old is on a partition when the
/// kernel first shows it, let alone when assemble or format writes to it.
#[test]
fn partition_zeroes_the_disk_then_each_new_partition() {
    let b = built(&[]);
    let cmds = b.stage(Stage::Partition);
    let t = text(cmds);
    let at = |needle: &str| {
        t.find(needle)
            .unwrap_or_else(|| panic!("{needle:?} not in:\n{t}"))
    };
    let order = [
        "wipefs --all /dev/vdb\n",
        "dd if=/dev/zero of=/dev/vdb bs=1M count=4 conv=fsync\n",
        "sh -c 'n=$(blockdev --getsz /dev/vdb) && dd if=/dev/zero of=/dev/vdb bs=512 seek=$((n - 2048)) count=2048 conv=fsync'\n",
        "# vda1: its first 4 MiB and its last 1 MiB\ndd if=/dev/zero of=/dev/vdb bs=512 seek=2048 count=8192 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=1953792 count=2048 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=1955840 count=8192 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=5859328 count=2048 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=5861376 count=8192 conv=fsync\n",
        "dd if=/dev/zero of=/dev/vdb bs=512 seek=33552384 count=2048 conv=fsync\n",
        "udevadm settle\nsfdisk ",
    ];
    for w in order.windows(2) {
        assert!(at(w[0]) < at(w[1]), "{:?} before {:?}:\n{t}", w[0], w[1]);
    }
    // Each partition's ranges lie inside it, on the disk's node (never
    // a partition's, which the kernel may still have from the old table).
    let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
    let parts = &l.disks[0].parts;
    let zs = dds(cmds, "/dev/vdb");
    assert_eq!(zs.len(), 1 + 2 * parts.len(), "{zs:?}");
    for &(seek, count) in &zs[1..] {
        assert!(
            parts
                .iter()
                .any(|p| seek >= p.start_lba && seek + count <= p.start_lba + p.sectors),
            "{seek}+{count} isn't inside a partition"
        );
    }
    assert!(
        !cmds.iter().any(|c| c
            .argv
            .iter()
            .any(|a| a.starts_with("of=/dev/vdb") && a != "of=/dev/vdb")),
        "{t}"
    );
    // Nothing later zeroes: assemble and format write to what's clean.
    for s in [Stage::Assemble, Stage::Format, Stage::Mount, Stage::Boot] {
        assert!(
            !text(b.stage(s)).contains("if=/dev/zero"),
            "{}",
            text(b.stage(s))
        );
    }
}

/// A partition inside the disk's first 4 MiB (a 1 MiB BIOS boot) is
/// zeroed by the disk's own; one smaller than 5 MiB is zeroed whole; on
/// 4096-byte sectors the counts are the disk's sectors.
#[test]
fn partition_zeroes_small_partitions_whole() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/rocky10-lvm/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &[]);
    let zs = dds(b.stage(Stage::Partition), "/dev/vdb");
    // vda1 is sectors 2048-4095: no dd of its own.
    assert!(!zs.iter().any(|&(s, _)| s == 2048), "{zs:?}");
    assert!(zs.contains(&(4096, 8192)), "{zs:?}");
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let d = l.disk("vda").unwrap();
    let mut d4 = d.clone();
    d4.sector_size = 4096;
    d4.parts = vec![
        Part {
            start_lba: 256,
            sectors: 1024,
            ..d.parts[1].clone()
        },
        Part {
            start_lba: 2048,
            sectors: 1280,
            ..d.parts[1].clone()
        },
    ];
    let z4 = dds(&zero_parts(&d4, "/dev/vdb"), "/dev/vdb");
    // The first is 4 MiB (from 1 MiB in): all of it.  The second is 5 MiB:
    // its first 4 and its last 1.
    assert_eq!(z4, vec![(256, 1024), (2048, 1024), (3072, 256)]);
}

/// Only the disks the plan maps are zeroed: a layout's other disk,
/// mapped nowhere, is touched by nothing.
#[test]
fn partition_zeroes_only_mapped_disks() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-stack/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &[]);
    let cmds = b.stage(Stage::Partition);
    let zeroed: Vec<&String> = cmds
        .iter()
        .filter(|c| c.argv.first().map(String::as_str) == Some("dd"))
        .flat_map(|c| c.argv.iter().filter(|a| a.starts_with("of=")))
        .collect();
    assert!(
        !zeroed.is_empty() && zeroed.iter().all(|a| *a == "of=/dev/vdb"),
        "{zeroed:?}"
    );
    let t = text(cmds);
    assert_eq!(t.matches("blockdev --getsz").count(), 1, "{t}");
}

#[test]
fn filesystems() {
    let b = built(&[]);
    let t = text(b.stage(Stage::Format));
    assert!(t.contains("mke2fs -F -q -t ext4 -O none,has_journal,ext_attr,resize_inode,dir_index,filetype,extent,64bit,flex_bg,sparse_super,large_file,huge_file,dir_nlink,extra_isize,metadata_csum -U 0b0e2c6e-1111-4222-8333-444455556666"), "{t}");
    assert!(!t.contains("needs_recovery"));
    assert!(
        t.contains("-E hash_seed=9a6c1c0e-aaaa-4bbb-8ccc-dddddddddddd /dev/vdb1"),
        "{t}"
    );
    assert!(t.contains("tune2fs -r 12211 /dev/vdb1\n"), "{t}");
    assert!(!t.contains(" -m 5"), "{t}");
    assert!(
        t.contains("mkswap -U 5e5e5e5e-0000-4000-8000-000000000002 --pagesize 4096 /dev/vdb2"),
        "{t}"
    );
    assert!(t.contains("mkfs.btrfs -f -O extref,skinny-metadata,no-holes,^raid56,^raid1c34,^zoned,^squota,free-space-tree,block-group-tree -U b7b7b7b7-0000-4000-8000-000000000003 --csum crc32c -n 16384 -s 4096 -d single -m dup /dev/vdb3"), "{t}");
    assert!(
        t.contains(&format!(
            "btrfs subvolume create {RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003/@rootfs"
        )),
        "{t}"
    );
    assert!(t.contains(&format!("btrfs property set {RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003/@rootfs compression zstd")), "{t}");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// The sample's swap as Ubuntu's installer encrypts it (26.10, ZFS +
/// encryption): plain dm-crypt dm-0 on vda2, which holds no header, and
/// crypttab's `dm_crypt-0 PARTUUID=... /dev/urandom ...,plain,swap`,
/// fstab naming the mapping.  crypttab makes it at every boot with a
/// random key and mkswaps it: load makes the partition and nothing on
/// it, adds no keyslot, and notes it.  With a real key file it stays a
/// Problem, as does a LUKS one's `swap` option (no PLAIN).
#[test]
fn plain_dm_crypt_swap_with_a_random_key_is_left_to_crypttab() {
    let layout = |key: &str, crypt_type: &str| {
        sample::bios_mbr()
            .replace(
                r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                r#""content": null"#,
            )
            .replace(
                r#""dm_devices": []"#,
                &format!(
                    r#""dm_devices": [{{"name": "dm-0", "kind": "dm", "size_bytes": 1999634432, "slaves": ["vda2"], "holders": [],
                            "content": {{"type": "swap", "usage": "other", "uuid": "de0ff632-a412-4f03-bc76-41b6f2566ced", "label": "dm_crypt-0", "version": "1"}},
                            "dm": {{"dm_name": "dm_crypt-0", "dm_uuid": "CRYPT-{crypt_type}-dm_crypt-0", "mapper_path": "/dev/mapper/dm_crypt-0", "target": "crypt", "crypt_type": "{crypt_type}"}}}}]"#
                ),
            )
            .replace(
                r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                r#"{"spec": "/dev/disk/by-id/dm-uuid-CRYPT-PLAIN-dm_crypt-0", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "dm-0"}"#,
            )
            .replace(
                r#""crypttab": null"#,
                &format!(r#""crypttab": [{{"name": "dm_crypt-0", "device": "/dev/vda2", "key_file": "{key}", "options": ["cipher=aes-cbc-essiv:sha256", "initramfs", "plain", "size=256", "swap"], "resolves_to": "vda2"}}]"#),
            )
    };
    let j = layout("/dev/urandom", "PLAIN");
    assert!(
        j.contains("CRYPT-PLAIN")
            && j.contains("\"resolves_to\": \"dm-0\"")
            && j.contains("\"content\": null")
    );
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = b.stages.iter().map(|(_, c)| text(c)).collect();
    assert!(
        !all.contains("cryptsetup") && !all.contains("dm_crypt-0") && !all.contains("mkswap"),
        "{all}"
    );
    assert!(b.notes.iter().any(|n| n
        == "dm-0 (dm_crypt-0): plain dm-crypt that crypttab makes at every boot with a random key from /dev/urandom (swap): nothing is made on vda2 but the partition (its ends zeroed, as every new partition's); the restored system's crypttab makes it at its first boot"), "{:?}", b.notes);
    let part = text(b.stage(Stage::Partition));
    assert!(
        part.contains("vda2: its first 4 MiB and its last 1 MiB"),
        "{part}"
    );
    // A real key: plain dm-crypt load can't make.
    let b = built_from(&layout("/etc/keys/swap.key", "PLAIN"), &[]);
    assert!(b.problems.iter().any(|p| p == "dm-0: vda2 doesn't hold a LUKS header in the dump (plain dm-crypt isn't supported)"), "{:?}", b.problems);
    let b = built_from(&layout("/dev/urandom", "LUKS2"), &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.contains("doesn't hold a LUKS header")),
        "{:?}",
        b.problems
    );
}

/// OpenRC's dmcrypt (Gentoo, Alpine) `swap=crypt-swap` with no `key=`, as
/// the stock /etc/conf.d/dmcrypt's swap example has it: dmcrypt opens it
/// with its default options `-c aes -h sha1 -d /dev/urandom`, so it is
/// the random-key plain swap above, made at every boot by the restored
/// dmcrypt.  Options of its own naming a random key file are too; ones
/// naming none (a passphrase at every boot) stay a Problem.
#[test]
fn dmcrypt_keyless_swap_is_a_random_key_plain_swap() {
    let layout = |opts: &str| {
        sample::bios_mbr()
            .replace(
                r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                r#""content": null"#,
            )
            .replace(
                r#""dm_devices": []"#,
                r#""dm_devices": [{"name": "dm-0", "kind": "dm", "size_bytes": 1999634432, "slaves": ["vda2"], "holders": [],
                        "content": {"type": "swap", "usage": "other", "uuid": "de0ff632-a412-4f03-bc76-41b6f2566ced", "label": null, "version": "1"},
                        "dm": {"dm_name": "crypt-swap", "dm_uuid": "CRYPT-PLAIN-crypt-swap", "mapper_path": "/dev/mapper/crypt-swap", "target": "crypt", "crypt_type": "PLAIN"}}]"#,
            )
            .replace(
                r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                r#"{"spec": "/dev/mapper/crypt-swap", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "dm-0"}"#,
            )
            .replace(
                r#""crypttab": null"#,
                &format!(r#""crypttab": null, "dmcrypt": {{"entries": [{{"name": "crypt-swap", "type": "swap", "device": "/dev/vda2", "key_file": null, "key_path": null, "key_mode": null, "key_present": null, "header": null, "loop_file": null, "remdev": null, "cryptsetup_options": {opts}, "options": ["swap"], "resolves_to": "vda2"}}], "other_lines": []}}"#),
            )
    };
    let j = layout("null");
    assert!(j.contains("\"dmcrypt\": {") && j.contains("CRYPT-PLAIN-crypt-swap"));
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = b.stages.iter().map(|(_, c)| text(c)).collect();
    assert!(!all.contains("cryptsetup") && !all.contains("mkswap"), "{all}");
    assert!(b.notes.iter().any(|n| n
        == "dm-0 (crypt-swap): plain dm-crypt that /etc/conf.d/dmcrypt makes at every boot with a random key from /dev/urandom (swap): nothing is made on vda2 but the partition (its ends zeroed, as every new partition's); the restored system's /etc/conf.d/dmcrypt makes it at its first boot"), "{:?}", b.notes);
    let b = built_from(&layout(r#""-c aes-xts-plain64 -s 512 --key-file=/dev/random""#), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.iter().any(|n| n.contains("random key from /dev/random (swap)")), "{:?}", b.notes);
    // Options of its own with no key file: a passphrase, not a random key.
    let b = built_from(&layout(r#""-c aes-xts-plain64 -s 512""#), &[]);
    assert!(b.problems.iter().any(|p| p == "dm-0: vda2 doesn't hold a LUKS header in the dump (plain dm-crypt isn't supported)"), "{:?}", b.problems);
}

/// LUKS1, as Guix's installer makes it (Guix's cryptsetup is built
/// --with-default-luks-format=LUKS1, and Guix's GRUB opens it: docs/
/// design/guix.md "guix15-luks"): made again with the dump's cipher, key
/// size, hash, offset and UUID, and the passphrase's keyslot with the
/// source's first active slot's PBKDF2 iterations, not a benchmark in the
/// rescue system, so GRUB's cryptomount costs what it did.  A dump from
/// before `keyslot_iterations` (or with none: 0) gets the benchmark, as
/// before.
#[test]
fn luks1_keeps_cipher_uuid_and_the_keyslot_iterations() {
    let layout = |iters: &str| {
        sample::bios_mbr()
            .replace(
                r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                &format!(
                    r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "a8aa9f20-5064-4dfd-b286-07e35e0767b0", "label": null, "version": "1", "cipher": "aes-xts-plain64", "hash": "sha256", "key_bits": 512, "data_offset_bytes": 2097152, "keyslots_active": 1, "mk_iterations": 394795{iters}}}"#
                ),
            )
            .replace(
                r#""dm_devices": []"#,
                r#""dm_devices": [{"name": "dm-0", "kind": "dm", "size_bytes": 1997537280, "slaves": ["vda2"], "holders": [],
                        "content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096},
                        "dm": {"dm_name": "cryptswap", "dm_uuid": "CRYPT-LUKS1-a8aa9f2050644dfdb28607e35e0767b0-cryptswap", "mapper_path": "/dev/mapper/cryptswap", "target": "crypt", "crypt_type": "LUKS1", "luks_uuid": "a8aa9f20-5064-4dfd-b286-07e35e0767b0"}}]"#,
            )
            .replace(
                r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                r#"{"spec": "/dev/mapper/cryptswap", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "dm-0"}"#,
            )
    };
    let j = layout(r#", "keyslot_iterations": 6297752"#);
    assert!(
        j.contains("crypto_LUKS")
            && j.contains("CRYPT-LUKS1")
            && j.contains("\"resolves_to\": \"dm-0\""),
        "the sample changed: {j}"
    );
    let b = built_from(&j, &["--key-file", "cryptswap=/root/k"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = text(b.stage(Stage::Assemble));
    let vk = format!("{RUN_DIR}/keys/cryptswap.volume-key");
    assert!(
        asm.contains(&format!("cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={vk} --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=6297752 --uuid=a8aa9f20-5064-4dfd-b286-07e35e0767b0 --key-file=/root/k /dev/vdb2\n")),
        "{asm}"
    );
    assert!(
        asm.contains("cryptsetup open --key-file=/root/k /dev/vdb2 cryptswap\n"),
        "{asm}"
    );
    // The volume key digest's iterations, the source's: a volume key of
    // load's (64 bytes, the key's 512 bits), luksFormat, the digest made
    // again, the key removed, then open.
    let at = |needle: &str| {
        asm.find(needle)
            .unwrap_or_else(|| panic!("{needle} not in {asm}"))
    };
    let dd = at(&format!(
        "dd if=/dev/urandom of={vk} bs=64 count=1 status=none\n"
    ));
    let fmt = at("cryptsetup luksFormat ");
    let dig = at(&format!(" luks1-digest /dev/vdb2 {vk} 394795\n"));
    let rm = at(&format!("rm -f {vk}\n"));
    let open = at("cryptsetup open ");
    assert!(dd < fmt && fmt < dig && dig < rm && rm < open, "{asm}");
    // No figure (an older dump), or 0: cryptsetup's benchmark, as before.
    for none in ["", r#", "keyslot_iterations": 0"#] {
        let b = built_from(&layout(none), &["--key-file", "cryptswap=/root/k"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm = text(b.stage(Stage::Assemble));
        assert!(
            asm.contains("--type=luks1 ") && !asm.contains("--pbkdf-force-iterations"),
            "{asm}"
        );
        assert!(asm.contains(" luks1-digest /dev/vdb2 "), "{asm}");
    }
    // Another hash: cryptsetup's digest count, and a note says so; no
    // mk_iterations (or under cryptsetup's least): nothing to set.
    let sha1 = layout(r#", "keyslot_iterations": 6297752"#)
        .replace(r#""hash": "sha256""#, r#""hash": "sha1""#);
    let b = built_from(&sha1, &["--key-file", "cryptswap=/root/k"]);
    let asm = text(b.stage(Stage::Assemble));
    assert!(
        !asm.contains("luks1-digest") && !asm.contains("--volume-key-file"),
        "{asm}"
    );
    assert!(
        b.notes.iter().any(|n| n
            .contains("volume key digest gets cryptsetup's iterations, not the source's 394795")
            && n.contains("hash is sha1")),
        "{:?}",
        b.notes
    );
    for mk in [r#", "mk_iterations": 394795"#] {
        for to in ["", r#", "mk_iterations": 999"#] {
            let j = layout(r#", "keyslot_iterations": 6297752"#).replace(mk, to);
            let b = built_from(&j, &["--key-file", "cryptswap=/root/k"]);
            let asm = text(b.stage(Stage::Assemble));
            assert!(
                !asm.contains("luks1-digest")
                    && !asm.contains("--volume-key-file")
                    && !asm.contains("dd if="),
                "{asm}"
            );
            assert!(
                !b.notes.iter().any(|n| n.contains("volume key digest")),
                "{:?}",
                b.notes
            );
        }
    }
    // A digest count past luks1digest::ITERATIONS_MAX: the plan refuses
    // it, before luksFormat, with no digest step; at the cap, it's set
    // (ext-audit 013).  Another hash's count isn't used: a note.
    let at_cap = |m: &str| {
        layout(r#", "keyslot_iterations": 6297752"#).replace(
            r#""mk_iterations": 394795"#,
            &format!(r#""mk_iterations": {m}"#),
        )
    };
    for m in ["10000001", "4294967296"] {
        let b = built_from(&at_cap(m), &["--key-file", "cryptswap=/root/k"]);
        assert!(
            b.problems.iter().any(|p| p.contains(&format!(
                "LUKS1 on /dev/vdb2: the dump gives its volume key digest {m} PBKDF2 iterations, more than the 10000000"
            ))),
            "{:?}",
            b.problems
        );
        let asm = text(b.stage(Stage::Assemble));
        assert!(
            !asm.contains("luks1-digest") && !asm.contains("--volume-key-file"),
            "{asm}"
        );
        let sha1 = at_cap(m).replace(r#""hash": "sha256""#, r#""hash": "sha1""#);
        let b = built_from(&sha1, &["--key-file", "cryptswap=/root/k"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            b.notes
                .iter()
                .any(|n| n.contains(&format!("not the source's {m}"))),
            "{:?}",
            b.notes
        );
    }
    let b = built_from(&at_cap("10000000"), &["--key-file", "cryptswap=/root/k"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = text(b.stage(Stage::Assemble));
    assert!(
        asm.contains(&format!(
            " luks1-digest /dev/vdb2 {RUN_DIR}/keys/cryptswap.volume-key 10000000\n"
        )),
        "{asm}"
    );
}

/// NixOS's graphical installer (`BackShot1`'s Thinkpad, NixOS 26.05): /
/// is the btrfs's top level (subvolid=5), /home and /nix subvolumes
/// under it, and srv, var/lib/portables, var/lib/machines, tmp and
/// var/tmp subvolumes nested in its tree, mounted nowhere.
fn nixos_top_level(subvolumes: &str) -> String {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "nixos", "version_id": "26.05""#)
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            &format!(r#""mounted_subvolumes": [{{"target": "/", "subvol": "/"}}, {{"target": "/home", "subvol": "/home"}}, {{"target": "/nix", "subvol": "/nix"}}], "subvolumes": {subvolumes},"#),
        )
        .replace(
            &format!(r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#),
            &format!(
                r#"{{"spec": "/dev/disk/by-uuid/{fs}", "file": "/", "type": "btrfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
                       {{"spec": "/dev/disk/by-uuid/{fs}", "file": "/home", "type": "btrfs", "options": "subvol=home", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
                       {{"spec": "/dev/disk/by-uuid/{fs}", "file": "/nix", "type": "btrfs", "options": "subvol=nix,noatime", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        )
}

#[test]
fn btrfs_top_level_root_makes_its_subvolumes() {
    let subs = [
        (256, "home"),
        (257, "nix"),
        (258, "srv"),
        (259, "var/lib/portables"),
        (260, "var/lib/machines"),
        (261, "tmp"),
        (262, "var/tmp"),
    ];
    let list: Vec<String> = subs
        .iter()
        .map(|(id, p)| format!(r#"{{"id": {id}, "gen": 9, "top_level": 5, "path": "{p}", "parent_uuid": null, "uuid": "u{id}", "readonly": false, "properties": {{"ro": "false"}}}}"#))
        .collect();
    let b = built_from(
        &nixos_top_level(&format!("[{}]", list.join(", "))),
        &["--repo", "/srv/repo", "--password-file", "/run/pw"],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    let at = |l: &str| {
        f.find(&format!("{l}\n"))
            .unwrap_or_else(|| panic!("{l} not in\n{f}"))
    };
    let mut prev = at(&format!("mount -t btrfs -o subvolid=5 /dev/vdb3 {top}"));
    assert!(
        at(
            "mkfs.btrfs -f -O extref,skinny-metadata,no-holes,^raid56,^raid1c34,^zoned,^squota,free-space-tree,block-group-tree -U b7b7b7b7-0000-4000-8000-000000000003 --csum crc32c -n 16384 -s 4096 -d single -m dup /dev/vdb3"
        ) < prev
    );
    // Each after the one before, in ID order, its parent directory made
    // just before it.
    for (_, p) in subs {
        let after = |l: &str, from: usize| {
            f[from..]
                .find(&format!("{l}\n"))
                .map_or_else(|| panic!("{l} not after {from} in\n{f}"), |i| i + from)
        };
        if let Some((parent, _)) = p.rsplit_once('/') {
            prev = after(&format!("mkdir -p {top}/{parent}"), prev);
        }
        prev = after(&format!("btrfs subvolume create {top}/{p}"), prev);
    }
    assert!(at(&format!("umount {top}")) > prev);
    assert!(!f.contains("property set"), "{f}");
    // The mount stage: the top level, then /boot, /home and /nix.
    let m = text(b.stage(Stage::Mount));
    let root = m
        .find("mount -t btrfs -o defaults /dev/vdb3 /mnt/bko-target\n")
        .expect(&m);
    let home = m
        .find("mount -t btrfs -o subvol=home /dev/vdb3 /mnt/bko-target/home\n")
        .expect(&m);
    let nix = m
        .find("mount -t btrfs -o subvol=nix,noatime /dev/vdb3 /mnt/bko-target/nix\n")
        .expect(&m);
    assert!(root < home && root < nix, "{m}");
    // The restore fills the top level and both mounts, leaving nothing
    // out but the backup tool's own files (open question 15): /home and
    // /nix are covered by their own mounts, not aliases.
    let r = text(b.stage(Stage::Restore));
    assert!(
        r.contains("restore --numeric-id --target-metadata --glob '!/.bko-holt/luks-headers/**' --glob '!/.bko-holt/luks-headers' --glob '!/.bko-holt/system.json' --glob '!/.bko-holt/source-open.json' --glob '!/.bko-holt/**' --glob '!/.bko-holt' latest /mnt/bko-target\n"),
        "{r}"
    );
    assert!(!r.contains("--glob-file"), "{r}");
}

/// The Thinkpad's layout as dumped before NixOS's tools were on the
/// dump's path: no subvolume list.  The subvolumes its mounts name are
/// made, parents first; the rest come back as directories.
#[test]
fn btrfs_unlisted_subvolumes_from_its_mounts() {
    let b = built_from(&nixos_top_level("null"), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    let mnt = f
        .find(&format!("mount -t btrfs -o subvolid=5 /dev/vdb3 {top}\n"))
        .expect(&f);
    let home = f
        .find(&format!("btrfs subvolume create {top}/home\n"))
        .expect(&f);
    let nix = f
        .find(&format!("btrfs subvolume create {top}/nix\n"))
        .expect(&f);
    assert!(
        mnt < home && home < nix && nix < f.find(&format!("umount {top}\n")).unwrap(),
        "{f}"
    );
    assert_eq!(f.matches("btrfs subvolume create").count(), 2, "{f}");
    let n = b.notes.join("\n");
    assert!(n.contains("doesn't list its subvolumes (its dump couldn't read them); made are those its mounts name, home, nix"), "{n}");
    // A layout that lists none (an empty list) makes none.
    let b = built_from(&nixos_top_level("[]"), &[]);
    assert!(!text(b.stage(Stage::Format)).contains("subvolume create"));
}

#[test]
fn named_subvolumes_parents_first() {
    let j = nixos_top_level("null")
        .replace(
            r#""options": "subvol=home""#,
            r#""options": "subvol=/@/home""#,
        )
        .replace(
            r#""options": "subvol=nix,noatime""#,
            r#""options": "subvol=<FS_TREE>/@,noatime""#,
        );
    let f = text(built_from(&j, &[]).stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    // fstab's and those mounted at the dump: a parent before what's in it.
    let order: Vec<usize> = ["@", "@/home", "home", "nix"]
        .iter()
        .map(|p| {
            f.find(&format!("btrfs subvolume create {top}/{p}\n"))
                .expect(&f)
        })
        .collect();
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{f}");
}

#[test]
fn timeshift_snapshots_are_told_apart() {
    use crate::load::shared::Mount;
    let m = |t: &str, s: &str| Mount {
        target: t.into(),
        subvol: s.into(),
    };
    let ms = [m("/", "@"), m("/home", "@home")];
    assert_eq!(
        timeshift_snapshot("timeshift-btrfs/snapshots/2026-11-14_10-00-01/@", &ms, &[]),
        Some("2026-11-14_10-00-01")
    );
    assert_eq!(
        timeshift_snapshot("timeshift-btrfs/snapshots/2026-11-14_10-00-01/@home", &ms, &[]),
        Some("2026-11-14_10-00-01")
    );
    for p in [
        "timeshift-btrfs/snapshots/X/home",
        "timeshift-btrfs/snapshots/X/@/var",
        "timeshift-btrfs/snapshots//@",
        "timeshift-btrfs/X/@",
        "@/timeshift-btrfs/snapshots/X/@",
        "@snapshots/1/snapshot",
    ] {
        assert_eq!(timeshift_snapshot(p, &ms, &[]), None, "{p}");
    }
    // Mounted, or in the backup through a mount of the top level: not left out.
    let p = "timeshift-btrfs/snapshots/X/@";
    assert_eq!(
        timeshift_snapshot(p, &[m("/", "@"), m("/mnt/old", p)], &[]),
        None
    );
    assert_eq!(
        timeshift_snapshot(p, &[m("/", "@"), m("/mnt/top", "")], &[]),
        None
    );
}

/// `BigLinux`'s btrfs with two Timeshift snapshots of / (one read-only,
/// with a qgroup), Arch's @snapshots unmounted, another Timeshift-looking
/// subvolume mounted at /mnt/old, and @var made after them all.
fn timeshift_layout(default_id: u64) -> String {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    let sub = |id: u64, p: &str, parent: &str, ro: bool| {
        format!(
            r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{p}", "uuid": "u{id}", "parent_uuid": {parent}, "readonly": {ro}, "properties": null}}"#
        )
    };
    let subs = [
        sub(256, "@rootfs", "null", false),
        sub(257, "@snapshots", "null", false),
        sub(
            258,
            "timeshift-btrfs/snapshots/2026-11-14_10-00-01/@rootfs",
            "\"u256\"",
            true,
        ),
        sub(
            260,
            "timeshift-btrfs/snapshots/2026-11-15_10-00-01/@rootfs",
            "\"u256\"",
            false,
        ),
        sub(
            261,
            "timeshift-btrfs/snapshots/2026-11-01_00-00-01/@",
            "null",
            false,
        ),
        sub(262, "@var", "null", false),
    ];
    sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            &format!(r#""subvolumes": [{}],"#, subs.join(", ")),
        )
        .replace(r#""default_subvolume": {"id": 5}, "quota_enabled": false, "qgroups": null"#, &format!(
            r#""default_subvolume": {{"id": {default_id}}}, "quota_enabled": true, "qgroups": [{{"qgroupid": "0/256", "parents": ["1/0"]}}, {{"qgroupid": "0/258", "parents": ["1/0"], "max_referenced": 1000}}, {{"qgroupid": "1/0", "parents": []}}]"#
        ))
        .replace(
            r#""resolves_to": "vda3"},"#,
            &format!(
                r#""resolves_to": "vda3"}},
      {{"spec": "UUID={fs}", "file": "/var", "type": "btrfs", "options": "subvol=@var", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
      {{"spec": "UUID={fs}", "file": "/mnt/old", "type": "btrfs", "options": "subvol=timeshift-btrfs/snapshots/2026-11-01_00-00-01/@", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        )
}

/// Timeshift's snapshots (Decision 3 of docs/design/biglinux.md): not
/// in the backup, so neither their subvolumes nor their NAME
/// directories are made, nor their qgroups, IDs or read-only flags; one
/// note names them.  An unmounted subvolume that isn't one, and a
/// mounted one under timeshift-btrfs, are made as before.
#[test]
fn timeshift_snapshots_are_not_made() {
    let j = timeshift_layout(5);
    let b = built_from(&j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    for p in [
        "@rootfs",
        "@snapshots",
        "timeshift-btrfs/snapshots/2026-11-01_00-00-01/@",
        "@var",
    ] {
        assert!(
            f.contains(&format!("btrfs subvolume create {top}/{p}\n")),
            "{p} not made in\n{f}"
        );
    }
    assert!(
        f.contains(&format!(
            "mkdir -p {top}/timeshift-btrfs/snapshots/2026-11-01_00-00-01\n"
        )),
        "{f}"
    );
    assert!(
        !f.contains("2026-11-14") && !f.contains("2026-11-15") && !f.contains("subvolume snapshot"),
        "{f}"
    );
    // Their IDs burnt, so that the mounted one and @var keep theirs.
    for n in 258..=260 {
        assert!(
            f.contains(&format!(
                "btrfs subvolume create {top}/.bko-holt-placeholder-{n}\n"
            )),
            "{n} in\n{f}"
        );
    }
    assert!(
        !f.contains("placeholder-261") && !f.contains("placeholder-262"),
        "{f}"
    );
    // Quotas: / 's qgroup in 1/0; the left-out snapshot's not at all.
    assert!(
        f.contains(&format!(
            "btrfs qgroup assign --no-rescan 0/256 1/0 {top}\n"
        )) && !f.contains("0/258"),
        "{f}"
    );
    let n = b.notes.join("\n");
    assert!(n.contains("btrfs b7b7b7b7-0000-4000-8000-000000000003: 2 Timeshift snapshots (2026-11-14_10-00-01, 2026-11-15_10-00-01) are not in the backup; not made"), "{n}");
    assert_eq!(
        b.notes.iter().filter(|x| x.contains("Timeshift")).count(),
        1,
        "{n}"
    );
    assert!(!n.contains("snapshot of a subvolume that's gone"), "{n}");
    // Arch's @snapshots, mounted nowhere, is made empty, and the plan says so.
    assert!(n.contains("btrfs b7b7b7b7-0000-4000-8000-000000000003: 1 subvolume is made empty, the backup having none of its files (mounted nowhere, and no mount of the backup's shows it): @snapshots"), "{n}");
    // No shared snapshot for them, and no read-only flag.
    let r = text(b.stage(Stage::Restore));
    assert!(!r.contains("--exact") && !r.contains("timeshift"), "{r}");
    let bt = text(b.stage(Stage::Boot));
    assert!(!bt.contains("timeshift") && !bt.contains("ro true"), "{bt}");
    // The default subvolume being one of them is a problem.
    let b = built_from(&timeshift_layout(258), &[]);
    assert_eq!(b.problems, vec!["btrfs b7b7b7b7-0000-4000-8000-000000000003: the default subvolume (ID 258) is a Timeshift snapshot, which isn't in the backup".to_string()]);
}

#[test]
fn nobara_updater_snapshots_are_told_apart() {
    use crate::load::shared::Mount;
    let m = |t: &str, s: &str| Mount {
        target: t.into(),
        subvol: s.into(),
    };
    let ms = [m("/", "@"), m("/home", "@home")];
    let job = "0123456789abcdef0123456789abcdef";
    for name in ["saved", "root", "displaced"] {
        let p = format!(".nobara-updater/{job}/{name}");
        assert_eq!(nobara_updater_snapshot(&p, &ms, &[]), Some(job), "{p}");
        assert_eq!(
            NotMade::of(&p, &ms, &[]),
            Some((NotMade::NobaraUpdater, job))
        );
    }
    for p in [
        ".nobara-updater/1/root",
        ".nobara-updater/0123456789ABCDEF0123456789ABCDEF/root",
        ".nobara-updater/0123456789abcdef0123456789abcdef0/root",
        ".nobara-updater/0123456789abcdef0123456789abcdef/other",
        ".nobara-updater/0123456789abcdef0123456789abcdef/root/var",
        ".nobara-updater/0123456789abcdef0123456789abcdef",
        "@/.nobara-updater/0123456789abcdef0123456789abcdef/root",
        "nobara-updater/0123456789abcdef0123456789abcdef/root",
    ] {
        assert_eq!(nobara_updater_snapshot(p, &ms, &[]), None, "{p}");
    }
    // The recovery boot's / (update_recovery.py's rootflags=subvol=), or in
    // the backup through a mount of the top level: not left out.
    let p = format!(".nobara-updater/{job}/root");
    assert_eq!(nobara_updater_snapshot(&p, &[m("/", &p)], &[]), None);
    assert_eq!(
        nobara_updater_snapshot(&p, &[m("/", "@"), m("/mnt/top", "")], &[]),
        None
    );
    // Timeshift's are still Timeshift's.
    assert_eq!(
        NotMade::of("timeshift-btrfs/snapshots/X/@", &ms, &[]),
        Some((NotMade::Timeshift, "X"))
    );
}

/// Nobara 44's btrfs after two updates with nobara-updater's recovery
/// (docs/design/nobara.md, gap (a)): each job's `saved` (read-only, a
/// snapshot of /, with a qgroup) and `root` (a snapshot of `saved`) under
/// `.nobara-updater/JOB/`, mounted nowhere; a subvolume under
/// `.nobara-updater` that isn't a job's; @var made after them all.  `ROOT`:
/// the subvolume fstab mounts at /.
fn nobara_updater_layout(default_id: u64, root: &str) -> String {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    let sub = |id: u64, p: &str, parent: &str, ro: bool| {
        format!(
            r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{p}", "uuid": "u{id}", "parent_uuid": {parent}, "readonly": {ro}, "properties": null}}"#
        )
    };
    let (j1, j2) = (NOBARA_JOB1, NOBARA_JOB2);
    let subs = [
        sub(256, "@rootfs", "null", false),
        sub(
            258,
            &format!(".nobara-updater/{j1}/saved"),
            "\"u256\"",
            true,
        ),
        sub(
            259,
            &format!(".nobara-updater/{j1}/root"),
            "\"u258\"",
            false,
        ),
        sub(
            260,
            &format!(".nobara-updater/{j2}/saved"),
            "\"u256\"",
            true,
        ),
        sub(
            261,
            &format!(".nobara-updater/{j2}/root"),
            "\"u260\"",
            false,
        ),
        sub(262, ".nobara-updater/manual/root", "\"u256\"", false),
        sub(263, "@var", "null", false),
    ];
    sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            &format!(r#""subvolumes": [{}],"#, subs.join(", ")),
        )
        .replace(r#""default_subvolume": {"id": 5}, "quota_enabled": false, "qgroups": null"#, &format!(
            r#""default_subvolume": {{"id": {default_id}}}, "quota_enabled": true, "qgroups": [{{"qgroupid": "0/256", "parents": ["1/0"]}}, {{"qgroupid": "0/258", "parents": ["1/0"]}}, {{"qgroupid": "1/0", "parents": []}}]"#
        ))
        .replace(
            r#""options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#,
            &format!(
                r#""options": "defaults,subvol={root}", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
      {{"spec": "UUID={fs}", "file": "/var", "type": "btrfs", "options": "subvol=@var", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        )
}

const NOBARA_JOB1: &str = "0123456789abcdef0123456789abcdef";
const NOBARA_JOB2: &str = "fedcba9876543210fedcba9876543210";

/// nobara-updater's recovery snapshots (docs/design/nobara.md, gap (a)):
/// not in the backup, so, as Timeshift's, neither their subvolumes nor
/// their JOB directories are made, nor their qgroups, IDs or read-only
/// flags; one note names the jobs.  Another subvolume under
/// `.nobara-updater`, mounted nowhere, is made empty as before, and a note
/// says so.  Booted into a recovery root, that one is made (it's /), as a
/// plain subvolume: its `saved` isn't made.
#[test]
fn nobara_updater_snapshots_are_not_made() {
    let (j1, j2) = (NOBARA_JOB1, NOBARA_JOB2);
    let fsu = "b7b7b7b7-0000-4000-8000-000000000003";
    let j = nobara_updater_layout(5, "@rootfs");
    assert_eq!(j.matches(".nobara-updater/").count(), 5, "{j}");
    let b = built_from(&j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/{fsu}");
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@rootfs\n")),
        "{f}"
    );
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@var\n")),
        "{f}"
    );
    assert!(
        f.contains(&format!(
            "btrfs subvolume snapshot {top}/@rootfs {top}/.nobara-updater/manual/root\n"
        )),
        "{f}"
    );
    // Neither the jobs' subvolumes nor their directories.
    assert!(!f.contains(j1) && !f.contains(j2), "{f}");
    // Their IDs burnt, so that the others keep theirs.
    for n in 258..=261 {
        assert!(
            f.contains(&format!(
                "btrfs subvolume create {top}/.bko-holt-placeholder-{n}\n"
            )),
            "{n} in\n{f}"
        );
    }
    assert!(!f.contains("placeholder-262"), "{f}");
    assert!(
        f.contains(&format!(
            "btrfs qgroup assign --no-rescan 0/256 1/0 {top}\n"
        )) && !f.contains("0/258"),
        "{f}"
    );
    let n = b.notes.join("\n");
    assert!(
        n.contains(&format!(
            "btrfs {fsu}: 2 nobara-updater recovery jobs ({j1}, {j2}): their snapshots are not in the backup; not made"
        )),
        "{n}"
    );
    assert_eq!(
        b.notes
            .iter()
            .filter(|x| x.contains("recovery job"))
            .count(),
        1,
        "{n}"
    );
    // Their recovery entries, restored with /boot, boot nothing now.
    assert!(n.contains(&format!("btrfs {fsu}: nobara-updater's recovery entries (/boot/loader/entries/nobara-recovery-{j1}.conf and /boot/nobara-updater/{j1}/; /boot/loader/entries/nobara-recovery-{j2}.conf and /boot/nobara-updater/{j2}/), restored with /boot, boot nothing: their root (.nobara-updater/JOB/root) isn't made, and nobara-updater, with no .nobara-updater to look in, won't remove them; delete them, and unset nobara_fallback in /boot/grub2/grubenv if it is set")), "{n}");
    assert!(!n.contains("recovery root"), "{n}");
    assert!(n.contains(&format!("btrfs {fsu}: 1 subvolume is made empty, the backup having none of its files (mounted nowhere, and no mount of the backup's shows it): .nobara-updater/manual/root")), "{n}");
    assert!(
        !n.contains("snapshot of a subvolume that's gone") && !n.contains("which isn't made"),
        "{n}"
    );
    // No shared snapshot for them, and no read-only flag.
    let r = text(b.stage(Stage::Restore));
    assert!(
        !r.contains("--exact") && !r.contains(j1) && !r.contains(j2),
        "{r}"
    );
    let bt = text(b.stage(Stage::Boot));
    assert!(
        !bt.contains(j1) && !bt.contains(j2) && !bt.contains("ro true"),
        "{bt}"
    );
    // One job alone: "snapshot ... is".
    let one = j.replace(&format!("{j2}/"), "manual2/");
    let b1 = built_from(&one, &[]);
    assert!(
        b1.notes.iter().any(|x| x
            == &format!(
                "btrfs {fsu}: 1 nobara-updater recovery job ({j1}): its snapshots are not in the backup; not made"
            )),
        "{:?}",
        b1.notes
    );
    // The default subvolume being one of them is a problem.
    let b = built_from(&nobara_updater_layout(259, "@rootfs"), &[]);
    assert_eq!(
        b.problems,
        vec![format!(
            "btrfs {fsu}: the default subvolume (ID 259) is a Nobara updater snapshot, which isn't in the backup"
        )]
    );
    // Booted into job 1's recovery root: that one is made, as a plain
    // subvolume (its `saved` isn't); @rootfs, mounted nowhere now, empty.
    let rec = format!("/.nobara-updater/{j1}/root");
    let b = built_from(&nobara_updater_layout(5, &rec), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    assert!(
        f.contains(&format!("mkdir -p {top}/.nobara-updater/{j1}\n")),
        "{f}"
    );
    assert!(
        f.contains(&format!(
            "btrfs subvolume create {top}/.nobara-updater/{j1}/root\n"
        )),
        "{f}"
    );
    assert!(
        !f.contains(&format!("{j1}/saved")) && !f.contains(j2),
        "{f}"
    );
    let n = b.notes.join("\n");
    assert!(n.contains(&format!("btrfs {fsu}: .nobara-updater/{j1}/root was a snapshot of .nobara-updater/{j1}/saved, which isn't made (not in the backup); it's made as a plain subvolume")), "{n}");
    assert!(
        n.contains(&format!(
            "btrfs {fsu}: 2 nobara-updater recovery jobs ({j1}, {j2}): their snapshots are not in the backup; not made"
        )),
        "{n}"
    );
    assert!(
        n.contains(&format!(
            "btrfs {fsu}: 2 subvolumes are made empty, the backup having none of their files (mounted nowhere, and no mount of the backup's shows them): @rootfs, .nobara-updater/manual/root"
        )),
        "{n}"
    );
    // The booted job's entry boots the restored root; job 2's, nothing.
    assert!(n.contains(&format!("btrfs {fsu}: the source ran from nobara-updater's recovery root .nobara-updater/{j1}/root (at /), restored there: its entry nobara-recovery-{j1} boots it; an entry whose root is one made empty (@rootfs, .nobara-updater/manual/root) boots an empty root")), "{n}");
    assert!(n.contains(&format!("btrfs {fsu}: nobara-updater's recovery entry (/boot/loader/entries/nobara-recovery-{j2}.conf and /boot/nobara-updater/{j2}/), restored with /boot, boots nothing: its root")), "{n}");
    assert!(!n.contains(&format!("nobara-recovery-{j1}.conf")), "{n}");
}

/// After a rollback (update_btrfs.py's `restore_root_layout`): the
/// recovered root took @rootfs's name (a new ID, a snapshot of the job's
/// `saved`), and the old @rootfs (ID 256) is the job's `displaced`, with
/// `saved` beside it.  Neither is made; @rootfs is made as a plain
/// subvolume (its origin `saved` isn't made), and the IDs below it,
/// 256 included, are burnt so that it keeps its own.
#[test]
fn nobara_updater_displaced_root_is_not_made() {
    let j1 = NOBARA_JOB1;
    let fsu = "b7b7b7b7-0000-4000-8000-000000000003";
    let sub = |id: u64, p: &str, parent: &str, ro: bool| {
        format!(
            r#"{{"id": {id}, "gen": {id}, "top_level": 5, "path": "<FS_TREE>/{p}", "uuid": "u{id}", "parent_uuid": {parent}, "readonly": {ro}, "properties": null}}"#
        )
    };
    let subs = [
        sub(
            256,
            &format!(".nobara-updater/{j1}/displaced"),
            "null",
            false,
        ),
        sub(
            258,
            &format!(".nobara-updater/{j1}/saved"),
            "\"u256\"",
            true,
        ),
        sub(259, "@rootfs", "\"u258\"", false),
    ];
    let j = sample::bios_mbr().replace(
        r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
        &format!(r#""subvolumes": [{}],"#, subs.join(", ")),
    );
    assert!(j.contains("displaced"), "{j}");
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let top = format!("{RUN_DIR}/btrfs/{fsu}");
    for n in [256, 257, 258] {
        assert!(
            f.contains(&format!(
                "btrfs subvolume create {top}/.bko-holt-placeholder-{n}\n"
            )),
            "{n} in\n{f}"
        );
    }
    assert!(
        f.contains(&format!("btrfs subvolume create {top}/@rootfs\n")) && !f.contains(j1),
        "{f}"
    );
    let n = b.notes.join("\n");
    assert!(n.contains(&format!("btrfs {fsu}: 1 nobara-updater recovery job ({j1}): its snapshots are not in the backup; not made")), "{n}");
    assert!(n.contains(&format!("btrfs {fsu}: @rootfs was a snapshot of .nobara-updater/{j1}/saved, which isn't made (not in the backup); it's made as a plain subvolume")), "{n}");
    assert!(n.contains(&format!("nobara-recovery-{j1}.conf")), "{n}");
    assert!(!n.contains("made empty"), "{n}");
}

/// A subvolume nested below a mounted one, whose place there another
/// mount covers (`shared::hidden`): made empty, and the note says where
/// it lies and which mount covers it.
#[test]
fn a_hidden_subvolume_made_empty_says_what_covers_it() {
    let fsu = "b7b7b7b7-0000-4000-8000-000000000003";
    let j = sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}, {"id": 257, "top_level": 5, "path": "<FS_TREE>/@srv", "readonly": false}, {"id": 258, "top_level": 256, "path": "<FS_TREE>/@rootfs/srv/data", "readonly": false}],"#,
        )
        .replace(
            r#""options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#,
            &format!(
                r#""options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
      {{"spec": "UUID={fsu}", "file": "/srv", "type": "btrfs", "options": "subvol=@srv", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        );
    assert!(
        j.contains("@rootfs/srv/data") && j.contains("subvol=@srv"),
        "{j}"
    );
    let b = built_from(&j, &[]);
    let n = b.notes.join("\n");
    assert!(n.contains(&format!("btrfs {fsu}: 1 subvolume is made empty, the backup having none of its files (mounted nowhere, and no mount of the backup's shows it): @rootfs/srv/data (at /srv/data, covered by the mount at /srv)")), "{n}");
}

/// `BigLinux`'s btrfs-fix: on a btrfs /boot, /boot and /usr/share/grub
/// defragmented uncompressed once grub.cfg is written; not with an
/// ext4 /boot, nor on another system.
#[test]
fn biglinux_boot_uncompressed() {
    let big = sample::bios_mbr().replace(
        r#""id": "debian", "version_id": "13""#,
        r#""id": "biglinux""#,
    );
    let defrag = "btrfs filesystem defragment --nocomp -r /mnt/bko-target";
    let bt = text(built_from(&big, &[]).stage(Stage::Boot));
    assert!(!bt.contains("defragment"), "{bt}");
    let boot_line = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    assert!(big.contains(boot_line));
    let b = built_from(&big.replace(boot_line, ""), &[]);
    let bt = text(b.stage(Stage::Boot));
    let cfg = bt
        .find("grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    let boot = bt.find(&format!("{defrag}/boot\n")).expect(&bt);
    let grub = bt.find(&format!("{defrag}/usr/share/grub\n")).expect(&bt);
    assert!(cfg < boot && boot < grub, "{bt}");
    assert!(b.stage(Stage::Boot).iter().any(|c| c.why.as_deref()
        == Some("/boot uncompressed, as BigLinux's installer leaves it (its btrfs-fix)")));
    let deb = sample::bios_mbr().replace(boot_line, "");
    assert!(!text(built_from(&deb, &[]).stage(Stage::Boot)).contains("defragment"));
}

/// A btrfs whose superblock has `default_subvol` with the top level as
/// its default (`BigLinux`'s set-default to ID 5, run at every boot): one
/// `set-default` of the top level sets the flag again.  Without the
/// flag, nothing; with another default, only that subvolume's.
#[test]
fn default_subvol_flag_kept() {
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003");
    let plain = r#""default_subvolume": {"id": 5}, "quota_enabled": false"#;
    let flagged = sample::bios_mbr().replace(
        plain,
        &format!(r#""features": ["mixed_backref", "default_subvol", "extended_iref"], {plain}"#),
    );
    assert_ne!(flagged, sample::bios_mbr());
    let b = built_from(&flagged, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    assert_eq!(f.matches("btrfs subvolume set-default").count(), 1, "{f}");
    let set = f
        .find(&format!("btrfs subvolume set-default {top}\n"))
        .expect(&f);
    assert!(
        f.find(&format!("btrfs subvolume create {top}/@rootfs\n"))
            .expect(&f)
            < set
            && set < f.find(&format!("umount {top}\n")).expect(&f),
        "{f}"
    );
    assert!(
        !text(built_from(&sample::bios_mbr(), &[]).stage(Stage::Format)).contains("set-default")
    );
    let other = flagged.replace(
        r#""default_subvolume": {"id": 5}"#,
        r#""default_subvolume": {"id": 256}"#,
    );
    let f = text(built_from(&other, &[]).stage(Stage::Format));
    assert_eq!(f.matches("btrfs subvolume set-default").count(), 1, "{f}");
    assert!(
        f.contains(&format!("btrfs subvolume set-default {top}/@rootfs\n")),
        "{f}"
    );
}

#[test]
fn mount_restore_boot_close() {
    let b = built(&["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    let m = text(b.stage(Stage::Mount));
    let root = m
        .find("mount -t btrfs -o subvol=@rootfs /dev/vdb3 /mnt/bko-target\n")
        .expect(&m);
    let boot = m
        .find("mount -t ext4 -o defaults /dev/vdb1 /mnt/bko-target/boot\n")
        .expect(&m);
    assert!(root < boot);
    assert!(!m.contains("swap"));
    let r = text(b.stage(Stage::Restore));
    assert!(r.contains(&format!("RUSTIC_STRICT_EXIT=true rustic-bko -P {} --repository /srv/repo --password-file /run/pw --no-progress restore --numeric-id --target-metadata --glob '!/.bko-holt/luks-headers/**' --glob '!/.bko-holt/luks-headers' --glob '!/.bko-holt/system.json' --glob '!/.bko-holt/source-open.json' --glob '!/.bko-holt/**' --glob '!/.bko-holt' latest /mnt/bko-target\n", crate::load::archprofile::path())), "{r}");
    // An sftp repository (crate::sftp): rustic-bko's opendal:sftp, the
    // address and the key in the restore's variables.
    let sb = built(&["--repo", "sftp://bko@nas.local:2222/srv/bko/l", "--password-file", "/run/pw", "--ssh-key", "/run/k"]);
    let sr = text(sb.stage(Stage::Restore));
    assert!(sr.contains(&format!("RUSTIC_STRICT_EXIT=true OPENDAL_ENDPOINT=ssh://nas.local:2222 OPENDAL_ROOT=/srv/bko/l OPENDAL_KNOWN_HOSTS_STRATEGY=strict OPENDAL_USER=bko OPENDAL_KEY=/run/k rustic-bko -P {} --repository opendal:sftp --password-file /run/pw --no-progress restore ", crate::load::archprofile::path())), "{sr}");
    // The archiver's thread cap (archcap.rs): its variables in every
    // archiver step's, after the sftp ones; none without it, nor with 0.
    assert!(!r.contains("BKO_ARCHIVER_THREADS") && !r.contains("GOMAXPROCS"), "{r}");
    let cb = built(&["--repo", "/srv/repo", "--password-file", "/run/pw", "--archiver-threads", "2"]);
    let cr = text(cb.stage(Stage::Restore));
    assert!(cr.contains(&format!("RUSTIC_STRICT_EXIT=true BKO_ARCHIVER_THREADS=2 GOMAXPROCS=2 RAYON_NUM_THREADS=2 rustic-bko -P {} --repository /srv/repo --password-file /run/pw --no-progress restore --numeric-id ", crate::load::archprofile::path())), "{cr}");
    let rc = cb.stage(Stage::Restore);
    let archivers: Vec<_> = rc.iter().filter(|c| c.archiver).collect();
    assert!(!archivers.is_empty());
    for c in archivers {
        assert_eq!(crate::load::archcap::of_env(&c.env), Some(2), "{}", c.shell());
    }
    assert!(rc.iter().filter(|c| !c.archiver).all(|c| crate::load::archcap::of_env(&c.env).is_none()));
    let zero = built(&["--repo", "/srv/repo", "--password-file", "/run/pw", "--archiver-threads", "0"]);
    assert_eq!(text(zero.stage(Stage::Restore)), r);
    let scb = built(&["--repo", "sftp://bko@nas.local:2222/srv/bko/l", "--password-file", "/run/pw", "--ssh-key", "/run/k", "--archiver-threads", "1"]);
    let scr = text(scb.stage(Stage::Restore));
    assert!(scr.contains(" OPENDAL_KEY=/run/k BKO_ARCHIVER_THREADS=1 GOMAXPROCS=1 RAYON_NUM_THREADS=1 rustic-bko -P "), "{scr}");
    let bt = text(b.stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(bt.contains("chroot /mnt/bko-target update-initramfs -u -k all\n"));
    assert_atimes_by_bash(&r);
    assert_atimes_by_bash(&bt);
    let before = bt.find("atimes.before").expect(&bt);
    assert!(before < bt.find("update-initramfs").unwrap());
    assert!(
        bt.contains("gzip -dc /run/bko-holt/atimes.before.gz | LC_ALL=C comm -z -23 - <(")
            && bt.contains(" atimes-back'\n")
            && !bt.contains("> /run/bko-holt/atimes.after"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C update-grub\n"),
        "{bt}"
    );
    // The tree's umount --recursive, unless nothing is mounted there.
    let cl = text(b.stage(Stage::Close));
    let first = cl.lines().find(|l| !l.starts_with('#')).unwrap_or_default();
    assert!(
        first.starts_with("sh -c 'if mountpoint -q /mnt/bko-target; then umount --recursive /mnt/bko-target; else ")
            && first.ends_with(" umount-tree /mnt/bko-target; fi'"),
        "{cl}"
    );
    let none = built(&[]);
    assert!(text(none.stage(Stage::Restore)).contains("no --repo"));
}

/// Ubuntu Core mounts nothing at the target itself, only under
/// run/mnt: close takes those off with umount-tree, not `umount
/// --recursive` of the target (which fails, "not mounted").
#[test]
fn close_without_a_root_mount() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/uc24/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &[]);
    assert!(
        !b.mount_points.iter().any(|p| p == "/mnt/bko-target")
            && b.mount_points
                .iter()
                .any(|p| p == "/mnt/bko-target/run/mnt/data"),
        "{:?}",
        b.mount_points
    );
    let c = text(b.stage(Stage::Close));
    let first = c
        .lines()
        .find(|l| !l.starts_with('#') && !l.is_empty())
        .unwrap();
    assert!(first.ends_with(" umount-tree /mnt/bko-target"), "{c}");
    assert!(!c.contains("umount --recursive /mnt/bko-target\n"), "{c}");
}

/// Close's other-namespaces script over a fake /proc, as on an ImgTest2
/// ubuntu24+img close (2026-12-15): the first process found in udevd's
/// namespace was a udev worker, gone before nsenter opened its
/// namespace; the namespace must still be done, by the next process in
/// it (udevd itself), or its copy of the target keeps the pool busy.
/// Each namespace is still done once (udevadm, a second live process in
/// udevd's, isn't entered again), and our own never (bash, in ours, has
/// the target too).
#[test]
fn close_namespaces_survive_a_process_gone() {
    use std::os::unix::fs::symlink;
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/uc24/src.json"
    ))
    .unwrap();
    // (built, the target, the mount point under it the fake shows)
    let cases = [
        (built(&[]), "/mnt/bko-target", "/mnt/bko-target"),
        (built_from(&j, &[]), "/mnt/bko-target", "/mnt/bko-target/run/mnt/data"),
        (built(&["--target", "/mnt/bko.t"]), "/mnt/bko.t", "/mnt/bko.t"),
    ];
    let t = crate::testutil::TempDir::new("close-ns");
    for (n, (b, target, m)) in cases.iter().enumerate() {
        let close = b.stage(Stage::Close);
        let script = &close
            .iter()
            .find(|c| c.argv.len() == 3 && c.argv[0] == "sh" && c.argv[2].contains("nsenter -t"))
            .expect("the namespaces script")
            .argv[2];
        assert!(script.contains(target), "{script}");
        for (i, sh) in shells().into_iter().enumerate() {
            let d = t.path().join(format!("{n}-{i}"));
            let proc_ = d.join("proc");
            let log = d.join("log");
            let mi = format!("22 1 0:40 / {m} rw,relatime shared:9 - zfs rpool/ROOT/ubuntu rw\n");
            for (pid, ns, comm, info) in [
                ("self", "mnt:[1]", "sh", "21 1 0:20 / / rw - ext4 /dev/vda1 rw\n".to_string()),
                ("27677", "mnt:[2]", "(udev-worker)", mi.clone()),
                ("464", "mnt:[3]", "systemd-resolve", mi.clone()),
                ("468", "mnt:[2]", "systemd-udevd", mi.clone()),
                ("500", "mnt:[1]", "bash", "21 1 0:20 / / rw - ext4 /dev/vda1 rw\n".to_string()),
                ("510", "mnt:[2]", "udevadm", mi.clone()),
                ("520", "mnt:[1]", "bash", mi.clone()),
            ] {
                let p = proc_.join(pid);
                std::fs::create_dir_all(p.join("ns")).unwrap();
                symlink(ns, p.join("ns/mnt")).unwrap();
                std::fs::write(p.join("comm"), format!("{comm}\n")).unwrap();
                std::fs::write(p.join("mountinfo"), info).unwrap();
            }
            // nsenter -t PID -m umount --recursive M: the worker is gone
            // by the time nsenter opens its namespace.
            let bin = fakes(
                &d,
                &[(
                    "nsenter",
                    format!(
                        "if [ \"$2\" = 27677 ]; then rm -r {p}/27677; echo \"nsenter: cannot open /proc/$2/ns/mnt: No such file or directory\" >&2; exit 1; fi\necho \"$2 $6\" >> {l}",
                        p = proc_.display(),
                        l = log.display()
                    ),
                )],
            );
            let s = script.replace("/proc/", &format!("{}/", proc_.display()));
            let o = run_script_in(&sh, &s, &bin, &d, &d.join("tmp"), None);
            let done = std::fs::read_to_string(&log).unwrap_or_default();
            assert_eq!(
                done,
                format!("464 {m}\n468 {m}\n"),
                "{sh:?} {target}: {}{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            );
        }
    }
}

#[test]
fn bios_grub_device_from_the_mbr() {
    // Mint leaves grub-pc/install_devices empty: the disk whose MBR holds
    // GRUB's boot code is the one.
    let j = sample::bios_mbr().replace(
        r#""grub-pc/install_devices": "/dev/disk/by-id/virtio-x""#,
        r#""grub-pc/install_devices": """#,
    );
    let b = built_from(&j, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// The corpus's ubuntu26-zfsmirror (BIOS, MBR, GRUB on both disks, debconf
/// "/dev/vda, /dev/vdb"), built with its disks mapped by `pairs`.
fn zfsmirror_built(json: &str, pairs: &[(&str, &str)]) -> Built {
    let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        pairs: pairs
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect(),
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

fn zfsmirror_json() -> String {
    std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/ubuntu26-zfsmirror/src.json"
    ))
    .unwrap()
}

/// The disks a build's boot stage runs BIOS grub-install on.
fn bios_grub_targets(b: &Built) -> Vec<String> {
    b.stage(Stage::Boot)
        .iter()
        .filter(|c| {
            c.argv.iter().any(|a| a == "grub-install") && c.argv.iter().any(|a| a == "--target=i386-pc")
        })
        .map(|c| c.argv.last().unwrap().clone())
        .collect()
}

#[test]
fn bios_grub_on_both_disks_of_a_whole_zfsmirror() {
    let j = zfsmirror_json();
    assert!(j.contains(r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#));
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdq", "/dev/sdr"]);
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
    let debconf = r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#;
    let mut j = zfsmirror_json().replace(debconf, "@DEBCONF@");
    for n in 1..=3 {
        j = j.replace(&format!("vda{n}"), &format!("nvme0n1p{n}"));
    }
    j = j.replace("vda", "nvme0n1").replace("@DEBCONF@", debconf);
    let mut v = crate::json::parse(&j).unwrap();
    // The added disk as the heal makes it: no links, no serial.
    let disks = v
        .get_mut("storage")
        .and_then(|s| s.get_mut("disks"))
        .and_then(Value::as_array_mut)
        .unwrap();
    let added = disks
        .iter_mut()
        .find(|k| k.get("name").and_then(Value::as_str) == Some("vdb"))
        .unwrap();
    assert_eq!(
        added.at(&["boot_code", "kind"]).and_then(Value::as_str),
        Some("grub2"),
        "the heal's copy keeps the template's boot_code"
    );
    added.put("links", Value::Arr(vec![]));
    added.put("serial", Value::Null);
    let j = v.compact();
    let b = zfsmirror_built(&j, &[("nvme0n1", "nvme0n1"), ("vdb", "nvme1n1")]);
    let mut got = bios_grub_targets(&b);
    got.sort();
    assert_eq!(got, ["/dev/nvme0n1", "/dev/nvme1n1"]);
    let bt = text(b.stage(Stage::Boot));
    assert!(!bt.contains("grub-install --target=i386-pc /dev/vda"), "{bt}");
}

/// A debconf answer that names every disk of the layout is the list: a
/// disk whose MBR held GRUB but that debconf leaves out stays as it was.
#[test]
fn bios_grub_debconf_whole_answer_is_the_list() {
    let j = zfsmirror_json().replace(
        r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#,
        r#""grub-pc/install_devices": "/dev/vdb""#,
    );
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdr"]);
}

/// zfsmirror with debconf answering ANSWER, /boot's md0 left with only
/// vdb1 when `md_on_vdb_only`, and vda's recorded core set to CORE.
fn zfsmirror_variant(answer: &str, md_on_vdb_only: bool, core: bool) -> String {
    let j = zfsmirror_json().replace(
        r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#,
        &format!(r#""grub-pc/install_devices": "{answer}""#),
    );
    let mut v = crate::json::parse(&j).unwrap();
    if md_on_vdb_only {
        let md = v
            .at_mut(&["storage", "md_arrays"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .iter_mut()
            .find(|m| m.get("name").and_then(Value::as_str) == Some("md0"))
            .unwrap();
        md.put("slaves", Value::Arr(vec![Value::from("vdb1")]));
        md.at_mut(&["md", "members"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .retain(|m| m.get("device").and_then(Value::as_str) == Some("vdb1"));
    }
    let vda = v
        .at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .find(|k| k.get("name").and_then(Value::as_str) == Some("vda"))
        .unwrap();
    vda.get_mut("boot_code")
        .unwrap()
        .put("grub_core_present", Value::Bool(core));
    v.compact()
}

/// A stale debconf answer (it names /dev/vdz, gone) adds the disks GRUB
/// reads /boot from whose MBR held GRUB 2 with its core: vda carries
/// /boot's md0 with vdb.
#[test]
fn bios_grub_stale_answer_adds_the_boot_set() {
    let j = zfsmirror_variant("/dev/vdb, /dev/vdz", false, true);
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdr", "/dev/sdq"]);
}

/// A stale debconf answer adds no disk outside the boot set, though its
/// MBR held GRUB 2 (zfsmirror review): vda carries none of /boot's md0
/// here, and debconf left it out, so it stays as it was.
#[test]
fn bios_grub_stale_answer_leaves_a_disk_outside_the_boot_set() {
    let j = zfsmirror_variant("/dev/vdb, /dev/vdz", true, true);
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdr"]);
}

/// A stale debconf answer adds no disk whose MBR held GRUB's boot.img
/// without its core (leftover bytes, zfsmirror review).
#[test]
fn bios_grub_stale_answer_needs_the_core() {
    let j = zfsmirror_variant("/dev/vdb, /dev/vdz", false, false);
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert_eq!(bios_grub_targets(&b), ["/dev/sdr"]);
}

/// zorin18's / is NILFS2, the MBR disk's last partition, to the disk's
/// end: BIOS grub-install runs through `GRUB_BIOS_NILFS2`
/// (t2h-20261119T1959-f82c).  A layout without NILFS2 runs it plain.
#[test]
fn bios_grub_install_with_nilfs2_at_the_disk_end() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/zorin18/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &[]);
    let c = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.iter().any(|a| a == "grub-install"))
        .expect("no grub-install")
        .clone();
    assert_eq!(c.argv[..2], ["sh", "-c"]);
    assert_eq!(c.argv[2], GRUB_BIOS_NILFS2);
    assert_eq!(
        c.argv[3..],
        [
            "sh",
            "/dev/vdb",
            "chroot",
            "/mnt/bko-target",
            "grub-install",
            "--target=i386-pc",
            "/dev/vdb"
        ]
    );
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(bt.matches(" grub-install --target=").count(), 1, "{bt}");
    assert!(
        bt.contains("# /dev/vdb: GRUB would take a NILFS2 partition's secondary superblock"),
        "{bt}"
    );
    assert!(!text(built(&[]).stage(Stage::Boot)).contains("GRUB would take a NILFS2"));
}

/// `GRUB_BIOS_NILFS2` run on a file for the disk, with a blockdev that
/// knows files: the command sees the last 4 KiB's magic cleared (the
/// cache flushed before each read and each write of it), the disk is as
/// it was after, and the command's exit status is the script's.  Without
/// the magic, the disk isn't written.
#[test]
fn grub_bios_nilfs2_hides_the_superblock_while_grub_runs() {
    let t = crate::testutil::Tree::new("grub-nilfs2");
    t.file("/bin/blockdev", "#!/bin/sh\ncase $1 in --flushbufs) echo \"flush $2\" >> \"${2%/*}/log\" ;; --getsize64) wc -c < \"$2\" | tr -d ' ' ;; *) exit 1 ;; esac\n");
    std::process::Command::new("chmod")
        .arg("755")
        .arg(t.p("/bin/blockdev"))
        .status()
        .unwrap();
    let path = format!(
        "{}:{}",
        t.p("/bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    // 64 KiB and 1 KiB more: the superblock is at the last whole 4 KiB.
    let size = 65 * 1024;
    let at = (size / 4096 - 1) * 4096;
    let mut sb = vec![0u8; 4096];
    sb[..8].copy_from_slice(&[2, 0, 0, 0, 0, 0, 0x34, 0x34]);
    sb[8..16].copy_from_slice(b"rest of ");
    let disk = t.p("/d/disk");
    let log = t.p("/d/log");
    // What GRUB sees: bytes 6 and 7 of the last 4 KiB, then exit RC.
    let grub = format!(
        "dd if={} bs=1 skip={} count=2 status=none | od -An -tx1 | tr -d ' \\n' >> {}; echo >> {}; exit \"$1\"",
        disk.display(),
        at + 6,
        log.display(),
        log.display()
    );
    for (magic, rc) in [(true, 0), (true, 1), (false, 0), (false, 3)] {
        let mut img = vec![0u8; size];
        img[size - 1] = 0xaa;
        if magic {
            img[at..at + 4096].copy_from_slice(&sb);
        } else {
            img[at + 6..at + 8].copy_from_slice(&[0x12, 0x34]);
        }
        t.file("/d/disk", &img);
        let _ = std::fs::remove_file(&log);
        let o = std::process::Command::new("sh")
            .args([
                "-c",
                GRUB_BIOS_NILFS2,
                "sh",
                disk.to_str().unwrap(),
                "sh",
                "-c",
                &grub,
                "grub",
                &rc.to_string(),
            ])
            .env("PATH", &path)
            .output()
            .unwrap();
        assert_eq!(
            o.status.code(),
            Some(rc),
            "{magic} {rc}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        let seen = std::fs::read_to_string(&log).unwrap();
        assert_eq!(
            seen,
            format!(
                "flush {d}\n{}\n",
                if magic {
                    format!("flush {d}\n0000\nflush {d}\nflush {d}", d = disk.display())
                } else {
                    "1234".to_string()
                },
                d = disk.display()
            ),
            "{magic} {rc}"
        );
        assert_eq!(
            std::fs::read(&disk).unwrap(),
            img,
            "{magic} {rc}: the disk changed"
        );
        assert_eq!(
            String::from_utf8_lossy(&o.stdout).contains("NILFS2 superblock"),
            magic,
            "{magic} {rc}"
        );
    }
}

/// `GRUB_BIOS_NILFS2` when the mounted NILFS2 writes its secondary
/// superblock back while the command runs (a superblock commit that
/// flips onto it: its in-memory copy has the magic; holt:zorin18 on
/// clementi, t2h-20261209T0427-7ba7): a failed command runs again, the
/// magic cleared again after a sync, three runs at most; a command that
/// succeeded isn't run again; a failure with the magic still cleared isn't
/// retried.  The cache is flushed before each write of the magic too, not
/// only before each read: the `sync` after the last read commits a
/// superblock through the partition, which dd's read-modify-write through
/// the whole disk's stale cache would undo.  The disk ends as it was each
/// time.
#[test]
fn grub_bios_nilfs2_clears_again_when_nilfs2_writes_it_back() {
    let t = crate::testutil::Tree::new("grub-nilfs2-back");
    let d = t.p("/d");
    t.file("/bin/blockdev", "#!/bin/sh\ncase $1 in --flushbufs) echo flush >> \"${2%/*}/log\" ;; --getsize64) wc -c < \"$2\" | tr -d ' ' ;; *) exit 1 ;; esac\n");
    t.file("/bin/sync", &format!("#!/bin/sh\necho sync >> {}/log\n", d.display()));
    for b in ["/bin/blockdev", "/bin/sync"] {
        std::process::Command::new("chmod")
            .arg("755")
            .arg(t.p(b))
            .status()
            .unwrap();
    }
    let path = format!(
        "{}:{}",
        t.p("/bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let size = 65 * 1024;
    let at = (size / 4096 - 1) * 4096;
    let mut img = vec![0u8; size];
    img[size - 1] = 0xaa;
    img[at..at + 8].copy_from_slice(&[2, 0, 0, 0, 0, 0, 0x34, 0x34]);
    img[at + 8..at + 16].copy_from_slice(b"rest of ");
    let disk = t.p("/d/disk");
    let log = t.p("/d/log");
    let cnt = t.p("/d/cnt");
    // GRUB: logs the magic it sees; while cnt > 0, NILFS2 writes the
    // magic back during the run, which then exits $1; else it exits $2.
    let grub = format!(
        "m=$(dd if={disk} bs=1 skip={o} count=2 status=none | od -An -tx1 | tr -d ' \\n'); echo \"grub $m\" >> {log}; n=$(cat {cnt}); \
         if [ \"$n\" -gt 0 ]; then echo $((n - 1)) > {cnt}; printf 44 | dd of={disk} bs=1 seek={o} count=2 conv=notrunc status=none; exit \"$1\"; fi; exit \"$2\"",
        disk = disk.display(),
        log = log.display(),
        cnt = cnt.display(),
        o = at + 6
    );
    // (rewrites, exit when rewritten, exit otherwise) -> (status, runs)
    for (n, rc_back, rc, want, runs) in [
        (1, 1, 0, 0, 2),
        (9, 1, 0, 1, 3),
        (1, 0, 0, 0, 1),
        (0, 1, 1, 1, 1),
    ] {
        t.file("/d/disk", &img);
        t.file("/d/cnt", format!("{n}\n").as_bytes());
        let _ = std::fs::remove_file(&log);
        let o = std::process::Command::new("sh")
            .args([
                "-c",
                GRUB_BIOS_NILFS2,
                "sh",
                disk.to_str().unwrap(),
                "sh",
                "-c",
                &grub,
                "grub",
                &rc_back.to_string(),
                &rc.to_string(),
            ])
            .env("PATH", &path)
            .output()
            .unwrap();
        let what = format!("{n} {rc_back} {rc}: {}", String::from_utf8_lossy(&o.stderr));
        assert_eq!(o.status.code(), Some(want), "{what}");
        let seen = std::fs::read_to_string(&log).unwrap();
        // The last run's magic still cleared (fewer rewrites than runs): put back.
        let run = "sync\nflush\ngrub 0000\nflush\n";
        let back = if n < runs { "flush\n" } else { "" };
        assert_eq!(seen, format!("flush\n{}{back}", run.repeat(runs)), "{what}");
        assert_eq!(std::fs::read(&disk).unwrap(), img, "{what}: the disk changed");
        assert_eq!(
            String::from_utf8_lossy(&o.stdout).contains("its magic cleared again"),
            runs > 1,
            "{what}"
        );
    }
}

#[test]
fn update_grub_lang() {
    let j = sample::bios_mbr().replace(
        r#""grub": {"debconf""#,
        r#""grub": {"grub_cfg": {"lang": "en_US"}, "debconf""#,
    );
    let bt = text(built_from(&j, &[]).stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=en_US.UTF-8 update-grub\n"),
        "{bt}"
    );
}

/// KDE neon: Ubuntu's update-grub, and its GRUB through shim in EFI/neon.
#[test]
fn kde_neon_boot_tools() {
    let neon = sample::bios_mbr().replace(
        r#""id": "debian", "version_id": "13""#,
        r#""id": "neon", "version_id": "24.04""#,
    );
    let bt = text(built_from(&neon, &[]).stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C update-grub\n")
            && !bt.contains("grub-mkconfig"),
        "{bt}"
    );
    let entry = r#"{"number": "0001", "description": "neon", "file": "\\EFI\\neon\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    let uefi = neon
        .replace(
            r#""firmware": {"mode": "bios"}"#,
            r#""firmware": {"mode": "uefi"}"#,
        )
        .replace(r#""firmware": "bios""#, r#""firmware": "uefi""#)
        .replace(
            r#""efi": null,"#,
            &format!(r#""efi": {{"entries": [{entry}], "boot_order": ["0001"]}}, "esps": [],"#),
        );
    let bt = text(built_from(&uefi, &[]).stage(Stage::Boot));
    let at = bt.find("--bootloader-id=").expect(&bt) + "--bootloader-id=".len();
    assert_eq!(bt[at..].split_whitespace().next(), Some("neon"), "{bt}");
    assert!(
        bt.contains("update-grub\n") && !bt.contains("grub-mkconfig"),
        "{bt}"
    );
}

/// openSUSE Leap 16 on UEFI (docs/design/leap16.md, L2): GRUB 2
/// through shim in EFI/opensuse, as Fedora's and Tumbleweed's: no
/// grub2-install or shim-install over the signed files the ESP brings
/// back, grub2-mkconfig, dracut, and the source's boot entry made again.
#[test]
fn leap16_uefi_grub_through_shim() {
    let entry = r#"{"number": "0001", "description": "opensuse-secureboot", "file": "\\EFI\\opensuse\\shim.efi", "partition": {"device": "vda1"}}"#;
    let j = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "opensuse-leap", "version_id": "16.1""#)
        // This bko-holt's dump: its package list is the source's own
        // (`foreign_package_list`).
        .replace(r#""boot": {"#, r#""boot": {"package_db": "rpm", "#)
        .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
        .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, r#""loader": {"name": "grub", "firmware": "uefi", "via_shim": true}"#)
        .replace(r#""efi": null,"#, &format!(r#""efi": {{"entries": [{entry}], "boot_current": "0001", "boot_order": ["0001"]}}, "esps": [],"#))
        .replace(r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#, r#""grub": {"dir": "/boot/grub2"}, "initramfs": {"generator": "dracut"}"#);
    assert!(
        j.contains("opensuse-leap")
            && j.contains("/boot/grub2")
            && j.contains("shim.efi")
            && j.contains(r#""via_shim": true"#)
    );
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    for no in [
        "grub2-install",
        "grub-install",
        "shim-install",
        "update-grub",
        "grub-mkconfig",
    ] {
        assert!(!bt.contains(no), "{no}: {bt}");
    }
    let cfg = "chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n";
    let nvram = "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label opensuse-secureboot --loader '\\EFI\\opensuse\\shim.efi'\n";
    let (d, c, e) = (
        bt.find("dracut --force").expect(&bt),
        bt.find(cfg).expect(&bt),
        bt.find(nvram).expect(&bt),
    );
    assert!(d < c && c < e, "{bt}");
    assert!(
        bt.contains("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE)")),
        "{:?}",
        b.notes
    );
    // The loader's directory is the entry's, EFI/opensuse.
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdb".into())],
        ..Mapping::default()
    };
    let b = Builder {
        layout: &l,
        dumped: &l,
        opts: &o,
        names: Names {
            layout: &l,
            mapping: &m,
            made: BTreeMap::new(),
            nowhere: RefCell::default(),
        },
        problems: vec![],
        notes: vec![],
        codes: vec![],
        note_codes: vec![],
        closers: vec![],
        openers: vec![],
        kept: vec![],
        pools: vec![],
        filesystems: vec![],
        datasets: vec![],
        mount_points: vec![],
        fam: None,
        btrfs: BTreeMap::new(),
        not_made: BTreeMap::new(),
        readonly_later: vec![],
        be_mounts: vec![],
        be_restored: vec![],
        key_asks: vec![],
        under: BTreeMap::new(),
        accepted: BTreeSet::new(),
        luks_unread: Vec::new(),
        unmade: BTreeSet::new(),
        lost_said: BTreeSet::new(),
        own_first: None,
        unlisted_btrfs_ways: vec![],
        unlisted_globs: vec![],
        grub_efi_written: None,
        zfs_set_aside: vec![],
        zfs_stale: vec![],
        md_left_out: vec![],
        unbacked: vec![],
        closed: vec![],
        unmounted: vec![],
        bare_disks: vec![],
        left_empty_paths: vec![],
        hidden: crate::covered::Hidden::default(),
        moved: vec![],
        moved_globs: vec![],
        moved_dirs: vec![],
        last: crate::load::landing::Last::default(),
    };
    assert_eq!(b.bootloader_id(), "opensuse");
    assert_eq!(
        (b.grub_tool("install"), b.grub_tool("mkconfig")),
        ("grub2-install", "grub2-mkconfig")
    );
}

/// openSUSE Leap 16 on BIOS (no guest: docs/design/leap16.md):
/// Tumbleweed's arm, grub2-install --target=i386-pc and grub2-mkconfig.
/// The tumbleweed guest's dump, named Leap 16.1, plans the same boot
/// stage.
#[test]
fn leap16_bios_is_tumbleweeds() {
    let tw = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/tumbleweed/src.json"
    ))
    .unwrap();
    let leap = tw
        .replace(
            "\"id\": \"opensuse-tumbleweed\",\n    \"version_id\": \"20261103\"",
            "\"id\": \"opensuse-leap\",\n    \"version_id\": \"16.1\"",
        )
        .replace(
            r#""pretty_name": "openSUSE Tumbleweed""#,
            r#""pretty_name": "openSUSE Leap 16.1""#,
        );
    assert!(
        leap.contains(r#""id": "opensuse-leap""#)
            && !leap.contains(r#""id": "opensuse-tumbleweed""#)
    );
    let (a, b) = (built_from(&tw, &[]), built_from(&leap, &[]));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(bt, text(a.stage(Stage::Boot)));
    assert!(
        bt.contains("grub2-install --target=i386-pc /dev/vdb\n")
            && bt.contains("grub2-mkconfig -o /boot/grub2/grub.cfg\n"),
        "{bt}"
    );
    assert!(
        bt.contains("dracut --force")
            && !bt.contains("grub-install")
            && !bt.contains("update-grub"),
        "{bt}"
    );
}

/// AlmaLinux 10 on UEFI (docs/design/alma.md): Rocky's and Fedora's arm,
/// GRUB 2 through shim in EFI/almalinux.  No grub2-install over the
/// signed files the ESP brings back; dracut, grub2-mkconfig, and the
/// source's boot entry (\EFI\almalinux\shimx64.efi) made again.
#[test]
fn almalinux10_uefi_grub_through_shim() {
    let entry = r#"{"number": "0002", "description": "AlmaLinux", "file": "\\EFI\\almalinux\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    let j = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "almalinux", "version_id": "10.3""#)
        // This bko-holt's dump: its package list is the source's own
        // (`foreign_package_list`).
        .replace(r#""boot": {"#, r#""boot": {"package_db": "rpm", "#)
        .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
        .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, r#""loader": {"name": "grub", "firmware": "uefi", "via_shim": true}"#)
        .replace(r#""efi": null,"#, &format!(r#""efi": {{"entries": [{entry}], "boot_current": "0002", "boot_order": ["0002"]}}, "esps": [],"#))
        .replace(r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#, r#""grub": {"dir": "/boot/grub2"}, "initramfs": {"generator": "dracut"}"#);
    assert!(
        j.contains(r#""id": "almalinux""#)
            && j.contains("/boot/grub2")
            && j.contains("shimx64.efi")
            && j.contains(r#""via_shim": true"#)
    );
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    for no in [
        "grub2-install",
        "grub-install",
        "shim-install",
        "update-grub",
        "grub-mkconfig",
    ] {
        assert!(!bt.contains(no), "{no}: {bt}");
    }
    let cfg = "chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n";
    let nvram = "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label AlmaLinux --loader '\\EFI\\almalinux\\shimx64.efi'\n";
    let (d, c, e) = (
        bt.find("dracut --force").expect(&bt),
        bt.find(cfg).expect(&bt),
        bt.find(nvram).expect(&bt),
    );
    assert!(d < c && c < e, "{bt}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE)")),
        "{:?}",
        b.notes
    );
    // Load takes it by its osrel row, and only by its ID.
    let other = j.replace(r#""id": "almalinux""#, r#""id": "alma""#);
    let e = Layout::from_json(crate::json::parse(&other).unwrap())
        .err()
        .expect("refused");
    assert!(
        e.contains("the source system is alma 10.3") && e.contains("AlmaLinux 10,"),
        "{e}"
    );
}

/// AlmaLinux 10 on BIOS (no guest): the rocky10-lvm guest's dump, named
/// AlmaLinux 10.3, plans Rocky's boot stage: grub2-install
/// --target=i386-pc, grub2-mkconfig and dracut.
#[test]
fn almalinux10_bios_is_rockys() {
    let rocky = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/rocky10-lvm/src.json"
    ))
    .unwrap();
    let alma = rocky
        .replace(
            "\"id\": \"rocky\",\n    \"version_id\": \"10.2\"",
            "\"id\": \"almalinux\",\n    \"version_id\": \"10.3\"",
        )
        .replace(
            r#""pretty_name": "Rocky Linux 10.2 (Red Quartz)""#,
            r#""pretty_name": "AlmaLinux 10.3 (Mauve Lion)""#,
        );
    assert!(alma.contains(r#""id": "almalinux""#) && !alma.contains(r#""id": "rocky""#));
    let (a, b) = (built_from(&rocky, &[]), built_from(&alma, &[]));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(bt, text(a.stage(Stage::Boot)));
    assert!(
        bt.contains("grub2-install --target=i386-pc /dev/vdb\n")
            && bt.contains("grub2-mkconfig -o /boot/grub2/grub.cfg\n")
            && bt.contains("dracut --force"),
        "{bt}"
    );
}

/// elementary OS (docs/design/elementary.md, decision 5): Ubuntu's
/// update-grub by its ID, not grub-mkconfig.
#[test]
fn elementary_boot_tools() {
    let e = sample::bios_mbr().replace(
        r#""id": "debian", "version_id": "13""#,
        r#""id": "elementary", "version_id": "8""#,
    );
    let bt = text(built_from(&e, &[]).stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C update-grub\n")
            && !bt.contains("grub-mkconfig"),
        "{bt}"
    );
}

/// --removable on elementary 8 (elementary8-luks's dump, the corpus's):
/// its grub-install is Ubuntu's 2.12, which has no
/// --force-extra-removable (`BackShot2`, the slim builder's seed 2: load
/// boot failed on "unrecognized option") but --no-extra-removable, and
/// writes the fallback path by default.  The option is chosen by the
/// restored grub-install's --help: Debian's when it lists it, nothing
/// when it lists Ubuntu's, upstream's copy when neither; then the
/// fallback must be EFI/ubuntu's shim or GRUB, or load fails.
#[test]
fn elementary_removable_by_its_grub_installs_help() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/elementary8-luks/src.json"
    ))
    .unwrap();
    let install = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram";
    let b = built_from(&j, &["--removable"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(
        bt.matches("sh -c 'h=$(chroot /mnt/bko-target grub-install --help 2>&1); case \"$h\" in ")
            .count(),
        1,
        "{bt}"
    );
    assert!(
        bt.contains(&format!(
            "*--force-extra-removable*) {install} --force-extra-removable ;; "
        )),
        "{bt}"
    );
    assert!(
        bt.contains(&format!("*--no-extra-removable*) {install} ;; ")),
        "{bt}"
    );
    let copy = "mkdir -p /mnt/bko-target/boot/efi/EFI/BOOT && cp /mnt/bko-target/boot/efi/EFI/ubuntu/shimx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI && cp /mnt/bko-target/boot/efi/EFI/ubuntu/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/grubx64.efi";
    assert!(
        bt.contains(&format!("*) {install} && {copy} ;; esac && ")),
        "{bt}"
    );
    assert!(bt.contains("{ cmp -s /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI /mnt/bko-target/boot/efi/EFI/ubuntu/shimx64.efi || cmp -s /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI /mnt/bko-target/boot/efi/EFI/ubuntu/grubx64.efi || { echo \"--removable: EFI/BOOT/BOOTX64.EFI is not a copy of EFI/ubuntu/shimx64.efi or grubx64.efi after grub-install\" >&2; exit 1; }; }'\n"), "{bt}");
    // grub-install runs once, in the script: no other step of its own.
    assert!(!bt.contains(&format!("\n{install}")), "{bt}");
    // Without --removable: grub-install as ever, no probe.
    let bt = text(built_from(&j, &[]).stage(Stage::Boot));
    assert!(
        bt.contains(&format!("\n{install}\n"))
            && !bt.contains("grub-install --help")
            && !bt.contains("extra-removable"),
        "{bt}"
    );
}

/// `debian_grub_removable()`'s script, run by sh on fake grub-installs: each
/// --help picks its arm, and a fallback that isn't the loader fails.
#[test]
fn debian_grub_removable_script_runs() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/elementary8-luks/src.json"
    ))
    .unwrap();
    let b = built_from(&j, &["--removable"]);
    let cmd = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.len() == 3 && c.argv[2].starts_with("h=$(chroot"))
        .expect("the script")
        .argv[2]
        .clone();
    let dir = crate::testutil::TempDir::new("debrm");
    let root = dir.path().to_str().unwrap().to_string();
    // chroot T grub-install ARGS: a fake chroot that runs T's fake
    // grub-install, which logs its arguments and writes what HELP says.
    let bin = format!("{root}/bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake_chroot = format!("#!/bin/sh\nshift\nexec \"{root}/$@\"\n");
    std::fs::write(format!("{bin}/chroot"), fake_chroot).unwrap();
    let run = |help: &str, writes_fallback: bool| -> (bool, String) {
        let t = format!("{root}/t");
        let _ = std::fs::remove_dir_all(&t);
        std::fs::create_dir_all(format!("{t}/boot/efi/EFI/ubuntu")).unwrap();
        let fb = if writes_fallback {
            "mkdir -p \"$T/boot/efi/EFI/BOOT\"; cp \"$T/boot/efi/EFI/ubuntu/shimx64.efi\" \"$T/boot/efi/EFI/BOOT/BOOTX64.EFI\""
        } else {
            ":"
        };
        let gi = format!(
            "#!/bin/sh\nT={t}\nif [ \"$1\" = --help ]; then echo '{help}'; exit 0; fi\necho \"$@\" > {root}/args\necho shim > $T/boot/efi/EFI/ubuntu/shimx64.efi\necho grub > $T/boot/efi/EFI/ubuntu/grubx64.efi\ncase \"$*\" in *--force-extra-removable*) mkdir -p $T/boot/efi/EFI/BOOT; cp $T/boot/efi/EFI/ubuntu/shimx64.efi $T/boot/efi/EFI/BOOT/BOOTX64.EFI;; *) {fb};; esac\n"
        );
        let p = format!("{root}/grub-install");
        std::fs::write(&p, gi).unwrap();
        for f in [&p, &format!("{bin}/chroot")] {
            std::process::Command::new("chmod")
                .args(["+x", f])
                .status()
                .unwrap();
        }
        let script = cmd.replace("/mnt/bko-target", &t);
        let ok = std::process::Command::new("sh")
            .arg("-c")
            .arg(&script)
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .status()
            .unwrap()
            .success();
        (
            ok,
            std::fs::read_to_string(format!("{root}/args")).unwrap_or_default(),
        )
    };
    // Debian's: its option given, it writes the fallback.
    let (ok, args) = run(
        "      --force-extra-removable  force installation to the removable media path also",
        false,
    );
    assert!(
        ok && args
            .trim_end()
            .ends_with("--no-nvram --force-extra-removable"),
        "{args}"
    );
    // Ubuntu's 2.12: no option, its default writes it.
    let (ok, args) = run(
        "      --no-extra-removable   Do not install bootloader code to the removable",
        true,
    );
    assert!(ok && args.trim_end().ends_with("--no-nvram"), "{args}");
    // Ubuntu's, had its default not written it: load fails, not silently.
    let (ok, _) = run(
        "      --no-extra-removable   Do not install bootloader code to the removable",
        false,
    );
    assert!(!ok);
    // Neither option: upstream's copy (shim and GRUB), then checked.
    let (ok, args) = run(
        "      --removable            the installation device is removable.",
        false,
    );
    assert!(ok && args.trim_end().ends_with("--no-nvram"), "{args}");
    let t = format!("{root}/t/boot/efi/EFI/BOOT");
    assert_eq!(
        std::fs::read_to_string(format!("{t}/BOOTX64.EFI")).unwrap(),
        "shim\n"
    );
    assert_eq!(
        std::fs::read_to_string(format!("{t}/grubx64.efi")).unwrap(),
        "grub\n"
    );
}

/// zfs-vdev-devid (docs/design/zfs-vdev-devid.md): which pools are
/// imported again by a scan.  A source vdev with a `devid` or `phys_path`
/// (a non-empty string), in its labels' tree or in `zpool status -j`'s,
/// at any depth (a mirror's children): yes; none, or null or empty: no.
#[test]
fn zfs_records_dev_strs_decides_from_the_dump() {
    let p = |j: &str| crate::json::parse(j).unwrap();
    let label = |vdev: &str| p(&format!(r#"{{"name":"tank","top_level_vdevs":[{vdev}]}}"#));
    let none = p(r#"{"name":"tank","vdevs":{"vdevs":{"tank":{"vdevs":{"/dev/vda3":{"path":"/dev/vda3"}}}}}}"#);
    let cases: [(Option<Value>, &Value, bool); 9] = [
        (None, &none, false),
        (Some(label(r#"{"type":"disk","path":"/dev/vda3"}"#)), &none, false),
        (Some(label(r#"{"type":"disk","path":"/dev/vda3","devid":null,"phys_path":null}"#)), &none, false),
        (Some(label(r#"{"type":"disk","path":"/dev/vda3","devid":"","phys_path":""}"#)), &none, false),
        (Some(label(r#"{"type":"disk","path":"/dev/mapper/v","devid":"dm-uuid-CRYPT-LUKS2-a-v"}"#)), &none, true),
        (Some(label(r#"{"type":"disk","path":"/dev/mapper/v","phys_path":"/dev/disk/by-uuid/7"}"#)), &none, true),
        (
            Some(label(r#"{"type":"mirror","children":[{"type":"disk","path":"/dev/vda3"},{"type":"disk","path":"/dev/vdb3","devid":"ata-X-part3"}]}"#)),
            &none,
            true,
        ),
        (None, &p(r#"{"name":"tank","vdevs":{"vdevs":{"tank":{"vdevs":{"/dev/vda3":{"path":"/dev/vda3","phys_path":"pci-0000:00:05.0"}}}}}}"#), true),
        (None, &p(r#"{"name":"tank","vdevs":{"vdevs":{"tank":{"vdevs":{"/dev/vda3":{"path":"/dev/vda3","devid":null}}}},"spares":null}}"#), false),
    ];
    for (i, (l, pool, want)) in cases.iter().enumerate() {
        assert_eq!(records_dev_strs(l.as_ref(), pool), *want, "case {i}");
    }
}

/// V (a dump) with DEVID and PHYS set on its pool labels' first top-level
/// vdev of pool POOL (at PATH below it: a mirror's child), and on the
/// matching leaf in `zpool status -j`'s tree.
fn with_dev_strs(v: &mut Value, pool: &str, path: &[&str], devid: &str, phys: &str) {
    let labels = at_mut(v, &["storage", "zfs", "pools_from_labels"]);
    let Value::Arr(ls) = labels else { panic!() };
    let l = ls
        .iter_mut()
        .find(|l| l.get("name").and_then(Value::as_str) == Some(pool))
        .unwrap();
    let leaf = at_mut(l, &[&["top_level_vdevs", "0"][..], path].concat());
    let Value::Obj(o) = leaf else { panic!() };
    o.retain(|(k, _)| k != "devid" && k != "phys_path");
    o.push(("devid".into(), devid.into()));
    o.push(("phys_path".into(), phys.into()));
}

/// zfs-vdev-devid: on Linux, a pool whose source vdevs record a `devid` or
/// `phys_path` is, after its reguid and its own dataset's unmount, exported
/// (udev shown its devices again, settled) and imported again by a scan
/// of its own devices, as open imports it (by its GUID, -N, cachefile=none,
/// under the source's hostid, F6): a cache-file import (the restored
/// system's first) never writes them.  The rest of the plan as before; a
/// pool without them, or FreeBSD's, as before.
#[test]
fn zfs_pool_with_source_devids_is_imported_again_by_a_scan() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-zfs/src.json"
    ))
    .unwrap();
    let src = crate::json::parse(&j).unwrap();
    let h = src
        .at(&["storage", "zfs", "pools_from_labels", "0", "hostid"])
        .and_then(Value::as_u64)
        .unwrap();
    let g = src
        .at(&["storage", "zfs", "pools_from_labels", "0", "pool_guid"])
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    let before = built_from(&j, &[]);
    let asm0 = text(before.stage(Stage::Assemble));
    assert!(!asm0.contains("zpool export") && !asm0.contains("zpool import"), "{asm0}");
    let mut v = src.clone();
    with_dev_strs(&mut v, "rpool", &[], "virtio-bkodisk-part3", "virtio-pci-0000:00:05.0");
    let b = built_from(&v.compact(), &[]);
    let asm = text(b.stage(Stage::Assemble));
    let lines: Vec<&str> = asm.lines().collect();
    let at = |w: &str| lines.iter().position(|l| l.contains(w)).unwrap_or_else(|| panic!("{w}: {asm}"));
    let (reguid, unmount, export, import) = (
        at(&format!("zpool reguid -g {g} rpool")),
        at("zfs unmount"),
        at("zpool export rpool"),
        at("zpool import "),
    );
    assert!(reguid < unmount && unmount < export && export < import, "{asm}");
    let ex = lines[export];
    assert!(ex.contains("until udevadm settle; zpool export rpool; do"), "{ex}");
    assert!(ex.contains("; udevadm trigger --action=change /dev/vdb3 || echo \"warning: udevadm trigger failed"), "{ex}");
    assert!(ex.ends_with("; udevadm settle || echo \"warning: udevadm settle failed, so the pool'\\''s vdevs may get no devid or phys_path\" >&2'"), "{ex}");
    let im = lines[import];
    assert!(
        im.contains(&format!("zpool import -f -N -o cachefile=none -R /mnt/bko-target -d /dev/vdb3 {g} 9>&-")),
        "{im}"
    );
    assert!(im.starts_with("sh -c 'zpool list -H -o name rpool >/dev/null 2>&1 && exit 0; ho=; pb() { "), "{im}");
    assert!(im.contains(&format!("{{ echo {h} > /sys/module/spl/parameters/spl_hostid; }}")), "{im}");
    assert!(asm.contains("# ZFS pool rpool: imported again by a scan of its own devices, nothing mounted, so that its vdevs' labels and the restored zpool.cache record their devid and phys_path"), "{asm}");
    assert!(b.stage(Stage::Assemble).iter().filter(|c| c.warns).count() >= 3);
    // The same import as open's, why aside.
    let open = text(b.stage(Stage::Open));
    assert!(open.lines().any(|l| l == im), "{open}\n{im}");
    // Nothing else changed: the plan is the one before, with the two steps.
    let strip = |cs: &[Cmd]| -> Vec<String> {
        cs.iter()
            .map(Cmd::shell)
            .filter(|c| !c.contains("zpool export rpool") && !c.contains("zpool import "))
            .collect()
    };
    for st in [Stage::Partition, Stage::Assemble, Stage::Format, Stage::Mount, Stage::Boot, Stage::Close, Stage::Open] {
        assert_eq!(strip(before.stage(st)), strip(b.stage(st)), "{st:?}");
    }
    assert_eq!(b.stage(Stage::Assemble).len(), before.stage(Stage::Assemble).len() + 2);
    // FreeBSD: no rescan (its ZFS writes no such strings this way).
    let mut f = v.clone();
    if let Value::Obj(o) = at_mut(&mut f, &["os"]) {
        o.retain(|(k, _)| k != "family");
        o.push(("family".into(), "freebsd".into()));
    }
    let fb = text(built_from(&f.compact(), &[]).stage(Stage::Assemble));
    assert!(!fb.contains("zpool export") && !fb.contains("zpool import"), "{fb}");
}

/// zfs-vdev-devid with more than one pool (Ubuntu's bpool and rpool): only
/// the pool whose source vdevs record them is imported again; and with a
/// mirror whose root is an encryption root (ubuntu26-zfsmirror): each of
/// its devices shown to udev and named to the import, and its key loaded
/// again after, before the datasets below it are made.
#[test]
fn zfs_rescan_is_per_pool_and_loads_the_roots_key() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/ubuntu26-zfs/src.json"
    ))
    .unwrap();
    let mut v = crate::json::parse(&j).unwrap();
    with_dev_strs(&mut v, "rpool", &[], "", "/dev/disk/by-uuid/1");
    let asm = text(built_from(&v.compact(), &[]).stage(Stage::Assemble));
    assert!(asm.contains("zpool export rpool;"), "{asm}");
    assert!(!asm.contains("zpool export bpool"), "{asm}");
    assert_eq!(asm.matches("zpool import ").count(), 1, "{asm}");
    assert!(asm.contains(" -d /dev/vdb4 "), "{asm}");
    assert!(!asm.contains(" -d /dev/vdb2 "), "{asm}");

    let mut v = crate::json::parse(&zfsmirror_json()).unwrap();
    with_dev_strs(&mut v, "rpool", &["children", "1"], "virtio-b-part3", "");
    let b = zfsmirror_built(&v.compact(), &[("vda", "sdq"), ("vdb", "sdr")]);
    let asm = text(b.stage(Stage::Assemble));
    let lines: Vec<&str> = asm.lines().collect();
    let at = |w: &str| lines.iter().position(|l| l.contains(w)).unwrap_or_else(|| panic!("{w}: {asm}"));
    let (export, import, key) = (at("zpool export rpool"), at("zpool import "), at("zfs load-key -L "));
    assert!(lines[export].contains("udevadm trigger --action=change /dev/sdq3 /dev/sdr3 ||"), "{}", lines[export]);
    assert!(lines[import].contains(" -d /dev/sdq3 -d /dev/sdr3 "), "{}", lines[import]);
    assert!(export < import && import < key, "{asm}");
    assert!(lines[key].contains(&format!("keystatus rpool)\" = available ] || zfs load-key -L file://{RUN_DIR}/keys/rpool rpool")), "{}", lines[key]);
    // Before any dataset below the root is made.
    let first_child = at("zfs create ");
    assert!(key < first_child, "{asm}");
}

/// zfs-vdev-devid review: the rescan's first step fails only when the
/// export does.  udev's trigger and settle after it (udevadm missing, or
/// its queue busy past settle's timeout) are warnings, so an exported pool
/// always goes on to the import; an export that keeps failing (busy) ends
/// the step 1, after settled_loop's tries, the pool still imported.
#[test]
fn zfs_rescan_export_step_fails_only_on_the_export() {
    let mut v = corpus_dump("debian13-zfs");
    with_dev_strs(&mut v, "rpool", &[], "virtio-bkodisk-part3", "");
    let b = built_from(&v.compact(), &[]);
    let script = b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| c.argv.len() == 3 && c.argv[2].contains("zpool export rpool"))
        .map(|c| c.argv[2].clone())
        .unwrap();
    let t = crate::testutil::TempDir::new("zfs-rescan-export");
    let (r, tmp) = (t.path().join("root"), t.path().join("tmp"));
    std::fs::create_dir_all(&r).unwrap();
    let log = t.path().join("calls");
    let rec = |ret: &str| format!("echo \"$(basename \"$0\") $*\" >> {}; {ret}", log.display());
    // udevadm fails every time (settle and trigger); the export works.
    let udev_fails = fakes(
        t.path(),
        &[("udevadm", rec("exit 1")), ("zpool", rec("exit 0")), ("sleep", ":".into())],
    );
    for sh in shells() {
        let _ = std::fs::remove_file(&log);
        let o = run_script_in(&sh, &script, &udev_fails, &r, &tmp, None);
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{sh:?}: {err}");
        assert!(err.contains("warning: udevadm trigger failed"), "{sh:?}: {err}");
        assert!(err.contains("warning: udevadm settle failed"), "{sh:?}: {err}");
        let calls = std::fs::read_to_string(&log).unwrap();
        assert_eq!(calls.matches("zpool export rpool").count(), 1, "{calls}");
        assert!(calls.trim_end().ends_with("udevadm settle"), "{calls}");
    }
    // The export fails every try: the step fails, and runs no udev step after.
    let busy = fakes(
        t.path(),
        &[("udevadm", rec("exit 0")), ("zpool", rec("exit 1")), ("sleep", ":".into())],
    );
    let _ = std::fs::remove_file(&log);
    let o = run_script(&script, &busy, &r, &tmp, None);
    assert_eq!(o.status.code(), Some(1));
    let calls = std::fs::read_to_string(&log).unwrap();
    assert_eq!(calls.matches("zpool export rpool").count(), 5, "{calls}");
    assert!(!calls.contains("udevadm trigger"), "{calls}");
}

/// zfs-vdev-devid review, the rescan's import in its other forms: (a) a
/// pool renamed here (the system load runs on has an rpool) is imported
/// as `-t GUID HERE`, its root's key loaded under HERE, and both come
/// before the `zfs set mountpoint=/NAME HERE` of a pool whose own
/// mountpoint isn't local; (b) with no pool GUID in the dump it is imported
/// by its name; (c) with no source hostid, with no F6 wrapper.
#[test]
fn zfs_rescan_import_renamed_no_guid_no_hostid() {
    let lines_of = |b: &Built| text(b.stage(Stage::Assemble));
    let find = |asm: &str, w: &str| -> usize {
        asm.lines().position(|l| l.contains(w)).unwrap_or_else(|| panic!("{w}: {asm}"))
    };
    // (a)
    let mut v = crate::json::parse(&zfsmirror_json()).unwrap();
    with_dev_strs(&mut v, "rpool", &[], "virtio-a-part3", "");
    let g = v
        .at(&["storage", "zfs", "pools_from_labels", "0", "pool_guid"])
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    if let Value::Arr(ds) = at_mut(&mut v, &["storage", "zfs", "tools", "datasets"]) {
        let root = ds
            .iter_mut()
            .find(|d| d.get("name").and_then(Value::as_str) == Some("rpool"))
            .unwrap();
        *at_mut(root, &["properties", "mountpoint", "source"]) = "default".into();
    }
    let l = Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "sdq".into()), ("vdb".into(), "sdr".into())],
        pool_names: vec![("rpool".into(), "rpool_bko".into())],
        ..Mapping::default()
    };
    let b = build(&l, &o, &m);
    let asm = lines_of(&b);
    let (export, import, key, set_mp) = (
        find(&asm, "zpool export rpool_bko;"),
        find(&asm, "zpool import "),
        find(&asm, "zfs load-key -L "),
        find(&asm, "zfs set mountpoint=/rpool rpool_bko"),
    );
    assert!(export < import && import < key && key < set_mp, "{asm}");
    let al: Vec<&str> = asm.lines().collect();
    assert!(al[import].starts_with("sh -c 'zpool list -H -o name rpool_bko >/dev/null 2>&1 && exit 0; "), "{}", al[import]);
    assert!(al[import].contains(&format!(" -d /dev/sdq3 -d /dev/sdr3 -t {g} rpool_bko 9>&-")), "{}", al[import]);
    assert!(al[key].ends_with(&format!("zfs load-key -L file://{RUN_DIR}/keys/rpool rpool_bko'")), "{}", al[key]);
    assert!(!asm.contains("zpool export rpool;") && !asm.contains(" rpool'\n"), "{asm}");

    // (b) and (c), on debian13-zfs.
    let base = || {
        let mut v = corpus_dump("debian13-zfs");
        with_dev_strs(&mut v, "rpool", &[], "virtio-bkodisk-part3", "");
        v
    };
    let import_of = |v: &Value| -> String {
        let asm = lines_of(&built_from(&v.compact(), &[]));
        asm.lines()
            .find(|l| l.contains("zpool import "))
            .unwrap_or_else(|| panic!("{asm}"))
            .to_string()
    };
    let mut no_guid = base();
    if let Value::Obj(o) = at_mut(&mut no_guid, &["storage", "zfs", "pools_from_labels", "0"]) {
        o.retain(|(k, _)| k != "pool_guid");
    }
    if let Value::Obj(o) = at_mut(&mut no_guid, &["storage", "zfs", "tools", "imported_pools", "0", "properties"]) {
        o.retain(|(k, _)| k != "guid");
    }
    let asm = lines_of(&built_from(&no_guid.compact(), &[]));
    assert!(!asm.contains("zpool reguid"), "{asm}");
    let im = import_of(&no_guid);
    assert!(im.contains(" -d /dev/vdb3 rpool 9>&-"), "{im}");
    assert!(im.contains("/sys/module/spl/parameters/spl_hostid"), "{im}");

    let mut no_hostid = base();
    without_label_hostid(&mut no_hostid);
    let g = no_hostid
        .at(&["storage", "zfs", "pools_from_labels", "0", "pool_guid"])
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    assert_eq!(
        import_of(&no_hostid),
        format!("sh -c 'zpool list -H -o name rpool >/dev/null 2>&1 || zpool import -f -N -o cachefile=none -R /mnt/bko-target -d /dev/vdb3 {g}'")
    );
}

/// zfs-vdev-devid review: a pool's spare or cache device is shown to udev
/// and named to the import with its other devices.  (A file vdev isn't
/// planned at all: `leaf` refuses a path that isn't a layout device.)
#[test]
fn zfs_rescan_names_spare_and_cache_devices() {
    for k in ["spares", "l2cache"] {
        let mut v = corpus_value("proxmox9-mirror");
        without_label_hostid(&mut v);
        let pool = at_mut(&mut v, &["storage", "zfs", "tools", "imported_pools", "0", "vdevs"]);
        *at_mut(pool, &["vdevs", "rpool", "vdevs"]) = crate::json::parse(
            r#"{"/dev/vda3": {"name": "/dev/vda3", "vdev_type": "disk", "path": "/dev/vda3", "devid": "virtio-a-part3"}}"#,
        )
        .unwrap();
        *at_mut(pool, &[k]) = crate::json::parse(&format!("{{{}}}", leaf3("vdb"))).unwrap();
        let b = zfsmirror_built(&v.compact(), &[("vda", "vda"), ("vdb", "vdb")]);
        assert!(b.problems.is_empty(), "{k}: {:?}", b.problems);
        let asm = text(b.stage(Stage::Assemble));
        let ex = asm.lines().find(|l| l.contains("zpool export rpool;")).unwrap_or_else(|| panic!("{k}: {asm}"));
        assert!(ex.contains("udevadm trigger --action=change /dev/vda3 /dev/vdb3 ||"), "{k}: {ex}");
        let im = asm.lines().find(|l| l.contains("zpool import ")).unwrap();
        assert!(im.contains(" -d /dev/vda3 -d /dev/vdb3 "), "{k}: {im}");
    }
}

/// zfs-vdev-devid review: illumos' dumps record devid and phys_path, but
/// its load makes no rescan (illumos' ZFS writes them at its own import).
#[test]
fn zfs_rescan_not_on_illumos() {
    let v = corpus_dump("omnios58");
    let pool = v.at(&["storage", "zfs", "tools", "imported_pools", "0"]).unwrap();
    let labels = v.at(&["storage", "zfs", "pools_from_labels", "0"]);
    assert!(records_dev_strs(labels, pool));
    let b = zfsmirror_built(&v.compact(), &[("c3t0d0", "sdq")]);
    let asm = text(b.stage(Stage::Assemble));
    assert!(asm.contains("zpool create "), "{asm}");
    assert!(!asm.contains("zpool export") && !asm.contains("zpool import"), "{asm}");
}

/// The value at PATH (keys and indexes) in V.
fn at_mut<'v>(v: &'v mut Value, path: &[&str]) -> &'v mut Value {
    path.iter().fold(v, |v, k| match v {
        Value::Obj(kv) => &mut kv.iter_mut().find(|(x, _)| x == k).unwrap().1,
        Value::Arr(a) => &mut a[k.parse::<usize>().unwrap()],
        _ => panic!("{k}: not an object or array"),
    })
}

/// V (a dump) with no hostid in its pool labels: its `zpool create`s are
/// plain commands, not F6's `under_hostid` scripts, for the tests that
/// read a create's own words (the vdev layout's tests, audit cmds-2 and
/// lead-2).
fn without_label_hostid(v: &mut Value) {
    if let Value::Arr(ls) = at_mut(v, &["storage", "zfs", "pools_from_labels"]) {
        for l in ls {
            if let Value::Obj(o) = l {
                o.retain(|(k, _)| k != "hostid");
            }
        }
    }
}

/// The corpus's dump NAME with its first ESP's file list FILES (JSON), and
/// its boot entries kept or not (ENTRIES).
fn with_esp_files(name: &str, files: &str, entries: bool) -> String {
    let j = std::fs::read_to_string(format!(
        "{}/tests/corpus/{name}/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let mut v = crate::json::parse(&j).unwrap();
    *at_mut(&mut v, &["boot", "esps", "0", "contents", "files"]) =
        crate::json::parse(files).unwrap();
    if !entries {
        *at_mut(&mut v, &["boot", "efi", "entries"]) = Value::Arr(vec![]);
    }
    v.compact()
}

/// Ubuntu's grub-install writes the fallback path by default, so a
/// fallback that is another system's, by the dump's ESP inventory, is kept
/// with --no-extra-removable, with a boot entry (the usual dual boot) and
/// without one; its own, one that is a copy of nothing found, none at all,
/// and --removable get the command as ever (user, 2026-12-14;
/// docs/design/sparky.md).
#[test]
fn ubuntu_grub_keeps_another_systems_fallback() {
    let install = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram";
    let own = r#"{"path": "EFI/ubuntu/grubx64.efi"}, {"path": "EFI/ubuntu/shimx64.efi"}"#;
    let esp = |rest: &str| format!("[{own}, {rest}]");
    let boot = |name: &str, files: &str, entries: bool, extra: &[&str]| {
        let b = built_from(&with_esp_files(name, files, entries), extra);
        let bt = text(b.stage(Stage::Boot));
        (b, bt)
    };
    // The step that keeps it: in the chroot, grub-install and its
    // arguments in the argv, named grub-install in a `failed` event.
    let keeps = |files: &str, entries: bool, other: &str| {
        let (b, bt) = boot("ubuntu24-uefi", files, entries, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let c = b
            .stage(Stage::Boot)
            .iter()
            .find(|c| c.argv.iter().any(|a| a == "grub-install"))
            .expect(&bt)
            .clone();
        let mut want = vec![
            "chroot",
            "/mnt/bko-target",
            "sh",
            "-c",
            GRUB_KEEP_FALLBACK,
            "sh",
        ];
        want.extend(install.split(' ').skip(2));
        assert_eq!(c.argv, want);
        assert_eq!(
            crate::load::jsonout::program_of(&c).as_deref(),
            Some("grub-install")
        );
        assert!(
            bt.contains(&format!(
                "EFI/BOOT/BOOTX64.EFI is a copy of {other}, not of EFI/ubuntu's loader"
            )),
            "{bt}"
        );
        // Once, and nothing else writes EFI/BOOT.
        assert!(!bt.contains(&format!("\n{install}")), "{bt}");
        assert!(!bt.contains("/EFI/BOOT"), "{bt}");
        assert_eq!(bt.contains("efibootmgr --quiet --create"), entries, "{bt}");
        b.notes.join("\n")
    };
    let of = |file: &str| {
        esp(&format!(
            r#"{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "{file}"}}, {{"path": "{file}", "same_as": "EFI/BOOT/BOOTX64.EFI"}}"#
        ))
    };
    for file in [
        "EFI/debian/shimx64.efi",
        "EFI/fedora/shim.efi",
        "EFI/arch/grubx64.efi",
        "EFI/systemd/systemd-bootx64.efi",
        "EFI/Microsoft/Boot/bootmgfw.efi",
    ] {
        for entries in [true, false] {
            let n = keeps(&of(file), entries, file);
            // With no entry, Debian's note (of a shim or GRUB by its own
            // name); with one, none: the firmware doesn't boot the fallback.
            let named =
                !entries && (file.ends_with("/shimx64.efi") || file.ends_with("/grubx64.efi"));
            assert_eq!(n.contains("not renewed"), named, "{file}: {n}");
            assert!(!n.contains("overwritten"), "{file}: {n}");
        }
    }
    // Named by the other's entry alone, or both naming a third; FAT's case.
    keeps(
        &esp(
            r#"{"path": "EFI/Boot/bootx64.efi"}, {"path": "EFI/Debian/SHIMX64.EFI", "same_as": "EFI/Boot/bootx64.efi"}"#,
        ),
        true,
        "EFI/Debian/SHIMX64.EFI",
    );
    keeps(
        &esp(
            r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/BOOT/a.efi"}, {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/a.efi"}"#,
        ),
        true,
        "EFI/debian/shimx64.efi",
    );

    // As ever: its own (here also a copy of another directory's shim, the
    // same signed one), one that is a copy of nothing found (nor of the
    // file beside it in EFI/BOOT), and none.
    let shared = r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/tuxedo/shimx64.efi"},
        {"path": "EFI/tuxedo/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/ubuntu/grubx64.efi"},
        {"path": "EFI/ubuntu/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}]"#;
    let lone = esp(r#"{"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/debian/shimx64.efi"}"#);
    let beside = esp(
        r#"{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/BOOT/x.efi"}, {"path": "EFI/BOOT/x.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/debian/shimx64.efi"}"#,
    );
    let none = esp(r#"{"path": "EFI/debian/shimx64.efi"}"#);
    for files in [shared, &lone, &beside, &none] {
        for entries in [true, false] {
            let (b, bt) = boot("ubuntu24-uefi", files, entries, &[]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert!(
                bt.contains(&format!("\n{install}\n")) && !bt.contains("extra-removable"),
                "{files}: {bt}"
            );
            assert!(
                !b.notes.iter().any(|n| n.contains("booting fallback")),
                "{files}: {:?}",
                b.notes
            );
        }
    }

    // --removable asks for it: the same boot stage whoever's it is.
    let debs = of("EFI/debian/shimx64.efi");
    let (b, bt) = boot("ubuntu24-uefi", &debs, true, &["--removable"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(bt, boot("ubuntu24-uefi", shared, true, &["--removable"]).1);
    assert!(
        bt.contains(&format!("*--no-extra-removable*) {install} ;; ")),
        "{bt}"
    );

    // --reformat: refused with no entry, over a GRUB copy, as on Debian;
    // a fallback no shim or GRUB is, left, said (not Windows's).
    let reformat: &[&str] = &["--reformat", "/=xfs"];
    let grub = of("EFI/arch/grubx64.efi");
    let (b, bt) = boot("ubuntu24-uefi", &grub, false, reformat);
    let p = b.problems.join("\n");
    assert!(
        p.contains("--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/arch's GRUB, not renewed; ")
            && !p.contains("overwrite"),
        "{p}"
    );
    assert!(bt.contains("--no-extra-removable"), "{bt}");
    let (b, bt) = boot("ubuntu24-uefi", &grub, true, reformat);
    assert!(
        !b.problems.iter().any(|p| p.contains("fallback")) && bt.contains("--no-extra-removable"),
        "{:?}\n{bt}",
        b.problems
    );
    for (file, said) in [
        ("EFI/systemd/systemd-bootx64.efi", true),
        ("EFI/Microsoft/Boot/bootmgfw.efi", false),
    ] {
        let (b, _) = boot("ubuntu24-uefi", &of(file), false, reformat);
        let n = b.notes.join("\n");
        assert_eq!(
            n.contains("is no copy of EFI/ubuntu's loader and is left as restored"),
            said,
            "{n}"
        );
    }

    // ARM64: BOOTAA64.EFI, shimaa64.efi; an x86 fallback beside is nothing
    // to it.
    let arm = r#"[{"path": "EFI/BOOT/BOOTAA64.EFI", "same_as": "EFI/debian/shimaa64.efi"},
        {"path": "EFI/debian/shimaa64.efi", "same_as": "EFI/BOOT/BOOTAA64.EFI"},
        {"path": "EFI/ubuntu/grubaa64.efi"}, {"path": "EFI/ubuntu/shimaa64.efi"}]"#;
    let arm_install = install.replace("x86_64-efi", "arm64-efi");
    let (b, bt) = boot("ubuntu26-arm64", arm, true, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        bt.contains("--no-extra-removable")
            && bt.contains(" grub-install --target=arm64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n")
            && bt.contains("EFI/BOOT/BOOTAA64.EFI is a copy of EFI/debian/shimaa64.efi")
            && !bt.contains(&format!("\n{arm_install}")),
        "{bt}"
    );
    let (_, bt) = boot("ubuntu26-arm64", &debs, true, &[]);
    assert!(bt.contains(&format!("\n{arm_install}\n")), "{bt}");

    // Debian's grub-install doesn't write it: a real Debian's command as it
    // was, beside Ubuntu's fallback too, with an entry or not.
    let deb = r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/ubuntu/shimx64.efi"},
        {"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/debian/shimx64.efi"},
        {"path": "EFI/ubuntu/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"}]"#;
    for entries in [true, false] {
        let (_, bt) = boot("debian13-4kn", deb, entries, &[]);
        assert!(
            bt.contains(&format!("\n{}\n", install.replace("=ubuntu", "=debian")))
                && !bt.contains("extra-removable"),
            "{bt}"
        );
    }
}

/// Under --no-nvram no boot entry is made, and a kept fallback is another
/// system's: where the source started by its entry, the plan says that the
/// firmware won't start this system by itself.
#[test]
fn ubuntu_grub_kept_fallback_without_nvram() {
    let files = |fb: &str| {
        format!(
            r#"[{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "{fb}"}},
            {{"path": "EFI/Microsoft/Boot/bootmgfw.efi"}}, {{"path": "EFI/arch/grubx64.efi"}},
            {{"path": "EFI/debian/shimx64.efi"}}, {{"path": "EFI/ubuntu/shimx64.efi"}}]"#
        )
    };
    let said = |name: &str, fb: &str, entries: bool, extra: &[&str]| {
        let b = built_from(&with_esp_files(name, &files(fb), entries), extra);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let n = b.notes.join("\n");
        assert_eq!(
            n.contains("--no-nvram: no boot entry is made, and the fallback"),
            n.contains(&format!("the fallback EFI/BOOT/BOOTX64.EFI is a copy of {fb}, another system's, left as restored: firmware without the source's entries starts that loader, not this system's; make an entry for EFI/ubuntu's loader")),
            "{n}"
        );
        n.contains("--no-nvram: no boot entry is made")
    };
    let no: &[&str] = &["--no-nvram"];
    for fb in [
        "EFI/debian/shimx64.efi",
        "EFI/arch/grubx64.efi",
        "EFI/Microsoft/Boot/bootmgfw.efi",
    ] {
        assert!(said("ubuntu24-uefi", fb, true, no), "{fb}");
        // Its entry is made; or the source had none, and started (or not)
        // by this same fallback.
        assert!(!said("ubuntu24-uefi", fb, true, &[]), "{fb}");
        assert!(!said("ubuntu24-uefi", fb, false, no), "{fb}");
        // Asked for: this system's loader is at the fallback path.
        assert!(
            !said("ubuntu24-uefi", fb, true, &["--no-nvram", "--removable"]),
            "{fb}"
        );
    }
    // --reformat of this system's / doesn't break the other's fallback: the
    // note, no problem.
    assert!(said(
        "ubuntu24-uefi",
        "EFI/arch/grubx64.efi",
        true,
        &["--no-nvram", "--reformat", "/=xfs"]
    ));
    // Its own fallback, renewed, starts it.
    assert!(!said("ubuntu24-uefi", "EFI/ubuntu/shimx64.efi", true, no));
}

/// NAME's dump with the ESP's FILES, its own entry 0006, and one for DIR's
/// shim, 0007, last in `BootOrder`, that started it.
fn started_from(name: &str, files: &str, dir: &str) -> Value {
    let mut v = crate::json::parse(&with_esp_files(name, files, true)).unwrap();
    let mut e = at_mut(&mut v, &["boot", "efi", "entries", "6"]).clone();
    assert_eq!(e.get("number").and_then(Value::as_str), Some("0006"));
    *at_mut(&mut e, &["number"]) = Value::Str("0007".into());
    *at_mut(&mut e, &["description"]) = Value::Str(dir.into());
    *at_mut(&mut e, &["file"]) = Value::Str(format!("\\EFI\\{dir}\\shimx64.efi"));
    for (k, x) in [("entries", e), ("boot_order", Value::Str("0007".into()))] {
        match at_mut(&mut v, &["boot", "efi", k]) {
            Value::Arr(a) => a.push(x),
            _ => panic!("{k}"),
        }
    }
    *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str("0007".into());
    v
}

/// An ESP's file list: a shim and a GRUB in each of DIRS, all different,
/// and the fallback, with FB (its `same_as`, or nothing) after its path.
fn esp_of(dirs: &[&str], fb: &str) -> String {
    let mut f = vec![format!(r#"{{"path": "EFI/BOOT/BOOTX64.EFI"{fb}}}"#)];
    for d in dirs {
        f.push(format!(r#"{{"path": "EFI/{d}/grubx64.efi"}}"#));
        f.push(format!(r#"{{"path": "EFI/{d}/shimx64.efi"}}"#));
    }
    format!("[{}]", f.join(", "))
}

/// The one --bootloader-id of B's grub-install (--removable's step tries
/// several commands).
fn id_written(b: &Built) -> String {
    let bt = text(b.stage(Stage::Boot));
    let id = |x: &str| x.split_whitespace().next().unwrap().to_string();
    let ids: Vec<String> = bt.split("--bootloader-id=").skip(1).map(id).collect();
    assert!(!ids.is_empty() && ids.iter().all(|x| *x == ids[0]), "{bt}");
    ids[0].clone()
}

/// What the plan says when a boot entry's directory is passed over.
const PASSED_OVER: &str = "this system's own directory: the boot entry that started the source names";

/// Whose the fallback is goes by this system's own directory.  Ubuntu (and
/// elementary, in EFI/ubuntu) started from Debian's GRUB menu
/// (`BootCurrent` is Debian's entry): GRUB goes to EFI/ubuntu, not over
/// Debian's loader, and Debian's fallback is kept, its own renewed (user,
/// 2026-12-14).  With no entry and Debian's fallback, elementary's GRUB
/// still goes to EFI/debian (docs/design/sparky.md, S4): said, and the
/// fallback kept.
#[test]
fn ubuntu_grub_fallback_when_the_entry_is_anothers() {
    let install = |id: &str| {
        format!(
            "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={id} --no-nvram"
        )
    };
    let files = |fb: &str| esp_of(&["debian", "ubuntu"], fb);
    let from_debians_menu =
        |name: &str, fb: &str| started_from(name, &files(fb), "debian").compact();
    let deb_shim = r#", "same_as": "EFI/debian/shimx64.efi""#;
    let deb_grub = r#", "same_as": "EFI/debian/grubx64.efi""#;
    let kept = |j: &str, id: &str, file: &str, extra: &[&str]| {
        let b = built_from(j, extra);
        let (bt, n) = (text(b.stage(Stage::Boot)), b.notes.join("\n"));
        assert!(
            !bt.contains(&format!("\n{}\n", install(id)))
                && bt.contains("*--no-extra-removable*) set -- ")
                && bt.contains(&format!("is a copy of {file}, not of EFI/ubuntu's loader")),
            "{bt}"
        );
        assert_eq!(id_written(&b), id);
        // Nor copied over as a copy of EFI/debian's GRUB.
        assert!(
            !bt.contains("/EFI/BOOT") && !bt.contains("fallback-is-grub"),
            "{bt}"
        );
        // Only one of the two is ever said.
        assert_eq!(n.contains(PASSED_OVER), id == "ubuntu", "{n}");
        assert_eq!(
            n.contains("though EFI/ubuntu is this system's by its name: if EFI/debian is another system's, its loader there is overwritten"),
            id == "debian",
            "{n}"
        );
        (n, b.problems.join("\n"))
    };
    for (fb, file) in [
        (deb_shim, "EFI/debian/shimx64.efi"),
        (deb_grub, "EFI/debian/grubx64.efi"),
    ] {
        for name in ["ubuntu24-uefi", "elementary8"] {
            for extra in [&[][..], &["--reformat", "/=xfs"], &["--no-nvram"]] {
                let (n, p) = kept(&from_debians_menu(name, fb), "ubuntu", file, extra);
                assert!(
                    !n.contains("not renewed") && !p.contains("fallback"),
                    "{n}\n{p}"
                );
                assert_eq!(
                    n.contains("make an entry for EFI/ubuntu's loader"),
                    extra == ["--no-nvram"],
                    "{n}"
                );
            }
        }
        // No entry: as with any fallback that isn't renewed.
        let j = with_esp_files("elementary8", &files(fb), false);
        let (n, p) = kept(&j, "debian", file, &[]);
        assert!(
            n.contains("GRUB is written to EFI/debian, picked with no boot entry to say")
                && n.contains("is a copy of EFI/debian's loader, not renewed"),
            "{n}"
        );
        assert!(p.is_empty(), "{p}");
        // Debian's GRUB doesn't read the filesystem made again: said, not
        // refused.
        let (n, p) = kept(&j, "debian", file, &["--reformat", "/=xfs"]);
        assert!(
            n.contains("is a copy of EFI/debian's loader, not renewed"),
            "{n}"
        );
        assert!(!p.contains("fallback"), "{p}");
    }
    // Ubuntu's own, and nobody's for certain: the command as ever.
    for fb in [r#", "same_as": "EFI/ubuntu/shimx64.efi""#, ""] {
        for name in ["ubuntu24-uefi", "elementary8"] {
            let b = built_from(&from_debians_menu(name, fb), &[]);
            let bt = text(b.stage(Stage::Boot));
            assert!(
                bt.contains(&format!("\n{}\n", install("ubuntu")))
                    && !bt.contains("extra-removable"),
                "{bt}"
            );
            assert!(
                !b.notes
                    .iter()
                    .any(|n| n.contains("this system's by its name")),
                "{:?}",
                b.notes
            );
        }
    }
    // A directory of the system's own choosing, with no other by its name:
    // its fallback is its own.
    let custom = files(deb_shim).replace("EFI/ubuntu/", "EFI/arch/");
    let b = built_from(&with_esp_files("elementary8", &custom, false), &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(bt.contains(&format!("\n{}\n", install("debian"))), "{bt}");
}

/// A boot entry's directory that is positively another system's gives way
/// to this system's own, when the ESP has it with a shim or GRUB (user,
/// 2026-12-14; docs/design/sparky.md); every other keeps its place: one by
/// a name of this system's, a neutral or chosen one, its parent
/// distribution's, and any when the own one isn't there.
#[test]
fn grub_passes_over_an_entry_that_is_anothers() {
    // ID's dump, GRUB's package at VERSION (none: Arch's "grub"), started
    // by the entry for EFI/DIR, with DIRS on the ESP.
    let dump = |id: &str, version: &str, distributor: &str, dir: &str, dirs: &[&str]| {
        let mut v = started_from("ubuntu24-uefi", &esp_of(dirs, ""), dir);
        // The source's own entry, 0006, names nothing here.
        *at_mut(&mut v, &["boot", "efi", "entries", "6", "file"]) =
            Value::Str("\\EFI\\BOOT\\BOOTX64.EFI".into());
        // At a VERSION_ID that load supports.
        let row = crate::osrel::SUPPORTED.iter().find(|r| r.0 == id);
        *at_mut(&mut v, &["os", "id"]) = Value::Str(id.into());
        *at_mut(&mut v, &["os", "version_id"]) =
            Value::Str(row.expect(id).1.trim_matches('*').into());
        *at_mut(
            &mut v,
            &["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"],
        ) = Value::Str(distributor.into());
        let j = v.compact();
        if version.is_empty() {
            j.replace(r#""grub2-common":"#, r#""x-grub2-common":"#)
                .replace(r#""grub-common":"#, r#""x-grub-common":"#)
                .replace(r#""package":"grub-efi-"#, r#""package":"x-grub-efi-"#)
        } else {
            j.replace("2.12-1ubuntu7.3", version)
        }
    };
    let ubuntus = "2.12-1ubuntu7.3";
    let debians = "2.12-9+deb13u2";
    let lsb = "`lsb_release -i -s 2> /dev/null || echo Debian`";
    #[rustfmt::skip]
    let cases = [
        // Another system's: passed over, whoever's GRUB it is, and
        // whatever the case; the own one as the ESP spells it.
        ("ubuntu", ubuntus, lsb, "debian", &["debian", "ubuntu"][..], "ubuntu"),
        ("ubuntu", ubuntus, lsb, "Debian", &["debian", "Ubuntu"], "Ubuntu"),
        ("ubuntu", ubuntus, lsb, "opensuse", &["opensuse", "ubuntu"], "ubuntu"),
        ("ubuntu", ubuntus, lsb, "kali", &["kali", "ubuntu"], "ubuntu"),
        ("ubuntu", ubuntus, lsb, "Microsoft", &["ubuntu"], "ubuntu"),
        ("debian", debians, lsb, "ubuntu", &["debian", "ubuntu"], "debian"),
        ("debian", debians, lsb, "fedora", &["debian", "fedora"], "debian"),
        ("linuxmint", ubuntus, lsb, "debian", &["debian", "ubuntu"], "ubuntu"),
        ("zorin", ubuntus, lsb, "debian", &["debian", "zorin"], "zorin"),
        ("neon", ubuntus, "KDE neon User Edition", "fedora", &["fedora", "neon"], "neon"),
        ("kali", "2.14-4+kali1", lsb, "ubuntu", &["kali", "ubuntu"], "kali"),
        ("sparky", debians, "Sparky", "ubuntu", &["debian", "sparky", "ubuntu"], "sparky"),
        ("arch", "", "Arch", "ubuntu", &["arch", "ubuntu"], "arch"),
        ("arch", "", "pearOS NiceC0re", "debian", &["arch", "debian", "pearOS_NiceC0re"], "pearOS_NiceC0re"),
        ("endeavouros", "", "Arch", "ubuntu", &["endeavouros", "ubuntu"], "endeavouros"),
        ("garuda", "", "Garuda", "manjaro", &["Garuda", "manjaro"], "Garuda"),
        ("void", "", "Void", "arch", &["Void", "arch"], "Void"),
        // A neutral or chosen name: the live one, beside a stale one by
        // the system's name.
        ("arch", "", "Arch", "GRUB", &["GRUB", "arch"], "GRUB"),
        ("ubuntu", ubuntus, lsb, "mine", &["mine", "ubuntu"], "mine"),
        ("arch", "", "Arch", "refind", &["arch"], "refind"),
        // MX's and antiX's os-release ID is debian: theirs.
        ("debian", debians, lsb, "MX", &["MX", "debian"], "MX"),
        ("debian", debians, lsb, "antiX", &["antiX", "debian"], "antiX"),
        // One of this system's own names, though the parent's too.
        ("endeavouros", "", "Arch", "arch", &["arch", "endeavouros"], "arch"),
        ("linuxmint", ubuntus, lsb, "ubuntu", &["linuxmint", "ubuntu"], "ubuntu"),
        ("elementary", ubuntus, lsb, "ubuntu", &["elementary", "ubuntu"], "ubuntu"),
        ("ubuntu", ubuntus, "Linux Lite", "ubuntu", &["Linux_Lite", "ubuntu"], "ubuntu"),
        // A derivative's parent's: may be the derivative's own directory,
        // the one by its name a stale one.  It stays, though beside a
        // real Ubuntu (Debian, Arch) it is that one's, as before.
        ("zorin", ubuntus, lsb, "ubuntu", &["ubuntu", "zorin"], "ubuntu"),
        ("neon", ubuntus, "KDE neon User Edition", "ubuntu", &["neon", "ubuntu"], "ubuntu"),
        ("tuxedo", ubuntus, "TUXEDO OS", "ubuntu", &["tuxedo", "ubuntu"], "ubuntu"),
        ("anduinos", "", lsb, "ubuntu", &["AnduinOS", "ubuntu"], "ubuntu"),
        ("kali", "2.14-4+kali1", lsb, "debian", &["debian", "kali"], "debian"),
        ("devuan", debians, lsb, "debian", &["debian", "devuan"], "debian"),
        ("sparky", debians, "Sparky", "debian", &["debian", "sparky"], "debian"),
        // (Mint's Debian edition: Mint's ID, Debian's GRUB.)
        ("linuxmint", debians, lsb, "debian", &["debian", "linuxmint"], "debian"),
        ("manjaro", "", "Manjaro", "arch", &["Manjaro", "arch"], "arch"),
        ("garuda", "", "Garuda", "arch", &["Garuda", "arch"], "arch"),
        ("biglinux", "", "BigLinux", "manjaro", &["BigLinux", "manjaro"], "manjaro"),
        // No directory of its own with a shim or GRUB: as before.
        ("ubuntu", ubuntus, lsb, "debian", &["debian"], "debian"),
        ("linuxmint", ubuntus, lsb, "debian", &["debian", "mint"], "debian"),
    ];
    for (id, version, distributor, dir, dirs, want) in cases {
        let b = built_from(&dump(id, version, distributor, dir, dirs), &[]);
        let n = b.notes.join("\n");
        let what = format!("{id} {distributor} {dir} {dirs:?}");
        assert_eq!(id_written(&b), want, "{what}");
        let over = !want.eq_ignore_ascii_case(dir);
        assert_eq!(n.contains(PASSED_OVER), over, "{what}: {n}");
        // No entry of its own in any of these: what starts it is said (not
        // an entry whose loader isn't on the ESP).
        assert_eq!(n.contains(&format!("the source's boot order has no entry for EFI/{want}, and none is made: ")), over, "{what}: {n}");
        assert_eq!(
            n.contains(&format!("this system starts as the source did, by its entry for \\EFI\\{dir}\\shimx64.efi, made again")),
            over && dirs.iter().any(|d| d.eq_ignore_ascii_case(dir)),
            "{what}: {n}"
        );
    }
}

/// A passed-over entry is still made again, in the source's order, and so
/// is this system's own; of two directories by its names, the one with an
/// entry gets GRUB.  With --reformat of GRUB's filesystem the note says
/// what the other's loader can't be counted on for; with --no-nvram, not
/// that the other's menu starts this system.
#[test]
fn a_passed_over_entry_is_made_again() {
    let dirs = &["debian", "elementary", "ubuntu"];
    for name in ["ubuntu24-uefi", "elementary8"] {
        let j = started_from(name, &esp_of(dirs, ""), "debian").compact();
        let plan = |extra: &[&str]| {
            let b = built_from(&j, extra);
            assert_eq!(id_written(&b), "ubuntu");
            let n = b.notes.join("\n");
            assert!(
                n.contains(&format!("GRUB is written to EFI/ubuntu, {PASSED_OVER} EFI/debian, another system's, whose loader is left as restored")),
                "{n}"
            );
            assert!(!n.contains("boot order"), "{n}");
            (text(b.stage(Stage::Boot)), n, b.problems.join("\n"))
        };
        let (bt, n, p) = plan(&[]);
        assert!(p.is_empty() && !n.contains("--reformat"), "{p}\n{n}");
        // Made in reverse: Debian's, last in BootOrder, first.
        let deb = bt.find("--loader '\\EFI\\debian\\shimx64.efi'").expect(&bt);
        let own = bt.find("--loader '\\EFI\\ubuntu\\shimx64.efi'").expect(&bt);
        assert!(deb < own, "{bt}");
        // Nothing but that entry names Debian's directory.
        assert!(!bt.contains("EFI/debian"), "{bt}");
        let (_, n, p) = plan(&["--reformat", "/=xfs"]);
        assert!(
            n.contains("; --reformat: EFI/debian's loader and menu were made for the old filesystem type, so if this system doesn't start from there, start EFI/ubuntu's loader"),
            "{n}"
        );
        assert!(!p.contains("EFI/"), "{p}");
    }
}

/// The notes that begin with START.
fn notes_of(b: &Built, start: &str) -> Vec<String> {
    let of = b.notes.iter().filter(|n| n.starts_with(start));
    of.cloned().collect()
}

/// Ubuntu's dump started by Debian's entry, the source's boot order being
/// ORDER, its own entry (0006) for OWN, and the fallback with FB.
fn from_debian(own: &str, order: &[&str], fb: &str) -> Value {
    let mut v = started_from("ubuntu24-uefi", &esp_of(&["debian", "ubuntu"], fb), "debian");
    *at_mut(&mut v, &["boot", "efi", "entries", "6", "file"]) = Value::Str(own.into());
    *at_mut(&mut v, &["boot", "efi", "boot_order"]) =
        Value::Arr(order.iter().map(|n| Value::Str((*n).into())).collect());
    v
}

/// The note's words for WAYS, what is known to start this system.
fn starts(ways: &str) -> String {
    if ways.is_empty() {
        String::new()
    } else {
        format!("this system starts {ways}; ")
    }
}

/// What starts this system when no entry made again names its directory: an
/// entry not in `BootOrder` isn't made again; the fallback counts where
/// load writes it (Ubuntu's default, --removable), not where another
/// system's is kept; the entry that started the source where it is made.
#[test]
fn a_passed_over_entry_and_what_starts_this_system() {
    let (own, boot) = ("\\EFI\\ubuntu\\shimx64.efi", "\\EFI\\BOOT\\BOOTX64.EFI");
    let ubuntus = r#", "same_as": "EFI/ubuntu/shimx64.efi""#;
    let debians = r#", "same_as": "EFI/debian/shimx64.efi""#;
    let did = "as the source did, by its entry for \\EFI\\debian\\shimx64.efi, made again";
    let fallback = "by the fallback EFI/BOOT/BOOTX64.EFI, written with this system's loader";
    let no: &[&str] = &["--no-nvram"];
    let removable: &[&str] = &["--no-nvram", "--removable"];
    #[rustfmt::skip]
    let cases = [
        (boot, &["0007", "0006"][..], ubuntus, &[][..], format!("{did}, or {fallback}")),
        (boot, &["0007", "0006"], debians, &[], did.to_string()),
        (boot, &["0007", "0006"], ubuntus, no, fallback.to_string()),
        (boot, &["0007", "0006"], debians, no, String::new()),
        (boot, &["0007", "0006"], debians, removable, fallback.to_string()),
        // Its own entry is there, but not in the order.
        (own, &["0007"], debians, &[], did.to_string()),
        // BootCurrent's isn't in the order either.
        (own, &[], debians, &[], String::new()),
    ];
    for (file, order, fb, extra, ways) in cases {
        let ways = starts(&ways);
        let b = built_from(&from_debian(file, order, fb).compact(), extra);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(id_written(&b), "ubuntu");
        assert_eq!(
            notes_of(&b, "GRUB is written to"),
            [format!("GRUB is written to EFI/ubuntu, {PASSED_OVER} EFI/debian, another system's, whose loader is left as restored; the source's boot order has no entry for EFI/ubuntu, and none is made: {ways}to start it from EFI/ubuntu, make one (efibootmgr --create --loader)")],
            "{file} {order:?} {extra:?}"
        );
        let bt = text(b.stage(Stage::Boot));
        assert!(!bt.contains(&format!("--loader '{own}'")), "{bt}");
        assert!(notes_of(&b, "WARNING").is_empty(), "{:?}", b.notes);
    }
}

/// The directory passed over needn't be what started the source: Ubuntu
/// started by an entry for the fallback, Windows's entry in the order too;
/// or an entry of a system that is gone, its directory not on the ESP.  The
/// plan doesn't say that its menu started this system, nor that a loader
/// that isn't there is left.
#[test]
fn a_passed_over_entry_that_did_not_start_the_source() {
    let boot = "\\EFI\\BOOT\\BOOTX64.EFI";
    for (dir, there) in [("Microsoft", true), ("debian", false)] {
        let mut v = from_debian(boot, &["0006", "0007"], "");
        *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str("0006".into());
        *at_mut(&mut v, &["boot", "efi", "entries", "7", "file"]) =
            Value::Str(format!("\\EFI\\{dir}\\Boot\\bootmgfw.efi"));
        let mut files = vec![r#"{"path": "EFI/ubuntu/shimx64.efi"}"#];
        if there {
            files.push(r#"{"path": "EFI/Microsoft/Boot/bootmgfw.efi"}"#);
        }
        *at_mut(&mut v, &["boot", "esps", "0", "contents", "files"]) =
            crate::json::parse(&format!("[{}]", files.join(", "))).unwrap();
        let b = built_from(&v.compact(), &["--reformat", "/=xfs"]);
        let left = if there { ", whose loader is left as restored" } else { "" };
        assert_eq!(
            notes_of(&b, "GRUB is written to"),
            [format!("GRUB is written to EFI/ubuntu, this system's own directory: the source's first boot entry that names a directory names EFI/{dir}, another system's{left}; the source's boot order has no entry for EFI/ubuntu, and none is made: this system starts by the fallback EFI/BOOT/BOOTX64.EFI, written with this system's loader; to start it from EFI/ubuntu, make one (efibootmgr --create --loader)")]
        );
    }
}

/// Partition N, SECTORS from the end of the root's, added to Ubuntu's dump
/// V: a TY filesystem with UUID, mounted nowhere, so made empty.
fn add_unmounted(v: &mut Value, n: u64, sectors: u64, ty: &str, uuid: &str) {
    let parts = at_mut(v, &["storage", "disks", "0", "partitions"]);
    let Value::Arr(parts) = parts else { panic!() };
    let mut p = parts[if ty == "vfat" { 0 } else { 1 }].clone();
    let start = parts[1].get("start_lba").and_then(Value::as_u64).unwrap();
    let rest = parts[1].get("sectors").and_then(Value::as_u64).unwrap() - sectors;
    for (p, start, len) in [(&mut parts[1], start, rest), (&mut p, start + rest, sectors)] {
        *at_mut(p, &["start_lba"]) = start.into();
        *at_mut(p, &["end_lba"]) = (start + len - 1).into();
        *at_mut(p, &["sectors"]) = len.into();
        *at_mut(p, &["start_bytes"]) = (start * 512).into();
        *at_mut(p, &["size_bytes"]) = (len * 512).into();
        if at_mut(p, &["content", "type"]).as_str() == Some("ext4") {
            *at_mut(p, &["content", "blocks"]) = (len / 8).into();
            *at_mut(p, &["content", "size_bytes"]) = (len * 512).into();
        }
    }
    for (k, x) in [
        ("name", format!("vda{n}")),
        ("path", format!("/dev/vda{n}")),
        ("uuid", format!("bc000000-0000-4000-8000-0000000000d{n}")),
    ] {
        *at_mut(&mut p, &[k]) = Value::Str(x);
    }
    *at_mut(&mut p, &["number"]) = n.into();
    *at_mut(&mut p, &["content", "type"]) = Value::Str(ty.into());
    *at_mut(&mut p, &["content", "uuid"]) = Value::Str(uuid.into());
    *at_mut(&mut p, &["links"]) = Value::Arr(vec![]);
    *at_mut(&mut p, &["mounted_at"]) = Value::Arr(vec![]);
    parts.push(p);
}

/// Half of the root of Ubuntu's dump, for `add_unmounted`.
const HALF: u64 = 15_993_856;

/// `debian_grub_stub` of an EFI/debian/grub.cfg that searches for UUID.
fn stub_of(uuid: &str) -> Value {
    crate::json::parse(&format!(
        r#"{{"search_uuids": ["{uuid}"], "prefix": null, "configfile": null}}"#
    ))
    .unwrap()
}

/// What the plan says where EFI/D's loader, by the entry for F, is the
/// first that starts anything and WHY its menu is lost (`put_own_first`):
/// MINE, this system's entry, is made first, or with --no-nvram, HOW, said.
fn put_first(d: &str, f: &str, why: &str, mine: &str, how: Option<&str>) -> String {
    let head = first_head(d, f, why);
    match how {
        None => format!("{head}, so {mine} is made first, the source's others after it in their order, EFI/{d}'s files left as they are"),
        Some(how) => format!("--no-nvram: no boot entry is made. With the source's: {head}; load would make {mine} first, the source's others after it in their order: {how}"),
    }
}

/// What `put_first` and the WARNING of a "may" say first.
fn first_head(d: &str, f: &str, why: &str) -> String {
    format!("EFI/{d}'s loader is the first in the source's boot order that starts anything, by the entry for {f}, and {why}: it can stop there with nothing to start, and not go on to this system's")
}

/// Ubuntu's own entry, 0006 in its dump, as `put_first` names it.
const UBUNTUS: &str = "this system's entry for \\EFI\\ubuntu\\shimx64.efi (\"Ubuntu\")";

/// A new entry for Ubuntu's shim on vda1 (vdb1 restored), as `put_first`
/// names it.
const NEW_UBUNTU: &str = "a new entry for EFI/ubuntu's loader, \\EFI\\ubuntu\\shimx64.efi, labelled \"ubuntu\"";

/// The notes `put_first` makes, of B.
fn put_first_notes(b: &Built) -> Vec<String> {
    let mut n = notes_of(b, "EFI/");
    n.retain(|n| n.contains(FIRST));
    n.extend(notes_of(b, "--no-nvram: no boot entry is made. With the source's: "));
    n
}

/// The loaders of BT's efibootmgr --create, in the order made (so the last
/// is first).
fn created(bt: &str) -> Vec<String> {
    bt.lines()
        .filter(|l| l.contains("efibootmgr --quiet --create"))
        .filter_map(|l| l.split("--loader '").nth(1)?.split('\'').next().map(str::to_string))
        .collect()
}

/// Another system's loader left first in the boot order, and what it
/// starts not in the backup: its filesystem was mounted nowhere, so load
/// makes it empty, and GRUB stops at its prompt where it once had Ubuntu's
/// loader in its place (booted on Chopin).  This system's entry is made
/// first, a new one where the source has none (user, 2026-12-15); with
/// --no-nvram the plan says so.  By EFI/debian's grub.cfg where the dump
/// has it; no way that leads through Debian's menu is named.  With no such
/// grub.cfg a filesystem made empty only "may" be its: the source's order,
/// and a WARNING says what to do, as before 2026-12-15.
#[test]
fn a_passed_over_entry_whose_system_is_not_in_the_backup() {
    let (own, boot) = ("\\EFI\\ubuntu\\shimx64.efi", "\\EFI\\BOOT\\BOOTX64.EFI");
    let (root, other) = (
        "bc000000-0000-4000-8000-000000000004",
        "bc000000-0000-4000-8000-0000000000d4",
    );
    // STUB: what EFI/debian/grub.cfg searches for.  EMPTY: vda3, Debian's
    // root, beside Ubuntu's, with its UUID.
    let dump = |own: &str, order: &[&str], stub: Option<&str>, empty: Option<&str>| {
        let mut v = from_debian(own, order, r#", "same_as": "EFI/debian/shimx64.efi""#);
        if let Some(ty) = empty {
            add_unmounted(&mut v, 3, HALF, ty, other);
        }
        if let Some(u) = stub {
            *at_mut(&mut v, &["boot", "esps", "0", "contents", "debian_grub_stub"]) = stub_of(u);
        }
        v.compact()
    };
    let first = &["0007", "0006"][..];
    let no: &[&str] = &["--no-nvram"];
    let made_empty = "vda3 (ext4), made empty: not mounted when the dump was made, so not in the backup";
    let elsewhere = format!("its menu is on the filesystem {other}, which load doesn't make");
    #[rustfmt::skip]
    let cases = [
        (own, first, Some(other), Some("ext4"), &[][..], Some(format!("its menu was on {made_empty}"))),
        (own, first, None, Some("ext4"), &[], Some(format!("its menu or system may have been on {made_empty}"))),
        (own, first, Some(other), None, &[], Some(elsewhere)),
        // Nothing made again leads to this system, or nothing is made.
        (boot, first, Some(other), Some("ext4"), &[], Some(format!("its menu was on {made_empty}"))),
        (own, first, Some(other), Some("ext4"), no, Some(format!("its menu was on {made_empty}"))),
        // Its own entry first; its menu on this system's root (the farm
        // guest's), whatever else is empty; nothing empty.
        (own, &["0006", "0007"], Some(other), Some("ext4"), &[], None),
        (own, first, Some(root), Some("ext4"), &[], None),
        (own, first, None, None, &[], None),
        // Swap is never a menu's.
        (own, first, None, Some("swap"), &[], None),
        // The fallback is this system's, its entry before Debian's.
        (boot, &["0006", "0007"], Some(other), Some("ext4"), &["--removable"], None),
    ];
    let deb = "\\EFI\\debian\\shimx64.efi";
    for (file, order, stub, empty, extra, want) in cases {
        let b = built_from(&dump(file, order, stub, empty), extra);
        let what = format!("{file} {order:?} {stub:?} {empty:?} {extra:?}");
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        assert_eq!(id_written(&b), "ubuntu");
        let (mine, how) = if file == own {
            (UBUNTUS, "put it first (efibootmgr --bootorder)")
        } else {
            (NEW_UBUNTU, "make one, which goes first (efibootmgr --create --disk /dev/vdb --part 1 --label ubuntu --loader '\\EFI\\ubuntu\\shimx64.efi')")
        };
        let how = (extra == no).then_some(how);
        let may = stub.is_none();
        let warn: Vec<String> = want.iter().filter(|_| may).map(|why| format!("WARNING: {}: {}", first_head("debian", deb, why), own_first_fix("ubuntu"))).collect();
        let want: Vec<String> = want.iter().filter(|_| !may).map(|why| put_first("debian", deb, why, mine, how)).collect();
        assert_eq!(put_first_notes(&b), want, "{what}");
        assert_eq!(notes_of(&b, "WARNING"), warn, "{what}: {:?}", b.notes);
        // Debian's menu is no way to start it then; the entry made first
        // is, so no other way is asked for.
        let n = notes_of(&b, "GRUB is written to").join("\n");
        assert!(n.contains(PASSED_OVER) && !n.contains("as the source did"), "{n}");
        assert_eq!(n.contains("and none is made"), (want.is_empty() || how.is_some()) && file == boot, "{what}: {n}");
        // The source's entries are made again in their order all the same,
        // after this system's.
        let bt = text(b.stage(Stage::Boot));
        let made = match (extra == no, &want[..], file == own) {
            (true, ..) => vec![],
            (false, [], _) if order == first => vec![own, deb],
            (false, [], _) => vec![deb, file],
            (false, [_], true) => vec![deb, own],
            (false, [_], false) => vec![file, deb, own],
            _ => unreachable!(),
        };
        assert_eq!(created(&bt), made, "{what}: {bt}");
        // The other system's files are left as they are.
        assert!(!bt.lines().any(|l| !l.starts_with('#') && l.contains("EFI/debian")), "{bt}");
    }
}

/// A grub-install that doesn't write the fallback (Ubuntu's before 2.12)
/// leaves it as restored: whose it is says the file list of the ESP its
/// entry is on (`loader_of`), here GRUB's, vda1, or a second one, vda4.
/// The first entry that starts something decides: another system's loader
/// whose menu is gone, by its directory or as the fallback, is named, and
/// this system's entry made first (`put_own_first`); this system's isn't;
/// of one that nothing in the dump tells, only that is said, and the order
/// is the source's.  "As the source did" is said of no such one.
#[test]
fn a_passed_over_entry_and_a_fallback_left_as_restored() {
    const GONE: &str = "bc000000-0000-4000-8000-0000000000d4";
    /// What the plan says of the first entry.
    #[derive(Clone, Copy, PartialEq)]
    enum Says {
        Nothing,
        /// That this directory's loader is first, and this system's entry
        /// is put before it.
        Warns(&'static str),
        /// That this directory's loader is first and its menu "may" be
        /// gone (no grub.cfg of Debian's says where it is): a WARNING, the
        /// source's order kept.
        May(&'static str),
        /// That what it starts isn't known.
        Unknown,
    }
    use Says::{May, Nothing, Unknown, Warns};
    // Boot entries: the fallback's and Debian's on vda1 and on vda4,
    // Ubuntu's, and one for a directory that isn't there.
    let entries = [
        ("fb1", "vda1", "\\EFI\\BOOT\\BOOTX64.EFI"),
        ("deb1", "vda1", "\\EFI\\debian\\shimx64.efi"),
        ("win1", "vda1", "\\EFI\\Microsoft\\Boot\\bootmgfw.efi"),
        ("ubu1", "vda1", "\\EFI\\ubuntu\\shimx64.efi"),
        ("mine1", "vda1", "\\EFI\\mine\\shimx64.efi"),
        ("old1", "vda1", "\\EFI\\fedora\\shimx64.efi"),
        ("top1", "vda1", "\\shellx64.efi"),
        ("fb4", "vda4", "\\EFI\\BOOT\\BOOTX64.EFI"),
        ("deb4", "vda4", "\\EFI\\debian\\shimx64.efi"),
    ];
    let file = |n: &str| entries.iter().find(|e| e.0 == n).unwrap().2;
    let ubu = r#", "same_as": "EFI/ubuntu/shimx64.efi""#;
    let deb = r#", "same_as": "EFI/debian/shimx64.efi""#;
    let win = r#", "same_as": "EFI/Microsoft/Boot/bootmgfw.efi""#;
    let arch = r#", "same_as": "EFI/arch/grubx64.efi""#;
    let mine = r#", "same_as": "EFI/mine/shimx64.efi""#;
    let all = &["arch", "debian", "mine", "ubuntu"][..];
    let esp1 = |fb: &str| {
        esp_of(all, fb).replace('[', r#"[{"path": "EFI/Microsoft/Boot/bootmgfw.efi"}, "#)
    };
    // Debian's and Ubuntu's shims the same file.
    let both = esp1(deb).replace(
        r#""EFI/ubuntu/shimx64.efi""#,
        r#""EFI/ubuntu/shimx64.efi", "same_as": "EFI/debian/shimx64.efi""#,
    );
    let ubuntus_esp = esp_of(&["ubuntu"], ubu);
    let debians_esp = esp_of(&["debian"], deb);
    let no: &[&str] = &["--no-nvram"];
    let reformat: &[&str] = &["--reformat", "/=xfs"];
    // BootCurrent; BootOrder; vda1's files; vda4's, when mounted at the
    // dump; load's options; whether it starts "as the source did"; and
    // what is said of the first entry.
    #[rustfmt::skip]
    let cases: Vec<(&str, &[&str], String, Option<&String>, &[&str], bool, Says)> = vec![
        // The fallback is this system's.
        ("fb1", &["fb1", "deb1"], esp1(ubu), None, &[], true, Nothing),
        ("fb1", &["fb1", "win1"], esp1(ubu), None, &[], true, Nothing),
        ("fb1", &["fb1", "deb1"], esp1(ubu), None, no, false, Nothing),
        ("fb1", &["deb1", "fb1"], esp1(ubu), None, &[], true, Warns("debian")),
        ("deb1", &["deb1", "fb1"], esp1(ubu), None, no, false, Warns("debian")),
        ("deb1", &["fb1", "deb1"], esp1(ubu), None, &[], false, Nothing),
        // Debian's, whose menu is gone: the same as its own entry.
        ("fb1", &["fb1", "deb1"], esp1(deb), None, &[], false, Warns("debian")),
        ("deb1", &["fb1", "ubu1"], esp1(deb), None, &[], false, Warns("debian")),
        ("deb1", &["fb1", "ubu1", "deb1"], esp1(deb), None, &[], false, Warns("debian")),
        ("deb1", &["fb1"], esp1(deb), None, &[], false, Warns("debian")),
        ("deb1", &["fb1", "win1"], esp1(win), None, &[], false, May("Microsoft")),
        // A third system's: its loader is named, not Debian's.
        ("deb1", &["fb1", "deb1"], esp1(arch), None, &[], false, May("arch")),
        // Nobody's that the dump shows: a copy of nothing, of a directory
        // by no system's name, or of two systems' loader.
        ("deb1", &["fb1", "deb1"], esp1(""), None, &[], false, Unknown),
        ("fb1", &["fb1", "deb1"], esp1(""), None, &[], false, Unknown),
        ("fb1", &["fb1", "deb1"], esp1(""), None, no, false, Unknown),
        ("fb1", &["fb1", "deb1"], esp1(""), None, reformat, false, Unknown),
        ("deb1", &["fb1", "deb1"], esp1(mine), None, &[], false, Unknown),
        ("deb1", &["fb1", "deb1"], both, None, &[], false, Unknown),
        ("deb1", &["mine1", "deb1"], esp1(ubu), None, &[], false, Unknown),
        ("deb1", &["top1", "deb1"], esp1(ubu), None, &[], false, Unknown),
        // Its file isn't there: the firmware goes on to the next.
        ("deb1", &["old1", "deb1", "ubu1"], esp1(ubu), None, &[], false, Warns("debian")),
        ("deb1", &["old1", "ubu1", "deb1"], esp1(ubu), None, &[], false, Nothing),
        // Debian's ESP is vda4.
        ("deb4", &["fb4", "deb4"], esp_of(&["ubuntu"], ubu), Some(&debians_esp), &[], false, Warns("debian")),
        ("fb4", &["fb4", "deb4"], esp_of(&["ubuntu"], ubu), Some(&debians_esp), &[], false, Warns("debian")),
        ("fb4", &["fb1", "deb4"], esp_of(&["ubuntu"], ubu), Some(&debians_esp), &[], false, Nothing),
        // vda4 not mounted at the dump.
        ("deb1", &["fb4", "deb1"], esp1(ubu), None, &[], false, Unknown),
        ("fb4", &["fb4", "deb1"], esp1(ubu), None, &[], false, Unknown),
        // vda4 is this system's, vda1's fallback Debian's.
        ("fb4", &["fb4", "deb1"], esp1(deb), Some(&ubuntus_esp), &[], true, Nothing),
        ("fb4", &["fb1", "fb4"], esp1(deb), Some(&ubuntus_esp), &[], true, Warns("debian")),
    ];
    for (current, order, vda1, vda4, extra, did, says) in cases {
        let what = format!("{current} {order:?} {vda1} {vda4:?} {extra:?}");
        let mut v = started_from("ubuntu24-uefi", &vda1, "debian");
        let e = at_mut(&mut v, &["boot", "efi", "entries", "7"]).clone();
        let made = entries.iter().map(|(n, part, file)| {
            let mut e = e.clone();
            *at_mut(&mut e, &["number"]) = Value::Str((*n).into());
            *at_mut(&mut e, &["file"]) = Value::Str((*file).into());
            *at_mut(&mut e, &["partition", "device"]) = Value::Str((*part).into());
            e
        });
        *at_mut(&mut v, &["boot", "efi", "entries"]) = Value::Arr(made.collect());
        *at_mut(&mut v, &["boot", "efi", "boot_order"]) =
            Value::Arr(order.iter().map(|n| Value::Str((*n).into())).collect());
        *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str(current.into());
        let mut esp4 = at_mut(&mut v, &["boot", "esps", "0"]).clone();
        for (esp, files) in [(at_mut(&mut v, &["boot", "esps", "0"]), Some(&vda1)), (&mut esp4, vda4)] {
            match files {
                Some(f) => {
                    *at_mut(esp, &["contents", "files"]) = crate::json::parse(f).unwrap();
                    *at_mut(esp, &["contents", "debian_grub_stub"]) =
                        if f.contains("EFI/debian") { stub_of(GONE) } else { Value::Null };
                }
                None => *at_mut(esp, &["contents"]) = Value::Null,
            }
        }
        *at_mut(&mut esp4, &["device"]) = Value::Str("vda4".into());
        *at_mut(&mut esp4, &["mounted_at"]) =
            vda4.map_or(Value::Null, |_| Value::Str("/boot/efi2".into()));
        match at_mut(&mut v, &["boot", "esps"]) {
            Value::Arr(a) => a.push(esp4),
            _ => panic!(),
        }
        add_unmounted(&mut v, 3, HALF, "ext4", GONE);
        add_unmounted(&mut v, 4, 1_562_624, "vfat", "BC00-00D4");
        let j = v.compact().replace("2.12-1ubuntu7.3", "2.06-2ubuntu7.2");
        let b = built_from(&j, extra);
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        assert_eq!(id_written(&b), "ubuntu");
        let n = notes_of(&b, "GRUB is written to").join("\n");
        assert!(n.contains("another system's, whose loader is left as restored"), "{what}: {n}");
        let ways = if did {
            format!("as the source did, by its entry for {}, made again", file(current))
        } else {
            String::new()
        };
        // (Unless this system's entry is made first.)
        let put = matches!(says, Warns(_)) && extra != no;
        assert_eq!(
            n.contains(&format!("and none is made: {}to start it from EFI/ubuntu, make one", starts(&ways))),
            !order.contains(&"ubu1") && !put,
            "{what}: {n}"
        );
        let warn = notes_of(&b, "WARNING");
        match says {
            May(d) => assert!(warn.len() == 1 && warn[0].starts_with(&format!("WARNING: EFI/{d}'s loader is the first in the source's boot order that starts anything, by the entry for {}, and its menu or system may have been on ", file(order[0]))), "{what}: {warn:?}"),
            _ => assert!(warn.is_empty(), "{what}: {:?}", b.notes),
        }
        let first = put_first_notes(&b);
        let unknown: Vec<&String> =
            b.notes.iter().filter(|n| n.contains("what it starts isn't known")).collect();
        match says {
            Nothing | May(_) => assert!(first.is_empty() && unknown.is_empty(), "{what}: {first:?} {unknown:?}"),
            Warns(d) => {
                assert!(unknown.is_empty() && first.len() == 1, "{what}: {first:?} {unknown:?}");
                let head = format!("EFI/{d}'s loader is the first in the source's boot order that starts anything, by the entry for ");
                let no_nvram = "--no-nvram: no boot entry is made. With the source's: ";
                let start = if put { head } else { format!("{no_nvram}{head}") };
                assert!(first[0].starts_with(&start), "{what}: {first:?}");
            }
            Unknown => {
                assert!(first.is_empty() && unknown.len() == 1, "{what}: {first:?} {unknown:?}");
                assert!(unknown[0].starts_with(&format!("the entry for {} is the first in the source's boot order that starts anything, and what it starts isn't known; EFI/debian's loader may have nothing to start: its menu was on vda3 (ext4), made empty", file(order[0]))), "{what}: {unknown:?}");
            }
        }
        // Left as restored (--reformat compares the two first).
        let bt = text(b.stage(Stage::Boot));
        assert!(!bt.contains("\ncp "), "{bt}");
        // Made last, so first: this system's own entry, where it is put.
        let last = created(&bt).pop();
        let own = last.as_deref().is_some_and(|l| l.contains("ubuntu") || l.contains("BOOT"));
        assert!(!put || own, "{what}: {bt}");
        if put && !order.iter().any(|e| ["ubu1", "fb1", "fb4"].contains(e)) {
            assert!(bt.contains("--label ubuntu --loader '\\EFI\\ubuntu\\shimx64.efi'"), "{what}: {bt}");
        }
    }
}

/// Ubuntu and the ESP on vda, started by Debian's entry; Debian's root on
/// vdb2, mounted at /mnt/debian, so in the backup.
fn debian_on_vdb(order: &[&str], fb: &str) -> Value {
    const ROOT: &str = "bc000000-0000-4000-8000-000000000004";
    const DEBIANS: &str = "bd000000-0000-4000-8000-000000000004";
    let mut v = from_debian("\\EFI\\ubuntu\\shimx64.efi", order, fb);
    *at_mut(&mut v, &["boot", "esps", "0", "contents", "debian_grub_stub"]) = stub_of(DEBIANS);
    let disk = at_mut(&mut v, &["storage", "disks", "0"]).compact();
    let disk = disk.replace("vda", "vdb").replace("bc000000-", "bd000000-");
    let mut disk = crate::json::parse(&disk.replace("BC00-0001", "BD00-0001")).unwrap();
    *at_mut(&mut disk, &["partitions", "0", "mounted_at"]) = Value::Arr(vec![]);
    *at_mut(&mut disk, &["partitions", "1", "mounted_at", "0"]) =
        Value::Str("/mnt/debian".into());
    let root = |v: &mut Value, k: &str| {
        let x = at_mut(v, &["storage", k, "0"]).compact();
        let x = x.replace("vda2", "vdb2").replace(ROOT, DEBIANS);
        crate::json::parse(&x.replace(r#""/","#, r#""/mnt/debian","#)).unwrap()
    };
    let (fstab, mount) = (root(&mut v, "fstab"), root(&mut v, "mounts"));
    for (k, x) in [("disks", disk), ("fstab", fstab), ("mounts", mount)] {
        match at_mut(&mut v, &["storage", k]) {
            Value::Arr(a) => a.push(x),
            _ => panic!("{k}"),
        }
    }
    v
}

/// V's plan with the disks PAIRS mapped.
fn built_on(v: &Value, pairs: &[(&str, &str)], extra: &[&str]) -> Built {
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let crate::load::Parsed::Run(o) = crate::load::parse_args(&a).unwrap() else {
        unreachable!()
    };
    let m = Mapping {
        pairs: pairs.iter().map(|(s, t)| ((*s).into(), (*t).into())).collect(),
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

/// What the plan says of a first entry whose menu isn't restored.
const FIRST: &str = "the first in the source's boot order that starts anything";

/// While a disk that holds something has no target (a refused run's plan),
/// nothing is said of a menu that isn't restored: the other system's may be
/// on that disk.  An empty disk needs no target, and changes nothing.
#[test]
fn a_passed_over_entry_with_a_disk_not_mapped() {
    let deb = &["0007", "0006"][..];
    let both = &[("vda", "vdc"), ("vdb", "vdd")][..];
    let vda = &both[..1];
    let debians = debian_on_vdb(deb, "");
    // The first entry's loader not known: the fallback, a copy of nothing.
    let mut unknown = debian_on_vdb(&["0006", "0007"], "");
    *at_mut(&mut unknown, &["boot", "efi", "entries", "6", "file"]) =
        Value::Str("\\EFI\\BOOT\\BOOTX64.EFI".into());
    let unknown = crate::json::parse(
        &unknown.compact().replace("2.12-1ubuntu7.3", "2.06-2ubuntu7.2"),
    )
    .unwrap();
    // Debian's root mounted nowhere: its menu is lost.
    let lost = |v: &Value| {
        let mut v = v.clone();
        *at_mut(&mut v, &["storage", "disks", "1", "partitions", "1", "mounted_at"]) =
            Value::Arr(vec![]);
        for k in ["fstab", "mounts"] {
            match at_mut(&mut v, &["storage", k]) {
                Value::Arr(a) => a.pop(),
                _ => panic!("{k}"),
            };
        }
        v
    };
    // Debian's root on no disk, and vdb empty.
    let mut empty = lost(&debians);
    let disk = at_mut(&mut empty, &["storage", "disks", "1"]);
    *at_mut(disk, &["partition_table"]) = Value::Null;
    *at_mut(disk, &["partitions"]) = Value::Arr(vec![]);
    for (what, v, pairs, says) in [
        ("restored", &debians, both, false),
        ("restored, vda alone", &debians, vda, false),
        ("restored, none", &debians, &[][..], false),
        ("lost", &lost(&debians), both, true),
        ("lost, vda alone", &lost(&debians), vda, false),
        ("lost, none", &lost(&debians), &[], false),
        ("unknown", &unknown, both, false),
        ("unknown, vda alone", &unknown, vda, false),
        ("unknown, lost", &lost(&unknown), both, true),
        ("unknown, lost, vda alone", &lost(&unknown), vda, false),
        ("vdb empty", &empty, vda, true),
    ] {
        let b = built_on(v, pairs, &[]);
        let n = b.notes.join("\n");
        assert_eq!(notes_of(&b, "GRUB is written to").len(), 1, "{what}: {n}");
        assert_eq!(n.contains(FIRST), says, "{what}: {n}");
        // This system's entry made first, or no change.
        let put = says && !what.contains("unknown");
        assert_eq!(n.contains("EFI/debian's loader is the first"), put, "{what}: {n}");
        assert!(!n.contains("WARNING"), "{what}: {n}");
        let bt = text(b.stage(Stage::Boot));
        let ubuntus = "\\EFI\\ubuntu\\shimx64.efi".to_string();
        assert_eq!(created(&bt).last() == Some(&ubuntus), put, "{what}: {bt}");
        // Nor that Debian's menu starts this system.
        assert!(pairs.len() == 2 || !n.contains("as the source did"), "{what}: {n}");
    }
}

/// Debian's root restored (on vdb, mounted at /mnt/debian), and an
/// unrelated data partition mounted nowhere, made empty.  With no grub.cfg
/// of Debian's that says where its menu is, that filesystem only "may" be
/// it: the source's order is kept, Debian's first (review of 4c0d96e9).
/// Where Debian's entry started the source (passed over), a WARNING says
/// what to do, as before; where Ubuntu's did, nothing is said.
#[test]
fn a_may_keeps_the_sources_order() {
    let both = &[("vda", "vdc"), ("vdb", "vdd")][..];
    let (own, deb) = ("\\EFI\\ubuntu\\shimx64.efi", "\\EFI\\debian\\shimx64.efi");
    for current in ["0007", "0006"] {
        let mut v = debian_on_vdb(&["0007", "0006"], "");
        *at_mut(&mut v, &["boot", "esps", "0", "contents", "debian_grub_stub"]) = Value::Null;
        add_unmounted(&mut v, 3, HALF, "ext4", "bc000000-0000-4000-8000-0000000000e3");
        *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str(current.into());
        let b = built_on(&v, both, &[]);
        let n = b.notes.join("\n");
        assert!(b.problems.is_empty(), "{current}: {:?}", b.problems);
        assert!(!n.contains("is made first"), "{current}: {n}");
        let warn = notes_of(&b, "WARNING");
        if current == "0007" {
            let why = "its menu or system may have been on vda3 (ext4), made empty: not mounted when the dump was made, so not in the backup";
            assert_eq!(warn, [format!("WARNING: {}: {}", first_head("debian", deb, why), own_first_fix("ubuntu"))], "{n}");
        } else {
            assert!(warn.is_empty(), "{n}");
        }
        let bt = text(b.stage(Stage::Boot));
        assert_eq!(created(&bt), [own, deb], "{current}: {bt}");
    }
}

/// Under any --reformat, not only of GRUB's filesystem, another system's
/// entry isn't said to start this system as it did the source: its menu
/// can be on the filesystem made again.  This system's own loader is.
#[test]
fn a_passed_over_entry_and_a_reformat_elsewhere() {
    let both = &[("vda", "vdc"), ("vdb", "vdd")][..];
    let reformat = &["--reformat", "/mnt/debian=xfs"][..];
    let debians = debian_on_vdb(&["0007"], "");
    // Started by the fallback, a copy of Ubuntu's shim.
    let mut own = debian_on_vdb(&["0006", "0007"], r#", "same_as": "EFI/ubuntu/shimx64.efi""#);
    *at_mut(&mut own, &["boot", "efi", "entries", "6", "file"]) =
        Value::Str("\\EFI\\BOOT\\BOOTX64.EFI".into());
    *at_mut(&mut own, &["boot", "efi", "boot_current"]) = Value::Str("0006".into());
    for (what, v, extra, did) in [
        ("Debian's", &debians, &[][..], true),
        ("Debian's, --reformat", &debians, reformat, false),
        ("its own", &own, &[], true),
        ("its own, --reformat", &own, reformat, true),
    ] {
        let b = built_on(v, both, extra);
        let n = notes_of(&b, "GRUB is written to").join("\n");
        assert!(n.contains("; the source's boot order has no entry for EFI/ubuntu, and none is made: "), "{what}: {n}");
        assert_eq!(n.contains("this system starts as the source did, by its entry for "), did, "{what}: {n}");
        // (GRUB's own filesystem keeps its type.)
        assert!(!n.contains("--reformat"), "{what}: {n}");
    }
}

/// Not only where an entry is passed over (user, 2026-12-15): Ubuntu
/// started by its own entry from the firmware's menu, Debian's first in
/// `BootOrder` and Debian's root made empty, gets its entry made first,
/// also one outside `BootOrder`; with no entry of its own, a new one for
/// its shim, or for its GRUB where EFI/ubuntu has no shim.  Not where
/// Debian's menu is restored, nor where what the first entry starts isn't
/// known.  With --no-nvram only said.
#[test]
fn own_entry_first_where_anothers_has_nothing_to_start() {
    const OTHER: &str = "bc000000-0000-4000-8000-0000000000d4";
    const ROOT: &str = "bc000000-0000-4000-8000-000000000004";
    let (own, deb, boot) = (
        "\\EFI\\ubuntu\\shimx64.efi",
        "\\EFI\\debian\\shimx64.efi",
        "\\EFI\\BOOT\\BOOTX64.EFI",
    );
    let grub = "\\EFI\\ubuntu\\grubx64.efi";
    let debians = r#", "same_as": "EFI/debian/shimx64.efi""#;
    let why = "its menu was on vda3 (ext4), made empty: not mounted when the dump was made, so not in the backup";
    let new_grub = format!("a new entry for EFI/ubuntu's loader, {grub}, labelled \"ubuntu\"");
    let bootorder = "put it first (efibootmgr --bootorder)";
    // BootCurrent; entry 0006's file; BootOrder; what EFI/debian/grub.cfg
    // searches for; whether EFI/ubuntu has a shim;
    // load's options; the note; the loaders made, in order.
    #[rustfmt::skip]
    let cases: Vec<(&str, &str, &[&str], &str, bool, &[&str], Option<String>, Vec<&str>)> = vec![
        ("0006", own, &["0007", "0006"], OTHER, true, &[], Some(put_first("debian", deb, why, UBUNTUS, None)), vec![deb, own]),
        ("0006", own, &["0007", "0006"], OTHER, true, &["--no-nvram"], Some(put_first("debian", deb, why, UBUNTUS, Some(bootorder))), vec![]),
        // Outside BootOrder: made again, first.
        ("0006", own, &["0007"], OTHER, true, &[], Some(put_first("debian", deb, why, UBUNTUS, None)), vec![deb, own]),
        // No entry of its own: a new one, for GRUB with no shim there.
        ("0007", boot, &["0007", "0006"], OTHER, false, &[], Some(put_first("debian", deb, why, &new_grub, None)), vec![boot, deb, grub]),
        // Debian's menu is on this system's root, restored.
        ("0006", own, &["0007", "0006"], ROOT, true, &[], None, vec![own, deb]),
        // The first one's loader isn't known (the fallback, a copy of
        // nothing, which Ubuntu's 2.06 leaves): the source's order.
        ("0006", own, &["0008", "0007", "0006"], OTHER, true, &[], None, vec![own, deb, boot]),
    ];
    for (current, file, order, stub, shim, extra, want, made) in cases {
        let what = format!("{current} {file} {order:?} {stub} {shim} {extra:?}");
        let mut v = from_debian(file, order, debians);
        let unknown = order.contains(&"0008");
        let fb = if unknown { "" } else { debians };
        let mut files = esp_of(&["debian", "ubuntu"], fb);
        if unknown {
            let mut e = at_mut(&mut v, &["boot", "efi", "entries", "7"]).clone();
            *at_mut(&mut e, &["number"]) = Value::Str("0008".into());
            *at_mut(&mut e, &["file"]) = Value::Str(boot.into());
            match at_mut(&mut v, &["boot", "efi", "entries"]) {
                Value::Arr(a) => a.push(e),
                _ => panic!(),
            }
        }
        if !shim {
            files = files.replace(r#", {"path": "EFI/ubuntu/shimx64.efi"}"#, "");
        }
        *at_mut(&mut v, &["boot", "esps", "0", "contents", "files"]) = crate::json::parse(&files).unwrap();
        *at_mut(&mut v, &["boot", "efi", "boot_current"]) = Value::Str(current.into());
        add_unmounted(&mut v, 3, HALF, "ext4", OTHER);
        *at_mut(&mut v, &["boot", "esps", "0", "contents", "debian_grub_stub"]) = stub_of(stub);
        let j = v.compact();
        let j = if unknown { j.replace("2.12-1ubuntu7.3", "2.06-2ubuntu7.2") } else { j };
        let b = built_from(&j, extra);
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        assert_eq!(id_written(&b), "ubuntu", "{what}");
        assert_eq!(put_first_notes(&b), Vec::from_iter(want), "{what}");
        assert!(notes_of(&b, "WARNING").is_empty(), "{what}: {:?}", b.notes);
        // Passed over only when started by Debian's entry.
        let over = notes_of(&b, "GRUB is written to");
        assert_eq!(over.len(), usize::from(current == "0007"), "{what}: {over:?}");
        let bt = text(b.stage(Stage::Boot));
        assert_eq!(created(&bt), made, "{what}: {bt}");
        assert!(!bt.lines().any(|l| !l.starts_with('#') && l.contains("EFI/debian")), "{bt}");
    }
}

/// --removable where grub-install isn't Debian's copies EFI/ID's own
/// loader to the fallback path: this system's, so whether a shim goes with
/// it is whether EFI/ID has one, not whether the source was started through
/// the passed-over system's.
#[test]
fn removable_copies_what_the_own_directory_has() {
    let efi = "/mnt/bko-target/boot/efi/EFI";
    for (shim, want) in [
        (false, format!("cp {efi}/arch/grubx64.efi {efi}/BOOT/BOOTX64.EFI'")),
        (true, format!("cp {efi}/arch/shimx64.efi {efi}/BOOT/BOOTX64.EFI && cp {efi}/arch/grubx64.efi {efi}/BOOT/grubx64.efi'")),
    ] {
        let files = esp_of(&["arch", "debian"], "");
        let files = if shim { files } else { files.replace(r#", {"path": "EFI/arch/shimx64.efi"}"#, "") };
        assert_eq!(files.contains("EFI/arch/shimx64.efi"), shim);
        let mut v = started_from("ubuntu24-uefi", &files, "debian");
        *at_mut(&mut v, &["os", "id"]) = Value::Str("arch".into());
        *at_mut(&mut v, &["os", "version_id"]) = Value::Null;
        *at_mut(&mut v, &["boot", "loader", "via_shim"]) = true.into();
        let j = v.compact()
            .replace(r#""grub2-common":"#, r#""x-grub2-common":"#)
            .replace(r#""grub-common":"#, r#""x-grub-common":"#)
            .replace(r#""package":"grub-efi-"#, r#""package":"x-grub-efi-"#);
        let b = built_from(&j, &["--removable"]);
        assert_eq!(id_written(&b), "arch");
        let bt = text(b.stage(Stage::Boot));
        assert!(bt.contains(&want), "{bt}");
    }
}

/// A system can have two directories, the installer's and the one
/// grub-install makes of GRUB_DISTRIBUTOR (elementary's EFI/ubuntu and
/// EFI/elementary, Linux Lite's EFI/Linux_Lite and EFI/linux): a fallback
/// that is a copy of either's loader isn't positively another system's, so
/// grub-install is run as ever, and renews it.  With no boot entry the note
/// and the --reformat problem say "overwritten", as before 61892bc6.  A
/// third directory's is still kept.
#[test]
fn ubuntu_grub_fallback_of_the_systems_second_directory() {
    let files = |dirs: [&str; 2], fb: &str| {
        let d = |d: &str| {
            format!(r#"{{"path": "EFI/{d}/grubx64.efi"}}, {{"path": "EFI/{d}/shimx64.efi"}}"#)
        };
        format!(
            r#"[{{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/{fb}"}}, {}, {}, {}]"#,
            d("debian"),
            d(dirs[0]),
            d(dirs[1])
        )
    };
    // The plan of J, GRUB written to EFI/ID: whether the fallback is kept;
    // the notes; the problems.
    let plan = |j: &str, id: &str, extra: &[&str]| {
        let b = built_from(j, extra);
        let bt = text(b.stage(Stage::Boot));
        let kept = bt.contains("--no-extra-removable");
        let install = format!(
            "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id={id} --no-nvram\n"
        );
        assert_eq!(bt.contains(&format!("\n{install}")), !kept, "{bt}");
        assert!(bt.contains(&format!("--bootloader-id={id} ")), "{bt}");
        (kept, b.notes.join("\n"), b.problems.join("\n"))
    };
    let elementary = ["elementary", "ubuntu"];
    let lite = ["Linux_Lite", "linux"];
    // Linux Lite's GRUB_DISTRIBUTOR; its os-release ID is ubuntu.
    let lites = |j: String| {
        let mut v = crate::json::parse(&j).unwrap();
        *at_mut(
            &mut v,
            &["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"],
        ) = Value::Str("Linux Lite".into());
        v.compact()
    };
    let reformat: &[&str] = &["--reformat", "/=xfs"];
    // With a boot entry (EFI/ubuntu's): nothing to say.
    for fb in ["elementary/shimx64.efi", "elementary/grubx64.efi"] {
        let j = with_esp_files("elementary8", &files(elementary, fb), true);
        for extra in [&[][..], &["--no-nvram"], reformat] {
            let (kept, n, p) = plan(&j, "ubuntu", extra);
            assert!(!kept, "{fb}");
            assert!(
                !n.contains("booting fallback") && !n.contains("another system's, left"),
                "{n}"
            );
            assert!(!p.contains("fallback"), "{p}");
        }
    }
    // With none: GRUB to the one its name says.
    for (j, id, other) in [
        (
            with_esp_files(
                "elementary8",
                &files(elementary, "ubuntu/grubx64.efi"),
                false,
            ),
            "elementary",
            "ubuntu",
        ),
        (
            lites(with_esp_files(
                "ubuntu24-uefi",
                &files(lite, "linux/grubx64.efi"),
                false,
            )),
            "Linux_Lite",
            "linux",
        ),
    ] {
        let said = format!(
            "is a copy of EFI/{other}'s loader, and is overwritten: GRUB is written to EFI/{id}, "
        );
        let (kept, n, p) = plan(&j, id, &[]);
        assert!(!kept && n.contains(&said) && p.is_empty(), "{n}\n{p}");
        assert!(!n.contains("not renewed"), "{n}");
        let (kept, n, p) = plan(&j, id, reformat);
        assert!(!kept && n.contains(&said), "{n}");
        assert!(
            p.contains(&format!("--reformat: the booting fallback EFI/BOOT/BOOTX64.EFI is a copy of EFI/{other}'s GRUB, which this system's grub-install (Ubuntu's) overwrites")),
            "{p}"
        );
    }
    // Debian's, beside both: kept.
    for (j, id) in [
        (
            with_esp_files(
                "elementary8",
                &files(elementary, "debian/shimx64.efi"),
                true,
            ),
            "ubuntu",
        ),
        (
            lites(with_esp_files(
                "ubuntu24-uefi",
                &files(lite, "debian/shimx64.efi"),
                false,
            )),
            "Linux_Lite",
        ),
    ] {
        assert!(plan(&j, id, &[]).0, "{id}");
    }
}

/// With no version of GRUB's package in the dump, the os-release ID says
/// whose grub-install it is.
#[test]
fn ubuntu_grub_by_os_id() {
    let files = r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/ubuntu/shimx64.efi"}]"#;
    let j = with_esp_files("ubuntu24-uefi", files, true)
        .replace(r#""grub2-common":"#, r#""x-grub2-common":"#)
        .replace(r#""grub-common":"#, r#""x-grub-common":"#);
    let bt = |j: &str| text(built_from(j, &[]).stage(Stage::Boot));
    assert!(bt(&j).contains("--no-extra-removable"));
    // Mint's Debian edition has Mint's ID and Debian's GRUB: by its version.
    let lmde =
        with_esp_files("ubuntu24-uefi", files, true).replace("2.12-1ubuntu7.3", "2.12-9+deb13u2");
    assert!(!bt(&lmde).contains("extra-removable"));
}

/// `GRUB_KEEP_FALLBACK` run by sh as the plan has it, on fake
/// grub-installs: --no-extra-removable is given when its --help lists it
/// (on standard output or error), else the command is as planned; its exit
/// status is the step's.  The fake writes EFI/BOOT unless told not to, as
/// Ubuntu's does.
#[test]
fn grub_keep_fallback_runs() {
    let files = r#"[{"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/debian/shimx64.efi"},
        {"path": "EFI/debian/shimx64.efi", "same_as": "EFI/BOOT/BOOTX64.EFI"},
        {"path": "EFI/ubuntu/shimx64.efi"}]"#;
    let b = built_from(&with_esp_files("ubuntu24-uefi", files, true), &[]);
    let argv = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.iter().any(|a| a == GRUB_KEEP_FALLBACK))
        .expect("the step")
        .argv
        .clone();
    let dir = crate::testutil::TempDir::new("keepfb");
    let root = dir.path().to_str().unwrap().to_string();
    let run = |help: &str, exit: i32| -> (Option<i32>, Vec<String>, String) {
        std::fs::write(format!("{root}/fallback"), "debian's\n").unwrap();
        let _ = std::fs::remove_file(format!("{root}/args"));
        let bin = fakes(
            dir.path(),
            &[
                (
                    "chroot",
                    "[ \"$1\" = /mnt/bko-target ] || exit 99; shift; exec \"$@\"".into(),
                ),
                (
                    "grub-install",
                    format!(
                        "if [ \"$1\" = --help ]; then {help}; exit 0; fi\nprintf '%s\\n' \"$@\" >> {root}/args\ncase \" $* \" in *' --no-extra-removable '*) ;; *) echo ubuntu > {root}/fallback ;; esac\nexit {exit}"
                    ),
                ),
            ],
        );
        let st = std::process::Command::new(format!("{bin}/{}", argv[0]))
            .args(&argv[1..])
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .status()
            .unwrap();
        (
            st.code(),
            std::fs::read_to_string(format!("{root}/args"))
                .unwrap_or_default()
                .lines()
                .map(str::to_string)
                .collect(),
            std::fs::read_to_string(format!("{root}/fallback")).unwrap(),
        )
    };
    let plain = [
        "--target=x86_64-efi",
        "--efi-directory=/boot/efi",
        "--bootloader-id=ubuntu",
        "--no-nvram",
    ];
    let mut kept = plain.to_vec();
    kept.push("--no-extra-removable");
    let ubuntus = "echo '      --no-extra-removable   Do not install bootloader code to the removable'; echo '                             media path.'";
    for help in [ubuntus.to_string(), format!("{{ {ubuntus}; }} >&2")] {
        let (st, args, fb) = run(&help, 0);
        assert_eq!((st, fb.as_str()), (Some(0), "debian's\n"));
        assert_eq!(args, kept);
    }
    // Debian's, and upstream's: no such option, so it isn't given.
    for help in [
        "echo '      --force-extra-removable  force installation to the removable media path also'",
        "echo '      --removable            the installation device is removable.'",
        "echo 'Usage: grub-install [OPTION...]'",
    ] {
        let (st, args, _) = run(help, 0);
        assert_eq!(st, Some(0));
        assert_eq!(args, plain, "{help}");
    }
    // Its failure is the step's.
    let (st, args, _) = run(ubuntus, 3);
    assert_eq!(st, Some(3));
    assert_eq!(args, kept);
}

/// Kali (docs/design/kali.md): Debian's arms as they are, named EFI/kali.
/// UEFI without shim (Kali has no shim-signed): grub-install into
/// EFI/kali with no NVRAM write, update-grub with os-prober off, the
/// update-initramfs step, and the source's boot entry made again.  The
/// guest's ESP has the removable copy too (force-efi-extra-removable),
/// which comes back with the ESP; grub-install writes it again only
/// with --removable.  Through shim (a Kali that had one) the same arm,
/// as on Debian; BIOS, Debian's i386-pc arm.
#[test]
fn kali_boot_tools() {
    let kali = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "kali", "version_id": "2026.3""#,
        )
        .replace(r#""hostname": "deb13""#, r#""hostname": "kali""#);
    let id_of = |bt: &str| {
        let at = bt.find("--bootloader-id=").expect(bt) + "--bootloader-id=".len();
        bt[at..].split_whitespace().next().unwrap().to_string()
    };
    let esp = r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "EFI/BOOT/grubx64.efi"}, {"path": "EFI/kali/grubx64.efi"}, {"path": "EFI/kali/grub.cfg"}]}}]"#;
    let uefi = |loader: &str, efi: &str| {
        kali.replace(
            r#""firmware": {"mode": "bios"}"#,
            r#""firmware": {"mode": "uefi"}"#,
        )
        .replace(
            r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#,
            &format!(r#""loader": {loader}"#),
        )
        .replace(
            r#""efi": null,"#,
            &format!(r#""efi": {efi}, "esps": {esp},"#),
        )
    };
    let plain =
        r#"{"name": "grub", "firmware": "uefi", "via_shim": false, "package": "grub-efi-amd64"}"#;
    let install = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=kali --no-nvram\n";
    let cfg = "chroot /mnt/bko-target env LANG=C update-grub\n";
    let initramfs = "chroot /mnt/bko-target update-initramfs -u -k all\n";

    // The vm-run guest: booted at the fallback path from blank variables,
    // so no entry at all; the ESP's EFI/kali names it.
    let b = built_from(&uefi(plain, r#"{"entries": [], "boot_order": []}"#), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert_eq!(id_of(&bt), "kali");
    let (i, g, c) = (
        bt.find(initramfs).expect(&bt),
        bt.find(install).expect(&bt),
        bt.find(cfg).expect(&bt),
    );
    let off = bt
        .find("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober")
        .expect(&bt);
    assert!(i < g && g < off && off < c, "{bt}");
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig")
            && !bt.contains("--removable")
            && !bt.contains("efibootmgr")
            && !bt.contains("--target=i386-pc"),
        "{bt}"
    );

    // A real PC's install: NVRAM's entry for EFI/kali, made again after
    // update-grub.
    let entry = r#"{"number": "0001", "description": "kali", "file": "\\EFI\\kali\\grubx64.efi", "partition": {"device": "vda1"}}"#;
    let efi =
        format!(r#"{{"entries": [{entry}], "boot_current": "0001", "boot_order": ["0001"]}}"#);
    let bt = text(built_from(&uefi(plain, &efi), &[]).stage(Stage::Boot));
    assert_eq!(id_of(&bt), "kali");
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label kali --loader '\\EFI\\kali\\grubx64.efi'\n").expect(&bt);
    assert!(
        bt.find(install).expect(&bt) < bt.find(cfg).unwrap() && bt.find(cfg).unwrap() < nvram,
        "{bt}"
    );
    // --removable: the fallback copy too; --no-nvram: no entry.
    let bt = text(built_from(&uefi(plain, &efi), &["--removable"]).stage(Stage::Boot));
    assert!(bt.contains("*--force-extra-removable*) chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=kali --no-nvram --force-extra-removable ;; "), "{bt}");
    let bt = text(built_from(&uefi(plain, &efi), &["--no-nvram"]).stage(Stage::Boot));
    assert!(bt.contains(install) && !bt.contains("efibootmgr"), "{bt}");

    // Through shim: Debian's arm still, shim's entry made again.
    let shim = r#"{"name": "grub", "firmware": "uefi", "via_shim": true, "package": "grub-efi-amd64-signed", "shim_package": "shim-signed"}"#;
    let entry = r#"{"number": "0001", "description": "kali", "file": "\\EFI\\kali\\shimx64.efi", "partition": {"device": "vda1"}}"#;
    let b = built_from(
        &uefi(
            shim,
            &format!(r#"{{"entries": [{entry}], "boot_current": "0001", "boot_order": ["0001"]}}"#),
        ),
        &[],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert!(
        bt.contains(install)
            && bt.contains(cfg)
            && bt.contains("--loader '\\EFI\\kali\\shimx64.efi'\n")
            && !bt.contains("grub-mkconfig"),
        "{bt}"
    );

    // BIOS: Debian's i386-pc arm, with debconf's note.
    let b = built_from(&kali, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    let g = bt
        .find("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    assert!(
        bt.find(initramfs).expect(&bt) < g && g < bt.find(cfg).expect(&bt),
        "{bt}"
    );
    assert!(
        !bt.contains("x86_64-efi") && !bt.contains("grub-mkconfig") && !bt.contains("efibootmgr"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n
                .starts_with("debconf's grub-pc/install_devices still names the source's disks")),
        "{:?}",
        b.notes
    );
}

/// Upstream GRUB on UEFI, as Alpine's setup-disk installs it: EFI/alpine
/// and a copy of its image at the fallback path (EFI/boot/bootx64.efi).
/// `BackShot2`'s fail-002 (testvm/backshot2/cases): grub-install renews
/// EFI/alpine only, and the fallback the firmware boots kept the old
/// /boot partition's number, so the copy is renewed too.  fail-003:
/// --removable gave grub-install Debian's --force-extra-removable,
/// which upstream GRUB refuses; the image is copied there instead.
#[test]
fn upstream_uefi_grub_fallback_copy_and_removable() {
    let alpine = sample::bios_mbr().replace(
        r#""id": "debian", "version_id": "13""#,
        r#""id": "alpine", "version_id": "3.24.3""#,
    );
    let esp = |same: &str| {
        format!(
            r#"[{{"device": "vda1", "mounted_at": "/boot/efi", "contents": {{"files": [{{"path": "EFI/alpine/grubx64.efi"}}, {{"path": "EFI/boot/bootx64.efi"{same}}}]}}}}]"#
        )
    };
    let uefi = |loader: &str, esp: &str| {
        alpine
            .replace(
                r#""firmware": {"mode": "bios"}"#,
                r#""firmware": {"mode": "uefi"}"#,
            )
            .replace(
                r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#,
                &format!(r#""loader": {loader}"#),
            )
            .replace(
                r#""efi": null,"#,
                &format!(r#""efi": {{"entries": [], "boot_order": []}}, "esps": {esp},"#),
            )
    };
    let plain = r#"{"name": "grub", "firmware": "uefi", "via_shim": false, "package": "grub-efi"}"#;
    let copy = esp(r#", "same_as": "EFI/alpine/grubx64.efi""#);
    let install = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=alpine --no-nvram\n";
    let renew = "cp /mnt/bko-target/boot/efi/EFI/alpine/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n";

    // fail-002: the copy renewed after grub-install, before grub.cfg.
    let bt = text(built_from(&uefi(plain, &copy), &[]).stage(Stage::Boot));
    let (i, r, c) = (
        bt.find(install).expect(&bt),
        bt.find(renew).expect(&bt),
        bt.find("grub-mkconfig -o /boot/grub/grub.cfg").expect(&bt),
    );
    assert!(i < r && r < c, "{bt}");
    assert!(!bt.contains("fallback-is-grub"), "{bt}");
    // Named either way round by same_as, or both naming a third.
    let twin = r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/alpine/grubx64.efi", "same_as": "EFI/boot/bootx64.efi"}, {"path": "EFI/boot/bootx64.efi", "same_as": "EFI/alpine/grubx64.efi"}]}}]"#;
    assert!(text(built_from(&uefi(plain, twin), &[]).stage(Stage::Boot)).contains(renew));
    let third = r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/BOOT/grubx64.efi", "same_as": "EFI/alpine/grubx64.efi"}, {"path": "EFI/alpine/grubx64.efi", "same_as": "EFI/BOOT/grubx64.efi"}, {"path": "EFI/BOOT/BOOTX64.EFI", "same_as": "EFI/BOOT/grubx64.efi"}]}}]"#;
    assert!(text(built_from(&uefi(plain, third), &[]).stage(Stage::Boot)).contains(renew));
    // A fallback that isn't GRUB's copy (another loader) is left.
    let bt = text(built_from(&uefi(plain, &esp("")), &[]).stage(Stage::Boot));
    assert!(
        bt.contains(install) && !bt.contains(renew) && !bt.contains("BOOTX64"),
        "{bt}"
    );
    // With --reformat, the dump's word for it is enough.
    let bt = text(built_from(&uefi(plain, &copy), &["--reformat", "/=xfs"]).stage(Stage::Boot));
    assert!(
        bt.contains(renew) && !bt.contains("fallback-is-grub"),
        "{bt}"
    );

    // fail-003: --removable copies the image; no Debian option.
    for files in [copy.as_str(), &esp("")] {
        let bt = text(built_from(&uefi(plain, files), &["--removable"]).stage(Stage::Boot));
        assert!(
            !bt.contains("--no-nvram --force-extra-removable") && bt.contains(install),
            "{bt}"
        );
        let cp = bt.find("mkdir -p /mnt/bko-target/boot/efi/EFI/BOOT && cp /mnt/bko-target/boot/efi/EFI/alpine/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI").expect(&bt);
        assert!(
            bt.find(install).unwrap() < cp && !bt.contains(renew),
            "{bt}"
        );
    }
    // Through shim: shim at the fallback path, GRUB beside it.
    let shim = r#"{"name": "grub", "firmware": "uefi", "via_shim": true, "package": "grub-efi"}"#;
    let bt = text(built_from(&uefi(shim, &esp("")), &["--removable"]).stage(Stage::Boot));
    assert!(bt.contains("cp /mnt/bko-target/boot/efi/EFI/alpine/shimx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI && cp /mnt/bko-target/boot/efi/EFI/alpine/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/grubx64.efi"), "{bt}");
    // Debian's GRUB (grub-common, or its family's ids) keeps its option.
    let deb = uefi(plain, &esp(""))
        .replace(
            r#""id": "alpine", "version_id": "3.24.3""#,
            r#""id": "devuan", "version_id": "6""#,
        )
        .replace(
            r#""kernels":"#,
            r#""packages": {"grub-common": "2.12-9"}, "kernels":"#,
        );
    let bt = text(built_from(&deb, &["--removable"]).stage(Stage::Boot));
    // (Chosen by its --help at load time: elementary_removable_by_its_grub_installs_help.)
    assert!(
        bt.contains("--bootloader-id=alpine --no-nvram --force-extra-removable ;; ")
            && !bt.contains("\nsh -c 'mkdir -p"),
        "{bt}"
    );
}

/// `AnduinOS` (docs/design/anduinos.md): Ubuntu's update-grub and the
/// generic dracut loop; through shim (or with the MOK in the dump) no
/// grub-install, only grub.cfg and the boot entry, and a note naming the
/// MOK; without shim, Ubuntu's arms, with the ESP directory's case kept.
#[test]
fn anduinos_boot_tools() {
    const FP: &str = "5d41402abc4b2a76b9719d911017c592aaaabbbbccccddddeeeeffff00001111";
    let base = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "anduinos", "version_id": "2.0.5""#,
        )
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "dracut"}, "packages": {PKGS},"#,
        );
    let uefi = |loader: &str, pkgs: &str| {
        let entry = r#"{"number": "0001", "description": "AnduinOS", "file": "\\EFI\\AnduinOS\\shimx64.efi", "partition": {"device": "vda1"}}"#;
        base.replace("{PKGS}", pkgs)
            .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
            .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, &format!(r#""loader": {loader}"#))
            .replace(r#""efi": null,"#, &format!(r#""efi": {{"entries": [{entry}], "boot_current": "0001", "boot_order": ["0001"]}}, "esps": [{{"device": "vda1", "mounted_at": "/boot/efi", "contents": {{"files": [{{"path": "EFI/AnduinOS/shimx64.efi"}}, {{"path": "EFI/AnduinOS/grubx64.efi"}}]}}}}],"#))
    };
    let ours = r#"{"anduinos-grub": "2.0.5+repack1-2", "anduinos-shim-signed": "15.8-1", "anduinos-btrfs-snapshots-manager": "2.0.5-3", "dracut": "110-11ubuntu0.1"}"#;
    let mok = format!(r#""mok": {{"cert": "/var/lib/shim-signed/mok/MOK.der", "sha256": "{FP}"}}"#);
    let shim = format!(
        r#"{{"name": "grub", "firmware": "uefi", "via_shim": true, "package": "anduinos-grub", {mok}}}"#
    );
    let dracut = &format!(
        "chroot /mnt/bko-target sh -c {}\n",
        shell_quote(DRACUT_EACH_KERNEL)
    );
    let snap_note = |n: &[String]| {
        n.iter().any(|n| n.starts_with("AnduinOS: the Disk Snapshots Manager's records name each snapshot by its Btrfs subvolume UUID"))
    };
    let mok_note = |n: &[String]| {
        n.iter()
            .find(|n| n.starts_with("AnduinOS: shim, MokManager and AnduinOS's GRUB"))
            .cloned()
    };

    // Through shim, its MOK in the dump.
    let b = built_from(&uefi(&shim, ours), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    assert!(
        !bt.contains("grub-install")
            && !bt.contains("grub-mkconfig")
            && !bt.contains("update-initramfs"),
        "{bt}"
    );
    let d = bt.find(dracut).expect(&bt);
    let off = bt
        .find("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober")
        .expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C update-grub\n")
        .expect(&bt);
    let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label AnduinOS --loader '\\EFI\\AnduinOS\\shimx64.efi'\n").expect(&bt);
    assert!(d < off && off < cfg && cfg < nvram, "{bt}");
    let n = mok_note(&b.notes).expect(&b.notes.join("\n"));
    assert!(
        n.contains(&format!(
            "signed with the MOK /var/lib/shim-signed/mok/MOK.der (SHA-256 {FP})"
        )),
        "{n}"
    );
    assert!(
        n.contains("grub-install --target=x86_64-efi isn't run")
            && n.contains(
                "`mokutil --import /var/lib/shim-signed/mok/MOK.der`, then confirm it at MokManager"
            )
            && n.contains("or turn Secure Boot off"),
        "{n}"
    );
    assert!(snap_note(&b.notes), "{:?}", b.notes);
    // --no-nvram: still no grub-install, and no entry.
    let bt = text(built_from(&uefi(&shim, ours), &["--no-nvram"]).stage(Stage::Boot));
    assert!(
        !bt.contains("grub-install") && !bt.contains("efibootmgr") && bt.contains("update-grub\n"),
        "{bt}"
    );
    // The MOK alone (booted at the fallback path, shim not told), or
    // shim with anduinos-grub but no MOK in the dump: kept too.
    for loader in [
        format!(r#"{{"name": "grub", "firmware": "uefi", "via_shim": false, {mok}}}"#),
        r#"{"name": "grub", "firmware": "uefi", "via_shim": true, "mok": null}"#.to_string(),
    ] {
        let b = built_from(&uefi(&loader, ours), &[]);
        let bt = text(b.stage(Stage::Boot));
        assert!(
            !bt.contains("grub-install") && bt.contains("update-grub\n"),
            "{loader}: {bt}"
        );
        assert!(mok_note(&b.notes).is_some(), "{loader}: {:?}", b.notes);
    }
    let b = built_from(
        &uefi(
            r#"{"name": "grub", "firmware": "uefi", "via_shim": true}"#,
            ours,
        ),
        &[],
    );
    assert!(
        mok_note(&b.notes).unwrap().contains(
            "signed with the MOK /var/lib/shim-signed/mok/MOK.der (its fingerprint not in the dump)"
        ),
        "{:?}",
        b.notes
    );

    // UEFI GRUB without shim or a MOK: Ubuntu's arm, as EFI/AnduinOS.
    let b = built_from(
        &uefi(
            r#"{"name": "grub", "firmware": "uefi", "via_shim": false}"#,
            ours,
        ),
        &[],
    );
    let bt = text(b.stage(Stage::Boot));
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=AnduinOS --no-nvram\n").expect(&bt);
    assert!(
        bt.find(dracut).unwrap() < install
            && install < bt.find("env LANG=C update-grub\n").unwrap(),
        "{bt}"
    );
    assert!(mok_note(&b.notes).is_none(), "{:?}", b.notes);
    // Before 2.0.5: Ubuntu's signed GRUB through shim, no anduinos-grub.
    let ubuntu = r#"{"grub-efi-amd64-signed": "1.218+2.14-2ubuntu1", "shim-signed": "1.61+15.8-0ubuntu1", "dracut": "110-11ubuntu0.1"}"#;
    let b = built_from(
        &uefi(
            r#"{"name": "grub", "firmware": "uefi", "via_shim": true, "package": "grub-efi-amd64-signed"}"#,
            ubuntu,
        ),
        &[],
    );
    let bt = text(b.stage(Stage::Boot));
    assert!(bt.contains("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=AnduinOS --no-nvram\n") && bt.contains("update-grub\n"), "{bt}");
    assert!(
        mok_note(&b.notes).is_none() && !snap_note(&b.notes),
        "{:?}",
        b.notes
    );

    // BIOS: Ubuntu's arm, with dracut's loop; the snapshot note on btrfs.
    let b = built_from(&base.replace("{PKGS}", ours), &[]);
    let bt = text(b.stage(Stage::Boot));
    let d = bt.find(dracut).expect(&bt);
    let install = bt
        .find("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    assert!(
        d < install && install < bt.find("env LANG=C update-grub\n").unwrap(),
        "{bt}"
    );
    assert!(
        !bt.contains("update-initramfs")
            && !bt.contains("grub-mkconfig")
            && !bt.contains("efibootmgr"),
        "{bt}"
    );
    assert!(
        mok_note(&b.notes).is_none() && snap_note(&b.notes),
        "{:?}",
        b.notes
    );
    // Not AnduinOS: a MOK in the dump changes nothing on Ubuntu.
    let u = uefi(&shim, ours).replace(
        r#""id": "anduinos", "version_id": "2.0.5""#,
        r#""id": "ubuntu", "version_id": "26.04""#,
    );
    let b = built_from(&u, &[]);
    assert!(
        text(b.stage(Stage::Boot)).contains("grub-install --target=x86_64-efi"),
        "{:?}",
        b.notes
    );
    assert!(
        mok_note(&b.notes).is_none() && !snap_note(&b.notes),
        "{:?}",
        b.notes
    );
}

/// `AnduinOS`'s erase-disk UEFI install is a BIOS install too (its
/// golden dump): the i386-pc grub-install comes back, before
/// update-grub, and still no x86_64-efi one.  A BIOS boot partition
/// without GRUB's core recorded: neither, and a note.
#[test]
fn anduinos_bios_install_too() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/anduinos2/src.json"
    ))
    .unwrap();
    let note = |n: &[String]| {
        n.iter().any(|n| {
            n.starts_with("vda has a BIOS boot partition, but the dump records no GRUB core in it")
        })
    };
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = text(b.stage(Stage::Boot));
    let bios = bt
        .find("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n")
        .expect(&bt);
    assert!(
        bios < bt
            .find("chroot /mnt/bko-target env LANG=C update-grub\n")
            .expect(&bt),
        "{bt}"
    );
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    assert!(
        !bt.contains("--target=x86_64-efi") && !note(&b.notes),
        "{bt}\n{:?}",
        b.notes
    );
    let none = j.replace(
        r#""grub_core_present": true"#,
        r#""grub_core_present": false"#,
    );
    assert_ne!(none, j);
    let b = built_from(&none, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(
        !bt.contains("grub-install") && bt.contains("update-grub\n"),
        "{bt}"
    );
    assert!(note(&b.notes), "{:?}", b.notes);
}

#[test]
fn btrfs_device_uuid() {
    let c = crate::json::parse(r#"{"type": "btrfs", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "device": {"uuid": "94a415d0-e252-4362-aa38-8b6d9bb369c8"}}"#).unwrap();
    let fs = crate::json::parse("{}").unwrap();
    let one = mkfs_btrfs(&["/dev/vdb3".into()], &c, &fs).join(" ");
    assert!(
        one.ends_with("--device-uuid 94a415d0-e252-4362-aa38-8b6d9bb369c8 /dev/vdb3"),
        "{one}"
    );
    let two = mkfs_btrfs(&["/dev/vdb3".into(), "/dev/vdc3".into()], &c, &fs).join(" ");
    assert!(!two.contains("--device-uuid"), "{two}");
}

#[test]
fn arch_and_fedora_boot_tools() {
    let arch = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "arch""#)
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "mkinitcpio"},"#,
        );
    let bt = text(built_from(&arch, &[]).stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target mkinitcpio -P\n"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"),
        "{bt}"
    );
    let fedora = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "fedora", "version_id": "44""#,
        )
        // This bko-holt's dump: its package list is the source's own
        // (`foreign_package_list`).
        .replace(r#""boot": {"#, r#""boot": {"package_db": "rpm", "#)
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "dracut"},"#,
        )
        .replace(
            r#""grub": {"debconf""#,
            r#""grub": {"dir": "/boot/grub2", "debconf""#,
        );
    let bt = text(built_from(&fedora, &[]).stage(Stage::Boot));
    assert!(bt.contains("dracut --force --kver"), "{bt}");
    assert!(!bt.contains("--regenerate-all"), "{bt}");
    assert!(bt.contains("[ -d \"$k/kernel\" ] || continue"), "{bt}");
    assert!(
        bt.contains("chroot /mnt/bko-target grub2-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n"),
        "{bt}"
    );
    assert!(bt.contains("setfiles \"$f\" /boot"), "{bt}");
    assert!(
        bt.contains("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober"),
        "{bt}"
    );
    let eos = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "endeavouros""#)
        .replace(r#""efi": null,"#, r#""efi": null, "initramfs": {"generator": "dracut"}, "packages": {"eos-dracut": "1.7-1"},"#);
    let bt = text(built_from(&eos, &[]).stage(Stage::Boot));
    assert!(
        bt.contains(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(DRACUT_REBUILD_RESUME)
        )) && !bt.contains("--regenerate-all"),
        "{bt}"
    );
    let garuda = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "garuda""#)
        .replace(r#""efi": null,"#, r#""efi": null, "initramfs": {"generator": "dracut"}, "packages": {"garuda-dracut-support": "1.6.0-2"},"#);
    let bt = text(built_from(&garuda, &[]).stage(Stage::Boot));
    assert!(
        bt.contains(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(DRACUT_REBUILD_RESUME)
        )) && !bt.contains("--regenerate-all")
            && !bt.contains("--kver"),
        "{bt}"
    );
    let alpine = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "alpine", "version_id": "3.24.3""#,
        )
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "mkinitfs"},"#,
        );
    let bt = text(built_from(&alpine, &[]).stage(Stage::Boot));
    assert!(bt.contains("mkinitfs"), "{bt}");
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"),
        "{bt}"
    );
    let prebuilt = arch.replace(r#""generator": "mkinitcpio""#, r#""generator": "prebuilt""#);
    let bt = text(built_from(&prebuilt, &[]).stage(Stage::Boot));
    assert!(
        !bt.contains("mkinitcpio") && !bt.contains("update-initramfs"),
        "{bt}"
    );
}

/// Host-only dracut records the root's mount options (rootflags=), so
/// the boot stage remounts the target's / with the source's atime
/// options first: atime with relatime or strictatime (which undoes a
/// ZFS dataset's noatime too), noatime as it was.  Not for another
/// generator, nor without the source's / in the dump's mounts.
#[test]
fn dracut_root_gets_the_source_atime_options() {
    let with = |opts: &str, generator: &str| {
        sample::bios_mbr()
            .replace(r#""id": "debian", "version_id": "13""#, r#""id": "fedora", "version_id": "44""#)
            // This bko-holt's dump: its package list is the source's own
            // (`foreign_package_list`).
            .replace(r#""boot": {"#, r#""boot": {"package_db": "rpm", "#)
            .replace(r#""efi": null,"#, &format!(r#""efi": null, "initramfs": {{"generator": "{generator}"}},"#))
            .replace(r#""grub": {"debconf""#, r#""grub": {"dir": "/boot/grub2", "debconf""#)
            .replace(r#""mounts": [],"#, &format!(r#""mounts": [{{"target": "/", "source": "/dev/vda3", "fstype": "btrfs", "root": "/@rootfs", "options": "{opts}", "super_options": "rw,space_cache=v2,subvolid=256,subvol=/@rootfs"}}],"#))
    };
    for (opts, want) in [
        ("rw,nodev,relatime", "remount,atime,relatime"),
        ("rw,noatime", "remount,noatime"),
        ("rw", "remount,atime,strictatime"),
        (
            "rw,relatime,nodiratime",
            "remount,atime,relatime,nodiratime",
        ),
    ] {
        let bt = text(built_from(&with(opts, "dracut"), &[]).stage(Stage::Boot));
        let remount = bt
            .find(&format!("mount -o {want} /mnt/bko-target\n"))
            .unwrap_or_else(|| panic!("{opts}: {bt}"));
        let dracut = bt.find("dracut --force --kver").expect(&bt);
        let rbind = bt.find("mount --rbind").expect(&bt);
        assert!(remount < rbind && rbind < dracut, "{bt}");
    }
    let bt = text(built_from(&with("rw,noatime", "mkinitcpio"), &[]).stage(Stage::Boot));
    assert!(!bt.contains("remount"), "{bt}");
    let bt = text(
        built_from(
            &sample::bios_mbr().replace(
                r#""efi": null,"#,
                r#""efi": null, "initramfs": {"generator": "dracut"},"#,
            ),
            &[],
        )
        .stage(Stage::Boot),
    );
    assert!(!bt.contains("remount"), "{bt}");
}

/// Chimera: Debian's initramfs-tools, without debconf or update-grub's
/// Debian side; GRUB by grub-PLATFORM packages and grub-mkconfig.  What
/// runs in the chroot runs on FreeBSD's userland (chimerautils).
#[test]
fn chimera_boot_tools() {
    let initramfs = &format!(
        "chroot /mnt/bko-target sh -c {}\n",
        shell_quote(UPDATE_INITRAMFS_RESUME)
    );
    let bios = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "chimera""#)
        .replace(r#""efi": null,"#, r#""efi": null, "initramfs": {"generator": "initramfs-tools"}, "packages": {"grub": "2.14-r1", "grub-i386-pc": "2.14-r1", "initramfs-tools": "0.148.3-r2"},"#)
        .replace(r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#, r#""grub": {"dir": "/boot/grub", "debconf": null}"#);
    let b = built_from(&bios, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(bt.contains(initramfs.as_str()), "{bt}");
    // The disk whose MBR holds GRUB, with no debconf to name it.
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"),
        "{bt}"
    );
    assert!(!bt.contains("update-grub") && !bt.contains("dpkg"), "{bt}");
    // No debconf, so no note sends the user to dpkg-reconfigure.
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("debconf") || n.contains("dpkg")),
        "{:?}",
        b.notes
    );
    let uefi = bios
        .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
        .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, r#""loader": {"name": "grub", "firmware": "uefi", "via_shim": false, "package": "grub-x86_64-efi"}"#)
        .replace(r#""efi": null,"#, r#""efi": {"entries": [], "boot_order": []}, "esps": [{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/chimera/grubx64.efi"}]}}],"#);
    let b = built_from(&uefi, &[]);
    let ut = text(b.stage(Stage::Boot));
    assert!(ut.contains("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=chimera --no-nvram\n"), "{ut}");
    assert!(
        ut.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"),
        "{ut}"
    );
    assert!(ut.contains(initramfs.as_str()), "{ut}");
    assert!(!ut.contains("gen-systemd-boot"), "{ut}");
    // UEFI with systemd-boot (chimera-uefi): the ESP as /boot; bootctl
    // reinstalls it, and gen-systemd-boot remakes the entries after the
    // initramfs, as Chimera's kernel hook does.
    let sd = bios
        .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
        .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, r#""loader": {"name": "systemd-boot", "firmware": "uefi", "via_shim": false, "package": "systemd-boot"}"#)
        .replace(r#""grub": "2.14-r1", "grub-i386-pc": "2.14-r1""#, r#""systemd-boot": "256.11-r5", "systemd-boot-efi": "256.11-r5""#)
        .replace(r#""efi": null,"#, r#""efi": {"entries": [], "boot_order": []}, "esps": [{"device": "vda1", "mounted_at": "/boot", "contents": {"files": [{"path": "EFI/systemd/systemd-bootx64.efi"}, {"path": "EFI/BOOT/BOOTX64.EFI"}]}}],"#);
    let b = built_from(&sd, &[]);
    let st = text(b.stage(Stage::Boot));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let gen_sd = "chroot /mnt/bko-target sh -c 'gen-systemd-boot; r=$?; [ \"$r\" -ne 1 ] || { echo '\\''gen-systemd-boot: warning: it made no entries (disabled, or bootctl says systemd-boot is not installed); the restored ones stay'\\'' >&2; r=0; }; exit \"$r\"'\n";
    let initramfs = st.find(initramfs.as_str()).expect(&st);
    let bootctl = st
        .find("chroot /mnt/bko-target bootctl install --no-variables\n")
        .expect(&st);
    let made = st.find(gen_sd).expect(&st);
    assert!(initramfs < made && bootctl < made, "{st}");
    assert_eq!(st.matches("gen-systemd-boot;").count(), 1, "{st}");
    assert!(!st.contains("grub"), "{st}");
    // gen-systemd-boot's exit status: 0 and 1 (made nothing) succeed,
    // with a warning for 1; the rest fail, with their own status.
    let c = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.iter().any(|a| a.starts_with("gen-systemd-boot;")))
        .unwrap()
        .clone();
    assert!(c.warns);
    let script = c.argv[4].replace("gen-systemd-boot;", "f() { return \"$1\"; }; f \"$0\";");
    for (rc, want) in [(0, 0), (1, 0), (2, 2), (69, 69), (127, 127)] {
        let o = std::process::Command::new("sh")
            .args(["-c", &script, &rc.to_string()])
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(want), "{rc}");
        assert_eq!(
            String::from_utf8_lossy(&o.stderr).contains("warning: it made no entries"),
            rc == 1,
            "{rc}"
        );
    }
    // Only Chimera's: not without its systemd-boot package, and not on
    // another system whose systemd-boot package has no gen-systemd-boot
    // (Pop!_OS's, Debian's).
    let no_pkg = sd.replace(r#""systemd-boot": "256.11-r5", "#, "");
    assert!(!text(built_from(&no_pkg, &[]).stage(Stage::Boot)).contains("gen-systemd-boot"));
    let pop = sd.replace(
        r#""id": "chimera""#,
        r#""id": "pop", "version_id": "24.04""#,
    );
    let pt = text(built_from(&pop, &[]).stage(Stage::Boot));
    assert!(
        pt.contains("chroot /mnt/bko-target bootctl install --no-variables\n")
            && !pt.contains("gen-systemd-boot"),
        "{pt}"
    );
    // No GNU-only option in what runs on the target's own tools.
    for l in bt
        .lines()
        .chain(ut.lines())
        .chain(st.lines())
        .filter(|l| l.starts_with("chroot "))
    {
        for gnu in [
            "stat -c",
            "sed -i",
            "df --output",
            "df -B",
            "date -d",
            "cp --",
            "sort -V",
            "readlink -e",
            "tac ",
        ] {
            assert!(!l.contains(gnu), "{gnu} in {l}");
        }
    }
}

#[test]
fn zfs_create_time_properties() {
    let ds = crate::json::parse(r#"{"name": "rpool/home", "type": "filesystem", "normalization": "formD", "utf8only": "on", "casesensitivity": "sensitive",
            "properties": {"mountpoint": {"value": "/home", "source": "local"}}}"#).unwrap();
    let j = sample::bios_mbr().replace(
        r#""zfs": {"pools_from_labels": [], "tools": null}"#,
        r#""zfs": {"pools_from_labels": [], "tools": {"datasets": [{"name": "rpool", "type": "filesystem", "encryption": "aes-256-gcm"}]}}"#,
    );
    assert!(j.contains("aes-256-gcm"));
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping::default();
    let mut b = Builder {
        layout: &l,
        dumped: &l,
        opts: &o,
        names: Names {
            layout: &l,
            mapping: &m,
            made: BTreeMap::new(),
            nowhere: RefCell::default(),
        },
        problems: vec![],
        notes: vec![],
        codes: vec![],
        note_codes: vec![],
        closers: vec![],
        openers: vec![],
        kept: vec![],
        pools: vec![],
        filesystems: vec![],
        datasets: vec![],
        mount_points: vec![],
        fam: None,
        btrfs: BTreeMap::new(),
        not_made: BTreeMap::new(),
        readonly_later: vec![],
        be_mounts: vec![],
        be_restored: vec![],
        key_asks: vec![],
        under: BTreeMap::new(),
        accepted: BTreeSet::new(),
        luks_unread: Vec::new(),
        unmade: BTreeSet::new(),
        lost_said: BTreeSet::new(),
        own_first: None,
        unlisted_btrfs_ways: vec![],
        unlisted_globs: vec![],
        grub_efi_written: None,
        zfs_set_aside: vec![],
        zfs_stale: vec![],
        md_left_out: vec![],
        unbacked: vec![],
        closed: vec![],
        unmounted: vec![],
        bare_disks: vec![],
        left_empty_paths: vec![],
        hidden: crate::covered::Hidden::default(),
        moved: vec![],
        moved_globs: vec![],
        moved_dirs: vec![],
        last: crate::load::landing::Last::default(),
    };
    let props = b.ds_props(&ds, false);
    assert!(
        props.contains(&("normalization".into(), "formD".into())),
        "{props:?}"
    );
    assert!(
        props.contains(&("utf8only".into(), "on".into())),
        "{props:?}"
    );
    assert!(
        !props.iter().any(|(k, _)| k == "casesensitivity"),
        "{props:?}"
    );
    let root = crate::json::parse(r#"{"name": "rpool", "type": "filesystem", "encryption": "aes-256-gcm", "encryptionroot": "rpool", "keyformat": "raw",
            "keylocation": "file:///run/keystore/rpool/system.key", "properties": {}}"#).unwrap();
    let props = b.ds_props(&root, true);
    assert!(
        props.contains(&("encryption".into(), "aes-256-gcm".into())),
        "{props:?}"
    );
    assert!(
        props.contains(&("keyformat".into(), "raw".into())),
        "{props:?}"
    );
    assert!(
        props.contains(&("keylocation".into(), format!("file://{RUN_DIR}/keys/rpool"))),
        "{props:?}"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let keystore = crate::json::parse(r#"{"name": "rpool/keystore", "type": "volume", "encryption": "off", "volsize": 20971520, "properties": {}}"#).unwrap();
    let props = b.ds_props(&keystore, false);
    assert!(
        props.contains(&("encryption".into(), "off".into())),
        "{props:?}"
    );
}

/// `keystores()` writes a random raw key only into a mount the dump left
/// out of the backup (report.rs `not_backed_up()`: not in fstab, at /run
/// or under it): Ubuntu's /run/keystore/rpool gets rpool's new key.  The
/// same keystore mounted at /keys (a .mount unit) is backed up, so the
/// restore would write the old key over the new one: load asks for
/// --key-file, and given one writes nothing there.
#[test]
fn keystore_only_where_the_backup_leaves_it_out() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/bs1-ubuntu2610-zfsenc/src.json"
    ))
    .unwrap();
    let plan = |json: &str, extra: &[&str]| {
        let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
        let mut a = vec!["l.json".to_string()];
        a.extend(extra.iter().map(ToString::to_string));
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&a) else {
            unreachable!()
        };
        build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("nvme0n1".into(), "sdq".into())],
                ..Mapping::default()
            },
        )
    };
    let need = "ZFS encryption root rpool: give its new key with --key-file rpool=FILE".to_string();
    let b = plan(&j, &[]);
    let fmt = text(b.stage(Stage::Format));
    assert!(
        fmt.contains("mount /dev/mapper/keystore-rpool /run/bko-holt/keystore\n"),
        "{fmt}"
    );
    assert!(
        fmt.contains("install -m 400 /run/bko-holt/keys/rpool /run/bko-holt/keystore/system.key\n"),
        "{fmt}"
    );
    assert!(!b.problems.contains(&need), "{:?}", b.problems);
    let keys = j.replace("/run/keystore/rpool", "/keys");
    let k = plan(&keys, &[]);
    assert!(k.problems.contains(&need), "{:?}", k.problems);
    let kc = k.coded_problems();
    let p = kc.iter().find(|p| p.text == need).unwrap();
    assert_eq!(
        (
            p.code,
            p.str_field("name"),
            p.str_field("group"),
            p.str_field("kind")
        ),
        (
            ProblemCode::KeyNeeded,
            Some("rpool"),
            Some("rpool"),
            Some("zfs")
        )
    );
    assert!(!text(k.stage(Stage::Format)).contains("/run/bko-holt/keystore"));
    let k = plan(&keys, &["--key-file", "rpool=/root/rpool.key"]);
    assert!(!text(k.stage(Stage::Format)).contains("/run/bko-holt/keystore"));
    assert_eq!(k.problems, b.problems);
}

#[test]
fn nilfs2() {
    let c = crate::json::parse(r#"{"type": "nilfs2", "uuid": "64962903-fd78-434b-9633-b73fd5eba5e8", "label": null,
            "block_size": 4096, "blocks_per_segment": 2048, "reserved_segments_percentage": 5, "features": []}"#).unwrap();
    assert_eq!(
        mkfs_nilfs2("/dev/vdb3", &c).join(" "),
        "mkfs.nilfs2 -f -q -b 4096 -B 2048 -m 5 -O ^block_count /dev/vdb3"
    );
    assert_eq!(
        nilfs_tune("/dev/vdb3", &c).unwrap().join(" "),
        "nilfs-tune -U 64962903-fd78-434b-9633-b73fd5eba5e8 /dev/vdb3"
    );
}

#[test]
fn jfs() {
    let c = crate::json::parse(r#"{"type": "jfs", "uuid": "d12ea338-ce14-4c47-90c8-7e72c24a87c6", "label": "root", "block_size": 4096}"#).unwrap();
    assert_eq!(
        mkfs_jfs("/dev/vdb3", &c).join(" "),
        "mkfs.jfs -q -L root /dev/vdb3"
    );
    let b = crate::json::parse(r#"{"type": "bcachefs", "uuid": "c9cbba71-4054-4849-a19c-e7d40fb5b1e4", "label": null, "version": "1.13", "block_size": 4096, "btree_node_size": 262144, "metadata_checksum": "crc32c", "data_checksum": "crc32c", "compression": "none", "str_hash": "siphash", "metadata_replicas": 1, "data_replicas": 1}"#).unwrap();
    assert_eq!(
        mkfs_bcachefs("/dev/vdb3", &b).join(" "),
        "bcachefs format --force --no_initialize --version=1037 --uuid=c9cbba71-4054-4849-a19c-e7d40fb5b1e4 --block_size=4096 --btree_node_size=262144 --metadata_checksum=crc32c --data_checksum=crc32c --str_hash=siphash /dev/vdb3"
    );
    // version_min, not the version a newer kernel raised it to (nixos2605's).
    let b2 =
        crate::json::parse(r#"{"type": "bcachefs", "version": "1.39", "version_min": "1.13"}"#)
            .unwrap();
    assert_eq!(
        mkfs_bcachefs("/dev/vdb3", &b2).join(" "),
        "bcachefs format --force --no_initialize --version=1037 /dev/vdb3"
    );
    // No version, or one that doesn't parse: no flag.
    for v in [
        r#"{"type": "bcachefs"}"#,
        r#"{"type": "bcachefs", "version": "1.x", "version_min": "junk"}"#,
    ] {
        let x = crate::json::parse(v).unwrap();
        assert_eq!(
            mkfs_bcachefs("/dev/vdb3", &x).join(" "),
            "bcachefs format --force --no_initialize /dev/vdb3"
        );
    }
    assert_eq!(bcachefs_version("1.39"), Some(1063));
    assert_eq!(bcachefs_version("0.24"), Some(24));
    assert_eq!(
        jfs_tune("/dev/vdb3", &c).unwrap().join(" "),
        "jfs_tune -U d12ea338-ce14-4c47-90c8-7e72c24a87c6 /dev/vdb3"
    );
    assert_eq!(
        jfs_version1("/dev/vdb3")[2],
        "printf '\\001' | dd of=/dev/vdb3 bs=1 seek=32772 count=1 conv=notrunc status=none && printf '\\001' | dd of=/dev/vdb3 bs=1 seek=61444 count=1 conv=notrunc status=none"
    );
}

#[test]
fn f2fs() {
    let c = crate::json::parse(r#"{"type": "f2fs", "uuid": "84cf3639-67d8-4237-9980-8dc6392e778c", "label": null,
            "features": ["extra_attr", "inode_checksum", "atomic_write", "sb_checksum"], "segments_per_section": 1, "sections_per_zone": 1}"#).unwrap();
    assert_eq!(
        mkfs_f2fs("/dev/vdb3", &c).join(" "),
        "mkfs.f2fs -f -q -U 84cf3639-67d8-4237-9980-8dc6392e778c -O extra_attr,inode_checksum,sb_checksum /dev/vdb3"
    );
}

/// The dump's GPT GUIDs, MBR type bytes and partition names go into the
/// sfdisk script as they are: one that could add a line to it (or isn't
/// what sfdisk reads there) is an error, not a script (ext-audit 005).
#[test]
fn sfdisk_script_refuses_what_would_break_a_line() {
    const G: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    let part = |ptype: &str| Part {
        number: 1,
        name: "vdb1".into(),
        start_lba: 2048,
        sectors: 2048,
        ptype: ptype.into(),
        uuid: Some("5e5e5e5e-0000-4000-8000-000000000001".into()),
        label: Some("a \"b\" \\ c\t".into()),
        attributes: 0,
        bootable: false,
        extended: false,
        logical: false,
        content: Value::Null,
    };
    let disk = |kind: TableKind, id: Option<&str>, p: Part| Disk {
        name: "vdb".into(),
        size_bytes: 1 << 30,
        sector_size: 512,
        model: None,
        serial: None,
        wwid: None,
        table: Some(super::super::layout::Table {
            kind,
            id: id.map(str::to_string),
            first_usable_lba: None,
            last_usable_lba: None,
            backup_lba: None,
            entry_count: None,
        }),
        parts: vec![p],
        content: Value::Null,
        used: true,
    };
    let id = Some("BC000000-0000-4000-8000-000000000001");
    let ok = sfdisk_script(&disk(TableKind::Gpt, id, part(G)), "vda", None).unwrap();
    // Its name has a double quote and a backslash: set after the script
    // (sfdisk_late_names; sfdisk_names_set_from_argv).
    assert_eq!(
        ok,
        "label: gpt\nlabel-id: BC000000-0000-4000-8000-000000000001\nunit: sectors\nsector-size: 512\n\n\
             /dev/vda1 : start=2048, size=2048, type=0FC63DAF-8483-4772-8E79-3D69D8477DE4, \
             uuid=5E5E5E5E-0000-4000-8000-000000000001\n"
    );
    let bad = "0fc63daf-8483-4772-8e79-3d69d8477de4\nlabel: dos";
    assert!(sfdisk_script(&disk(TableKind::Gpt, Some(bad), part(G)), "vda", None).is_err());
    assert!(sfdisk_script(&disk(TableKind::Gpt, id, part(bad)), "vda", None).is_err());
    assert!(sfdisk_script(&disk(TableKind::Gpt, id, part("L")), "vda", None).is_err());
    for guid in [bad, "5e5e5e5e-0000-4000-8000-00000000000", ""] {
        let mut p = part(G);
        p.uuid = Some(guid.into());
        assert!(
            sfdisk_script(&disk(TableKind::Gpt, id, p), "vda", None).is_err(),
            "{guid:?}"
        );
    }
    for name in ["a\nb", "a\rb", "a\0b", "a\"\nb", "a\\\rb"] {
        let mut p = part(G);
        p.label = Some(name.into());
        let d = disk(TableKind::Gpt, id, p);
        let err = sfdisk_script(&d, "vda", None).unwrap_err();
        assert!(err.starts_with("partition 1's name "), "{err}");
        assert!(sfdisk_late_names(&d, "vda").is_empty(), "{name:?}");
    }
    // MBR: a type is a hex byte, with or without its 0x.
    for (ty, want) in [("0x83", "type=83"), ("0x0c", "type=0c"), ("ee", "type=ee")] {
        let script = sfdisk_script(&disk(TableKind::Mbr, None, part(ty)), "vda", None).unwrap();
        assert!(
            script.ends_with(&format!("/dev/vda1 : start=2048, size=2048, {want}\n")),
            "{script}"
        );
    }
    for ty in ["0x83\nlabel: gpt", "0x100", "0x", "+8", "0x-1", G] {
        assert!(
            sfdisk_script(&disk(TableKind::Mbr, None, part(ty)), "vda", None).is_err(),
            "{ty:?}"
        );
    }
}

/// A GPT's tail past its last usable LBA, on a bigger target: kept, so the
/// script gives last-lba where the tail is longer than sfdisk's own (the
/// backup entries and header), and leaves sfdisk's default where it isn't
/// (writetable::gpt_last_kept).  The same size: the source's, as before.
#[test]
fn sfdisk_script_keeps_a_gpts_tail_on_a_bigger_disk() {
    let total: u64 = 2 << 21; // 2 GiB of 512-byte sectors
    let disk = |last: Option<u64>, backup: Option<u64>| Disk {
        name: "vdb".into(),
        size_bytes: total * 512,
        sector_size: 512,
        model: None,
        serial: None,
        wwid: None,
        table: Some(super::super::layout::Table {
            kind: TableKind::Gpt,
            id: None,
            first_usable_lba: Some(40),
            last_usable_lba: last,
            backup_lba: backup,
            entry_count: Some(128),
        }),
        parts: vec![Part {
            number: 1,
            name: "vdb1".into(),
            start_lba: 2048,
            sectors: 2048,
            ptype: "0fc63daf-8483-4772-8e79-3d69d8477de4".into(),
            uuid: None,
            label: None,
            attributes: 0,
            bootable: false,
            extended: false,
            logical: false,
            content: Value::Null,
        }],
        content: Value::Null,
        used: true,
    };
    let last_lba = |s: &str| {
        s.lines()
            .find_map(|l| l.strip_prefix("last-lba: "))
            .map(|n| n.parse::<u64>().unwrap())
    };
    let big = (total + 4096) * 512;
    // FreeBSD's 40: moved by the growth.
    let s = sfdisk_script(&disk(Some(total - 41), Some(total - 1)), "vda", Some(big)).unwrap();
    assert_eq!(last_lba(&s), Some(total - 41 + 4096), "{s}");
    // The same size: the source's.
    let s = sfdisk_script(&disk(Some(total - 41), Some(total - 1)), "vda", None).unwrap();
    assert_eq!(last_lba(&s), Some(total - 41), "{s}");
    // sfdisk's own 33, none, or one in the backup: sfdisk's default.
    for (last, backup) in [
        (Some(total - 34), Some(total - 1)),
        (None, None),
        (Some(total - 10), Some(total - 1)),
    ] {
        let s = sfdisk_script(&disk(last, backup), "vda", Some(big)).unwrap();
        assert_eq!(last_lba(&s), None, "{last:?} {s}");
    }
    // A partition run into the source's tail (out of spec), one sector
    // more: last-lba reaches its end, or sfdisk would refuse it.
    let mut d = disk(Some(total - 41), Some(total - 1));
    d.parts[0].start_lba = total - 38 - 2047;
    let s = sfdisk_script(&d, "vda", Some((total + 1) * 512)).unwrap();
    assert_eq!(last_lba(&s), Some(total - 38), "{s}");
    // A backup header short of the disk's end (grown without moving the
    // table): the tail to it, 33, so sfdisk's default, as before.
    let s = sfdisk_script(&disk(Some(total / 2 - 34), Some(total / 2 - 1)), "vda", Some(big))
        .unwrap();
    assert_eq!(last_lba(&s), None, "{s}");
}

/// OG4 H-1 (debian13-hostile): sfdisk's script parser has no escapes, so a
/// GPT name with a double quote broke the partition stage ("unsupported
/// command") and one with a backslash came back with it doubled.  Such a
/// name is left out of the script and set after it with
/// `sfdisk --part-label -- DEV N NAME` (argv, the name's bytes as they are),
/// in partition order; every other name, single quotes, commas and tabs
/// included, is still the script's.
#[test]
fn sfdisk_names_set_from_argv() {
    const G: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    let names: [Option<&str>; 7] = [
        Some("plain"),
        Some("data, \"x\""),
        Some("C:\\x41\\"),
        Some("-rf \"z"),
        Some("it's, a\tb; c"),
        None,
        Some("\""),
    ];
    let parts = names
        .iter()
        .enumerate()
        .rev()
        .map(|(i, l)| Part {
            number: u32::try_from(i).unwrap() + 1,
            name: format!("vdb{}", i + 1),
            start_lba: 2048 * (i as u64 + 1),
            sectors: 2048,
            ptype: G.into(),
            uuid: None,
            label: l.map(str::to_string),
            attributes: 0,
            bootable: false,
            extended: false,
            logical: false,
            content: Value::Null,
        })
        .collect();
    let disk = |kind: TableKind, parts: Vec<Part>| Disk {
        name: "vdb".into(),
        size_bytes: 1 << 30,
        sector_size: 512,
        model: None,
        serial: None,
        wwid: None,
        table: Some(super::super::layout::Table {
            kind,
            id: None,
            first_usable_lba: None,
            last_usable_lba: None,
            backup_lba: None,
            entry_count: None,
        }),
        parts,
        content: Value::Null,
        used: true,
    };
    let d = disk(TableKind::Gpt, parts);
    let script = sfdisk_script(&d, "vda", None).unwrap();
    let names_in: Vec<&str> = script
        .lines()
        .filter(|l| l.starts_with("/dev/"))
        .map(|l| l.split_once(", name=").map_or("", |(_, n)| n))
        .collect();
    assert_eq!(
        names_in,
        ["\"plain\"", "", "", "", "\"it's, a\tb; c\"", "", ""],
        "{script}"
    );
    let late: Vec<Vec<String>> = sfdisk_late_names(&d, "vda")
        .into_iter()
        .map(|c| c.argv)
        .collect();
    let want: Vec<Vec<String>> = [
        (2, "data, \"x\""),
        (3, "C:\\x41\\"),
        (4, "-rf \"z"),
        (7, "\""),
    ]
    .iter()
    .map(|(n, l)| {
        [
            "sfdisk",
            "--part-label",
            "--",
            "/dev/vda",
            &n.to_string(),
            l,
        ]
        .iter()
        .map(ToString::to_string)
        .collect()
    })
    .collect();
    assert_eq!(late, want);
    // MBR has no names; a table-less disk no commands.
    let mut mbr = disk(TableKind::Mbr, Vec::new());
    assert!(sfdisk_late_names(&mbr, "vda").is_empty());
    mbr.table = None;
    assert!(sfdisk_late_names(&mbr, "vda").is_empty());
}

/// debian13-4kn's corpus dump with REPL applied, each of whose patterns
/// must be in it.
fn debian13_4kn_with(repl: &[(&str, &str)]) -> String {
    let mut j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-4kn/src.json"
    ))
    .unwrap();
    for (from, to) in repl {
        assert!(j.contains(from), "{from}");
        j = j.replacen(from, to, 1);
    }
    j
}

/// OG4 H-1 in the partition stage: GPT names with a double quote or a
/// backslash are set by `sfdisk --part-label` right after the script that
/// leaves them out, before anything else writes the disk.
#[test]
fn partition_stage_sets_hostile_gpt_names_from_argv() {
    let j = debian13_4kn_with(&[
        (r#""partlabel": "swap""#, r#""partlabel": "sw\\ap""#),
        (r#""partlabel": "root""#, r#""partlabel": "data, \"x\"""#),
    ]);
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let cmds = b.stage(Stage::Partition);
    let script = cmds
        .iter()
        .position(|c| c.argv.first().is_some_and(|a| a == "sfdisk") && c.stdin.is_some())
        .unwrap();
    let s = cmds[script].stdin.as_deref().unwrap();
    assert!(s.contains(", name=\"EFI system partition\""), "{s}");
    assert!(!s.contains("sw\\ap") && !s.contains("data, "), "{s}");
    let late: Vec<Vec<&str>> = cmds[script + 1..script + 3]
        .iter()
        .map(|c| c.argv.iter().map(String::as_str).collect())
        .collect();
    assert_eq!(
        late,
        [
            ["sfdisk", "--part-label", "--", "/dev/vdb", "2", "sw\\ap"],
            [
                "sfdisk",
                "--part-label",
                "--",
                "/dev/vdb",
                "3",
                "data, \"x\""
            ]
        ]
    );
    let t = text(cmds);
    assert!(
        t.contains("sfdisk --part-label -- /dev/vdb 3 'data, \"x\"'\n"),
        "{t}"
    );
}

/// OG4 H-2's load side: an fstab entry whose spec the dump couldn't
/// resolve (a dump before the fix took PARTLABEL=data,\040"x" for
/// `data, "x`), at a mount point the source had a device mounted on, is
/// mounted from that device, with a Note: its files go back on it, not
/// into the file system below, where the restored system's own mount
/// would hide them.  Without such a mount (or one of another type, or a
/// bind of a directory) it isn't mounted, as before.
#[test]
fn unresolved_fstab_entry_mounts_the_device_the_source_had_there() {
    let spec = r#""spec": "UUID=BC00-0001","#;
    let resolved = r#""passno": 1,
        "resolves_to": "vda1""#;
    let unresolved = r#""passno": 1,
        "resolves_to": null"#;
    let hostile = r#""spec": "PARTLABEL=EFI \"x","#;
    let mount_of = |b: &Built| text(b.stage(Stage::Mount));
    let want = mount_of(&built_from(&debian13_4kn_with(&[]), &[]));
    assert!(
        want.contains(" /dev/vdb1 /mnt/bko-target/boot/efi\n"),
        "{want}"
    );
    let b = built_from(
        &debian13_4kn_with(&[(spec, hostile), (resolved, unresolved)]),
        &[],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(mount_of(&b), want);
    assert!(
        b.notes.iter().any(|n| n
            == "fstab's /boot/efi (PARTLABEL=EFI \"x, vfat) names no device the dump could resolve; mounted from vda1, which the source had mounted there when it was dumped, so that the backup's files under /boot/efi go back on it"),
        "{:?}",
        b.notes
    );
    // Nothing mounted there, another type, a bind: not mounted, as before.
    for mount in [
        (r#""target": "/boot/efi","#, r#""target": "/boot/efi2","#),
        (r#""fstype": "vfat","#, r#""fstype": "ext4","#),
        (
            r#""root": "/",
        "options": "rw,relatime",
        "super_options": "rw,fmask"#,
            r#""root": "/sub",
        "options": "rw,relatime",
        "super_options": "rw,fmask"#,
        ),
    ] {
        let b = built_from(
            &debian13_4kn_with(&[(spec, hostile), (resolved, unresolved), mount]),
            &[],
        );
        let t = mount_of(&b);
        assert!(!t.contains("/boot/efi\n"), "{mount:?}: {t}");
        assert!(
            b.notes
                .iter()
                .any(|n| n == "fstab's /boot/efi (vfat) isn't on the layout's disks; not mounted"),
            "{mount:?}: {:?}",
            b.notes
        );
    }
}

/// The fallback of `unresolved_fstab_entry_mounts_the_device_the_source_had_there`
/// (OG4 H-2) stays out of the way: beside a line at the same mount point
/// that resolves (a stale or alternate line), for a second unresolved line
/// there, for a btrfs subvolume other than the one the line names (or one
/// named by id only), and its Note only when the mount is planned.
#[test]
fn unresolved_fstab_fallback_only_where_it_is_the_mount() {
    let efi_entry = r#""resolves_to": "vda1"
      },"#;
    let line = |spec: &str, ty: &str, opts: &str| {
        format!(
            r#""resolves_to": "vda1"
      }},
      {{
        "spec": "{spec}",
        "file": "/boot/efi",
        "type": "{ty}",
        "options": "{opts}",
        "freq": 0,
        "passno": 0,
        "resolves_to": null
      }},"#
        )
    };
    let mount_of = |b: &Built| text(b.stage(Stage::Mount));
    let fell_back = |b: &Built| {
        b.notes
            .iter()
            .filter(|n| n.contains("names no device the dump could resolve"))
            .count()
    };
    let want = mount_of(&built_from(&debian13_4kn_with(&[]), &[]));
    let n_efi = |t: &str| {
        t.lines()
            .filter(|l| l.starts_with("mount ") && l.ends_with(" /mnt/bko-target/boot/efi"))
            .count()
    };
    assert_eq!(n_efi(&want), 1, "{want}");

    // A stale noauto line beside the one that resolves: one mount, as before.
    let stale = line("PARTLABEL=gone", "vfat", "noauto");
    let b = built_from(&debian13_4kn_with(&[(efi_entry, &stale)]), &[]);
    assert_eq!(mount_of(&b), want);
    assert_eq!(fell_back(&b), 0, "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n == "fstab's /boot/efi (vfat) isn't on the layout's disks; not mounted"),
        "{:?}",
        b.notes
    );

    // Two lines that don't resolve: the first falls back, the second doesn't.
    let unresolved = (
        r#""passno": 1,
        "resolves_to": "vda1""#,
        r#""passno": 1,
        "resolves_to": null"#,
    );
    let b = built_from(
        &debian13_4kn_with(&[
            (efi_entry, &line("PARTLABEL=gone", "vfat", "noauto")),
            unresolved,
        ]),
        &[],
    );
    assert_eq!(mount_of(&b), want);
    assert_eq!(fell_back(&b), 1, "{:?}", b.notes);

    // The device the source had there isn't restored: no Note that says
    // it's mounted from it.
    let b = built_from(
        &debian13_4kn_with(&[
            unresolved,
            (
                r#""devno": "254:1",
        "device": "vda1","#,
                r#""devno": "8:1",
        "device": "sdz1","#,
            ),
        ]),
        &[],
    );
    assert_eq!(n_efi(&mount_of(&b)), 0, "{}", mount_of(&b));
    assert_eq!(fell_back(&b), 0, "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n == "fstab's /boot/efi is on sdz1, which isn't restored"),
        "{:?}",
        b.notes
    );

    // btrfs: the mount's root must be the subvolume the line names.
    let btrfs = |opts: &str, root: &str| {
        built_from(
            &debian13_4kn_with(&[
                (
                    r#""type": "vfat",
        "options": "umask=0077",
        "freq": 0,
        "passno": 1,
        "resolves_to": "vda1""#,
                    &format!(
                        r#""type": "btrfs",
        "options": "{opts}",
        "freq": 0,
        "passno": 1,
        "resolves_to": null"#
                    ),
                ),
                (
                    r#""fstype": "vfat",
        "devno": "254:1",
        "device": "vda1",
        "root": "/","#,
                    &format!(
                        r#""fstype": "btrfs",
        "devno": "254:1",
        "device": "vda1",
        "root": "{root}","#
                    ),
                ),
            ]),
            &[],
        )
    };
    for (opts, root, mounted) in [
        ("subvol=@home", "/@home", true),
        ("subvol=/@home", "/@home", true),
        ("noatime,subvol=@home", "/@old", false),
        ("subvol=@home", "/", false),
        ("subvolid=257", "/@home", false),
        ("defaults", "/", true),
        ("defaults", "/@home", false),
    ] {
        let b = btrfs(opts, root);
        assert_eq!(
            n_efi(&mount_of(&b)),
            usize::from(mounted),
            "{opts} {root}: {}",
            mount_of(&b)
        );
        assert_eq!(
            fell_back(&b),
            usize::from(mounted),
            "{opts} {root}: {:?}",
            b.notes
        );
    }
}

#[test]
fn helpers() {
    assert_eq!(part_path("vda", 3), "/dev/vda3");
    assert_eq!(part_path("nvme0n1", 2), "/dev/nvme0n1p2");
    assert_eq!(gpt_attrs(0), Ok(String::new()));
    assert_eq!(
        gpt_attrs(1 | 4 | (1 << 60)),
        Ok("RequiredPartition LegacyBIOSBootable GUID:60".into())
    );
    assert_eq!(gpt_attrs(1 << 10), Err(10));
    assert_eq!(
        md_layout_name("raid5", 2).as_deref(),
        Some("left-symmetric")
    );
    assert_eq!(md_layout_name("raid10", 0x102).as_deref(), Some("n2"));
    assert_eq!(md_layout_name("raid10", 0x201).as_deref(), Some("f2"));
    assert_eq!(md_layout_name("raid1", 0), None);
    assert_eq!(
        mount_options("defaults,noatime,x-systemd.device-timeout=5,nofail"),
        "noatime"
    );
    assert_eq!(mount_options("defaults"), "defaults");
    // The stage writes into every mount, ostree's ro `/` too.
    assert_eq!(
        mount_options("subvol=root,compress=zstd:1,ro"),
        "subvol=root,compress=zstd:1"
    );
    assert_eq!(mount_options("ro,noatime"), "noatime");
    assert_eq!(mount_options("ro"), "defaults");
    assert_eq!(mount_options("errors=remount-ro"), "errors=remount-ro");
    // libmount's X-* are userspace-only too (Nobara's btrfs lines).
    assert_eq!(
        mount_options(
            "subvol=/@,defaults,relatime,compress=zstd:1,discard=async,X-fstrim.notrim,x-systemd.device-timeout=0"
        ),
        "subvol=/@,relatime,compress=zstd:1,discard=async"
    );
    assert_eq!(mount_options("X-mount.mkdir"), "defaults");
    // Those that change what the mount shows: dropped too, but told
    // apart (a problem, `fstab_view_options_are_a_problem`).
    assert_eq!(
        mount_options("defaults,X-mount.subdir=data,x-mount.idmap=b:0:1000:1"),
        "defaults"
    );
    assert_eq!(
        view_options("defaults,X-mount.subdir=data,X-mount.mkdir,x-mount.idmap=b:0:1000:1,X-mount.idmap=u:0:1:1,X-fstrim.notrim"),
        vec!["X-mount.subdir=data", "x-mount.idmap=b:0:1000:1", "X-mount.idmap=u:0:1:1"]
    );
    assert!(view_options("subvol=/@,X-fstrim.notrim,x-systemd.automount,X-mount.subdirx=1").is_empty());
    let c = Cmd::write_file("/run/x", "a\n".into());
    assert_eq!(c.shell(), "cat > /run/x <<'EOF'\na\nEOF\n");
}

/// Assemble's steps for volume group VG on a BIOS sample's plan: close's
/// steps (argv joined) and assemble's own.
fn vg_plan(vg: &Value) -> (Vec<String>, Vec<Cmd>) {
    vg_plan_fitted(vg, &[])
}

/// `vg_plan` where the fit changed the groups FITTED.
fn vg_plan_fitted(vg: &Value, fitted: &[&str]) -> (Vec<String>, Vec<Cmd>) {
    let j = sample::bios_mbr();
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        fitted_vgs: fitted.iter().map(ToString::to_string).collect(),
        ..Mapping::default()
    };
    let mut b = Builder {
        layout: &l,
        dumped: &l,
        opts: &o,
        names: Names {
            layout: &l,
            mapping: &m,
            made: BTreeMap::new(),
            nowhere: RefCell::default(),
        },
        problems: vec![],
        notes: vec![],
        codes: vec![],
        note_codes: vec![],
        closers: vec![],
        openers: vec![],
        kept: vec![],
        pools: vec![],
        filesystems: vec![],
        datasets: vec![],
        mount_points: vec![],
        fam: None,
        btrfs: BTreeMap::new(),
        not_made: BTreeMap::new(),
        readonly_later: vec![],
        be_mounts: vec![],
        be_restored: vec![],
        key_asks: vec![],
        under: BTreeMap::new(),
        accepted: BTreeSet::new(),
        luks_unread: Vec::new(),
        unmade: BTreeSet::new(),
        lost_said: BTreeSet::new(),
        own_first: None,
        unlisted_btrfs_ways: vec![],
        unlisted_globs: vec![],
        grub_efi_written: None,
        zfs_set_aside: vec![],
        zfs_stale: vec![],
        md_left_out: vec![],
        unbacked: vec![],
        closed: vec![],
        unmounted: vec![],
        bare_disks: vec![],
        left_empty_paths: vec![],
        hidden: crate::covered::Hidden::default(),
        moved: vec![],
        moved_globs: vec![],
        moved_dirs: vec![],
        last: crate::load::landing::Last::default(),
    };
    let mut out = vec![];
    b.vg(vg, &mut out);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    (
        b.closers
            .iter()
            .map(|c| c.argv.join(" "))
            .collect::<Vec<_>>(),
        out,
    )
}

#[test]
fn vg_text() {
    let vg = crate::json::parse(
        r#"{"name": "vg0", "id": "AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA", "seqno": 3, "format": "lvm2", "status": ["READ", "WRITE"], "flags": [], "extent_size_bytes": 4194304,
                "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
                "physical_volumes": [{"name": "pv0", "id": "PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP", "device_hint": "/dev/md0", "dev_size_bytes": 1073741824, "pe_start_bytes": 1048576, "pe_count": 255, "status": ["ALLOCATABLE"]}],
                "logical_volumes": [{"name": "root", "id": "LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "creation_host": "h", "creation_time": 1700000000,
                  "segments": [{"start_extent": 0, "extent_count": 100, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]}]}]}"#,
    )
    .unwrap();
    let t = vg_metadata(&vg).unwrap();
    assert!(
        t.starts_with("vg0 {\n\tid = \"AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA\"\n\tseqno = 3\n"),
        "{t}"
    );
    assert!(t.contains("\textent_size = 8192\n"), "{t}");
    assert!(
        t.contains("\t\tpv0 {\n\t\t\tid = \"PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP\"\n\t\t\tdevice = \"/dev/md0\"\n"),
        "{t}"
    );
    assert!(
        t.contains("\t\t\tsegment_count = 1\n\t\t\tsegment1 {\n\t\t\t\tstart_extent = 0\n"),
        "{t}"
    );
    assert!(t.contains("stripes = [\"pv0\", 0]"), "{t}");
    assert!(
        t.contains("contents = \"Text Format Volume Group\"\nversion = 1\n"),
        "{t}"
    );
    // A read-only LV with ACTIVATION_SKIP (the LV's own status and
    // flags only, not the group's "flags": []): vgcfgrestore makes it
    // writable and active, for format and restore ...
    let c = vg.compact();
    let lv_from = "\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"],\"flags\":[]";
    let changed = c.replacen(
        lv_from,
        "\"status\":[\"READ\",\"VISIBLE\"],\"flags\":[\"ACTIVATION_SKIP\"]",
        1,
    );
    assert_ne!(changed, c, "{lv_from}");
    let ro_skip = crate::json::parse(&changed).unwrap();
    assert_eq!(
        LvAttrs::of(
            &ro_skip
                .get("logical_volumes")
                .and_then(Value::as_array)
                .unwrap()[0]
        ),
        LvAttrs {
            tags: vec![],
            activation_skip: true,
            read_only: true
        }
    );
    let rt = vg_metadata(&ro_skip).unwrap();
    assert!(rt.contains("\t\troot {\n\t\t\tid = \"LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL\"\n\t\t\tstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\n\t\t\tflags = []\n"), "{rt}");
    assert!(!rt.contains("ACTIVATION_SKIP"), "{rt}");
    // ... and close sets both again, before the group's vgchange -an
    // (closers run last first).
    let closers = |vg: &Value| vg_plan(vg).0;
    let cl = closers(&ro_skip);
    let at = |w: &str| {
        cl.iter()
            .position(|c| c.contains(w))
            .unwrap_or_else(|| panic!("{w}: {cl:?}"))
    };
    let (an, skip, ro) = (
        at("vgchange --devicesfile"),
        at(" --setactivationskip y vg0/root"),
        at(" --permission r vg0/root"),
    );
    // Each only when lvs finds the LV (audit review I-2: close run again,
    // or after a stop before the LV was made).
    for c in [&cl[skip], &cl[ro]] {
        assert!(
            c.starts_with("sh -c lvs --devicesfile '' --devices '<>' vg0/root >/dev/null 2>&1 || { echo 'vg0/root: not found, no flag to set'; exit 0; }; lvchange --devicesfile '' --devices '<>' "),
            "{cl:?}"
        );
    }
    assert!(cl[an].contains(" --activate n vg0"), "{cl:?}");
    assert!(an < skip && an < ro, "{cl:?}");
    // The seqno's check, between them (`vg_restored_at_the_source_seqno`).
    let check = at("vg_seqno");
    assert!(an < check && check < skip && check < ro, "{cl:?}");
    assert_eq!(cl.len(), 4, "{cl:?}");
    // A writable LV without the flag: no lvchange.
    let cl = closers(&vg);
    assert!(!cl.iter().any(|c| c.contains("lvchange")), "{cl:?}");
    // Tags (Nobara's read-only nobara_reserve has one): the group's and
    // the LV's are in the metadata, vgcfgrestore's to put back, the
    // read-only LV's too; none where there are none, and close does what
    // it did without them.
    assert!(!t.contains("tags"), "{t}");
    let tagged = crate::json::parse(
        &ro_skip
            .compact()
            .replacen("\"flags\":[],", "\"flags\":[],\"tags\":[\"site.lab\"],", 1)
            .replacen(
                "\"flags\":[\"ACTIVATION_SKIP\"],",
                "\"flags\":[\"ACTIVATION_SKIP\"],\"tags\":[\"nobara.rollback.reserve\",\"b\"],",
                1,
            ),
    )
    .unwrap();
    let tt = vg_metadata(&tagged).unwrap();
    assert!(
        tt.contains("\tflags = []\n\ttags = [\"site.lab\"]\n\textent_size = 8192\n"),
        "{tt}"
    );
    assert!(tt.contains("\t\troot {\n\t\t\tid = \"LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL\"\n\t\t\tstatus = [\"READ\", \"WRITE\", \"VISIBLE\"]\n\t\t\tflags = []\n\t\t\ttags = [\"nobara.rollback.reserve\", \"b\"]\n"), "{tt}");
    assert_eq!(
        tt.replace("\ttags = [\"site.lab\"]\n", "")
            .replace("\t\t\ttags = [\"nobara.rollback.reserve\", \"b\"]\n", ""),
        rt
    );
    assert_eq!(closers(&tagged), closers(&ro_skip));
}

/// The metadata file vgcfgrestore reads is one commit short of the source's
/// seqno for each that follows it in the plan (vgcfgrestore's own, and
/// close's lvchanges), so the restored group comes out at the source's, as
/// the restored /etc/lvm/backup has it.  A group with thin pools keeps the
/// dump's: lvcreate's commits aren't one per command.
#[test]
fn vg_restored_at_the_source_seqno() {
    assert_eq!(restore_seqno(Some(2), 0), 1);
    assert_eq!(restore_seqno(Some(9), 2), 6);
    assert_eq!(restore_seqno(Some(1), 0), 0);
    assert_eq!(restore_seqno(Some(1), 3), 0);
    assert_eq!(restore_seqno(None, 0), 0);
    let written_fitted = |vg: &Value, fitted: &[&str]| {
        let (_, out) = vg_plan_fitted(vg, fitted);
        let w: Vec<&Cmd> = out
            .iter()
            .filter(|c| c.write.as_deref().is_some_and(|f| f.ends_with(".vg")))
            .collect();
        assert_eq!(w.len(), 1, "{out:?}");
        w[0].stdin.clone().unwrap()
    };
    let written = |vg: &Value| written_fitted(vg, &[]);
    let vg = crate::json::parse(
        r#"{"name": "vg0", "id": "AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA", "seqno": 3, "format": "lvm2", "status": ["READ", "WRITE"], "flags": [], "extent_size_bytes": 4194304,
                "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
                "physical_volumes": [{"name": "pv0", "id": "PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP", "device_hint": "/dev/md0", "dev_size_bytes": 1073741824, "pe_start_bytes": 1048576, "pe_count": 255, "status": ["ALLOCATABLE"]}],
                "logical_volumes": [{"name": "root", "id": "LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "creation_host": "h", "creation_time": 1700000000,
                  "segments": [{"start_extent": 0, "extent_count": 100, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]}]}]}"#,
    )
    .unwrap();
    // vgcfgrestore alone: 2 + 1.
    let t = written(&vg);
    assert!(
        t.starts_with("vg0 {\n\tid = \"AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA\"\n\tseqno = 2\n"),
        "{t}"
    );
    assert_eq!(t, vg_metadata_at(&vg, 2).unwrap());
    // The dump's own view is unchanged.
    assert!(vg_metadata(&vg).unwrap().contains("\tseqno = 3\n"));
    // A read-only LV with ACTIVATION_SKIP: close's two lvchanges, one
    // commit each (0 + 1 + 2), each where `lvs` finds the LV
    // (`lv_flag_closer`), as it does on a load that reaches close.
    let ro_skip = crate::json::parse(&vg.compact().replacen(
        "\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"],\"flags\":[]",
        "\"status\":[\"READ\",\"VISIBLE\"],\"flags\":[\"ACTIVATION_SKIP\"]",
        1,
    ))
    .unwrap();
    assert_eq!(
        vg_plan(&ro_skip)
            .0
            .iter()
            .filter(|c| c.starts_with("sh -c lvs ") && c.contains("; lvchange --devicesfile "))
            .count(),
        2
    );
    let t = written(&ro_skip);
    assert!(t.contains("\tseqno = 0\n"), "{t}");
    // Close checks the seqno, after the lvchanges (closers run last
    // first), before vgchange -an; a warning, never a failure.
    let (cl, _) = vg_plan(&ro_skip);
    let check = cl.iter().position(|c| c.contains("vg_seqno")).unwrap();
    assert!(
        cl[check].contains("[ \"$n\" = 3 ] || printf 'warning: "),
        "{cl:?}"
    );
    assert!(
        cl[check].contains(") || { echo 'warning: volume group vg0: vgs failed"),
        "{cl:?}"
    );
    assert!(cl[check].contains("exit 0; }"), "{cl:?}");
    assert!(cl[check].ends_with("; true"), "{cl:?}");
    assert!(
        cl[check].contains("$(vgs --devicesfile '' --devices "),
        "{cl:?}"
    );
    // (The lvchanges each behind `lvs` asking for the LV: `lv_flag_closer`.)
    assert!(
        cl[..check].iter().all(|c| !c.contains("lvchange")),
        "{cl:?}"
    );
    assert!(
        cl[check + 1..]
            .iter()
            .all(|c| c.starts_with("sh -c lvs ") && c.contains("; lvchange --devicesfile ")),
        "{cl:?}"
    );
    let sh = &vg_plan(&vg).0;
    assert!(sh.iter().any(|c| c.contains("[ \"$n\" = 3 ]")), "{sh:?}");
    // A group the fit changed: the dump's seqno, so LVM writes the
    // restored backup (the source's, before the fit) anew; no check.
    let (cl, out) = vg_plan_fitted(&ro_skip, &["vg0"]);
    let w = out.iter().find(|c| c.write.is_some()).unwrap();
    assert_eq!(
        w.stdin.as_deref(),
        Some(vg_metadata(&ro_skip).unwrap().as_str())
    );
    assert!(!cl.iter().any(|c| c.contains("vg_seqno")), "{cl:?}");
    // Another group's fit changes nothing here.
    assert!(written_fitted(&vg, &["vg1"]).contains("\tseqno = 2\n"));
    // Thin pools: the dump's seqno, as before, and no check.
    let thin = crate::probe::lvm::sample::thin_vg();
    let want = num(&thin, "seqno").unwrap();
    let t = written(&thin);
    assert!(t.contains(&format!("\tseqno = {want}\n")), "{t}");
    assert_eq!(t, vg_metadata(&thin).unwrap());
    assert!(!vg_plan(&thin).0.iter().any(|c| c.contains("vg_seqno")));
}

/// Close's seqno check, run by sh with a fake vgs: silent at the source's
/// seqno, a warning (for the terminal: `warns`) at another one or where
/// vgs fails, and exit 0 each time.
#[test]
fn seqno_check_warns_never_fails() {
    let t = crate::testutil::TempDir::new("seqno-check");
    let c = seqno_check("vg0", "/dev/vdb3", 3);
    assert!(c.warns);
    let script = &c.argv[2];
    for (vgs, warn) in [
        ("echo '    3'", None),
        (
            "echo '    4'",
            Some(
                "warning: volume group vg0 is at seqno 4, not the source's 3 (a resumed load's open and close add to it, or this LVM commits otherwise than bko-holt counts): the restored /etc/lvm/backup/vg0 is at 3, so the restored system's first LVM command writes that file anew and archives it in /etc/lvm/archive\n",
            ),
        ),
        (
            "echo '  Volume group \"vg0\" not found' >&2; exit 5",
            Some(
                "warning: volume group vg0: vgs failed, so its seqno isn't checked against the source's 3\n",
            ),
        ),
    ] {
        let bin = fakes(
            t.path(),
            &[(
                "vgs",
                format!(
                    "[ \"$*\" = \"--devicesfile  --devices /dev/vdb3 --noheadings -o vg_seqno vg0\" ] || exit 9\n{vgs}"
                ),
            )],
        );
        for sh in shells() {
            let o = run_script_in(&sh, script, &bin, t.path(), &t.path().join("tmp"), None);
            assert_eq!(o.status.code(), Some(0), "{sh:?} {vgs}: {o:?}");
            let err = String::from_utf8_lossy(&o.stderr);
            let err = err
                .lines()
                .filter(|l| l.contains("warning:"))
                .map(|l| format!("{l}\n"))
                .collect::<String>();
            assert_eq!(err, warn.unwrap_or(""), "{sh:?} {vgs}");
            assert!(o.stdout.is_empty(), "{sh:?} {vgs}: {o:?}");
        }
    }
}

/// A volume group name LVM wouldn't make (a `..` in it would put its
/// metadata file outside `RUN_DIR/lvm`), or such a PV or LV name, is a
/// plan problem, and the group gets no step: no metadata written, no
/// vgcfgrestore (ext-audit 001).
#[test]
fn names_lvm_wouldnt_make_are_problems() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/rocky10-lvm/src.json"
    ))
    .unwrap();
    let good = built_from(&j, &[]);
    let t = text(good.stage(Stage::Assemble));
    assert!(
        t.contains(&format!("cat > {RUN_DIR}/lvm/rl_host-1.vg <<")) && t.contains("vgcfgrestore"),
        "{t}"
    );
    assert!(
        !good.problems.iter().any(|p| p.starts_with("volume group ")),
        "{:?}",
        good.problems
    );
    for (from, to, what) in [
        (
            "\"name\": \"rl_host-1\"",
            "\"name\": \"../../../etc/bko\"",
            "the name \"../../../etc/bko\"",
        ),
        (
            "\"name\": \"rl_host-1\"",
            "\"name\": \"-vg\"",
            "the name \"-vg\"",
        ),
        ("\"name\": \"pv0\"", "\"name\": \"a/b\"", "PV \"a/b\""),
        (
            "\"name\": \"root\"",
            "\"name\": \"[root]\"",
            "LV \"[root]\"",
        ),
    ] {
        let changed = j.replacen(from, to, 1);
        assert_ne!(changed, j, "{from}");
        let b = built_from(&changed, &[]);
        assert!(
            b.problems.iter().any(|p| p.starts_with("volume group ")
                && p.contains(&format!("{what} isn't a name LVM makes"))),
            "{to}: {:?}",
            b.problems
        );
        let t = text(b.stage(Stage::Assemble));
        assert!(
            !t.contains(".vg <<") && !t.contains("vgcfgrestore") && !t.contains("/etc/bko"),
            "{to}: {t}"
        );
    }
}

/// boot.lilo.conf must be /etc/lilo.conf, the dump's: the copy lilo
/// runs on is written, and removed, at `{t}{conf}.bko-holt` from
/// outside the chroot, while the host's /run and /dev are bound in.
/// Any other (relative, with a `..`, or in /run) is a plan problem, and
/// no LILO step is built (ext-audit 001).
#[test]
fn a_lilo_conf_outside_the_target_is_a_problem() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/slackware15/src.json"
    ))
    .unwrap();
    let from = "\"conf\": \"/etc/lilo.conf\"";
    let good = built_from(&j, &[]);
    let t = text(good.stage(Stage::Boot));
    assert!(t.contains(" lilo "), "{t}");
    assert!(
        !good.problems.iter().any(|p| p.contains("boot.lilo.conf")),
        "{:?}",
        good.problems
    );
    for conf in [
        "/etc/../../../root/x",
        "etc/lilo.conf",
        "../x",
        "/run/a/b",
        "/dev/lilo-x",
        "/etc/lilo.conf/",
    ] {
        let changed = j.replacen(from, &format!("\"conf\": \"{conf}\""), 1);
        assert_ne!(changed, j, "{from}");
        let b = built_from(&changed, &[]);
        let want = format!(
            "LILO: the dump's boot.lilo.conf {conf:?} isn't /etc/lilo.conf, the only one bko-holt dump keeps, so bko-holt won't write a copy of it in the restored system"
        );
        assert!(b.problems.contains(&want), "{conf}: {:?}", b.problems);
        let t = text(b.stage(Stage::Boot));
        assert!(!t.contains(" lilo ") && !t.contains(conf), "{conf}: {t}");
    }
}

/// Vanilla OS's vos-root: vgcfgrestore's file has the PV, the group and
/// `init` only; `thin_of` has the pool at the dump's sizes, its thin LVs
/// in `device_id` order, and the spare.
#[test]
fn thin_pool_left_to_lvcreate() {
    let vg = crate::probe::lvm::sample::thin_vg();
    let t = vg_metadata(&vg).unwrap();
    assert!(
        t.starts_with("vos-root {\n\tid = \"VoSr00-tAAA-BBBB-CCCC-DDDD-EEEE-FFFFFF\"\n"),
        "{t}"
    );
    assert!(
        t.contains("\t\tpv0 {\n\t\t\tid = \"Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\n"),
        "{t}"
    );
    assert!(
        t.contains("\t\tinit {\n\t\t\tid = \"1n1t00-aaaa-bbbb-cccc-dddd-eeee-ffffff\"\n"),
        "{t}"
    );
    for gone in [
        "\troot {",
        "root-a",
        "root-b",
        "pmspare",
        "root_tmeta",
        "root_tdata",
        "thin",
        "p00l00",
    ] {
        assert!(!t.contains(gone), "{gone}: {t}");
    }
    let th = thin_of(&vg).unwrap();
    assert!(th.spare);
    assert_eq!(
        th.dropped,
        vec![
            "root_tdata",
            "root_tmeta",
            "root",
            "root-a",
            "root-b",
            "lvol0_pmspare"
        ]
    );
    assert_eq!(
        th.pools,
        vec![ThinPool {
            name: "root".into(),
            data_bytes: 19 << 30,
            meta_bytes: 1 << 30,
            data_stripes: None,
            chunk_bytes: Some(64 << 10),
            discards: Some("passdown".into()),
            zero: true,
            error_when_full: false,
            attrs: LvAttrs::default(),
            thins: vec![
                ThinLv {
                    name: "root-a".into(),
                    bytes: 19 << 30,
                    device_id: 1,
                    attrs: LvAttrs::default(),
                    origin: None
                },
                ThinLv {
                    name: "root-b".into(),
                    bytes: 19 << 30,
                    device_id: 2,
                    attrs: LvAttrs::default(),
                    origin: None
                }
            ],
            data_used: None,
            meta_used: None,
        }]
    );
    assert_eq!(th.spare_note, None);
    let c = vg.compact();
    let with = |from: &str, to: &str| {
        let changed = c.replacen(from, to, 1);
        assert_ne!(changed, c, "{from}");
        thin_of(&crate::json::parse(&changed).unwrap()).unwrap()
    };
    // device_id order, not the metadata's.
    assert_eq!(
        with("\"device_id\":1", "\"device_id\":7").pools[0]
            .thins
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        vec!["root-b", "root-a"]
    );
    // lvm2 writes zero_new_blocks only when it is on.
    assert!(!with(",\"zero_new_blocks\":1", "").pools[0].zero);
    // ERROR_WHEN_FULL is the pool LV's flag; ACTIVATION_SKIP, tags and
    // read-only (no WRITE) a thin LV's.
    assert!(with("\"name\":\"root\",\"id\":\"p00l00-aaaa-bbbb-cccc-dddd-eeee-ffffff\",\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"]", "\"name\":\"root\",\"id\":\"p00l00-aaaa-bbbb-cccc-dddd-eeee-ffffff\",\"status\":[\"READ\",\"WRITE\",\"VISIBLE\",\"ERROR_WHEN_FULL\"]").pools[0].error_when_full);
    let b = with(
        "\"status\":[\"READ\",\"WRITE\",\"VISIBLE\"],\"flags\":[],\"size_bytes\":20401094656,\"creation_host\":\"vanilla\",\"creation_time\":1762300003",
        "\"status\":[\"READ\",\"VISIBLE\"],\"flags\":[\"ACTIVATION_SKIP\"],\"size_bytes\":20401094656,\"creation_host\":\"vanilla\",\"creation_time\":1762300003,\"tags\":[\"keep\"]",
    );
    assert_eq!(
        b.pools[0].thins[1].attrs,
        LvAttrs {
            tags: vec!["keep".into()],
            activation_skip: true,
            read_only: true
        }
    );
    assert_eq!(b.pools[0].thins[0].attrs, LvAttrs::default());
    // A data LV striped over two PVs keeps its stripes.
    let at = c.find("\"name\":\"root_tdata\"").unwrap();
    let striped = format!(
        "{}{}",
        &c[..at],
        c[at..].replacen(
            "\"stripe_count\":1",
            "\"stripe_count\":2,\"stripe_size\":128",
            1
        )
    );
    assert_eq!(
        thin_of(&crate::json::parse(&striped).unwrap())
            .unwrap()
            .pools[0]
            .data_stripes,
        Some((2, 64 << 10))
    );
    // A spare smaller than the metadata: made again where the free
    // extents cover the difference, else left out with a note.
    let at = c.find("\"name\":\"lvol0_pmspare\"").unwrap();
    let small = format!(
        "{}{}",
        &c[..at],
        c[at..].replacen("\"extent_count\":256", "\"extent_count\":128", 1)
    );
    let roomy = thin_of(&crate::json::parse(&small).unwrap()).unwrap();
    assert!(roomy.spare && roomy.spare_note.is_none(), "{roomy:?}");
    let full = thin_of(
        &crate::json::parse(&small.replacen("\"pe_count\":5657", "\"pe_count\":5600", 1)).unwrap(),
    )
    .unwrap();
    assert!(!full.spare);
    assert_eq!(
        full.spare_note.as_deref(),
        Some(
            "volume group vos-root: its pool metadata spare (512 MiB) is smaller than the largest pool's metadata (1 GiB), and the group's 384 MiB free can't make up the 512 MiB a new one takes: the pools are made without a spare (--poolmetadataspare n); `lvconvert --repair` needs one, which `lvconvert --poolmetadataspare y` makes once there is room"
        )
    );
    // No thin pool: nothing dropped, the spare (a cache pool's) stays.
    let plain = crate::json::parse(
        &vg.compact()
            .replace("\"thin-pool\"", "\"striped\"")
            .replace("\"thin\"", "\"striped\""),
    )
    .unwrap();
    assert_eq!(thin_of(&plain).unwrap(), Thin::default());
    assert_eq!(lvm_size(19 << 30), "19456m");
    assert_eq!(lvm_size(64 << 10), "64k");
    assert_eq!(lvm_size(1536), "3s");
}

/// An ID LVM wouldn't read back is refused at plan time, by what it is of
/// (pvcreate and vgcfgrestore run after the wipe): the group's, a PV's, an
/// LV's.  LVM's own `!` and `#` pass.
#[test]
fn an_id_lvm_refuses_is_refused_at_plan_time() {
    let vg = crate::json::parse(
        r#"{"name": "vg0", "id": "AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA", "seqno": 3, "format": "lvm2", "status": ["READ", "WRITE"], "flags": [], "extent_size_bytes": 4194304,
                "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
                "physical_volumes": [{"name": "pv0", "id": "PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP", "device": "vda2", "dev_size_bytes": 1073741824, "pe_start_bytes": 1048576, "pe_count": 255, "status": ["ALLOCATABLE"]}],
                "logical_volumes": [{"name": "root", "id": "LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL", "status": ["READ", "WRITE", "VISIBLE"], "flags": [],
                  "segments": [{"start_extent": 0, "extent_count": 100, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]}]}]}"#,
    )
    .unwrap()
    .compact();
    let with = |id: &str, to: &str| {
        let changed = vg.replacen(id, to, 1);
        assert_ne!(changed, vg, "{id}");
        vg_metadata(&crate::json::parse(&changed).unwrap())
    };
    for (id, what) in [
        ("AAAAAA-AAAA-AAAA-AAAA-AAAA-AAAA-AAAAAA", "its"),
        ("PPPPPP-PPPP-PPPP-PPPP-PPPP-PPPP-PPPPPP", "PV pv0's"),
        ("LLLLLL-LLLL-LLLL-LLLL-LLLL-LLLL-LLLLLL", "LV root's"),
    ] {
        assert!(with(id, "Ab0!9z-####-0000-0000-0000-0000-000000").is_ok(), "{what}");
        for bad in ["", "not-an-id"] {
            let e = with(id, bad).unwrap_err();
            assert!(e.starts_with(&format!("{what} ID {bad:?} isn't one LVM takes")), "{e}");
        }
    }
}

/// Refused, each by name: external origins, a snapshot of an LV not
/// in the pool, a pool on RAID or cached, a thin LV of no pool.
#[test]
fn thin_refusals() {
    let vg = crate::probe::lvm::sample::thin_vg().compact();
    let err = |from: &str, to: &str| {
        let changed = vg.replacen(from, to, 1);
        assert_ne!(changed, vg, "{from}");
        vg_metadata(&crate::json::parse(&changed).unwrap()).unwrap_err()
    };
    // A thin snapshot is made (in the restore stage, load/rawvol.rs):
    // after its origin, whatever their device ids; one of an LV not
    // in the pool, or a loop, is refused.
    let snap = vg.replacen(
        "\"device_id\":1",
        "\"device_id\":1,\"origin\":\"root-b\"",
        1,
    );
    let th = thin_of(&crate::json::parse(&snap).unwrap()).unwrap();
    assert_eq!(
        th.pools[0]
            .thins
            .iter()
            .map(|l| (l.name.as_str(), l.origin.as_deref()))
            .collect::<Vec<_>>(),
        vec![("root-b", None), ("root-a", Some("root-b"))]
    );
    let gone = err("\"device_id\":2", "\"device_id\":2,\"origin\":\"root-x\"");
    assert_eq!(
        gone,
        "thin LV vos-root/root-b is a thin snapshot of root-x, which isn't a thin LV of pool root in the dump: bko-holt load can't make it without its origin"
    );
    let looped = vg
        .replacen(
            "\"device_id\":1",
            "\"device_id\":1,\"origin\":\"root-b\"",
            1,
        )
        .replacen(
            "\"device_id\":2",
            "\"device_id\":2,\"origin\":\"root-a\"",
            1,
        );
    assert!(
        vg_metadata(&crate::json::parse(&looped).unwrap())
            .unwrap_err()
            .contains("are snapshots of each other in a loop")
    );
    let ext = err(
        "\"device_id\":2",
        "\"device_id\":2,\"external_origin\":\"init\"",
    );
    assert_eq!(
        ext,
        "thin LV vos-root/root-b has the external origin init; version 1 doesn't make thin LVs with one"
    );
    // The pool's use, where the dump has it (crate::qubes::thin_usage).
    let used = vg.replacen(
        "\"zero_new_blocks\":1}]",
        "\"zero_new_blocks\":1}],\"data_used_bytes\":1048576,\"metadata_used_bytes\":4096",
        1,
    );
    let p = &thin_of(&crate::json::parse(&used).unwrap()).unwrap().pools[0];
    assert_eq!((p.data_used, p.meta_used), (Some(1 << 20), Some(4096)));
    // root_tdata as RAID1 (its one segment's type).
    let at = vg.find("\"name\":\"root_tdata\"").unwrap();
    let raid = format!(
        "{}{}",
        &vg[..at],
        vg[at..].replacen("\"type\":\"striped\"", "\"type\":\"raid1\"", 1)
    );
    let e = vg_metadata(&crate::json::parse(&raid).unwrap()).unwrap_err();
    assert_eq!(
        e,
        "thin pool vos-root/root's data LV root_tdata has a raid1 segment; version 1 makes thin pools on linear and striped LVs only (not RAID or cache)"
    );
    let at = vg.find("\"name\":\"root_tmeta\"").unwrap();
    let cached = format!(
        "{}{}",
        &vg[..at],
        vg[at..].replacen("\"type\":\"striped\"", "\"type\":\"cache\"", 1)
    );
    assert!(
        vg_metadata(&crate::json::parse(&cached).unwrap())
            .unwrap_err()
            .starts_with("thin pool vos-root/root's metadata LV root_tmeta has a cache segment")
    );
    let orphan = err("\"thin_pool\":\"root\"", "\"thin_pool\":\"other\"");
    assert_eq!(
        orphan,
        "thin LV vos-root/root-a's pool other isn't a thin pool in the group"
    );
    let meta_striped = format!(
        "{}{}",
        &vg[..at],
        vg[at..].replacen(
            "\"stripe_count\":1",
            "\"stripe_count\":2,\"stripe_size\":128",
            1
        )
    );
    assert_eq!(
        vg_metadata(&crate::json::parse(&meta_striped).unwrap()).unwrap_err(),
        "thin pool vos-root/root's metadata LV is striped across 2 PVs; version 1 makes a pool's metadata LV linear only"
    );
    let at = vg.find("\"name\":\"root_tdata\"").unwrap();
    let mixed = vg[at..].replacen("\"segments\":[{", "\"segments\":[{\"start_extent\":0,\"extent_count\":1,\"type\":\"striped\",\"stripe_count\":2,\"stripe_size\":128,\"stripes\":[\"pv0\",0,\"pv0\",1]},{", 1);
    let e =
        vg_metadata(&crate::json::parse(&format!("{}{mixed}", &vg[..at])).unwrap()).unwrap_err();
    assert_eq!(
        e,
        "thin pool vos-root/root's data LV root_tdata has segments of different stripes; version 1 makes a pool's data LV with one stripe count and size"
    );
    let e = err("\"status\":[\"ALLOCATABLE\"]", "\"status\":[]");
    assert_eq!(
        e,
        "thin pool vos-root/root's data LV root_tdata is on pv0, which isn't allocatable (pvchange -x n): lvcreate can't make it there again"
    );
}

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

/// boot.lilo as the dump keeps a lilo.conf's items (`lilo_conf_json`'s
/// options, and each section's kind, path and options).
fn lilo_dump(text: &str) -> Value {
    use crate::json::Obj;
    let c = crate::boot::LiloConf::parse(text);
    let list = |its: &[crate::boot::LiloItem]| -> Vec<String> {
        its.iter()
            .map(|(k, v)| v.as_ref().map_or_else(|| k.clone(), |v| format!("{k}={v}")))
            .collect()
    };
    let images: Vec<Value> = c
        .sections
        .iter()
        .map(|(k, p, its)| {
            Obj::new()
                .set("kind", k.as_str())
                .set("path", p.as_str())
                .set("options", list(its))
                .build()
        })
        .collect();
    Obj::new()
        .set("conf", "/etc/lilo.conf")
        .set("options", list(&c.global))
        .set("images", images)
        .build()
}

/// `lilo_root_copy` where the rescue names every device as the source did.
fn copy_of(lilo: &Value) -> Result<Option<LiloCopy>, String> {
    lilo_root_copy(lilo, &|_| None, &|_| None, None)
}

/// The copy's sections, parsed as the dump parses lilo.conf.
fn lilo_copy(text: &str) -> (String, crate::boot::LiloConf) {
    let copy = copy_of(&lilo_dump(text)).unwrap().expect(text).text;
    let c = crate::boot::LiloConf::parse(&copy);
    (copy, c)
}

/// `lilo_root_copy`: root=/dev/NAME by name at the end of the image's
/// effective append= (the global one it inherits made its own; its own;
/// a new one), nothing for root=UUID= or a root= already in append=,
/// /dev/md/N as the kernel's /dev/mdN, and every other item kept.
#[test]
fn lilo_root_copies() {
    use crate::boot::lilo_get;
    // The global append=, inherited: the image's own copy of it.  A
    // second image on another root keeps the global one unchanged.
    let conf = "append=\" vt.default_utf8=0\"\nboot = /dev/vda\nprompt\ntimeout = 50\nchange-rules\n  reset\nvga = normal\nimage = /boot/vmlinuz\n  root = /dev/vda2\n  label = Linux\n  read-only\nimage = /boot/vmlinuz-old\n  root = UUID=1234\n  label = Old\nother = /dev/vda3\n  label = Other\n";
    let (copy, c) = lilo_copy(conf);
    assert_eq!(
        lilo_get(&c.global, "append"),
        Some(" vt.default_utf8=0"),
        "{copy}"
    );
    assert_eq!(
        c.global,
        crate::boot::LiloConf::parse(conf).global,
        "{copy}"
    );
    assert_eq!(
        lilo_get(&c.sections[0].2, "append"),
        Some(" vt.default_utf8=0 root=/dev/vda2"),
        "{copy}"
    );
    assert_eq!(lilo_get(&c.sections[0].2, "root"), Some("/dev/vda2"));
    assert!(
        c.sections[0]
            .2
            .iter()
            .any(|(k, v)| k == "read-only" && v.is_none())
    );
    // root=UUID= goes through as text: left alone.
    assert_eq!(lilo_get(&c.sections[1].2, "append"), None, "{copy}");
    assert_eq!(
        (c.sections[2].0.as_str(), c.sections[2].1.as_str()),
        ("other", "/dev/vda3")
    );
    assert_eq!(c.sections.len(), 3);

    // The image's own append=: there.
    let (copy, c) = lilo_copy(
        "boot=/dev/vda\nappend=\"quiet\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  append=\"vga=normal ro\"\n",
    );
    assert_eq!(lilo_get(&c.global, "append"), Some("quiet"), "{copy}");
    assert_eq!(
        lilo_get(&c.sections[0].2, "append"),
        Some("vga=normal ro root=/dev/vda2"),
        "{copy}"
    );
    assert_eq!(
        c.sections[0]
            .2
            .iter()
            .filter(|(k, _)| k == "append")
            .count(),
        1
    );

    // No append= at all, the root= global: a new append= on the image.
    let (copy, c) =
        lilo_copy("boot=/dev/vda\nroot=/dev/vda2\nimage=/boot/vmlinuz\n  label=Linux\n");
    assert_eq!(
        lilo_get(&c.sections[0].2, "append"),
        Some("root=/dev/vda2"),
        "{copy}"
    );
    assert_eq!(lilo_get(&c.global, "append"), None);
    assert!(copy.starts_with("# bko-holt load: /etc/lilo.conf with root= by name added to append= (Linux: root=/dev/vda2)"), "{copy}");

    // A /dev/md/N root, by the kernel's name.
    let (copy, c) =
        lilo_copy("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/md/0\n  label=Linux\n");
    assert_eq!(
        lilo_get(&c.sections[0].2, "append"),
        Some("root=/dev/md0"),
        "{copy}"
    );

    // Nothing to add: root=UUID=, LABEL=, current, /dev/mapper/, no
    // root=, literal=, or a root= already in append= or addappend=.
    for conf in [
        "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=UUID=1234\n",
        "boot=/dev/vda\nroot=LABEL=root\nimage=/boot/vmlinuz\n",
        "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=current\n",
        "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/mapper/root\n",
        "boot=/dev/vda\nimage=/boot/vmlinuz\n",
        "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  literal=\"root=/dev/vda2 ro\"\n",
        "boot=/dev/vda\nappend=\"root=/dev/vda2 ro\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n",
        "boot=/dev/vda\nappend=\"ro\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  addappend=\"root=/dev/vda3\"\n",
    ] {
        assert_eq!(copy_of(&lilo_dump(conf)), Ok(None), "{conf}");
    }
}

/// `lilo_root_copy` refuses what lilo would refuse (a command line over
/// 511 characters) and what the copy couldn't say as lilo reads it.
#[test]
fn lilo_root_copy_refusals() {
    let long = "x".repeat(490);
    let e = copy_of(&lilo_dump(&format!("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\n  append=\"{long}\"\n"))).unwrap_err();
    assert!(e.starts_with("/etc/lilo.conf's image Linux would have a kernel command line of up to 522 characters with root=/dev/vda2 added to its append=, over lilo's 511"), "{e}");
    // Just under: ro (3) root=ffffffff (14) the append, less its space.
    let fits = "x".repeat(511 - 3 - 14 - " root=/dev/vda2".len());
    assert!(copy_of(&lilo_dump(&format!("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  read-only\n  append=\"{fits}\"\n"))).unwrap().is_some());
    let e = copy_of(&lilo_dump(
        "boot=/dev/vda\npassword=\"\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n",
    ))
    .unwrap_err();
    assert!(e.starts_with("/etc/lilo.conf has password=\"\""), "{e}");
    let e = copy_of(&lilo_dump(
        "boot=/dev/vda\nmessage=$HOME/m\nimage=/boot/vmlinuz\n  root=/dev/vda2\n",
    ))
    .unwrap_err();
    assert!(
        e.starts_with("/etc/lilo.conf's message=$HOME/m has a quote, backslash or $"),
        "{e}"
    );
    let e = copy_of(
        &crate::json::Obj::new()
            .set("conf", "/etc/lilo.conf")
            .build(),
    )
    .unwrap_err();
    assert!(
        e.starts_with("the dump's boot.lilo doesn't keep /etc/lilo.conf's items"),
        "{e}"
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

/// `lilo_root_copy` with the rescue naming the target otherwise: boot=
/// and disk= (global and a section's) and the root= of an image given
/// root= by name are the rescue's names; the root= by name stays the
/// source's.  A copy is made for the names alone, too.
#[test]
fn lilo_copy_renames_for_the_rescue() {
    use crate::boot::lilo_get;
    let rescue = |p: &str| p.strip_prefix("/dev/vda").map(|n| format!("/dev/vdb{n}"));
    let conf = "boot=/dev/vda\ndisk=/dev/vda\n  bios=0x80\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\n";
    let c = lilo_root_copy(&lilo_dump(conf), &rescue, &|_| None, None)
        .unwrap()
        .unwrap();
    let p = crate::boot::LiloConf::parse(&c.text);
    assert_eq!(lilo_get(&p.global, "boot"), Some("/dev/vdb"), "{}", c.text);
    assert_eq!(lilo_get(&p.global, "disk"), Some("/dev/vdb"), "{}", c.text);
    assert_eq!(
        lilo_get(&p.sections[0].2, "root"),
        Some("/dev/vdb2"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[0].2, "append"),
        Some("root=/dev/vda2"),
        "{}",
        c.text
    );
    assert_eq!(c.added, ["Linux: root=/dev/vda2"]);
    assert_eq!(
        c.renamed,
        [
            "Linux's root=/dev/vda2 as /dev/vdb2",
            "boot=/dev/vda as /dev/vdb",
            "disk=/dev/vda as /dev/vdb"
        ]
    );
    assert!(c.text.starts_with("# bko-holt load: /etc/lilo.conf with root= by name added to append= (Linux: root=/dev/vda2) and with the devices lilo opens named as the rescue names the target's (Linux's root=/dev/vda2 as /dev/vdb2, boot=/dev/vda as /dev/vdb, disk=/dev/vda as /dev/vdb);"), "{}", c.text);
    // root=UUID= needs no root= by name, but boot= is still the rescue's.
    let c = lilo_root_copy(
        &lilo_dump("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=\"UUID=1234\"\n  label=Linux\n"),
        &rescue,
        &|_| None,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(
        c.added.is_empty() && c.renamed == ["boot=/dev/vda as /dev/vdb"],
        "{c:?}"
    );
    assert_eq!(
        lilo_get(&crate::boot::LiloConf::parse(&c.text).sections[0].2, "root"),
        Some("UUID=1234")
    );
    // The refusals hold for a copy made for the names alone.
    let e = lilo_root_copy(
        &lilo_dump("boot=/dev/vda\nmessage=$HOME/m\nimage=/boot/vmlinuz\n  root=UUID=1234\n"),
        &rescue,
        &|_| None,
        None,
    )
    .unwrap_err();
    assert!(
        e.starts_with("/etc/lilo.conf's message=$HOME/m has a quote, backslash or $"),
        "{e}"
    );
    // The same names in the rescue: nothing to change.
    assert_eq!(
        lilo_root_copy(
            &lilo_dump("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=UUID=1234\n"),
            &|_| None,
            &|_| None,
            None
        ),
        Ok(None)
    );

    // Every device lilo opens: the root= of an image whose append= has
    // root= already, the global root= an image inherits, an other=
    // section's device and its table=, raid-extra-boot='s disks.
    let conf = "boot=/dev/vda\nroot=/dev/vda2\nraid-extra-boot=/dev/vda,/dev/sdc\nimage=/boot/vmlinuz\n  label=Linux\n  append=\"root=/dev/vda5 ro\"\n  root=/dev/vda5\nimage=/boot/vmlinuz-old\n  label=Old\n  addappend=\"root=/dev/vda2\"\nother=/dev/vda1\n  label=Windows\n  table=/dev/vda\n";
    let c = lilo_root_copy(&lilo_dump(conf), &rescue, &|_| None, None)
        .unwrap()
        .unwrap();
    assert!(c.added.is_empty(), "{c:?}");
    assert_eq!(
        c.renamed,
        [
            "Linux's root=/dev/vda5 as /dev/vdb5",
            "Windows's other=/dev/vda1 as /dev/vdb1",
            "Windows's table=/dev/vda as /dev/vdb",
            "boot=/dev/vda as /dev/vdb",
            "root=/dev/vda2 as /dev/vdb2",
            "raid-extra-boot=/dev/vda,/dev/sdc as /dev/vdb,/dev/sdc"
        ]
    );
    let p = crate::boot::LiloConf::parse(&c.text);
    assert_eq!(lilo_get(&p.global, "root"), Some("/dev/vdb2"), "{}", c.text);
    assert_eq!(
        lilo_get(&p.sections[0].2, "root"),
        Some("/dev/vdb5"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[0].2, "append"),
        Some("root=/dev/vda5 ro"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[1].2, "addappend"),
        Some("root=/dev/vda2"),
        "{}",
        c.text
    );
    assert_eq!(
        (p.sections[2].0.as_str(), p.sections[2].1.as_str()),
        ("other", "/dev/vdb1"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[2].2, "table"),
        Some("/dev/vdb"),
        "{}",
        c.text
    );
    // literal= with no root= in it: its kernel takes lilo's number for
    // root=, which a renamed root= would make the rescue's; refused.
    // With root= in it, the number doesn't matter: renamed.
    let lit = |l: &str| {
        lilo_dump(&format!(
            "boot=/dev/vda\nimage=/boot/vmlinuz\n  label=Linux\n  root=/dev/vda2\n  literal=\"{l}\"\n"
        ))
    };
    let e = lilo_root_copy(&lit("ro quiet"), &rescue, &|_| None, None).unwrap_err();
    assert!(e.starts_with("/etc/lilo.conf's image Linux has literal= with no root= in it, so its kernel finds / by the device number lilo writes for root=/dev/vda2"), "{e}");
    assert_eq!(copy_of(&lit("ro quiet")), Ok(None));
    let c = lilo_root_copy(&lit("root=/dev/vda2 ro"), &rescue, &|_| None, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        c.renamed,
        [
            "Linux's root=/dev/vda2 as /dev/vdb2",
            "boot=/dev/vda as /dev/vdb"
        ]
    );

    // With the source's number for a root= (lilo_root_number): root= is
    // that number, global or an image's, the root= by name in append=
    // still the source's name; boot= the rescue's.  A literal= image
    // then keeps the source's number, so it isn't refused.
    let number = |p: &str| (p == "/dev/vda2").then(|| "0xfe02".to_string());
    let conf = "boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\n";
    let c = lilo_root_copy(&lilo_dump(conf), &rescue, &number, None)
        .unwrap()
        .unwrap();
    let p = crate::boot::LiloConf::parse(&c.text);
    assert_eq!(
        lilo_get(&p.sections[0].2, "root"),
        Some("0xfe02"),
        "{}",
        c.text
    );
    assert_eq!(
        lilo_get(&p.sections[0].2, "append"),
        Some("root=/dev/vda2"),
        "{}",
        c.text
    );
    assert_eq!(
        (c.renamed.as_slice(), c.numbered.as_slice()),
        (
            &["boot=/dev/vda as /dev/vdb".to_string()][..],
            &["Linux's root=/dev/vda2 as 0xfe02".to_string()][..]
        )
    );
    assert!(c.text.contains(" and with root= as the device number the source's map has (Linux's root=/dev/vda2 as 0xfe02);"), "{}", c.text);
    let c = lilo_root_copy(&lilo_dump("boot=/dev/vda\nroot=/dev/vda2\nimage=/boot/vmlinuz\n  label=Linux\n  append=\"root=/dev/vda2\"\n"), &|_| None, &number, None).unwrap().unwrap();
    assert_eq!(
        lilo_get(&crate::boot::LiloConf::parse(&c.text).global, "root"),
        Some("0xfe02"),
        "{}",
        c.text
    );
    assert!(
        c.added.is_empty() && c.renamed.is_empty() && c.numbered == ["root=/dev/vda2 as 0xfe02"],
        "{c:?}"
    );
    let c = lilo_root_copy(&lit("ro quiet"), &rescue, &number, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        lilo_get(&crate::boot::LiloConf::parse(&c.text).sections[0].2, "root"),
        Some("0xfe02"),
        "{}",
        c.text
    );
    // Another device, with no number: renamed as before.
    let c = lilo_root_copy(
        &lilo_dump("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda5\n  label=Linux\n"),
        &rescue,
        &number,
        None,
    )
    .unwrap()
    .unwrap();
    assert!(
        c.numbered.is_empty()
            && c.renamed
                .contains(&"Linux's root=/dev/vda5 as /dev/vdb5".to_string()),
        "{c:?}"
    );
}

/// `lilo_root_copy` with STOCK, the image the source booted with lilo's
/// line from a stock lilo.conf (`lilo_stock_image`): no root= by name is
/// added to its append= when its root= has the source's number, so the
/// map gets the source's line; every other image, and STOCK with no
/// number, gets root= by name as before.
#[test]
fn lilo_root_copy_stock_image() {
    use crate::boot::lilo_get;
    let number = |p: &str| (p == "/dev/vda2").then(|| "0xfd02".to_string());
    let conf = "boot=/dev/vda\nappend=\" console=ttyS0\"\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  read-only\nimage=/boot/vmlinuz-old\n  root=/dev/vda2\n  label=Old\n  read-only\n";
    let lilo = lilo_dump(conf);
    let img = |n: &str| lilo.at(&["images", n]).unwrap();
    let c = lilo_root_copy(&lilo, &|_| None, &number, Some(img("0")))
        .unwrap()
        .unwrap();
    let p = crate::boot::LiloConf::parse(&c.text);
    // Linux: the source's number, and the global append= it inherits.
    assert_eq!(lilo_get(&p.sections[0].2, "root"), Some("0xfd02"), "{}", c.text);
    assert_eq!(lilo_get(&p.sections[0].2, "append"), None, "{}", c.text);
    assert_eq!(lilo_get(&p.global, "append"), Some(" console=ttyS0"), "{}", c.text);
    // Old, not the booted image: root= by name as before.
    assert_eq!(
        lilo_get(&p.sections[1].2, "append"),
        Some(" console=ttyS0 root=/dev/vda2"),
        "{}",
        c.text
    );
    assert_eq!(c.added, ["Old: root=/dev/vda2"]);
    assert_eq!(c.unnamed, ["Linux: root=/dev/vda2"]);
    assert_eq!(
        c.numbered,
        ["Linux's root=/dev/vda2 as 0xfd02", "Old's root=/dev/vda2 as 0xfd02"]
    );
    assert!(c.text.contains(" and with no root= by name added to append= where the source's command line has none (Linux: root=/dev/vda2);"), "{}", c.text);
    // With no number for its root=, lilo would write the rescue's: root=
    // by name, as before.
    let c = lilo_root_copy(&lilo, &|_| None, &|_| None, Some(img("0")))
        .unwrap()
        .unwrap();
    assert!(c.unnamed.is_empty() && c.added == ["Linux: root=/dev/vda2", "Old: root=/dev/vda2"], "{c:?}");
    // A root= already in its append=: nothing added, nothing to say.
    let lilo = lilo_dump("boot=/dev/vda\nimage=/boot/vmlinuz\n  root=/dev/vda2\n  label=Linux\n  append=\"root=/dev/vda2\"\n");
    let c = lilo_root_copy(&lilo, &|_| None, &number, lilo.at(&["images", "0"]))
        .unwrap()
        .unwrap();
    assert!(c.added.is_empty() && c.unnamed.is_empty() && c.numbered == ["Linux's root=/dev/vda2 as 0xfd02"], "{c:?}");
}

/// `lilo_hex_is`: lilo's root=HEX against the dump's major:minor, the
/// minor exactly, the major exactly or both dynamic (virtio_blk's 254
/// where Slackware's installer ran lilo, 253 under the huge kernel) when
/// no other device of the dump is HEX's own; never in major 259.
#[test]
fn lilo_hex_is_the_devices_number() {
    let none: &[(u64, u64)] = &[];
    for (h, d, want) in [
        ("fd02", (253, 2), true),
        ("fe02", (253, 2), true),
        ("FD02", (253, 2), true),
        ("802", (8, 2), true),
        ("fd12", (253, 18), true),
        ("11032c", (259, 300), false),
        ("10302", (259, 2), false),
        ("fd02", (259, 2), false),
        ("10302", (253, 2), false),
        ("fd02", (253, 3), false),
        ("fe01", (253, 2), false),
        ("fd02", (8, 2), false),
        ("802", (253, 2), false),
        ("fd12", (253, 2), false),
        ("/dev/vda2", (253, 2), false),
        ("", (253, 2), false),
    ] {
        assert_eq!(lilo_hex_is(h, d, none), want, "{h} {d:?}");
    }
    // The dump's devices: the root's own, and another's.
    let vda = [(253, 0), (253, 1), (253, 2)];
    assert!(lilo_hex_is("fd02", (253, 2), &vda));
    assert!(lilo_hex_is("fe02", (253, 2), &vda));
    // fe02 is a device of the dump too (another dynamic-major driver's):
    // it may be that one.
    assert!(!lilo_hex_is("fe02", (253, 2), &[(253, 2), (254, 0), (254, 2)]));
    assert!(lilo_hex_is("fd02", (253, 2), &[(253, 2), (254, 2)]));
}

#[test]
fn shell_heredoc_and_hostile_targets_are_quoted() {
    let mut c = Cmd::new(&["sfdisk", "/dev/vdb"]).input("label: gpt\nEOF\nEOF_1\n".into());
    c.env.push(("BAD;KEY".into(), "val".into()));
    let s = c.shell();
    assert!(
        s.starts_with("env 'BAD;KEY=val' sfdisk /dev/vdb <<'EOF_2'\n"),
        "{s}"
    );
    assert!(s.ends_with("\nEOF_2\n"), "{s}");
    assert!(
        std::process::Command::new("sh")
            .args(["-n", "-c", &s])
            .status()
            .unwrap()
            .success(),
        "{s}"
    );

    let hostile = "/mnt/new d'isk\"$HOME`id`\nz";
    let l = Layout::from_json(crate::json::parse(&sample::bios_mbr()).unwrap()).unwrap();
    let Ok(crate::load::Parsed::Run(o)) =
        crate::load::parse_args(&["l.json".into(), "--target".into(), hostile.into()])
    else {
        unreachable!()
    };
    let b = build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Default::default()
        },
    );
    for st in Stage::ALL {
        for cmd in b.stage(st).iter().filter(|c| {
            c.argv.len() > 2 && matches!(c.argv[0].as_str(), "sh" | "bash") && c.argv[1] == "-c"
        }) {
            let script = &cmd.argv[2];
            assert!(
                !script.contains(hostile),
                "{} unquoted: {script}",
                st.name()
            );
            assert!(
                std::process::Command::new(&cmd.argv[0])
                    .args(["-n", "-c", script])
                    .status()
                    .unwrap()
                    .success(),
                "{} syntax: {script}",
                st.name()
            );
        }
    }
    assert!(!safe_target_subpath("/../../etc"));
    assert!(!safe_target_subpath("relative/path"));
    assert!(safe_target_subpath("/boot/efi"));
}

/// `Cmd::script`'s values reach its text as "$1", "$2" and "$@" as they are,
/// run from its argv and from the line the plan shows.
#[test]
fn a_fixed_script_reads_its_values_as_arguments() {
    let c = Cmd::script("printf '%s|' \"$2\" \"$@\"", &[ODD, "", "-n", "a\\nb\nc"]);
    assert_eq!(c.argv[..2], ["sh", "-c"]);
    let want = format!("|{ODD}||-n|a\\nb\nc|");
    let shown = c.shell();
    for argv in [
        c.argv.iter().map(String::as_str).collect::<Vec<_>>(),
        vec!["sh", "-c", &shown],
    ] {
        let o = std::process::Command::new(argv[0])
            .args(&argv[1..])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout), want, "{argv:?}");
    }
}

/// A name with a blank and what counts to sh inside '...' or "...", but a
/// backslash (which can't be in a directory's name on the ESP, as the dump
/// has it).  `shell_quote` and `dq_escape` both change it, so a script that
/// holds it as it is put it in unquoted.
const ODD: &str = "o'd \"$x`y";

/// S as it stands inside a JSON string.
fn in_json(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// The corpus's dump GUEST with OLD, wherever it stands in the text, made
/// NEW, JSON too (`ODD` in it, `in_json`).
fn renamed(guest: &str, old: &[&str], new: &str) -> String {
    let mut j = std::fs::read_to_string(format!(
        "{}/tests/corpus/{guest}/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    for o in old {
        assert!(j.contains(o), "{guest}: {o}");
        j = j.replace(o, new);
    }
    j
}

/// The plan of dump J with ARGS, each of its disks on a target of its own.
fn built_on_all(j: &str, args: &[&str]) -> Built {
    let l = Layout::from_json(crate::json::parse(j).unwrap()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let crate::load::Parsed::Run(o) = crate::load::parse_args(&a).unwrap() else {
        unreachable!()
    };
    let m = Mapping {
        pairs: l
            .disks
            .iter()
            .zip('q'..)
            .map(|(d, c)| (d.name.clone(), format!("sd{c}")))
            .collect(),
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

/// B's scripts of every stage: the shell, and the text after its -c, in a
/// chroot or not.
fn scripts(b: &Built) -> Vec<(Stage, String, String)> {
    Stage::ALL
        .into_iter()
        .flat_map(|st| b.stage(st).iter().map(move |c| (st, c)))
        .filter_map(|(st, c)| {
            let at = c.argv.windows(2).position(|w| {
                matches!(w[0].as_str(), "sh" | "bash" | "/bin/sh") && w[1] == "-c"
            })?;
            Some((st, c.argv[at].clone(), c.argv.get(at + 2)?.clone()))
        })
        .collect()
}

/// The one of B's scripts that holds PART.
fn script_with(b: &Built, part: &str) -> String {
    let mut found = scripts(b).into_iter().filter(|(_, _, s)| s.contains(part));
    let one = found.next().unwrap_or_else(|| panic!("no script with {part}")).2;
    assert!(found.next().is_none(), "{part}: two scripts");
    one
}

/// A name of the source's that sh would read something into (a mount
/// point's, crypttab's, an md array's, a directory's on the ESP) stands in
/// every script quoted, and each script that has it is one its shell can
/// read.
#[test]
fn odd_names_are_quoted_in_every_script() {
    let odd = in_json(ODD);
    for (guest, old, new, args) in [
        ("elementary8-luks", &["EFI/ubuntu", "EFI\\\\ubuntu"][..], format!("EFI/{odd}"), &["--removable"][..]),
        ("elementary8-luks", &["cryptdata"], odd.clone(), &[]),
        ("debian13-stack", &["md1_crypt"], odd.clone(), &[]),
        ("debian13-stack", &["\"devname\": \"0\""], format!("\"devname\": \"{odd}\""), &[]),
        ("debian13-stack", &["/srv"], format!("/{odd}"), &[]),
        ("anduinos2", &["/home"], format!("/{odd}"), &[]),
    ] {
        let b = built_on_all(&renamed(guest, old, &new), args);
        let mut held = 0;
        for (st, sh, s) in scripts(&b) {
            assert!(!s.contains(ODD), "{guest} {old:?}, {}: unquoted: {s}", st.name());
            // As `shell_quote` writes it, or `dq_escape`.
            if !s.contains("o'\\''d \"$x`y") && !s.contains("o'd \\\"\\$x\\`y") {
                continue;
            }
            held += 1;
            let ok = std::process::Command::new(&sh)
                .args(["-n", "-c", &s])
                .status()
                .unwrap()
                .success();
            assert!(ok, "{guest} {old:?}, {}: syntax: {s}", st.name());
        }
        assert!(held > 0, "{guest} {old:?}: in no script");
    }
}

/// The messages in scripts that name a directory on the ESP, the archiver,
/// or a disk say the name as it is, whatever is in it, and the check they
/// belong to still fails with its own status.
#[test]
fn odd_names_are_shown_as_they_are() {
    let dir = crate::testutil::TempDir::new("oddnames");
    let tmp = dir.path().join("tmp");
    let run = |s: &str, bin: &str| {
        let o = run_script(s, bin, dir.path(), &tmp, None);
        (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned())
    };

    // --removable: a grub-install that writes nothing.
    let j = renamed("elementary8-luks", &["EFI/ubuntu", "EFI\\\\ubuntu"], &format!("EFI/{}", in_json(ODD)));
    let s = script_with(&built_on_all(&j, &["--removable"]), "--removable: ");
    let bin = fakes(dir.path(), &[("chroot", "case $* in *--help) echo --no-extra-removable ;; esac".into())]);
    assert_eq!(
        run(&s.replace("/mnt/bko-target", &format!("{}/t", dir.path().display())), &bin),
        (Some(1), format!("--removable: EFI/BOOT/BOOTX64.EFI is not a copy of EFI/{ODD}/shimx64.efi or grubx64.efi after grub-install\n"))
    );

    // The archiver's options: one that has none of them.  (dash's echo
    // would end the message at \c.)
    let odd = format!("{ODD}\\cz");
    let bin = fakes(dir.path(), &[(&odd, "echo Usage".into())]);
    let arch = format!("{bin}/{odd}");
    let b = built_on_all(
        &renamed("anduinos2", &[], ""),
        &["--repo", "/srv/r", "--archiver", &arch],
    );
    // (exec.rs tells the step by these words.)
    let s = script_with(&b, " restore --help > ");
    std::fs::create_dir_all(dir.path().join("run")).unwrap();
    assert_eq!(
        run(&s.replace(RUN_DIR, &format!("{}/run", dir.path().display())), &bin),
        (Some(1), format!("{arch} has no restore --exact, which this layout's btrfs needs: use rustic-bko 0.11.4+backotter.11 or newer\n"))
    );

    // open's look at the LV's size: another size there.
    let b = built_on_all(
        &sample::fittable_lvm(false).replace("vda", &in_json(&odd)),
        &["--fit", &format!("{odd}=fill")],
    );
    let s = script_with(&b, "the table there is this layout's");
    let bin = fakes(dir.path(), &[("lvs", "echo '  5'".into())]);
    let (code, said) = run(&s, &bin);
    assert_eq!(code, Some(1), "{said}");
    assert!(
        said.starts_with(&format!("{odd} -> /dev/sdq: the table there is this layout's, and vg0/root is 5 bytes there, this plan makes it "))
            && said.contains(&format!(": --fit {odd}=fill-lv made it; run the stages with the fit that wrote it, or --erase /dev/sdq to start again\n")),
        "{said}"
    );
}

/// How many `sh -c` scripts each source file puts together from values, from
/// before `Cmd::script`: each value in one is quoted there by hand, or isn't.
/// A number may fall, never rise (one of commands.rs's is `Cmd::script`
/// itself, exec.rs's only tells such a step).  commands.rs's two and
/// geli.rs's one more since: the restored key file's and GELI setkey's
/// scripts behind a link (keylink.rs), made beside this list, not after it.
const HAND_QUOTED_SCRIPTS: &[(&str, usize)] = &[
    ("load/abroot.rs", 1),
    ("load/biosboot.rs", 1),
    ("load/commands.rs", 52),
    ("load/deepin.rs", 1),
    ("load/easyos.rs", 5),
    ("load/espdir.rs", 3),
    ("load/exec.rs", 1),
    ("load/kdelinux.rs", 1),
    ("load/keptwipe.rs", 1),
    ("load/kernelfs.rs", 1),
    ("load/mkinitfs.rs", 1),
    ("load/open.rs", 8),
    ("load/ostree.rs", 1),
    ("load/peppermint.rs", 1),
    ("load/puppy.rs", 1),
    ("load/qubes.rs", 3),
    ("load/rawvol.rs", 5),
    ("load/rewrite.rs", 2),
    ("load/snapcore.rs", 2),
    ("load/steamos.rs", 1),
    ("load/tinyhat.rs", 2),
    ("load/transactional.rs", 4),
    ("load/truenas.rs", 2),
    ("load/zfs_be.rs", 4),
    ("load/zfsbootmenu.rs", 1),
    ("load/zimaos.rs", 1),
    ("other/geli.rs", 5),
    ("other/load.rs", 17),
    ("other/softraid.rs", 4),
];

/// A new step that needs a shell has a fixed text, a literal or a constant,
/// and its values as "$1", "$2": `Cmd::script`.
#[test]
fn no_new_hand_quoted_scripts() {
    fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let (p, name) = (e.path(), e.file_name());
            let name = name.to_str().unwrap();
            if p.is_dir() {
                if !["scenarios", "tests"].contains(&name) {
                    files(&p, out);
                }
            } else if name.ends_with(".rs")
                && !name.ends_with("tests.rs")
                && !["testutil.rs", "scenarios.rs"].contains(&name)
            {
                out.push(p);
            }
        }
    }
    // The scripts in TEXT, a source file's: an argument -c (or -ec) soon
    // after a shell's name, however the two are put together, and after it
    // no literal and no constant.
    fn hand_quoted(text: &str) -> usize {
        // (A test module may be `pub(crate)`, for others' tests: geli.rs's.)
        let code: String = text
            .split("\nmod tests {")
            .next()
            .unwrap_or_default()
            .split("\npub(crate) mod tests {")
            .next()
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.trim_start().starts_with("//"))
            .flat_map(|l| l.chars().filter(char::is_ascii_graphic))
            .collect();
        code.match_indices("\"-")
            .filter(|(at, _)| {
                let Some((option, mut after)) = code[at + 2..].split_once('"') else {
                    return false;
                };
                let before = &code[at.saturating_sub(60)..*at];
                if !option.ends_with('c')
                    || !option.bytes().all(|b| b.is_ascii_lowercase())
                    || !["\"sh\"", "/sh\"", "\"bash\"", "/bash\"", "\"dash\""]
                        .iter()
                        .any(|sh| before.contains(sh))
                {
                    return false;
                }
                while let Some(a) = [
                    ".into()", ".to_string()", ".to_owned()", ",", "&", ")", "]", ".arg(", ".args(",
                ]
                .iter()
                .find_map(|x| after.strip_prefix(x))
                {
                    after = a;
                }
                let path = after
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == ':'))
                    .next()
                    .unwrap_or_default();
                let name = path.rsplit(':').next().unwrap_or_default();
                let constant = name.starts_with(|c: char| c.is_ascii_uppercase())
                    && !name.bytes().any(|b| b.is_ascii_lowercase());
                let literal = ["\"", "r\"", "r#"].iter().any(|q| after.starts_with(q));
                !constant && !literal
            })
            .count()
    }
    for (n, code) in [
        (1, "Cmd::new(&[\"sh\", \"-c\", &format!(\"rm {f}\")])"),
        (1, "vec![\"chroot\".into(), t, \"bash\".into(),\n    \"-ec\".into(), script]"),
        (1, "a.push(\"sh\".to_string()); a.push(\"-c\".to_string()); a.push(text);"),
        (1, "Command::new(\"/bin/sh\").env(\"A\", a).arg(\"-c\").arg(&script)"),
        (0, "Cmd::new(&[\"chroot\", t, \"sh\", \"-c\", super::ONE_IMAGE, \"sh\", k])"),
        (0, "Cmd::new(&[\"sh\", \"-c\", \"exec \\\"$@\\\"\", \"sh\", k])"),
        (0, "Cmd::new(&[\"stat\", \"-c\", &format])"),
        (0, "// Cmd::new(&[\"sh\", \"-c\", &script])"),
    ] {
        assert_eq!(hand_quoted(code), n, "{code}");
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut all = Vec::new();
    files(&src, &mut all);
    let mut bad = Vec::new();
    for p in all {
        let n = hand_quoted(&std::fs::read_to_string(&p).unwrap());
        let name = p.strip_prefix(&src).unwrap().to_str().unwrap();
        let was = HAND_QUOTED_SCRIPTS
            .iter()
            .find(|(f, _)| *f == name)
            .map_or(0, |(_, n)| *n);
        if n > was {
            bad.push(format!("src/{name}: {n}, {was} before"));
        }
    }
    assert!(
        bad.is_empty(),
        "`sh -c` scripts put together from values: give a new one a fixed text and its values as \"$1\", \"$2\" (Cmd::script, load/commands.rs)\n{}",
        bad.join("\n")
    );
}

/// c1-holt-d13stack-esp (OtterGrind1 20261208): a source with two ESPs,
/// /boot/efi and a copy at /boot/efi2 (debian13-stack), lists them in the
/// dump in its mount order, which its boot decides: /boot/efi2 first
/// there.  The boot stage's grub-install goes on /boot/efi all the same,
/// the ESP the source's own grub-install uses (its default
/// --efi-directory, and what Debian's grub-efi package hook runs), so the
/// restore leaves /boot/efi2 as the source had it, not half renewed
/// (EFI/debian/grubx64.efi the installed package's, EFI/BOOT's the old).
#[test]
fn grub_install_goes_on_boot_efi_whatever_the_mount_order() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-stack/src.json"
    ))
    .unwrap();
    let boot_of = |json: &str| text(built_from(json, &[]).stage(Stage::Boot));
    let want = "grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram\n";
    let t = boot_of(&j);
    assert!(t.contains(want), "{t}");
    let mut v = crate::json::parse(&j).unwrap();
    let Some(Value::Arr(esps)) = v.at_mut(&["boot", "esps"]) else {
        panic!("no boot.esps")
    };
    assert_eq!(esps.len(), 2);
    esps.reverse();
    let t = boot_of(&v.compact());
    assert!(t.contains(want), "{t}");
    assert!(!t.contains("--efi-directory=/boot/efi2"), "{t}");
}

/// Review D1 of c1-holt-d13stack-esp: with no NVRAM entry naming a file,
/// --bootloader-id is read off GRUB's own ESP (`grub_esp`, /boot/efi), the
/// one --efi-directory names, not off whichever ESP the dump lists first:
/// else a /boot/efi2 listed first, its loader in EFI/other, would have the
/// plan write EFI/other onto /boot/efi, which the source never had there.
#[test]
fn bootloader_id_comes_from_grub_esp_whatever_the_mount_order() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-stack/src.json"
    ))
    .unwrap();
    let mut v = crate::json::parse(&j).unwrap();
    let Some(Value::Arr(esps)) = v.at_mut(&["boot", "esps"]) else {
        panic!("no boot.esps")
    };
    assert_eq!(esps.len(), 2);
    esps.reverse();
    assert_eq!(s(&esps[0], "mounted_at").as_deref(), Some("/boot/efi2"));
    let Some(Value::Arr(files)) = esps[0].at_mut(&["contents", "files"]) else {
        panic!("no files on /boot/efi2")
    };
    let mut renamed = 0;
    for f in files {
        if let Some(Value::Str(p)) = f.get_mut("path") {
            if let Some(rest) = p.strip_prefix("EFI/debian/") {
                *p = format!("EFI/other/{rest}");
                renamed += 1;
            }
        }
    }
    assert!(renamed > 0);
    let t = text(built_from(&v.compact(), &[]).stage(Stage::Boot));
    assert!(
        t.contains("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram\n"),
        "{t}"
    );
    assert!(!t.contains("--bootloader-id=other"), "{t}");
}

/// The boot key steps' test (`luks_key_test`), run by sh with a
/// `cryptsetup` that exits CODE: 0 runs the "opens" arm, 2 the "doesn't"
/// arm, and anything else (argon2's ENOMEM is 3) runs neither and fails
/// with that status, saying so.
#[test]
fn a_luks_key_test_acts_only_on_its_two_answers() {
    let run = |code: u8| {
        let script = luks_key_test("/k", "/dev/vdb3", "echo opens", "echo not");
        let out = std::process::Command::new("sh")
            .args(["-c", &format!("cryptsetup() {{ return {code}; }}; {script}")])
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    assert_eq!(run(0), (Some(0), "opens\n".into(), String::new()));
    assert_eq!(run(2), (Some(0), "not\n".into(), String::new()));
    for code in [1, 3, 5] {
        let (st, out, err) = run(code);
        assert_eq!((st, out.as_str()), (Some(i32::from(code)), ""), "{code}");
        assert!(err.contains(&format!("on /dev/vdb3: exit {code}")), "{err}");
    }
}

/// LUKS2's persistent flags map to `cryptsetup open`'s options, with
/// --persistent first; none gives none; one bko-holt doesn't know (or
/// dm-integrity's no-journal, or not a string) is an error naming it.
#[test]
fn luks2_persistent_flags_map_to_open_options() {
    let c = |j: &str| crate::json::parse(j).unwrap();
    let all: Vec<&str> = LUKS2_PERSISTENT_FLAGS.iter().map(|(n, _)| *n).collect();
    assert_eq!(
        all,
        [
            "allow-discards",
            "same-cpu-crypt",
            "submit-from-crypt-cpus",
            "no-read-workqueue",
            "no-write-workqueue",
            "high_priority"
        ]
    );
    assert_eq!(
        luks2_persistent_options(&c(r#"{"config_flags":["allow-discards"]}"#)).unwrap(),
        ["--persistent", "--allow-discards"]
    );
    assert_eq!(
        luks2_persistent_options(&c(
            r#"{"config_flags":["allow-discards","same-cpu-crypt","submit-from-crypt-cpus","no-read-workqueue","no-write-workqueue","high_priority","allow-discards"]}"#
        ))
        .unwrap(),
        [
            "--persistent",
            "--allow-discards",
            "--perf-same_cpu_crypt",
            "--perf-submit_from_crypt_cpus",
            "--perf-no_read_workqueue",
            "--perf-no_write_workqueue",
            "--perf-high_priority"
        ]
    );
    for none in [r#"{"config_flags":[]}"#, r#"{"config_flags":null}"#, "{}"] {
        assert!(luks2_persistent_options(&c(none)).unwrap().is_empty(), "{none}");
    }
    let e = luks2_persistent_options(&c(r#"{"config_flags":["allow-discards","no-journal","inline",7]}"#))
        .unwrap_err();
    assert!(
        e.starts_with(r#"persistent flags "no-journal", "inline", 7 bko-holt can't set (it sets allow-discards, "#),
        "{e}"
    );
    assert!(luks2_persistent_options(&c(r#"{"config_flags":"allow-discards"}"#)).is_err());
}

/// A LUKS2 source whose header has persistent flags (alma1: Anaconda's
/// allow-discards) gets them back by `open --persistent` right after
/// luksFormat, with a why; one with none keeps the plain open; a flag
/// bko-holt can't set is refused with no luksFormat; LUKS1 has none.
#[test]
fn luks2_open_gives_back_persistent_flags() {
    let all = |b: &Built| {
        [Stage::Partition, Stage::Assemble, Stage::Format]
            .iter()
            .map(|st| text(b.stage(*st)))
            .collect::<String>()
    };
    let luks = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/elementary8-luks/src.json"
    ))
    .unwrap();
    assert_eq!(luks.matches(r#""config_flags": []"#).count(), 1);
    let plain = built_from(&luks, &[]);
    assert!(plain.problems.is_empty(), "{:?}", plain.problems);
    let asm = text(plain.stage(Stage::Assemble));
    let open: Vec<&str> = asm.lines().filter(|l| l.starts_with("cryptsetup open ")).collect();
    assert_eq!(open.len(), 1, "{asm}");
    assert!(!open[0].contains("--persistent"), "{asm}");
    assert!(!asm.contains("persistent flags"), "{asm}");
    // No read-back of the flags after a flagless open.
    assert!(
        plain.stage(Stage::Assemble).iter().all(|c| c.check.is_none()),
        "{asm}"
    );

    let j = luks.replace(r#""config_flags": []"#, r#""config_flags": ["allow-discards"]"#);
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm2 = text(b.stage(Stage::Assemble));
    let open2: Vec<&str> = asm2.lines().filter(|l| l.starts_with("cryptsetup open ")).collect();
    assert_eq!(
        open2,
        [open[0].replacen("cryptsetup open ", "cryptsetup open --persistent --allow-discards ", 1)],
        "{asm2}"
    );
    assert!(asm2.contains("persistent flags (allow-discards)"), "{asm2}");
    // Right after it, the header read back: its config.flags exactly the
    // source's (cryptsetup's open exits 0 when it can't write them).
    let dev = open2[0].rsplit(' ').nth(1).unwrap();
    let after = &asm2[asm2.find(open2[0]).unwrap() + open2[0].len() + 1..];
    assert!(
        after.starts_with(&format!(
            "# LUKS2 on {dev}: cryptsetup open exits 0 even when it can't make the flags persistent\n\
             # check: {dev}'s LUKS2 header has exactly the source's persistent flags (allow-discards) (read back by bko-holt's own probe)\n"
        )),
        "{asm2}"
    );
    let checks: Vec<_> = b
        .stage(Stage::Assemble)
        .iter()
        .filter_map(|c| c.check.as_ref())
        .collect();
    assert_eq!(
        checks,
        [&(
            dev.to_string(),
            crate::load::readback::luks2_flags_want(&crate::json::parse(r#"["allow-discards"]"#).unwrap())
        )]
    );
    // Nothing else changes: the same commands with the open's line (and
    // its why) and the read-back apart.
    let strip = |t: &str| {
        t.lines()
            .filter(|l| {
                !l.starts_with("cryptsetup open ")
                    && !l.contains("persistent flags")
                    && !l.contains("make the flags persistent")
            })
            .map(str::to_string)
            .collect::<Vec<_>>()
    };
    assert_eq!(strip(&asm), strip(&asm2));
    // The reopen of later stages (--only) never writes the header again.
    assert!(
        !b.open.iter().any(|c| c.shell().contains("--persistent")),
        "{:?}",
        b.open
    );

    let j = luks.replace(r#""config_flags": []"#, r#""config_flags": ["allow-discards", "no-journal"]"#);
    let b = built_from(&j, &[]);
    assert!(
        b.problems.iter().any(|p| p.contains(r#"its header's persistent flag "no-journal" bko-holt can't set"#)),
        "{:?}",
        b.problems
    );
    assert!(!all(&b).contains("cryptsetup luksFormat"), "{}", all(&b));

    // LUKS1: no persistent flags, whatever the dump says.
    let guix = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/guix15-luks/src.json"
    ))
    .unwrap();
    let before = text(built_from(&guix, &[]).stage(Stage::Assemble));
    let j = guix.replace(
        r#""type": "crypto_LUKS","#,
        r#""type": "crypto_LUKS", "config_flags": ["allow-discards", "bogus"],"#,
    );
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty() || before.is_empty(), "{:?}", b.problems);
    assert_eq!(text(b.stage(Stage::Assemble)), before);
    assert!(before.contains("cryptsetup open "), "{before}");
}

/// `zero_segment`'s script, run on an image file (a `blockdev` of the
/// test's gives its sectors): the segment's two ends, nothing outside it,
/// a small segment whole, and nothing at all where it doesn't fit.
#[cfg(target_os = "linux")]
#[test]
fn zero_segment_stays_in_the_segment() {
    use std::os::unix::fs::PermissionsExt;
    let t = crate::testutil::Tree::new("zero-segment");
    t.file(
        "/bin/blockdev",
        "#!/bin/sh\n[ \"$1\" = --getsz ] && echo $(($(stat -c %s \"$2\") / 512))\n",
    );
    std::fs::set_permissions(t.p("/bin/blockdev"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let img = t.p("/it's an image");
    let path = format!(
        "{}:{}",
        t.p("/bin").display(),
        std::env::var("PATH").unwrap_or_default()
    );
    const M: u64 = 1 << 20;
    // (file bytes, offset, size, what is zero after, or None for a refusal)
    type Case = (u64, u64, Option<u64>, Option<Vec<(u64, u64)>>);
    let cases: [Case; 8] = [
        (
            40 * M,
            16 * M,
            None,
            Some(vec![(16 * M, 24 * M), (39 * M, 40 * M)]),
        ),
        // Fixed: what follows the segment isn't the container's.
        (
            40 * M,
            16 * M,
            Some(20 * M),
            Some(vec![(16 * M, 24 * M), (35 * M, 36 * M)]),
        ),
        // The ends meet, and smaller than one.
        (
            16 * M + 8 * M + 4096,
            16 * M,
            None,
            Some(vec![(16 * M, 24 * M + 4096)]),
        ),
        (
            16 * M + 3 * 512,
            16 * M,
            None,
            Some(vec![(16 * M, 16 * M + 3 * 512)]),
        ),
        (
            20 * M,
            16 * M,
            Some(512),
            Some(vec![(16 * M, 16 * M + 512)]),
        ),
        // Not in the partition: refused, nothing written.
        (16 * M, 16 * M, None, None),
        (10 * M, 16 * M, None, None),
        (20 * M, 16 * M, Some(5 * M), None),
    ];
    for (bytes, offset, size, want) in cases {
        std::fs::write(&img, vec![0xa5u8; bytes as usize]).unwrap();
        let c = zero_segment(&img.to_string_lossy(), offset, size);
        let o = std::process::Command::new(&c.argv[0])
            .args(&c.argv[1..])
            .env("PATH", &path)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&o.stderr).into_owned();
        assert_eq!(
            o.status.success(),
            want.is_some(),
            "{bytes} {offset}: {said}"
        );
        let got = std::fs::read(&img).unwrap();
        assert_eq!(got.len() as u64, bytes);
        let want = want.unwrap_or_default();
        let wrong = got.iter().enumerate().find(|(i, b)| {
            let zero = want.iter().any(|(a, e)| (*a..*e).contains(&(*i as u64)));
            **b != if zero { 0 } else { 0xa5 }
        });
        assert_eq!(wrong, None, "{bytes} {offset} {size:?}");
    }
}

/// An LV's ends on one of its group's PVs: by segment and stripe, the
/// other PV's left out, a small one whole, damaged numbers passed over.
#[test]
fn lv_ends_by_segment_and_stripe() {
    const M: u64 = 1 << 20;
    let vg = crate::json::parse(
        r#"{"name": "vg", "extent_size_bytes": 4194304, "logical_volumes": [
          {"name": "two", "segments": [
            {"extent_count": 10, "stripes": ["pv0", 0]},
            {"extent_count": 5, "stripes": ["pv0", 20]}]},
          {"name": "striped", "segments": [{"extent_count": 8, "stripes": ["pv0", 30, "pv1", 0]}]},
          {"name": "small", "segments": [{"extent_count": 1, "stripes": ["pv0", 40]}]},
          {"name": "elsewhere", "segments": [{"extent_count": 8, "stripes": ["pv1", 9]}]},
          {"name": "damaged", "segments": [
            {"extent_count": 8, "stripes": ["pv0", 18446744073709551615]},
            {"extent_count": 8, "stripes": []}, {}]},
          {"name": "none"}]}"#,
    )
    .unwrap();
    let pv = crate::json::parse(r#"{"name": "pv0", "pe_start_bytes": 1048576}"#).unwrap();
    let e = |n: &str, o: u64, l: u64| (n.to_string(), o * M, l * M);
    assert_eq!(
        lv_ends(&vg, &pv),
        [
            e("two", 1, 8),
            e("two", 1 + 25 * 4 - 1, 1),
            e("striped", 1 + 30 * 4, 8),
            e("striped", 1 + 34 * 4 - 1, 1),
            e("small", 1 + 40 * 4, 4),
        ]
    );
    let no_start = crate::json::parse(r#"{"name": "pv0"}"#).unwrap();
    assert!(lv_ends(&vg, &no_start).is_empty());
    let dd = |o, l| zero_at("/dev/x", o, l).argv[3..6].join(" ");
    assert_eq!(dd(17 * M, 8 * M), "bs=1048576 seek=17 count=8");
    assert_eq!(dd(M + 4096, M), "bs=4096 seek=257 count=256");
    assert_eq!(dd(M + 512, M), "bs=512 seek=2049 count=2048");
}

/// The atimes' listing names the directories find won't come to (an
/// openSUSE root's mount points in /.snapshots/1/snapshot), in every list of
/// it alike, so that the boot stage's `comm` sees one whose atime moved;
/// with none it's as it was.  Run for real: the slot is pruned here, as a
/// loop can't be made without root.
#[test]
#[cfg(target_os = "linux")]
fn atimes_list_names_the_dirs_find_leaves_out() {
    let t = crate::testutil::Tree::new("atimes-dirs");
    let root = t.root().to_string_lossy().into_owned();
    let slot = format!("{root}/.snapshots/1/snapshot");
    std::fs::create_dir_all(format!("{slot}/home")).unwrap();
    std::fs::create_dir_all(format!("{slot}/a b")).unwrap();
    std::fs::create_dir_all(format!("{root}/etc")).unwrap();
    let dirs = [format!("{slot}/a b"), format!("{slot}/home")];
    let list = |dirs: &[String]| -> Vec<String> {
        let cmd = atimes_list(&root, std::slice::from_ref(&slot), dirs, None);
        let o = std::process::Command::new("sh").args(["-c", &cmd]).output().unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{cmd}: {o:?}");
        o.stdout
            .split(|&b| b == 0)
            .filter(|e| !e.is_empty())
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect()
    };
    let names = |l: &[String]| -> Vec<String> {
        let mut n: Vec<String> = l
            .iter()
            .map(|e| e.split_once('\t').unwrap().1[root.len()..].to_string())
            .collect();
        n.sort();
        n
    };
    assert_eq!(names(&list(&[])), ["", "/.snapshots", "/.snapshots/1", "/etc"]);
    let l = list(&dirs);
    assert_eq!(
        names(&l),
        [
            "",
            "/.snapshots",
            "/.snapshots/1",
            "/.snapshots/1/snapshot/a b",
            "/.snapshots/1/snapshot/home",
            "/etc"
        ]
    );
    let mut sorted = l.clone();
    sorted.sort();
    assert_eq!(l, sorted, "comm needs one sorted list");
    for what in ["before", "if-missing", "restore"] {
        let with = atimes_cmd_in("/t", what, &[], &["/t/.snapshots/1/snapshot/home".into()], None);
        assert!(
            with.contains("; find /t/.snapshots/1/snapshot/home -maxdepth 0 -printf '%A@\\t%p\\0'; }")
                && with.contains(" | LC_ALL=C sort -z"),
            "{with}"
        );
        assert!(!atimes_cmd_in("/t", what, &[], &[], None).contains("-maxdepth 0 -printf '%A@"));
    }
}

/// The atimes lists' round trip, run for real (`atimes_script`, bash, a run
/// directory of the test's own, a stand-in for atimes-back that keeps what
/// it reads): "before" keeps one sorted list, gzipped, and no `.part`;
/// "if-missing" leaves it as it is; "restore" hands on the before record of
/// the path whose atime moved and not of the one that didn't.  A list cut
/// short fails "restore"; a `sort` that fails part-way fails "before" and
/// leaves no list; an after list that comes out empty sends every record
/// (each set to what it was).
#[test]
#[cfg(target_os = "linux")]
fn atimes_round_trip_compressed() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::{Command, Output};
    let t = crate::testutil::Tree::new("atimes-gz");
    t.file("/etc/x", "x").file("/etc/y", "y").file("/run/z", "z");
    let root = t.root().to_string_lossy().into_owned();
    let d = crate::testutil::TempDir::new("atimes-gz-run");
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();
    let (run, out) = (p("run"), p("out"));
    let b = format!("{run}/atimes.before.gz");
    let part = format!("{b}.part");
    let exe = p("back");
    let script = |path: &str, body: &str| {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    script(&exe, &format!("cat > {}", shell_quote(&out)));
    std::fs::create_dir(p("bad")).unwrap();
    std::fs::create_dir(p("none")).unwrap();
    script(&p("bad/sort"), "printf 'cut short\\0'; exit 1");
    script(&p("none/sort"), "cat > /dev/null");
    let sh = |what: &str, stub: Option<&str>| -> Output {
        let s = atimes_script(&run, &exe, &root, what, &[], &[], None);
        let mut c = Command::new("bash");
        c.args(["-c", &s]);
        if let Some(dir) = stub {
            c.env("PATH", format!("{}:{}", p(dir), std::env::var("PATH").unwrap()));
        }
        c.output().unwrap()
    };
    let records = |bytes: &[u8]| -> Vec<String> {
        bytes
            .split(|&c| c == 0)
            .filter(|e| !e.is_empty())
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect()
    };
    let unzipped = || {
        let o = Command::new("gzip").args(["-dc", &b]).output().unwrap();
        assert!(o.status.success(), "{o:?}");
        records(&o.stdout)
    };
    let touch = |when: &str, f: &str| {
        let s = Command::new("touch")
            .args(["-a", "-d", when, &t.p(f).to_string_lossy()])
            .status()
            .unwrap();
        assert!(s.success());
    };
    let rec = |l: &[String], f: &str| -> Option<String> {
        let path = t.p(f).to_string_lossy().into_owned();
        l.iter().find(|e| e.ends_with(&format!("\t{path}"))).cloned()
    };
    touch("@1000000000", "/etc/x");
    touch("@1000000000", "/etc/y");

    let o = sh("before", None);
    assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
    assert!(!std::path::Path::new(&part).exists());
    let before = unzipped();
    let mut sorted = before.clone();
    sorted.sort();
    assert_eq!(before, sorted, "comm needs one sorted list");
    assert!(rec(&before, "/etc/x").is_some() && rec(&before, "/etc/y").is_some(), "{before:?}");
    assert!(!before.iter().any(|e| e.contains("/run/z")), "{before:?}");

    touch("@2000000000", "/etc/x");
    let meta = |f: &str| std::fs::metadata(f).unwrap().modified().unwrap();
    let (bytes, when) = (std::fs::read(&b).unwrap(), meta(&b));
    let o = sh("if-missing", None);
    assert!(o.status.success(), "{o:?}");
    assert_eq!((std::fs::read(&b).unwrap(), meta(&b)), (bytes.clone(), when));

    let o = sh("restore", None);
    assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
    let back = records(&std::fs::read(&out).unwrap());
    assert!(back.contains(&rec(&before, "/etc/x").unwrap()), "{back:?}");
    assert!(rec(&back, "/etc/y").is_none(), "{back:?}");
    // Each a before record: the main list's, or T/run's (F4: listed apart).
    let o = Command::new("gzip").args(["-dc", &format!("{run}/atimes.before.run.gz")]).output().unwrap();
    let apart = records(&o.stdout);
    assert!(back.iter().all(|e| before.contains(e) || apart.contains(e)), "{back:?}");

    // Cut short: gzip finds it so, and the step fails.
    std::fs::write(&b, &bytes[..bytes.len() / 2]).unwrap();
    assert!(!sh("restore", None).status.success());
    // A sort that fails part-way: no list, and no part of one.
    let o = sh("before", Some("bad"));
    assert!(!o.status.success(), "{o:?}");
    assert!(!std::path::Path::new(&b).exists() && !std::path::Path::new(&part).exists());
    // "if-missing" makes it again; an after list that comes out empty
    // sends every record.
    assert!(sh("if-missing", None).status.success());
    let before = unzipped();
    // T/run's own list (F4): the tree's /run, listed apart, sent too (first:
    // "restore" lists the apart ones before the main one).
    let o = Command::new("gzip").args(["-dc", &format!("{run}/atimes.before.run.gz")]).output().unwrap();
    assert!(o.status.success(), "{o:?}");
    let run_list = records(&o.stdout);
    assert!(rec(&run_list, "/run/z").is_some(), "{run_list:?}");
    std::fs::remove_file(&out).unwrap();
    assert!(sh("restore", Some("none")).status.success());
    assert_eq!(records(&std::fs::read(&out).unwrap()), [run_list, before].concat());
}

/// F4 (docs/design/stick-stacks.md): the restored T/dev and T/run (Debian's
/// dev/fd and dev/std* symlinks, run/shm under the devtmpfs and tmpfs a
/// running system mounts there) get their atimes back as the other paths
/// do, run for real through atimes-back's calls (`atimesback::one`, Real):
/// "before" lists each apart, sorted and gzipped; "restore" sends the
/// before record of each that moved, a symlink's own atime, and nothing of
/// one that didn't, nor of T/proc and T/sys (left out as they were).  The
/// main list is as it was: nothing of T/dev or T/run in it.
#[test]
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn atimes_dev_and_run_put_back() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::process::Command;
    let t = crate::testutil::Tree::new("atimes-devrun");
    t.file("/etc/x", "x")
        .symlink("/dev/fd", "/proc/self/fd")
        .symlink("/dev/stdin", "/proc/self/fd/0")
        .symlink("/dev/stdout", "/proc/self/fd/1")
        .symlink("/run/shm", "/dev/shm")
        .file("/run/lock/f", "f")
        .file("/proc/p", "p")
        .file("/sys/s", "s");
    let root = t.root().to_string_lossy().into_owned();
    let d = crate::testutil::TempDir::new("atimes-devrun-run");
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();
    let (run, out, exe) = (p("run"), p("out"), p("back"));
    std::fs::write(&exe, format!("#!/bin/sh\ncat > {}\n", shell_quote(&out))).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sh = |what: &str| {
        let s = atimes_script(&run, &exe, &root, what, &[], &[], None);
        let o = Command::new("bash").args(["-c", &s]).output().unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{what}: {o:?}");
    };
    let touch = |when: &str, f: &str| {
        let s = Command::new("touch")
            .args(["-h", "-a", "-d", when, &t.p(f).to_string_lossy()])
            .status()
            .unwrap();
        assert!(s.success());
    };
    let atime = |f: &str| std::fs::symlink_metadata(t.p(f)).unwrap().atime();
    let files = ["/etc/x", "/dev/fd", "/dev/stdin", "/dev/stdout", "/run/shm", "/run/lock/f", "/proc/p", "/sys/s"];
    for f in files {
        touch("@1000000000", f);
    }
    sh("before");
    let gz = |name: &str| -> Vec<String> {
        let o = Command::new("gzip").args(["-dc", &format!("{run}/{name}")]).output().unwrap();
        assert!(o.status.success(), "{name}: {o:?}");
        o.stdout
            .split(|&c| c == 0)
            .filter(|e| !e.is_empty())
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect()
    };
    let names = |l: &[String]| -> Vec<String> {
        l.iter().map(|e| e.split_once('\t').unwrap().1[root.len()..].to_string()).collect()
    };
    let main = names(&gz("atimes.before.gz"));
    assert!(main.contains(&"/etc/x".to_string()), "{main:?}");
    assert!(
        !main.iter().any(|n| ["/dev", "/run", "/proc/", "/sys/"].iter().any(|d| n.starts_with(d))),
        "{main:?}"
    );
    let (dev, runl) = (gz("atimes.before.dev.gz"), gz("atimes.before.run.gz"));
    let mut sorted = dev.clone();
    sorted.sort();
    assert_eq!(dev, sorted, "comm needs one sorted list");
    let mut dn = names(&dev);
    dn.sort();
    assert_eq!(dn, ["/dev", "/dev/fd", "/dev/stdin", "/dev/stdout"].map(String::from));
    let mut rn = names(&runl);
    rn.sort();
    assert_eq!(rn, ["/run", "/run/lock", "/run/lock/f", "/run/shm"].map(String::from));

    // What reads the tree after the restore stage (the stick's check of the
    // restored files reads every link) moves them.
    for f in files {
        if f != "/dev/stdin" {
            touch("@2000000000", f);
        }
    }
    sh("restore");
    let sent: Vec<Vec<u8>> = std::fs::read(&out)
        .unwrap()
        .split(|&c| c == 0)
        .filter(|e| !e.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    let sent_names: Vec<String> = sent
        .iter()
        .map(|e| String::from_utf8_lossy(e).split_once('\t').unwrap().1[root.len()..].to_string())
        .collect();
    for f in ["/etc/x", "/dev/fd", "/dev/stdout", "/run/shm", "/run/lock/f"] {
        assert!(sent_names.contains(&f.to_string()), "{f}: {sent_names:?}");
    }
    for f in ["/dev/stdin", "/proc/p", "/sys/s"] {
        assert!(!sent_names.contains(&f.to_string()), "{f}: {sent_names:?}");
    }
    let mut tally = crate::load::atimesback::Tally::default();
    for r in &sent {
        crate::load::atimesback::one(r, &mut crate::load::atimesback::Real, &mut tally);
    }
    assert!(tally.failed.is_empty(), "{:?}", tally.failed);
    for f in ["/etc/x", "/dev/fd", "/dev/stdin", "/dev/stdout", "/run/shm", "/run/lock/f"] {
        assert_eq!(atime(f), 1_000_000_000, "{f}");
    }
    for f in ["/proc/p", "/sys/s"] {
        assert_eq!(atime(f), 2_000_000_000, "{f}");
    }
    // Their links are as they were: a symlink's own atime, not its target's.
    assert_eq!(std::fs::read_link(t.p("/run/shm")).unwrap(), std::path::Path::new("/dev/shm"));
}

/// F4's limits, with real mounts (a user and mount namespace of the test's
/// own: `unshare -rm`; skipped where the system allows none): a mount
/// below T/run when "before" lists it (load's tree ESPs at run/bko-esp) is
/// neither listed nor gone into, its mount point's own record left out too;
/// a mount over T/dev when "restore" runs (the chroot's bind of the rescue
/// system's /dev) gets nothing of T/dev's list, and isn't listed; T/run's
/// list, made from T's own file system, still is put back.  With RUN_KEEP,
/// T/run is the main listing's as it was, and only T/dev is apart.
#[test]
#[cfg(target_os = "linux")]
fn atimes_apart_never_through_a_mount() {
    use std::os::unix::fs::PermissionsExt;
    use std::process::Command;
    if !Command::new("unshare").args(["-rm", "true"]).status().is_ok_and(|s| s.success()) {
        crate::skip::skip("no user namespace (unshare -rm)");
        return;
    }
    let t = crate::testutil::Tree::new("atimes-mnt");
    t.file("/etc/x", "x")
        .symlink("/dev/fd", "/proc/self/fd")
        .symlink("/run/shm", "/dev/shm")
        .dir("/run/bko-esp/e");
    let root = t.root().to_string_lossy().into_owned();
    let d = crate::testutil::TempDir::new("atimes-mnt-run");
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();
    let (run, out, exe) = (p("run"), p("out"), p("back"));
    std::fs::write(&exe, format!("#!/bin/sh\ncat > {}\n", shell_quote(&out))).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    // WHAT's script, run after MOUNT (a tmpfs at a path of T, with a file in
    // it), in a namespace of its own: the mount is gone when it ends.
    // Its stderr.
    let sh = |what: &str, mount: &str| -> String {
        let s = atimes_script(&run, &exe, &root, what, &[], &[], None);
        let m = shell_quote(&t.p(mount).to_string_lossy());
        let full = format!("mount -t tmpfs bko-test {m} && : > {m}/inside && {{ {s}; }}");
        let o = Command::new("unshare").args(["-rm", "bash", "-c", &full]).output().unwrap();
        assert!(o.status.success(), "{what}: {o:?}");
        String::from_utf8_lossy(&o.stderr).into_owned()
    };
    // NAME's paths, sorted.
    let gz = |name: &str| -> Vec<String> {
        let o = Command::new("gzip").args(["-dc", &format!("{run}/{name}")]).output().unwrap();
        assert!(o.status.success(), "{name}: {o:?}");
        let mut v: Vec<String> = o
            .stdout
            .split(|&c| c == 0)
            .filter(|e| !e.is_empty())
            .map(|e| String::from_utf8_lossy(e).split_once('\t').unwrap().1[root.len()..].to_string())
            .collect();
        v.sort();
        v
    };
    assert_eq!(sh("before", "/run/bko-esp/e"), "");
    assert_eq!(gz("atimes.before.run.gz"), ["/run", "/run/bko-esp", "/run/shm"].map(String::from));
    assert_eq!(gz("atimes.before.dev.gz"), ["/dev", "/dev/fd"].map(String::from));
    for f in ["/dev/fd", "/run/shm"] {
        let s = Command::new("touch")
            .args(["-h", "-a", "-d", "@2000000000", &t.p(f).to_string_lossy()])
            .status()
            .unwrap();
        assert!(s.success());
    }
    // The mount over T/dev is said, one line naming it.
    let err = sh("restore", "/dev");
    assert_eq!(
        err,
        format!(
            "atimes: {root}/dev: its atimes not put back: it is not on the restored file system now\n"
        )
    );
    let sent: Vec<String> = std::fs::read(&out)
        .unwrap()
        .split(|&c| c == 0)
        .filter(|e| !e.is_empty())
        .map(|e| String::from_utf8_lossy(e).split_once('\t').unwrap().1[root.len()..].to_string())
        .collect();
    assert!(sent.contains(&"/run/shm".to_string()), "{sent:?}");
    assert!(!sent.iter().any(|n| n.starts_with("/dev")), "{sent:?}");

    // Not mounted over: nothing said.
    let s = atimes_script(&run, &exe, &root, "restore", &[], &[], None);
    let o = Command::new("bash").args(["-c", &s]).output().unwrap();
    assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
}

/// F4 with `RUN_KEEP` (Ubuntu Core's run/mnt, Tiny Hat's run/tinyhat, Puppy's
/// run/puppy, EasyOS's run/easyos): the main list has T/run itself and the
/// kept directory, as it had; the rest of T/run is listed apart, none of it
/// twice, and its atimes come back as without RUN_KEEP's, through
/// atimes-back's calls; T/run's own too, though T/run's apart listing reads
/// it after "before" recorded it.
///
/// The tree is `Tree::hidden`: another reader of its directories meanwhile
/// (the du -sk that HoltTest2's gate:holt runs over its RAM directory every
/// 0.2 s) moved T/run's and T/run/other's atimes as a read of the script's
/// own would (relatime: the 1000000000 set is older than their ctime), and
/// "before" recorded the read's time.
#[test]
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn atimes_run_keep_lists_the_rest_apart() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::process::Command;
    let t = crate::testutil::Tree::hidden("atimes-keep");
    t.file("/run/mnt/data/f", "f")
        .symlink("/run/shm", "/dev/shm")
        .file("/run/other/x", "x")
        .symlink("/dev/fd", "/proc/self/fd");
    let root = t.root().to_string_lossy().into_owned();
    let d = crate::testutil::TempDir::new("atimes-keep-run");
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();
    let (run, out, exe) = (p("run"), p("out"), p("back"));
    std::fs::write(&exe, format!("#!/bin/sh\ncat > {}\n", shell_quote(&out))).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let sh = |what: &str| {
        let s = atimes_script(&run, &exe, &root, what, &[], &[], Some("mnt"));
        let o = Command::new("bash").args(["-c", &s]).output().unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{what}: {o:?}");
    };
    let touch = |when: &str, f: &str| {
        let s = Command::new("touch")
            .args(["-h", "-a", "-d", when, &t.p(f).to_string_lossy()])
            .status()
            .unwrap();
        assert!(s.success());
    };
    let atime = |f: &str| std::fs::symlink_metadata(t.p(f)).unwrap().atime();
    let all = ["/run", "/run/mnt/data/f", "/run/shm", "/run/other", "/run/other/x", "/dev/fd"];
    for f in all {
        touch("@1000000000", f);
    }
    sh("before");
    let gz = |name: &str| -> Vec<String> {
        let o = Command::new("gzip").args(["-dc", &format!("{run}/{name}")]).output().unwrap();
        assert!(o.status.success(), "{name}: {o:?}");
        let mut v: Vec<String> = o
            .stdout
            .split(|&c| c == 0)
            .filter(|e| !e.is_empty())
            .map(|e| String::from_utf8_lossy(e).split_once('\t').unwrap().1[root.len()..].to_string())
            .collect();
        v.sort();
        v
    };
    let main = gz("atimes.before.gz");
    for f in ["/run", "/run/mnt", "/run/mnt/data", "/run/mnt/data/f"] {
        assert!(main.contains(&f.to_string()), "{f}: {main:?}");
    }
    assert!(!main.iter().any(|n| n.starts_with("/run/shm") || n.starts_with("/run/other")), "{main:?}");
    assert_eq!(gz("atimes.before.run.gz"), ["/run/other", "/run/other/x", "/run/shm"].map(String::from));
    assert_eq!(gz("atimes.before.dev.gz"), ["/dev", "/dev/fd"].map(String::from));
    // T/run as "before" recorded it: what the restore set, not a read's.
    let rec = std::process::Command::new("bash")
        .args(["-c", &format!("gzip -dc {}/atimes.before.gz | tr '\\0' '\\n' | grep -x '[^\t]*\t{root}/run'", shell_quote(&run))])
        .output()
        .unwrap();
    let rec = String::from_utf8_lossy(&rec.stdout);
    assert_eq!(rec.trim_end(), format!("1000000000.0000000000\t{root}/run"), "T/run's record");
    for f in all {
        touch("@2000000000", f);
    }
    sh("restore");
    let sent: Vec<Vec<u8>> = std::fs::read(&out)
        .unwrap()
        .split(|&c| c == 0)
        .filter(|e| !e.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    let mut tally = crate::load::atimesback::Tally::default();
    for r in &sent {
        crate::load::atimesback::one(r, &mut crate::load::atimesback::Real, &mut tally);
    }
    assert!(tally.failed.is_empty(), "{:?}", tally.failed);
    for f in all {
        assert_eq!(atime(f), 1_000_000_000, "{f}");
    }
}

/// Alpine onto NVMe or an SD card: the boot stage adds the disk's mkinitfs
/// feature (load/mkinitfs.rs), on the disks restored onto, not the source's;
/// any other target keeps the step as it was, and no other distribution has
/// it.
#[test]
fn mkinitfs_feature_only_for_the_target_disk() {
    let alpine = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "alpine", "version_id": "3.24.3""#,
        )
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "mkinitfs"},"#,
        );
    let boot = |json: &str, target: &str| {
        let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
        let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let m = Mapping {
            pairs: vec![("vda".into(), target.into())],
            ..Mapping::default()
        };
        text(build(&l, &o, &m).stage(Stage::Boot))
    };
    let plain = "chroot /mnt/bko-target sh -c 'for k in /lib/modules/*; do mkinitfs \"${k##*/}\" || exit; done'\n";
    for t in ["vdb", "sda"] {
        let b = boot(&alpine, t);
        assert!(b.contains(plain) && !b.contains("add nvme") && !b.contains("add mmc"), "{b}");
    }
    let b = boot(&alpine, "nvme0n1");
    assert!(b.contains("add nvme; for k in") && !b.contains(plain) && !b.contains("add mmc"), "{b}");
    let b = boot(&alpine, "mmcblk0");
    assert!(b.contains("add mmc; for k in") && !b.contains("add nvme"), "{b}");
    assert!(!boot(&sample::bios_mbr(), "nvme0n1").contains("mkinitfs"));
}

/// The corpus's NAME layout as a value.
fn corpus_value(name: &str) -> Value {
    let p = format!(
        "{}/tests/corpus/{name}/src.json",
        env!("CARGO_MANIFEST_DIR")
    );
    crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap()
}

/// Adds to V's disks a copy of the disk FROM, named TO.
fn add_disk_like(v: &mut Value, from: &str, to: &str) {
    let disks = at_mut(v, &["storage", "disks"]).as_array_mut().unwrap();
    let d = disks
        .iter()
        .find(|d| d.get("name").and_then(Value::as_str) == Some(from))
        .unwrap();
    let copy = crate::json::parse(&d.compact().replace(from, to)).unwrap();
    disks.push(copy);
}

/// A hot spare is one of the devices `mdadm --create` is given, so it must
/// be counted (--spare-devices): mdadm otherwise refuses ("You have listed
/// more devices (5) than are in the array(4)!"), after the partition stage
/// has wiped the disks.
#[test]
fn md_create_counts_a_hot_spare() {
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    at_mut(md, &["slaves"])
        .as_array_mut()
        .unwrap()
        .push("vde2".into());
    at_mut(md, &["md", "members"]).as_array_mut().unwrap().push(
        crate::json::parse(r#"{"device": "vde2", "slot": "none", "state": "spare"}"#).unwrap(),
    );
    let b = zfsmirror_built(
        &v.compact(),
        &[
            ("vda", "vda"),
            ("vdb", "vdb"),
            ("vdc", "vdc"),
            ("vdd", "vdd"),
            ("vde", "vde"),
        ],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let a = &b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| {
            c.argv
                .starts_with(&["mdadm".to_string(), "--create".to_string()])
        })
        .expect("an mdadm --create")
        .argv;
    let count = |k: &str| {
        a.iter()
            .find_map(|x| x.strip_prefix(k))
            .map_or(0, |n| n.parse::<usize>().unwrap())
    };
    let (raid, spare) = (count("--raid-devices="), count("--spare-devices="));
    // After "mdadm --create NODE": the options, then the devices.
    let devices: Vec<&String> = a[3..].iter().filter(|x| !x.starts_with("--")).collect();
    assert!(
        devices.iter().any(|d| *d == "/dev/vde2"),
        "the spare: {a:?}"
    );
    assert_eq!(
        devices.len(),
        raid + spare,
        "mdadm is given {} devices for --raid-devices={raid} and --spare-devices={spare}: {a:?}",
        devices.len()
    );
    assert_eq!((raid, spare), (4, 1), "{a:?}");
}

/// The vdevs that `zpool create`, and any `zpool add` after it, make of
/// POOL, as zpool(8) reads their words: every device after `mirror` or
/// `raidzN` is that group's until the next keyword.  Each (class, kind,
/// devices), sorted.
fn pool_topology(cmds: &[Cmd], pool: &str) -> Vec<(String, String, Vec<String>)> {
    let mut out: Vec<(String, String, Vec<String>)> = Vec::new();
    for c in cmds {
        let a: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        if !matches!(a.as_slice(), ["zpool", "create" | "add", ..]) {
            continue;
        }
        let mut i = 2;
        while a[i].starts_with('-') {
            i += if matches!(a[i], "-o" | "-O" | "-t" | "-R" | "-m") {
                2
            } else {
                1
            };
        }
        assert_eq!(a[i], pool, "{a:?}");
        let (mut class, mut group) = ("data", false);
        for &w in &a[i + 1..] {
            match w {
                "log" | "cache" | "spare" => (class, group) = (w, false),
                "mirror" | "raidz1" | "raidz2" | "raidz3" => {
                    out.push((class.into(), w.into(), Vec::new()));
                    group = true;
                }
                dev if group => out.last_mut().unwrap().2.push(dev.into()),
                dev => out.push((class.into(), "disk".into(), vec![dev.into()])),
            }
        }
    }
    out.iter_mut().for_each(|v| v.2.sort());
    out.sort();
    out
}

/// `zpool create tank mirror a b; zpool add -f tank c` is a mirror and a
/// stripe.  A bare path after `mirror a b` is a third member of the mirror,
/// so a single disk after a group (in zpool status's order) can't just be
/// appended to the create's words: likewise after raidz, and in logs.
#[test]
fn a_single_disk_beside_a_group_stays_its_own_vdev() {
    let disk = |d: &str| {
        format!(r#""/dev/{d}3": {{"name": "/dev/{d}3", "vdev_type": "disk", "path": "/dev/{d}3"}}"#)
    };
    let group = |name: &str, ty: &str, disks: &[&str]| {
        let kids: Vec<String> = disks.iter().map(|d| disk(d)).collect();
        format!(
            r#""{name}": {{"name": "{name}", "vdev_type": "{ty}", "vdevs": {{{}}}}}"#,
            kids.join(", ")
        )
    };
    let vdev = |class: &str, kind: &str, disks: &[&str]| {
        (
            class.to_string(),
            kind.to_string(),
            disks
                .iter()
                .map(|d| format!("/dev/{d}3"))
                .collect::<Vec<_>>(),
        )
    };
    // (the shape, the root's vdevs, the logs, what the source has)
    let shapes = [
        (
            "mirror + disk",
            format!(
                "{}, {}",
                group("mirror-0", "mirror", &["vda", "vdb"]),
                disk("vdc")
            ),
            None,
            vec![
                vdev("data", "disk", &["vdc"]),
                vdev("data", "mirror", &["vda", "vdb"]),
            ],
        ),
        (
            "raidz1 + disk",
            format!(
                "{}, {}",
                group("raidz1-0", "raidz", &["vda", "vdb", "vdc"]),
                disk("vdd")
            ),
            None,
            vec![
                vdev("data", "disk", &["vdd"]),
                vdev("data", "raidz1", &["vda", "vdb", "vdc"]),
            ],
        ),
        (
            "disk, log mirror + log disk",
            disk("vda"),
            Some(format!(
                "{}, {}",
                group("mirror-1", "mirror", &["vdb", "vdc"]),
                disk("vdd")
            )),
            vec![
                vdev("data", "disk", &["vda"]),
                vdev("log", "disk", &["vdd"]),
                vdev("log", "mirror", &["vdb", "vdc"]),
            ],
        ),
    ];
    let mut wrong = Vec::new();
    for (what, root, logs, want) in shapes {
        let mut v = corpus_value("proxmox9-mirror");
        without_label_hostid(&mut v);
        add_disk_like(&mut v, "vdb", "vdc");
        add_disk_like(&mut v, "vdb", "vdd");
        let pool = at_mut(
            &mut v,
            &["storage", "zfs", "tools", "imported_pools", "0", "vdevs"],
        );
        *at_mut(pool, &["vdevs", "rpool", "vdevs"]) =
            crate::json::parse(&format!("{{{root}}}")).unwrap();
        if let Some(l) = logs {
            *at_mut(pool, &["logs"]) = crate::json::parse(&format!("{{{l}}}")).unwrap();
        }
        let b = zfsmirror_built(
            &v.compact(),
            &[
                ("vda", "vda"),
                ("vdb", "vdb"),
                ("vdc", "vdc"),
                ("vdd", "vdd"),
            ],
        );
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        let got = pool_topology(b.stage(Stage::Assemble), "rpool");
        if got != want {
            wrong.push(format!("{what}: made as {got:?}, the source has {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A sparse zvol (`zfs create -s -V`, Proxmox's thin provisioning) has no
/// refreservation set, so the dump records none; `zfs create -V` without -s
/// reserves the whole volume.  It must be made with -s, or with
/// refreservation=none.
#[test]
fn a_sparse_zvol_is_made_sparse() {
    let create = |v: &Value| {
        let b = built_from(&v.compact(), &[]);
        b.stage(Stage::Assemble)
            .iter()
            .chain(b.stage(Stage::Format))
            .find(|c| {
                c.argv
                    .starts_with(&["zfs".to_string(), "create".to_string()])
                    && c.argv
                        .last()
                        .is_some_and(|d| d == "rpool/data/vm-100-disk-0")
            })
            .expect("the zvol's zfs create")
            .argv
            .clone()
    };
    // As dumped, a thick one: its reservation is replayed.
    let mut v = corpus_value("proxmox9");
    let thick = create(&v);
    assert!(
        thick.contains(&"refreservation=70254592".to_string()),
        "{thick:?}"
    );
    // The same volume made sparse: `zfs get -s local,received` lists no
    // refreservation for it.
    let vol = at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d.get("name").and_then(Value::as_str) == Some("rpool/data/vm-100-disk-0"))
        .unwrap();
    let Value::Obj(props) = at_mut(vol, &["properties"]) else {
        panic!("no properties");
    };
    props.retain(|(k, _)| k != "refreservation");
    let sparse = create(&v);
    assert!(
        sparse
            .iter()
            .any(|a| a == "-s" || a == "refreservation=none"),
        "a sparse zvol is made thick (no -s, no refreservation=none): {sparse:?}"
    );
}

/// btrfs numbers subvolumes in the order they are made, so a gap in the
/// source's IDs is burnt with placeholders.  Past 4096 none are made: each
/// subvolume after such a gap gets another ID than the source's, which a
/// plan must at least say.  (A text that names the subvolume says nothing of
/// its ID: a note lists the ones made empty.)
#[test]
#[ignore = "cmds-7: subvolume IDs after a gap over 4096 change unsaid"]
fn btrfs_ids_after_a_long_gap_are_kept_or_said_not_to_be() {
    let subs: [(u64, &str); 4] = [
        (256, "@rootfs"),
        (5000, "@swap"),
        (5001, "@images"),
        (5003, "@libvirt"),
    ];
    let list: Vec<String> = subs
        .iter()
        .map(|(id, p)| {
            format!(r#"{{"id": {id}, "top_level": 5, "path": "<FS_TREE>/{p}", "readonly": false}}"#)
        })
        .collect();
    let one = r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#;
    let j = sample::bios_mbr().replace(one, &format!(r#""subvolumes": [{}],"#, list.join(", ")));
    assert_ne!(j, sample::bios_mbr());
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // btrfs gives each subvolume made the next ID, from 256 up.
    let top = format!("{RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003/");
    let mut next = 256u64;
    let mut made: Vec<(String, u64)> = Vec::new();
    for c in b.stage(Stage::Format) {
        let a: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        if let ["btrfs", "subvolume", "create" | "snapshot", .., path] = a.as_slice() {
            if let Some(p) = path.strip_prefix(&top) {
                made.push((p.to_string(), next));
            }
            next += 1;
        }
    }
    let mut wrong = Vec::new();
    for (id, path) in subs {
        let got = made
            .iter()
            .find(|(p, _)| p == path)
            .unwrap_or_else(|| panic!("{path} isn't made: {made:?}"))
            .1;
        let said = b.problems.iter().chain(&b.notes).any(|t| {
            t.contains(&id.to_string()) || t.contains("subvolume ID") || t.contains("subvolid")
        });
        if got != id && !said {
            wrong.push(format!(
                "{path}: source ID {id}, made as {got}, with no problem or note"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}\nnotes: {:?}", b.notes);
}

// Audit cmds2 (2026-12-14): defects in the second half of commands.rs,
// each test failing until its defect is fixed.

fn corpus_json(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/corpus/{name}/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

/// `bios_mbr` with vda1's fstab line replaced by `line` (nothing, when
/// empty), and `mounts` and `backup_sources` as the dump records them.
fn bios_mbr_vda1(line: &str, data_at: Option<&str>) -> String {
    let boot = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    let mut mounts = vec![r#"{"target": "/", "source": "/dev/vda3", "device": "vda3", "fstype": "btrfs", "root": "/@rootfs", "options": "rw,relatime", "super_options": "rw,subvol=/@rootfs"}"#.to_string()];
    let mut sources = vec![r#"{"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "@rootfs"}"#.to_string()];
    if let Some(at) = data_at {
        mounts.push(format!(
            r#"{{"target": "{at}", "source": "/dev/vda1", "device": "vda1", "fstype": "ext4", "root": "/", "options": "rw,relatime", "super_options": "rw"}}"#
        ));
        sources.push(format!(
            r#"{{"path": "{at}", "from": "{at}", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null}}"#
        ));
    }
    let j = sample::bios_mbr();
    assert!(j.contains(boot) && j.contains(r#""mounts": [],"#));
    j.replace(boot, line).replace(
        r#""mounts": [],"#,
        &format!(
            r#""mounts": [{}], "backup_sources": [{}],"#,
            mounts.join(", "),
            sources.join(", ")
        ),
    )
}

/// cmds2-1: a filesystem the source mounted without an fstab line (Proxmox
/// VE's directory storage is a mnt-pve-NAME.mount unit) is in the backup's
/// tree (`backup_sources`), and format makes it, so the mount stage must mount
/// it (or load must refuse).  Else the restore writes its files into the
/// parent filesystem, and the unit mounts the empty one over them at boot.
#[test]
fn a_filesystem_mounted_without_an_fstab_line_is_mounted_for_the_restore() {
    let j = bios_mbr_vda1("", Some("/mnt/pve/data"));
    let b = built_from(&j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
    // The premise: its filesystem is made anew.
    let f = text(b.stage(Stage::Format));
    assert!(
        f.lines()
            .any(|l| l.starts_with("mke2fs ") && l.contains(" /dev/vdb1 ")),
        "{f}"
    );
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains(" /dev/vdb1 /mnt/bko-target/mnt/pve/data\n")
            || b.problems.iter().any(|p| p.contains("/mnt/pve/data")),
        "vda1 is made but never mounted, so /mnt/pve/data's files are restored into /\nmount stage:\n{m}problems: {:?}\nnotes: {:?}",
        b.problems,
        b.notes
    );
}

/// cmds2-2: Secure Boot on and no shim: the loader on the restored ESP is
/// signed with the owner's own keys (`sbctl sign -s`), and grub-install
/// writes an unsigned one over it, which the firmware won't start.  Load
/// must leave it, sign it again, or refuse (as it does for Gentoo).
#[test]
#[ignore = "cmds2-2: an owner-key-signed loader is replaced by an unsigned one"]
fn an_own_key_signed_loader_is_not_replaced_by_an_unsigned_one() {
    let j = corpus_json("endeavouros-grub");
    assert!(j.contains(r#""secure_boot": null,"#) && j.contains(r#""via_shim": false"#));
    let j = j
        .replace(r#""secure_boot": null,"#, r#""secure_boot": true,"#)
        .replacen(r#""id": "endeavouros""#, r#""id": "arch""#, 1);
    let b = built_from(&j, &[]);
    let bt = text(b.stage(Stage::Boot));
    let overwritten = bt
        .lines()
        .any(|l| l.contains("grub-install ") && l.contains("--target=x86_64-efi"));
    assert!(
        !overwritten
            || bt.contains("sbctl sign")
            || bt.contains("sbsign ")
            || !b.problems.is_empty(),
        "Secure Boot with own keys: an unsigned GRUB is written over the signed one, with no problem\nboot stage:\n{bt}problems: {:?}\nnotes: {:?}",
        b.problems,
        b.notes
    );
}

/// cmds2-3: a GPT disk that boots both ways (an ESP, and GRUB's core in a
/// BIOS boot partition), dumped under UEFI: the partition stage blanks the
/// disk's start, so the boot stage must write the i386-pc boot code again,
/// as it does for `AnduinOS` (`anduinos_bios_install_too`).  The generic UEFI
/// GRUB arm (Debian) and the /boot/grub2 through-shim one (Fedora).
#[test]
#[ignore = "cmds2-3: a UEFI+BIOS disk gets no BIOS boot code back"]
fn a_disk_that_boots_by_bios_too_gets_its_bios_boot_code_back() {
    let mut lost = Vec::new();
    for (name, at, sectors, install) in [
        ("debian13-hostile", 16_517_120u64, 2048u64, "grub-install"),
        ("fedora44-uefi", 33_552_384, 2015, "grub2-install"),
    ] {
        let mut v = crate::json::parse(&corpus_json(name)).unwrap();
        let disk = v.at_mut(&["storage", "disks", "0"]).unwrap();
        let parts = disk
            .get_mut("partitions")
            .and_then(Value::as_array_mut)
            .unwrap();
        let n = parts.len() + 1;
        parts.push(
            crate::json::parse(&format!(
                r#"{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "start_lba": {at}, "end_lba": {}, "sectors": {sectors}, "start_bytes": {}, "size_bytes": {}, "type": "21686148-6449-6e6f-744e-656564454649", "type_name": "BIOS boot", "uuid": "bc000000-0000-4000-8000-0000000000bb", "partlabel": "bios", "attributes": "0x0000000000000000", "attribute_flags": [], "links": [], "holders": [], "mounted_at": [], "content": null}}"#,
                at + sectors - 1,
                at * 512,
                sectors * 512
            ))
            .unwrap(),
        );
        disk.put(
            "boot_code",
            crate::json::parse(&format!(
                r#"{{"kind": "grub2", "first_bytes": "eb639000000000000000000000000000", "grub_core_lba": {at}, "grub_boot_drive": "0xff", "grub_core_present": true, "grub_core_in": "partition"}}"#
            ))
            .unwrap(),
        );
        v.at_mut(&["boot", "grub"]).unwrap().put(
            "installed_platforms",
            Value::Arr(vec![Value::from("i386-pc"), Value::from("x86_64-efi")]),
        );
        let b = built_from(&v.compact(), &[]);
        let bt = text(b.stage(Stage::Boot));
        // The premise: the partition table has the BIOS boot partition.
        let pt = text(b.stage(Stage::Partition));
        assert!(
            pt.to_ascii_uppercase()
                .contains("21686148-6449-6E6F-744E-656564454649"),
            "{name}: {pt}"
        );
        let bios = bt.lines().any(|l| {
            l.contains(install) && l.contains("--target=i386-pc") && l.ends_with(" /dev/vdb")
        });
        if !bios && b.problems.is_empty() {
            lost.push(format!(
                "{name}: no {install} --target=i386-pc and no problem\nboot stage:\n{bt}notes: {:?}",
                b.notes
            ));
        }
    }
    assert!(lost.is_empty(), "{}", lost.join("\n"));
}

/// `corpus_json(name)` with a BIOS boot partition added to its first disk
/// at AT (SECTORS long), and the disk's boot code GRUB's with its core
/// there (CORE) or not found there.
fn with_bios_boot(name: &str, at: u64, sectors: u64, core: bool) -> String {
    let mut v = crate::json::parse(&corpus_json(name)).unwrap();
    let disk = v.at_mut(&["storage", "disks", "0"]).unwrap();
    let parts = disk
        .get_mut("partitions")
        .and_then(Value::as_array_mut)
        .unwrap();
    let n = parts.len() + 1;
    parts.push(
        crate::json::parse(&format!(
            r#"{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "start_lba": {at}, "end_lba": {}, "sectors": {sectors}, "start_bytes": {}, "size_bytes": {}, "type": "21686148-6449-6e6f-744e-656564454649", "type_name": "BIOS boot", "uuid": "bc000000-0000-4000-8000-0000000000bb", "partlabel": "bios", "attributes": "0x0000000000000000", "attribute_flags": [], "links": [], "holders": [], "mounted_at": [], "content": null}}"#,
            at + sectors - 1,
            at * 512,
            sectors * 512
        ))
        .unwrap(),
    );
    disk.put(
        "boot_code",
        crate::json::parse(&format!(
            r#"{{"kind": "grub2", "first_bytes": "eb639000000000000000000000000000", "grub_core_lba": {at}, "grub_boot_drive": "0xff", "grub_core_present": {core}, "grub_core_in": "partition"}}"#
        ))
        .unwrap(),
    );
    v.compact()
}

/// Every stage's commands, as the plan shows them.
fn all_stages(b: &Built) -> String {
    [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Restore,
        Stage::Boot,
        Stage::Close,
    ]
    .iter()
    .map(|st| text(b.stage(*st)))
    .collect()
}

/// cmds2-3, B5 (option 3): a UEFI disk that boots by BIOS too (GRUB's core
/// in its BIOS boot partition), restored by an arm that writes no BIOS
/// GRUB (Debian's generic UEFI GRUB, Fedora's through shim), gets a
/// WARNING that it boots by UEFI only and how to install GRUB for BIOS by
/// hand; nothing a stage runs changes.  A BIOS boot partition with no core
/// in the dump, an arm that writes the BIOS GRUB (`AnduinOS`, the
/// transactional one, `TrueNAS`) and a BIOS source get none.
#[test]
fn a_disk_that_boots_by_bios_too_is_warned_of_when_its_bios_code_isnt_written() {
    for (name, at, sectors, tool) in [
        ("debian13-hostile", 16_517_120u64, 2048u64, "grub-install"),
        ("fedora44-uefi", 33_552_384, 2015, "grub2-install"),
    ] {
        let b = built_from(&with_bios_boot(name, at, sectors, true), &[]);
        let warned: Vec<&String> = b.notes.iter().filter(|n| n.contains("boots by BIOS too")).collect();
        assert_eq!(warned.len(), 1, "{name}: {:#?}", b.notes);
        let n = warned[0];
        assert!(
            n.starts_with("WARNING: vda boots by BIOS too (GRUB's core is in its BIOS boot partition, vda")
                && n.contains("this restore writes no BIOS boot code, so /dev/vdb boots by UEFI only")
                && n.contains(&format!("`{tool} --target=i386-pc /dev/vdb` in a chroot of the restored system")),
            "{name}: {n}"
        );
        let none = built_from(&with_bios_boot(name, at, sectors, false), &[]);
        assert!(!none.notes.iter().any(|n| n.contains("boots by BIOS too")), "{name}: {:#?}", none.notes);
        assert_eq!(all_stages(&b), all_stages(&none), "{name}");
        assert_eq!(b.problems, none.problems, "{name}");
    }
    for name in ["anduinos2", "microos", "truenas25", "rocky10-lvm"] {
        let b = built_from(&corpus_json(name), &[]);
        assert!(
            !b.notes.iter().any(|n| n.contains("boots by BIOS too")),
            "{name}: {:#?}",
            b.notes
        );
    }
}

/// cmds2-4: the source's grub.cfg had an entry os-prober made (Windows on
/// another disk, `GRUB_DISABLE_OS_PROBER=false`).  The boot stage's grub.cfg
/// commands, run over a fake target whose grub-mkconfig adds what os-prober
/// finds: the entry must still be there afterwards, or a note must say it
/// is gone.
#[test]
#[ignore = "cmds2-4: an os-prober grub.cfg entry is lost unsaid"]
fn an_os_prober_entry_is_kept_or_its_loss_is_said() {
    let t = crate::testutil::TempDir::new("grub-other-system");
    let (root, tmp) = (t.path().join("target"), t.path().join("tmp"));
    let grub = r#""grub": {"debconf""#;
    let j = sample::bios_mbr();
    assert!(j.contains(grub));
    let j = j
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "ubuntu", "version_id": "24.04""#,
        )
        .replace(
            grub,
            r#""grub": {"default_grub": {"GRUB_DISABLE_OS_PROBER": "false"}, "grub_cfg": {"entries": ["Ubuntu", "Windows 10 (on /dev/sdb1)"]}, "debconf""#,
        );
    let b = built_from(&j, &["--target", root.to_str().unwrap()]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);

    // The restored tree.  os-prober finds the Windows disk, which is intact.
    std::fs::create_dir_all(root.join("boot/grub")).unwrap();
    let cfg = root.join("boot/grub/grub.cfg");
    std::fs::write(
        &cfg,
        "menuentry 'Ubuntu' {}\nmenuentry 'Windows 10 (on /dev/sdb1)' {}\n",
    )
    .unwrap();
    // Run by sh (below), so plain files do.
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::write(
        root.join("usr/bin/os-prober"),
        "echo '/dev/sdb1:Windows 10:Windows:chain'\n",
    )
    .unwrap();
    std::fs::write(root.join("usr/bin/true"), "exit 0\n").unwrap();
    // mount --bind and umount as a copy over and back; chroot runs only
    // grub.cfg's maker, which lists what the tree's os-prober prints.
    let bin = fakes(
        t.path(),
        &[
            (
                "mount",
                "[ \"$1\" = --bind ] || exit 0\nmv \"$3\" \"$3.covered\" && cp -p \"$2\" \"$3\"".into(),
            ),
            (
                "umount",
                "[ ! -e \"$1.covered\" ] || mv \"$1.covered\" \"$1\"".into(),
            ),
            (
                "grep",
                "[ \"$3\" = /proc/self/mountinfo ] || PATH=/usr/bin:/bin exec grep \"$@\"\np=${2# }; [ -e \"${p% }.covered\" ]".into(),
            ),
            (
                "chroot",
                "r=$1; shift\ncase \"$*\" in *update-grub*|*grub-mkconfig*) ;; *) exit 0 ;; esac\n{ echo \"menuentry 'Ubuntu' {}\"; sh \"$r/usr/bin/os-prober\" | while IFS=: read -r dev name rest; do echo \"menuentry '$name (on $dev)' {}\"; done; } >\"$r/boot/grub/grub.cfg\"".into(),
            ),
        ],
    );
    let sh = |script: &str| {
        let o = run_script(script, &bin, &root, &tmp, None);
        assert!(
            o.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    // The fake's control: with os-prober in place the entry is made.
    sh("chroot \"$R\" env LANG=C update-grub");
    assert!(
        std::fs::read_to_string(&cfg)
            .unwrap()
            .contains("Windows 10")
    );

    let cmds: Vec<String> = b
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .filter(|c| {
            ["os-prober", "update-grub", "grub-mkconfig", "grub.cfg"]
                .iter()
                .any(|w| c.contains(w))
        })
        .collect();
    assert!(!cmds.is_empty());
    for c in &cmds {
        sh(c);
    }
    let got = std::fs::read_to_string(&cfg).unwrap();
    let said = b
        .notes
        .iter()
        .any(|n| n.contains("os-prober") || n.contains("Windows"));
    assert!(
        got.contains("Windows 10") || said,
        "the Windows entry is gone from grub.cfg and no note says so\ngrub.cfg:\n{got}commands:\n{}notes: {:?}",
        cmds.concat(),
        b.notes
    );
}

/// cmds2-5: a boot stage that failed after the chroot's LVM rewrote
/// system.devices (grub2-mkconfig, efibootmgr) is run again whole (exec.rs
/// skips only key steps): the file put back at its end must still be the
/// restored one, not the rewritten one saved by the second run.
#[test]
fn lvm_devices_file_is_the_restored_one_after_a_boot_stage_run_again() {
    let t = crate::testutil::TempDir::new("lvm-again");
    let (root, run, tmp) = (
        t.path().join("target"),
        t.path().join("run"),
        t.path().join("tmp"),
    );
    let b = built_from(
        &corpus_json("rocky10-lvm"),
        &["--target", root.to_str().unwrap()],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // The boot stage's scripts over the saved copy, RUN_DIR under the test's.
    let saved = format!("{}/lvm-devices", RUN_DIR);
    let cmds: Vec<String> = b
        .stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.len() == 3 && c.argv[2].contains(&saved))
        .map(|c| c.argv[2].replace(RUN_DIR, run.to_str().unwrap()))
        .collect();
    // The save (first) and the put-back (last).
    assert!(cmds.len() >= 2, "{cmds:?}");
    let (back, before) = cmds.split_last().unwrap();

    std::fs::create_dir_all(root.join("etc/lvm/devices")).unwrap();
    std::fs::create_dir_all(&run).unwrap();
    let devices = root.join("etc/lvm/devices/system.devices");
    let bin = fakes(t.path(), &[]);
    let sh = |script: &str| {
        let o = run_script(script, &bin, &root, &tmp, None);
        assert!(
            o.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    let restored = "IDTYPE=sys_wwid IDNAME=source-disk DEVNAME=/dev/vda3\n";
    let rescue = "IDTYPE=devname IDNAME=/dev/vdb3 DEVNAME=/dev/vdb3\n";
    // The chroot's LVM, between the save and the put-back.
    let lvm = || std::fs::write(&devices, rescue).unwrap();

    // The control: a run that goes through.
    std::fs::write(&devices, restored).unwrap();
    before.iter().for_each(|c| sh(c));
    lvm();
    sh(back);
    assert_eq!(std::fs::read_to_string(&devices).unwrap(), restored);

    // A run that fails before the put-back, then Try again.
    std::fs::remove_dir_all(&run).unwrap();
    std::fs::create_dir_all(&run).unwrap();
    before.iter().for_each(|c| sh(c));
    lvm();
    before.iter().for_each(|c| sh(c));
    lvm();
    sh(back);
    assert_eq!(
        std::fs::read_to_string(&devices).unwrap(),
        restored,
        "the second run saved the rewritten system.devices and put it back"
    );
}

/// cmds2-6: debconf names only disk 1, and grub-install was run on disk 2 of
/// the md RAID1 by hand (ubuntu26-zfsmirror: /boot is md0 over both disks,
/// GRUB's boot.img and core in both MBRs).  The partition stage blanks disk
/// 2's MBR: it must get boot code again, or a note must say it gets none.
#[test]
fn a_mirror_disk_that_held_grub_but_debconf_omits_is_not_left_blank_unsaid() {
    let j = zfsmirror_json();
    let both = r#""grub-pc/install_devices": "/dev/vda, /dev/vdb""#;
    assert!(j.contains(both));
    let j = j.replace(both, r#""grub-pc/install_devices": "/dev/vda""#);
    let v = crate::json::parse(&j).unwrap();
    assert_eq!(
        v.at(&["storage", "disks", "1", "boot_code", "grub_core_present"]),
        Some(&Value::Bool(true))
    );
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let got = bios_grub_targets(&b);
    let said = b.notes.iter().any(|n| {
        (n.contains("vdb") || n.contains("/dev/sdr"))
            && (n.contains("GRUB") || n.contains("boot code"))
    });
    assert!(
        got.iter().any(|d| d == "/dev/sdr") || said,
        "disk 2 gets no BIOS boot code and no note says so: grub-install on {got:?}\nnotes: {:?}",
        b.notes
    );
}

/// cmds2-7: a noauto fstab filesystem that wasn't mounted when the source
/// was dumped is not in the backup; what the backup has under its mount
/// point are /'s own files.  Mounting it for the restore puts them on it,
/// hidden from the restored system, which doesn't mount it.
#[test]
fn an_unmounted_noauto_filesystem_is_not_mounted_for_the_restore() {
    let line = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/mnt/backup", "type": "ext4", "options": "noauto", "freq": 0, "passno": 0, "resolves_to": "vda1"},"#;
    let at = " /dev/vdb1 /mnt/bko-target/mnt/backup\n";
    // The control: mounted when dumped, it is in the backup, and is mounted.
    let b = built_from(&bios_mbr_vda1(line, Some("/mnt/backup")), &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        b.problems.is_empty() && m.contains(at),
        "{m}{:?}",
        b.problems
    );
    let b = built_from(&bios_mbr_vda1(line, None), &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        !m.contains(at),
        "the unmounted noauto filesystem is mounted over /'s own /mnt/backup, whose files the restore then puts on it\nmount stage:\n{m}problems: {:?}\nnotes: {:?}",
        b.problems,
        b.notes
    );
}

// cmds2-1 and cmds2-7's fixes (load/unlisted.rs), beyond the audit's tests.

/// A mount of the source's: (target, device, fstype, root, options,
/// `super_options`, subvol).
type SrcMount<'a> = (&'a str, &'a str, &'a str, &'a str, &'a str, &'a str, Option<&'a str>);

/// `bios_mbr` without vda1's fstab line, with the source's mounts at / and
/// at each of ON as the dump records them, each one a backup source too.
fn bios_mbr_unlisted(on: &[SrcMount<'_>]) -> String {
    let boot = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    let mut mounts = vec![r#"{"target": "/", "source": "/dev/vda3", "device": "vda3", "fstype": "btrfs", "root": "/@rootfs", "options": "rw,relatime", "super_options": "rw,subvol=/@rootfs"}"#.to_string()];
    let mut sources = vec![r#"{"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "@rootfs"}"#.to_string()];
    for (at, dev, ty, root, o, so, sv) in on {
        mounts.push(format!(
            r#"{{"target": "{at}", "source": "/dev/{dev}", "device": "{dev}", "fstype": "{ty}", "root": "{root}", "options": "{o}", "super_options": "{so}"}}"#
        ));
        let sv = sv.map_or_else(|| "null".to_string(), |v| format!("\"{v}\""));
        sources.push(format!(
            r#"{{"path": "{at}", "from": "{at}", "device": "{dev}", "fstype": "{ty}", "source": "/dev/{dev}", "subvol": {sv}}}"#
        ));
    }
    let j = sample::bios_mbr();
    assert!(j.contains(boot) && j.contains(r#""mounts": [],"#));
    j.replace(boot, "").replace(
        r#""mounts": [],"#,
        &format!(
            r#""mounts": [{}], "backup_sources": [{}],"#,
            mounts.join(", "),
            sources.join(", ")
        ),
    )
}

/// vda1 made a vfat (the sample's is an ext4).
fn vda1_vfat(j: &str) -> String {
    let ext4 = r#"{"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": null,"#;
    let start = j.find(ext4).unwrap();
    let end = start + j[start..].find("\"blocks\": 244224}").unwrap() + "\"blocks\": 244224}".len();
    format!(
        "{}{}{}",
        &j[..start],
        r#"{"type": "vfat", "usage": "filesystem", "uuid": "1A2B-3C4D", "label": null, "version": "FAT32"}"#,
        &j[end..]
    )
}

/// The sample with btrfs subvolumes @nasv (on a noauto fstab line at
/// /mnt/nasv, not mounted when the source was dumped), a read-only
/// snapshot of it at the top level and one nested in it; with TOP, the top
/// level mounted at /mnt/btr_pool by an fstab line, a backup source.
fn btrfs_noauto_subvol(top: bool) -> String {
    let pool = ("/mnt/btr_pool", "vda3", "btrfs", "/", "rw,relatime", "rw,space_cache=v2,subvolid=5,subvol=/", Some("/"));
    let on: Vec<SrcMount<'_>> = if top { vec![pool] } else { vec![] };
    let nasv = "423e17ca-b86e-4147-8a7a-d8e7ec7f71aa";
    let mut fstab = String::from(
        r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/mnt/nasv", "type": "btrfs", "options": "noauto,subvol=@nasv", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#,
    );
    if top {
        fstab += r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/mnt/btr_pool", "type": "btrfs", "options": "subvolid=5", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#;
    }
    let root = r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#;
    let j = bios_mbr_unlisted(&on);
    assert!(j.contains(root));
    j.replace(root, &format!("{root}{fstab}")).replace(
        r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
        &format!(
            r#""subvolumes": [{{"id": 256, "gen": 86, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "uuid": "e3af679a-2461-d144-86b0-1f6a6e42200f", "properties": {{"compression": "zstd"}}}},
              {{"id": 257, "gen": 85, "top_level": 5, "path": "<FS_TREE>/@nasv", "readonly": false, "uuid": "{nasv}"}},
              {{"id": 258, "gen": 84, "top_level": 5, "path": "<FS_TREE>/@nasv-snap1", "readonly": true, "uuid": "507271af-6a86-a841-a4f4-8dce97546ae7", "parent_uuid": "{nasv}"}},
              {{"id": 259, "gen": 85, "top_level": 257, "path": "<FS_TREE>/@nasv/.snaps/s1", "readonly": true, "uuid": "0bb5b7f7-2992-624f-b78e-c9cce9a2650d", "parent_uuid": "{nasv}"}}],"#
        ),
    )
}

/// A btrfs subvolume on a noauto fstab line the source hadn't mounted is
/// in the backup all the same when another mount shows it: the top level
/// at /mnt/btr_pool holds it at /mnt/btr_pool/@nasv.  It is restored from
/// there, not left out as an alias of a mount the restore doesn't make
/// (that dropped its only copy: 0 of 22 files on a VM), and so are its
/// snapshots, from the paths the backup has.  /mnt/nasv isn't
/// mounted (cmds2-7), and the note says where its files come from.  With
/// no such mount, it is made empty and the note says so, as before.
#[test]
fn a_noauto_btrfs_subvolume_shown_by_the_top_level_is_restored_from_there() {
    let repo = ["--repo", "/r", "--password-file", "/k/pw"];
    let b = built_from(&btrfs_noauto_subvol(true), &repo);
    let m = text(b.stage(Stage::Mount));
    let r = text(b.stage(Stage::Restore));
    assert!(
        m.contains(" /dev/vdb3 /mnt/bko-target/mnt/btr_pool\n") && !m.contains("/mnt/nasv"),
        "{m}"
    );
    // Nothing of /mnt/btr_pool/@nasv is left out, its nested snapshot
    // included: with @nasv not mounted for the restore, nothing is made
    // before them to snapshot, and they come back as full copies, as any
    // snapshot of an unmounted subvolume does.
    assert!(!r.contains("!/mnt/btr_pool/@nasv"), "{r}");
    assert!(!r.contains("/mnt/nasv"), "{r}");
    for p in ["@nasv-snap1", "@nasv/.snaps/s1"] {
        assert!(
            b.notes.iter().any(|n| n.contains(&format!("{p}: nothing restored before it to make it from, so it is restored as a full copy"))),
            "{p}: {:?}",
            b.notes
        );
    }
    let notes: Vec<&String> = b.notes.iter().filter(|n| n.contains("/mnt/nasv")).collect();
    assert_eq!(notes.len(), 1, "{:?}", b.notes);
    assert!(
        notes[0].contains("its files come back through /mnt/btr_pool/@nasv")
            && !notes[0].contains("has none of its files"),
        "{}",
        notes[0]
    );
    // No mount shows it: not in the backup, made empty, and said so.
    let b = built_from(&btrfs_noauto_subvol(false), &repo);
    let m = text(b.stage(Stage::Mount));
    assert!(!m.contains("/mnt/nasv"), "{m}");
    let notes: Vec<&String> = b.notes.iter().filter(|n| n.contains("/mnt/nasv")).collect();
    assert_eq!(notes.len(), 1, "{:?}", b.notes);
    assert!(notes[0].contains("the backup has none of its files"), "{}", notes[0]);
    // The general note names its snapshots, not @nasv again (the noauto
    // line's note says it's made empty).
    assert!(b.notes.iter().any(|n| n.ends_with("made empty, the backup having none of their files (mounted nowhere, and no mount of the backup's shows them): @nasv-snap1, @nasv/.snaps/s1")), "{:?}", b.notes);
}

/// A btrfs subvolume and a vfat mounted with no fstab line are mounted as
/// the source had them: the subvolume by its `subvol=` (not the source's
/// `subvolid=`, which the new btrfs needn't give it) with the source's
/// compression; the vfat with the source's options, whose codepage,
/// iocharset and shortname decide the names written.  A note says so.
#[test]
fn an_unlisted_mount_takes_the_sources_subvolume_and_options() {
    let j = bios_mbr_unlisted(&[
        (
            "/srv/data",
            "vda3",
            "btrfs",
            "/@data",
            "rw,noatime",
            "rw,compress=zstd:3,ssd,space_cache=v2,subvolid=257,subvol=/@data",
            Some("@data"),
        ),
        (
            "/srv/fat",
            "vda1",
            "vfat",
            "/",
            "rw,relatime",
            "rw,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro",
            None,
        ),
    ])
    .replace(
        r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
        r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}, {"id": 257, "top_level": 5, "path": "<FS_TREE>/@data", "readonly": false}],"#,
    );
    let b = built_from(&vda1_vfat(&j), &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains(
            "\nmount -t btrfs -o subvol=/@data,compress=zstd:3 /dev/vdb3 /mnt/bko-target/srv/data\n"
        ),
        "{m}"
    );
    assert!(
        m.lines().any(|l| l.starts_with("mount -t vfat -o ")
            && l.contains("codepage=437,iocharset=ascii,shortname=mixed")
            && l.ends_with(" /dev/vdb1 /mnt/bko-target/srv/fat")),
        "{m}"
    );
    assert!(!m.contains("subvolid="), "{m}");
    for at in ["/srv/data", "/srv/fat"] {
        assert!(
            b.notes
                .iter()
                .any(|n| n.contains(at) && n.contains("fstab has no line")),
            "{at}: {:?}",
            b.notes
        );
    }
}

/// What the mount stage can't mount as the source had it, with no fstab
/// line, isn't mounted, and a note says where its files go: a directory
/// of a filesystem bound there (its root isn't the filesystem's), any
/// such mount on an ostree system.  A running dump's gpt-auto ESP at /efi
/// is mounted there, so that its files go back on it (the user's "fix
/// it" of 2026-12-15, a077652e; load/unlisted.rs's module doc).
#[test]
fn an_unlisted_mount_load_cannot_make_as_the_source_had_it_is_said() {
    let said = |b: &Built, at: &str, what: &str| {
        let m = text(b.stage(Stage::Mount));
        assert!(!m.contains(&format!("/mnt/bko-target{at}\n")), "{m}");
        assert!(
            b.notes.iter().any(|n| n.contains(at) && n.contains(what)),
            "{at}: no note says {what:?}: {:?}",
            b.notes
        );
    };
    // A directory of vda1, bound at /srv/sub.
    let j = bios_mbr_unlisted(&[("/srv/sub", "vda1", "ext4", "/sub", "rw", "rw", None)]);
    said(&built_from(&j, &[]), "/srv/sub", "filesystem below");
    // A running dump's ESP at /efi, gpt-auto's.
    let j = vda1_vfat(&bios_mbr_unlisted(&[(
        "/efi",
        "vda1",
        "vfat",
        "/",
        "rw,relatime",
        "rw,fmask=0077,dmask=0077",
        None,
    )]))
    .replace(
        r#""efi": null,"#,
        r#""efi": null, "esps": [{"device": "vda1", "mounted_at": "/efi"}],"#,
    );
    let b = built_from(&j, &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.lines().any(|l| l.starts_with("mount -t vfat ") && l.ends_with(" /dev/vdb1 /mnt/bko-target/efi")),
        "{m}"
    );
    assert!(
        b.notes.iter().any(|n| n.contains("/efi") && n.contains("fstab has no line")),
        "{:?}",
        b.notes
    );
    // ostree: fstab's lines only.
    let j = bios_mbr_unlisted(&[("/srv/data", "vda1", "ext4", "/", "rw", "rw", None)])
        .replace(r#""efi": null,"#, r#""efi": null, "ostree": {},"#);
    said(&built_from(&j, &[]), "/srv/data", "ostree");
}

/// The btrfs top level mounted with no fstab line (at /mnt/top), by
/// subvolid=5 (load/unlisted.rs `unlisted_options`): the shared
/// snapshots' and aliases' plan knows the mount stage mounts it, so the
/// restore leaves out the root's subvolume seen again under it, as it does
/// when an fstab line mounts it there.
#[test]
fn an_unlisted_btrfs_mount_is_in_the_btrfs_plan() {
    let unit = bios_mbr_unlisted(&[(
        "/mnt/top",
        "vda3",
        "btrfs",
        "/",
        "rw,relatime",
        "rw,space_cache=v2,subvolid=5,subvol=/",
        Some("/"),
    )]);
    let line = r#"{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "/mnt/top", "type": "btrfs", "options": "subvol=/", "freq": 0, "passno": 0, "resolves_to": "vda3"},"#;
    let fstab = unit.replace(r#""fstab": ["#, &format!(r#""fstab": [{line}"#));
    let opts = ["--repo", "/srv/repo", "--password-file", "/run/pw"];
    let (u, f) = (built_from(&unit, &opts), built_from(&fstab, &opts));
    assert!(
        u.problems.is_empty() && f.problems.is_empty(),
        "{:?} {:?}",
        u.problems,
        f.problems
    );
    let mu = text(u.stage(Stage::Mount));
    assert!(
        mu.contains("\nmount -t btrfs -o subvolid=5 /dev/vdb3 /mnt/bko-target/mnt/top\n"),
        "{mu}"
    );
    let (ru, rf) = (text(u.stage(Stage::Restore)), text(f.stage(Stage::Restore)));
    assert!(
        rf.contains("/mnt/top/@rootfs"),
        "the control leaves out no alias:\n{rf}"
    );
    assert_eq!(ru, rf);
}

/// The noauto lines that are mounted for the restore all the same: /boot,
/// which the boot stage writes (a note says the backup has none of its
/// files); an x-systemd.automount line (the restored system mounts it at
/// the first access); one the source had mounted, though the backup
/// sources don't list it; and any, in a dump without backup sources (an
/// older one, which can't tell).
#[test]
fn the_noauto_lines_still_mounted_for_the_restore() {
    let line = |at: &str, o: &str| {
        format!(
            r#"{{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "{at}", "type": "ext4", "options": "{o}", "freq": 0, "passno": 0, "resolves_to": "vda1"}},"#
        )
    };
    let mounted = |j: &str, at: &str| {
        let b = built_from(j, &[]);
        let m = text(b.stage(Stage::Mount));
        assert!(
            m.contains(&format!(" /dev/vdb1 /mnt/bko-target{at}\n")),
            "{at}: {m}{:?}",
            b.problems
        );
        b
    };
    let b = mounted(
        &bios_mbr_vda1(&line("/boot", "defaults,noauto"), None),
        "/boot",
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("/boot") && n.contains("none of its files")),
        "{:?}",
        b.notes
    );
    let b = mounted(
        &bios_mbr_vda1(&line("/mnt/auto", "noauto,x-systemd.automount"), None),
        "/mnt/auto",
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("noauto")),
        "{:?}",
        b.notes
    );
    // Mounted when dumped, but not a backup source (--only-disk's way).
    let j = bios_mbr_vda1(&line("/mnt/backup", "noauto"), Some("/mnt/backup")).replace(
        r#", {"path": "/mnt/backup", "from": "/mnt/backup", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null}"#,
        "",
    );
    assert!(!j.contains(r#""path": "/mnt/backup""#));
    mounted(&j, "/mnt/backup");
    // No backup sources at all.
    let j = sample::bios_mbr().replace(
        r#""options": "defaults", "freq": 0, "passno": 2"#,
        r#""options": "noauto", "freq": 0, "passno": 2"#,
    );
    assert!(j.contains(r#""options": "noauto""#) && !j.contains("backup_sources"));
    mounted(&j, "/boot");
}

/// The unmounted noauto line that isn't mounted (the audit's test): a note
/// says it comes back empty, and that what the backup has under it is the
/// filesystem below's.
#[test]
fn an_unmounted_noauto_line_left_unmounted_is_said() {
    let line = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/mnt/backup", "type": "ext4", "options": "noauto", "freq": 0, "passno": 0, "resolves_to": "vda1"},"#;
    let b = built_from(&bios_mbr_vda1(line, None), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(|n| n.contains("/mnt/backup")
            && n.contains("made empty and not mounted")
            && n.contains("filesystem below")),
        "{:?}",
        b.notes
    );
    // Still made (empty, as the source's had what the backup can't give).
    let f = text(b.stage(Stage::Format));
    assert!(
        f.lines()
            .any(|l| l.starts_with("mke2fs ") && l.contains(" /dev/vdb1 ")),
        "{f}"
    );
}

/// A subvolume `home` left in a btrfs whose top level is /, mounted at
/// /mnt/oldhome, while another file system (ext4) is mounted at /home, or
/// below it: the backup holds that file system's files at those paths, so
/// the restore must not leave them out as an alias's (btrfs-snapshots.md
/// "Words", Alias: "no mount covers that path"; compare.py's
/// `btrfs_aliases()` counts every mount).
#[test]
fn another_file_systems_files_on_an_alias_path_are_restored() {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    let top_level_root = sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/home", "readonly": false}],"#,
        )
        .replace(
            &format!(r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#),
            &format!(
                r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
                   {{"spec": "UUID={fs}", "file": "/mnt/oldhome", "type": "btrfs", "options": "subvol=home", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        );
    let built = |j: &str| {
        let b = built_from(j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        b
    };
    // Control: nothing else on /home, so the top level does show the
    // subvolume there again, and it is left out.
    let r = text(built(&top_level_root).stage(Stage::Restore));
    assert!(r.contains("\n!/home/**\n"), "{r}");

    let mut lost = Vec::new();
    // vda1 (ext4) at /home, then below it.
    for at in ["/home", "/home/data"] {
        let b = built(&top_level_root.replace(
            r#""file": "/boot", "type": "ext4""#,
            &format!(r#""file": "{at}", "type": "ext4""#),
        ));
        // The ext4 is mounted there before the restore, which fills it.
        let m = text(b.stage(Stage::Mount));
        assert!(
            m.contains(&format!("/dev/vdb1 /mnt/bko-target{at}\n")),
            "{m}"
        );
        let r = text(b.stage(Stage::Restore));
        if r.contains("\n!/home/**\n") && !r.contains(&format!("\n{at}/**\n")) {
            lost.push(format!(
                "the ext4 mounted at {at} is left out of the restore (!/home/**):\n{r}"
            ));
        }
    }
    assert!(lost.is_empty(), "{}", lost.join("\n"));
}

/// Try again and Go on run the restore stage again (`--only restore`) over
/// what a failed attempt left: its shared snapshots, and its placeholder
/// subvolumes where the source's IDs have a gap.  Tumbleweed's restore
/// stage up to the end of its shared snapshots, run by sh over a fake
/// btrfs (a list of its subvolumes, their inode 256) and archiver, whose
/// restore of the snapshot fails once (a dropped sftp connection).
#[test]
fn a_failed_shared_snapshot_restore_can_be_run_again() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/tumbleweed/src.json"
    ))
    .unwrap();
    // As dumped, and with snapshot 2 three IDs higher (snapshots deleted
    // since), so that placeholders burn 265 to 267.
    let gap = j.replace(r#""id": 265,"#, r#""id": 268,"#);
    assert_ne!(gap, j);
    let top = btrfs_top("bc000000-0000-4000-8000-000000000004");
    let exe = std::env::current_exe().unwrap().display().to_string();
    let mut broken = Vec::new();
    for (name, layout, placeholders) in [("as dumped", &j, 0), ("an ID gap", &gap, 3)] {
        let b = built_from(layout, &["--repo", "/srv/repo"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let cmds = b.stage(Stage::Restore);
        let end = cmds
            .iter()
            .position(|c| c.argv == ["umount", top.as_str()])
            .expect("the shared snapshots' umount");
        let stage = text(&cmds[..=end]);
        assert!(stage.contains("btrfs subvolume snapshot "), "{stage}");
        assert_eq!(
            stage
                .matches(&format!(
                    "btrfs subvolume create {top}/.bko-holt-placeholder-"
                ))
                .count(),
            placeholders,
            "{stage}"
        );

        let t = crate::testutil::TempDir::new("shared-rerun");
        let d = t.path().display().to_string();
        let tmp = t.path().join("tmp");
        let script = format!(
            "set -e\n{}",
            stage
                .replace(&exe, "bko-holt-fake")
                .replace(RUN_DIR, &format!("{d}/run"))
                .replace("/mnt/bko-target", &format!("{d}/target"))
        );
        let fs_top = std::path::PathBuf::from(top.replace(RUN_DIR, &format!("{d}/run")));
        let subvols = format!("{d}/subvolumes");
        std::fs::create_dir_all(t.path().join("target")).unwrap();
        // What format and the main restore leave: /.snapshots/2/snapshot an
        // empty plain directory.
        let fresh = || {
            let _ = std::fs::remove_dir_all(&fs_top);
            std::fs::create_dir_all(fs_top.join("@/.snapshots/1/snapshot/etc")).unwrap();
            std::fs::create_dir_all(fs_top.join("@/.snapshots/2/snapshot")).unwrap();
            std::fs::write(fs_top.join("@/.snapshots/1/snapshot/etc/hostname"), "x\n").unwrap();
            std::fs::write(fs_top.join("@/.snapshots/2/info.xml"), "<snapshot/>\n").unwrap();
            std::fs::write(
                &subvols,
                format!(
                    "{0}/@/.snapshots\n{0}/@/.snapshots/1/snapshot\n",
                    fs_top.display()
                ),
            )
            .unwrap();
        };
        let bin = fakes(
            t.path(),
            &[
                (
                    "btrfs",
                    format!(
                        r#"S={subvols}
isub() {{ grep -qxF -- "$1" "$S"; }}
there() {{ [ ! -e "$1" ] || {{ echo "ERROR: target path already exists: $1" >&2; exit 1; }}; }}
case "$1 $2" in
"subvolume create") there "$3"; mkdir "$3" && echo "$3" >>"$S" ;;
"subvolume snapshot") shift 2; [ "$1" != -r ] || shift
    to=$2; [ ! -d "$to" ] || to=$to/$(basename "$1")
    there "$to"; cp -a "$1" "$to" && echo "$to" >>"$S" ;;
"subvolume delete") shift 2
    for p; do
        case $p in -*) continue ;; esac
        isub "$p" || {{ echo "ERROR: Not a Btrfs subvolume: $p" >&2; exit 1; }}
        rm -rf -- "$p"; grep -vxF -- "$p" "$S" >"$S.new" || :; mv "$S.new" "$S"
    done ;;
"subvolume show") isub "$3" ;;
"inspect-internal rootid") echo 265 ;;
"subvolume sync"|"subvolume set-default"|"property "*|"quota "*|"qgroup "*) : ;;
*) echo "fake btrfs: unexpected: $*" >&2; exit 2 ;;
esac"#
                    ),
                ),
                (
                    "stat",
                    format!(
                        r#"[ "$1 $2" = "-c %i" ] || exec /usr/bin/stat "$@"
if grep -qxF -- "$3" {subvols}; then echo 256; else echo 999; fi"#
                    ),
                ),
                (
                    "rustic-bko",
                    format!(
                        r#"case " $* " in
*" restore --help "*) echo "--exact --clone-from --target-metadata"; exit 0 ;;
*" --exact "*) ;;
*) exit 0 ;;
esac
for to; do :; done
echo restored >"$to/restored" || exit 1
[ ! -e {d}/drop ] || {{ echo "sftp: connection lost" >&2; exit 1; }}"#
                    ),
                ),
                ("bko-holt-fake", String::new()),
                ("mount", String::new()),
                ("umount", String::new()),
            ],
        );
        let run = || run_script(&script, &bin, t.path(), &tmp, None);
        // Control: an attempt that nothing interrupts passes.
        fresh();
        let clean = run();
        assert!(
            clean.status.success(),
            "{name}: {}\n{script}",
            String::from_utf8_lossy(&clean.stderr)
        );
        fresh();
        std::fs::write(t.path().join("drop"), "").unwrap();
        let first = run();
        let err = String::from_utf8_lossy(&first.stderr).into_owned();
        assert!(
            !first.status.success() && err.contains("sftp: connection lost"),
            "{name}: the first attempt fails in the snapshot's restore: {err}\n{script}"
        );
        std::fs::remove_file(t.path().join("drop")).unwrap();
        let again = run();
        if !again.status.success() {
            broken.push(format!(
                "{name}: the restore stage run again fails: {}",
                String::from_utf8_lossy(&again.stderr)
            ));
        }
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// Audit meta-3, as the VM re-run found it: the restore stage run again
/// over a complete or a failed attempt (Go on after a reboot, Try again
/// after a dropped connection).  Tumbleweed's whole restore stage up to
/// the shared snapshots' umount, run by sh over a fake btrfs that keeps
/// what a real one would refuse: a read-only subvolume refuses the main
/// restore (chmod of its own directory) and writes; `subvolume show` gives
/// a snapshot's parent UUID; a qgroup or a membership made again is
/// EEXIST.  Run again, the stage passes, keeps the snapshot it made (its
/// ID), makes it exact from the backup again, and sets it read-only again;
/// a first run is as before.
#[test]
fn a_shared_snapshot_restore_run_again_keeps_and_remakes_the_snapshot() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/tumbleweed/src.json"
    ))
    .unwrap();
    let top = btrfs_top("bc000000-0000-4000-8000-000000000004");
    let exe = std::env::current_exe().unwrap().display().to_string();
    let b = built_from(&j, &["--repo", "/srv/repo"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let cmds = b.stage(Stage::Restore);
    let end = cmds
        .iter()
        .position(|c| c.argv == ["umount", top.as_str()])
        .expect("the shared snapshots' umount");
    let stage = text(&cmds[..=end]);
    // The read-only flag set at the end, the qgroups made.
    assert!(
        stage.contains(&format!(
            "btrfs property set -ts {top}/@/.snapshots/2/snapshot ro true"
        )),
        "{stage}"
    );
    assert!(stage.contains("qgroup create 1/0"), "{stage}");

    let t = crate::testutil::TempDir::new("shared-again");
    let d = t.path().display().to_string();
    let tmp = t.path().join("tmp");
    let script = format!(
        "set -e\n{}",
        stage
            .replace(&exe, "bko-holt-fake")
            .replace(RUN_DIR, &format!("{d}/run"))
            .replace("/mnt/bko-target", &format!("{d}/target"))
    );
    let fs_top = std::path::PathBuf::from(top.replace(RUN_DIR, &format!("{d}/run")));
    let snap = format!("{}/@/.snapshots/2/snapshot", fs_top.display());
    let (subvols, parents, ro, qg, log) = (
        format!("{d}/subvolumes"),
        format!("{d}/parents"),
        format!("{d}/ro"),
        format!("{d}/qgroups"),
        format!("{d}/log"),
    );
    std::fs::create_dir_all(t.path().join("target")).unwrap();
    // What format and the main restore leave on a first run.
    std::fs::create_dir_all(fs_top.join("@/.snapshots/1/snapshot/etc")).unwrap();
    std::fs::create_dir_all(&snap).unwrap();
    std::fs::write(fs_top.join("@/.snapshots/1/snapshot/etc/hostname"), "x\n").unwrap();
    std::fs::write(
        &subvols,
        format!(
            "{0}/@/.snapshots\n{0}/@/.snapshots/1/snapshot\n",
            fs_top.display()
        ),
    )
    .unwrap();
    for f in [&parents, &ro, &qg, &log] {
        std::fs::write(f, "").unwrap();
    }
    let bin = fakes(
        t.path(),
        &[
            (
                "btrfs",
                format!(
                    r#"S={subvols}
isub() {{ grep -qxF -- "$1" "$S"; }}
there() {{ [ ! -e "$1" ] || {{ echo "ERROR: Could not create subvolume: File exists" >&2; exit 1; }}; }}
echo "btrfs $*" >>{log}
case "$1 $2" in
"subvolume create") there "$3"; mkdir "$3" && echo "$3" >>"$S" ;;
"subvolume snapshot") shift 2; [ "$1" != -r ] || shift
    to=$2; [ ! -d "$to" ] || to=$to/$(basename "$1")
    there "$to"; cp -a "$1" "$to" && echo "$to" >>"$S" && echo "$to" >>{parents} ;;
"subvolume delete") shift 2
    for p; do
        case $p in -*) continue ;; esac
        isub "$p" || {{ echo "ERROR: Not a Btrfs subvolume: $p" >&2; exit 1; }}
        rm -rf -- "$p"; grep -vxF -- "$p" "$S" >"$S.new" || :; mv "$S.new" "$S"
    done ;;
"subvolume show") isub "$3" || exit 1
    if grep -qxF -- "$3" {parents}; then echo "	Parent UUID: 		3f2a0c4e-0000-4000-8000-000000000001"; else echo "	Parent UUID: 		-"; fi ;;
"property set") [ "$3" = -ts ] || exit 2
    grep -vxF -- "$4" {ro} >{ro}.new || :; mv {ro}.new {ro}
    [ "$6" != true ] || echo "$4" >>{ro} ;;
"qgroup create") if grep -qxF -- "$3" {qg}; then echo "ERROR: unable to create quota group: File exists" >&2; exit 1; fi
    echo "$3" >>{qg} ;;
"qgroup assign") if grep -qxF -- "$4 $5" {qg}; then echo "ERROR: unable to assign quota group: File exists" >&2; exit 1; fi
    echo "$4 $5" >>{qg} ;;
"inspect-internal rootid") echo 265 ;;
"subvolume sync"|"subvolume set-default"|"quota "*|"qgroup limit") : ;;
*) echo "fake btrfs: unexpected: $*" >&2; exit 2 ;;
esac"#
                ),
            ),
            (
                "stat",
                format!(
                    r#"[ "$1 $2" = "-c %i" ] || exec /usr/bin/stat "$@"
if grep -qxF -- "$3" {subvols}; then echo 256; else echo 999; fi"#
                ),
            ),
            (
                "rustic-bko",
                format!(
                    r#"case " $* " in
*" restore --help "*) echo "--exact --clone-from --target-metadata"; exit 0 ;;
esac
for to; do :; done
if [ -s {ro} ]; then echo "chmod $(head -n 1 {ro}): Read-only file system (os error 30)" >&2; exit 1; fi
case " $* " in
*" --exact "*) echo "exact $to" >>{log}; echo restored >"$to/restored" || exit 1
    [ ! -e {d}/drop ] || {{ echo "sftp: connection lost" >&2; exit 1; }} ;;
esac
exit 0"#
                ),
            ),
            ("bko-holt-fake", String::new()),
            ("mount", String::new()),
            ("umount", String::new()),
        ],
    );
    let run = || run_script(&script, &bin, t.path(), &tmp, None);
    let made = || {
        std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .filter(|l| {
                (l.starts_with("btrfs subvolume create ") || l.starts_with("btrfs subvolume snapshot "))
                    && l.ends_with("/@/.snapshots/2/snapshot")
            })
            .count()
    };
    let exact = || {
        std::fs::read_to_string(&log)
            .unwrap()
            .lines()
            .filter(|l| l.starts_with("exact ") && l.ends_with("/@/.snapshots/2/snapshot"))
            .count()
    };
    let ro_now = || std::fs::read_to_string(&ro).unwrap().lines().any(|l| l == snap);
    let out = |o: &std::process::Output| {
        format!(
            "{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        )
    };

    // A first run: the snapshot made once, filled once, read-only at the end.
    let first = run();
    assert!(first.status.success(), "{}\n{script}", out(&first));
    assert_eq!((made(), exact(), ro_now()), (1, 1, true));
    let mut broken = Vec::new();
    // Go on after a reboot over the complete restore (M1).
    let again = run();
    if !again.status.success() {
        broken.push(format!("over a complete restore: {}", out(&again)));
    }
    if (made(), exact(), ro_now()) != (1, 2, true) {
        broken.push(format!(
            "over a complete restore: made {}, filled {}, read-only {}",
            made(),
            exact(),
            ro_now()
        ));
    }
    // Try again after the snapshot's restore was cut off (M2).
    std::fs::write(t.path().join("drop"), "").unwrap();
    let cut = run();
    assert!(!cut.status.success(), "{}", out(&cut));
    std::fs::remove_file(t.path().join("drop")).unwrap();
    let again = run();
    if !again.status.success() {
        broken.push(format!("after a cut: {}", out(&again)));
    }
    if (made(), exact(), ro_now()) != (1, 4, true) {
        broken.push(format!(
            "after a cut: made {}, filled {}, read-only {}",
            made(),
            exact(),
            ro_now()
        ));
    }
    assert!(broken.is_empty(), "{}\n{script}", broken.join("\n"));
}

/// Audit rewrite-1: a UEFI machine with a dos (MBR) disk.  Its NVRAM
/// entry's device path is HD(1,MBR,SIGNATURE,...); the restore must make the
/// entry again, as on a GPT disk: with blank NVRAM and no
/// EFI/BOOT/BOOTX64.EFI (Debian's default) the firmware has nothing else to
/// start.  The dump's efi section here is `efi::boot_json`'s own, read from
/// the firmware's variables.
#[test]
fn audit_rewrite1_uefi_on_a_dos_disk_gets_its_boot_entry() {
    use crate::json::Value;
    const GLOBAL: &str = "8be4df61-93ca-11d2-aa0d-00e098032b8c";

    // Boot0000 "debian": HD(1,MBR,1f2e3d4c,0x800,0x100000)/File(...), the
    // signature and partition of the sample's vda1.
    let ucs2 = |s: &str| -> Vec<u8> {
        s.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    let file = ucs2(r"\EFI\debian\shimx64.efi");
    let mut path = vec![4u8, 1, 42, 0];
    path.extend(1u32.to_le_bytes());
    path.extend(2048u64.to_le_bytes());
    path.extend(1_048_576u64.to_le_bytes());
    path.extend(0x1f2e_3d4cu32.to_le_bytes());
    path.extend([0; 12]);
    path.extend([1, 1]); // the MBR format, an MBR signature
    path.extend([4, 4]);
    path.extend((file.len() as u16 + 4).to_le_bytes());
    path.extend(&file);
    path.extend([0x7f, 0xff, 4, 0]);
    // efivarfs' 4 attribute bytes, then the active load option.
    let mut var = vec![7u8, 0, 0, 0, 1, 0, 0, 0];
    var.extend((path.len() as u16).to_le_bytes());
    var.extend(ucs2("debian"));
    var.extend(&path);

    let t = crate::testutil::Tree::new("audit-rewrite1");
    t.file(
        &format!("/sys/firmware/efi/efivars/Boot0000-{GLOBAL}"),
        &var,
    )
    .file(
        &format!("/sys/firmware/efi/efivars/BootOrder-{GLOBAL}"),
        [7u8, 0, 0, 0, 0, 0],
    );
    let sys = crate::sys::Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false);
    // The kernel's PARTUUID of an MBR partition: SIGNATURE-NN.
    let lookup = |u: &str| {
        u.eq_ignore_ascii_case("1f2e3d4c-01")
            .then(|| "vda1".to_string())
    };
    let efi = crate::efi::boot_json(&sys, &lookup);
    assert_eq!(
        efi.at(&["entries", "0", "device_path", "0"])
            .and_then(Value::as_str),
        Some(r"HD(1,MBR,1f2e3d4c,0x800,0x100000)/File(\EFI\debian\shimx64.efi)")
    );

    // The sample's dos disk, booted by UEFI: vda1 the ESP.
    let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
    for (at, key, json) in [
        (&[][..], "firmware", r#"{"mode": "uefi"}"#),
        (
            &["storage", "disks", "0", "partitions", "0"],
            "type",
            r#""0xef""#,
        ),
        (
            &["storage", "disks", "0", "partitions", "0"],
            "content",
            r#"{"type": "vfat", "usage": "filesystem", "uuid": "ABCD-1234", "label": null}"#,
        ),
        (&["storage", "fstab", "1"], "spec", r#""UUID=ABCD-1234""#),
        (&["storage", "fstab", "1"], "file", r#""/boot/efi""#),
        (&["storage", "fstab", "1"], "type", r#""vfat""#),
        (&["storage", "fstab", "1"], "options", r#""umask=0077""#),
        (
            &["boot"],
            "loader",
            r#"{"name": "grub", "firmware": "uefi", "via_shim": true}"#,
        ),
        (&["boot"], "grub", r#"{"dir": "/boot/grub"}"#),
        (
            &["boot"],
            "esps",
            r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/debian/shimx64.efi"}, {"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/debian/grub.cfg"}]}}]"#,
        ),
    ] {
        v.at_mut(at)
            .unwrap()
            .put(key, crate::json::parse(json).unwrap());
    }
    v.at_mut(&["boot"]).unwrap().put("efi", efi);
    let plan = |v: &Value| {
        let b = built_from(&v.compact(), &[]);
        (
            text(b.stage(Stage::Boot)),
            b.notes.join("\n"),
            b.problems.clone(),
        )
    };
    let made = "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label debian --loader '\\EFI\\debian\\shimx64.efi'\n";

    // Control: this plan makes the entry once the dump names its partition.
    let mut named = v.clone();
    named
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("device", "vda1");
    let (bt, _, p) = plan(&named);
    assert!(p.is_empty() && bt.contains(made), "{p:?}\n{bt}");

    // As dumped: the same entry must be made.
    let (bt, n, p) = plan(&v);
    let device = v.at(&["boot", "efi", "entries", "0", "partition", "device"]);
    assert!(
        bt.contains(made),
        "no boot entry is made for the dos disk's ESP (the dump's partition.device: {device:?})\nproblems: {p:?}\nnotes:\n{n}\nboot stage:\n{bt}"
    );
}

/// rewrite-1's fix for a dump made before it: an entry on a dos disk has
/// `partition.device` null there, and load finds the partition by the dos
/// disk's signature and the entry's number.  One on a partition efibootmgr
/// can't name (a logical one), or on a signature that names no one disk
/// (zero, or shared), is said in a note, not dropped unseen, where it may
/// be on a disk being restored.
#[test]
fn an_older_dumps_dos_disk_entry_is_made_or_said() {
    use crate::json::Value;
    let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
    for (at, key, json) in [
        (&[][..], "firmware", r#"{"mode": "uefi"}"#),
        (
            &["storage", "disks", "0", "partitions", "0"],
            "type",
            r#""0xef""#,
        ),
        (
            &["storage", "disks", "0", "partitions", "0"],
            "content",
            r#"{"type": "vfat", "usage": "filesystem", "uuid": "ABCD-1234", "label": null}"#,
        ),
        (&["storage", "fstab", "1"], "spec", r#""UUID=ABCD-1234""#),
        (&["storage", "fstab", "1"], "file", r#""/boot/efi""#),
        (&["storage", "fstab", "1"], "type", r#""vfat""#),
        (&["storage", "fstab", "1"], "options", r#""umask=0077""#),
        (
            &["boot"],
            "loader",
            r#"{"name": "grub", "firmware": "uefi", "via_shim": true}"#,
        ),
        (&["boot"], "grub", r#"{"dir": "/boot/grub"}"#),
        (
            &["boot"],
            "esps",
            r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/debian/shimx64.efi"}, {"path": "EFI/debian/grubx64.efi"}, {"path": "EFI/debian/grub.cfg"}]}}]"#,
        ),
        (
            &["boot"],
            "efi",
            r#"{"boot_current": "0000", "boot_order": ["0000"], "entries": [{"number": "0000", "description": "debian", "active": true, "in_boot_order": 0, "device_path": "HD(1,MBR,1f2e3d4c,0x800,0x1dd000)/File(\\EFI\\debian\\shimx64.efi)", "partition": {"number": 1, "table": "dos", "uuid": "1f2e3d4c", "start_lba": 2048, "sectors": 1953792, "device": null}, "file": "\\EFI\\debian\\shimx64.efi", "optional_data_bytes": 0}]}"#,
        ),
    ] {
        v.at_mut(at)
            .unwrap()
            .put(key, crate::json::parse(json).unwrap());
    }
    let plan = |v: &Value| {
        let b = built_from(&v.compact(), &[]);
        (text(b.stage(Stage::Boot)), b.notes.join("\n"), b.problems.clone())
    };
    // The plan with vdc restored too, onto vdd.
    let both = |v: &Value| {
        let b = built_on(v, &[("vda", "vdb"), ("vdc", "vdd")], &[]);
        (text(b.stage(Stage::Boot)), b.notes.join("\n"))
    };
    let said = |n: &str, what: &str| {
        n.contains(&format!(
            "UEFI entry \"debian\" (\\EFI\\debian\\shimx64.efi, {what}. Unless"
        ))
    };
    let made = "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label debian --loader '\\EFI\\debian\\shimx64.efi'\n";
    let (bt, n, p) = plan(&v);
    assert!(p.is_empty() && bt.contains(made), "{p:?}\n{n}\n{bt}");
    assert!(!n.contains("isn't recreated"), "{n}");

    // Another signature: no disk of the layout's, so nothing is made and
    // nothing said, as for any entry off the layout's disks.
    let mut other = v.clone();
    other
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("uuid", "0badf00d");
    let (bt, n, p) = plan(&other);
    assert!(p.is_empty() && !bt.contains("efibootmgr --quiet --create"), "{p:?}\n{bt}");
    assert!(!n.contains("isn't recreated"), "{n}");

    // A logical partition of the layout's dos disk (where none of the
    // dump's partitions is): said.
    let mut logical = v.clone();
    for (k, x) in [
        ("number", 5u64),
        ("start_lba", 1_957_888),
        ("sectors", 1_048_576),
    ] {
        logical
            .at_mut(&["boot", "efi", "entries", "0", "partition"])
            .unwrap()
            .put(k, x);
    }
    let (bt, n, p) = plan(&logical);
    assert!(p.is_empty() && !bt.contains("efibootmgr --quiet --create"), "{p:?}\n{bt}");
    assert!(
        said(
            &n,
            "partition 5 of vda's dos table) isn't recreated: efibootmgr can't name that partition"
        ),
        "{n}"
    );

    // A primary partition the dump hasn't (an entry left from an older
    // table): said, and why.
    let mut stale = v.clone();
    stale
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("number", 4u64);
    let (bt, n, _) = plan(&stale);
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    assert!(
        said(
            &n,
            "partition 4 of vda's dos table) isn't recreated: the dump has no such partition"
        ),
        "{n}"
    );

    // A zero signature, on the layout's dos disk too: no entry (it names
    // no one disk), but said.
    let mut zero = v.clone();
    zero.at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("uuid", "00000000");
    zero.at_mut(&["storage", "disks", "0", "partition_table"])
        .unwrap()
        .put("disk_signature", "00000000");
    let (bt, n, p) = plan(&zero);
    assert!(p.is_empty() && !bt.contains("efibootmgr --quiet --create"), "{p:?}\n{bt}");
    assert!(
        n.contains("UEFI entry \"debian\" (\\EFI\\debian\\shimx64.efi, partition 1 of a dos table with a zero signature, as vda has) isn't recreated"),
        "{n}"
    );
    // A zero signature no disk of the layout's has: off the layout's
    // disks, nothing said.
    let mut zero_off = v.clone();
    zero_off
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("uuid", "00000000");
    let (_, n, _) = plan(&zero_off);
    assert!(!n.contains("isn't recreated"), "{n}");

    // vdc beside vda, with SIG and PARTS (nothing on them).
    let with_vdc = |v: &Value, sig: &str, parts: &str| {
        let mut v = v.clone();
        v.at_mut(&["storage", "disks"])
            .unwrap()
            .as_array_mut()
            .unwrap()
            .push(
                crate::json::parse(&format!(
                    r#"{{"name": "vdc", "kind": "disk", "size_bytes": 17179869184, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null, "partition_table": {{"type": "dos", "sector_size": 512, "disk_signature": "{sig}"}}, "partitions": [{parts}], "content": null}}"#
                ))
                .unwrap(),
            );
        v
    };
    // vda's table copied (`sfdisk -d | sfdisk`), signature and all.
    let copy = r#"{"name": "vdc1", "number": 1, "start_lba": 2048, "sectors": 1953792, "type": "0xef", "bootable": true, "content": null}, {"name": "vdc2", "number": 2, "start_lba": 1955840, "sectors": 3905536, "type": "0x82", "bootable": false, "content": null}, {"name": "vdc3", "number": 3, "start_lba": 5861376, "sectors": 27693056, "type": "0x83", "bootable": false, "content": null}"#;

    // A signature vdc has too, with no partition there: the entry can only
    // be vda1's, but load ties none to a signature two disks have.  Said,
    // and vda named.
    let shared = with_vdc(&v, "1f2e3d4c", "");
    let (bt, n, _) = plan(&shared);
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    assert!(
        said(
            &n,
            "partition 1 of vda's dos table) isn't recreated: its signature is on vdc too, so the dump ties no partition to it"
        ),
        "{n}"
    );

    // A copied table: which of them the entry names isn't known.  Said
    // while vda is restored, with vdc or without it.
    let copied = with_vdc(&v, "1f2e3d4c", copy);
    let which = "partition 1 of a dos table with the signature 0x1f2e3d4c, which vda and vdc share) isn't recreated: which of them it names isn't known";
    let (bt, n) = both(&copied);
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    assert!(said(&n, which), "{n}");
    let (_, n, _) = plan(&copied);
    assert!(said(&n, which), "{n}");

    // Both have a partition 1, only vdc's where the entry says: it is
    // vdc's, said when vdc is restored, and not when the restore leaves it
    // alone (as an entry made on no disk).
    let mut on_vdc = with_vdc(
        &v,
        "1f2e3d4c",
        r#"{"name": "vdc1", "number": 1, "start_lba": 2048, "sectors": 1048576, "type": "0xef", "bootable": false, "content": null}"#,
    );
    on_vdc
        .at_mut(&["boot", "efi", "entries", "0", "partition"])
        .unwrap()
        .put("sectors", 1_048_576u64);
    let (_, n, _) = plan(&on_vdc);
    assert!(!n.contains("isn't recreated"), "{n}");
    let (bt, n) = both(&on_vdc);
    assert!(!bt.contains("efibootmgr --quiet --create"), "{bt}");
    assert!(
        said(
            &n,
            "partition 1 of vdc's dos table) isn't recreated: its signature is on vda too, so the dump ties no partition to it"
        ),
        "{n}"
    );

    // A zero signature on both of a copied table's disks.
    let (_, n) = both(&with_vdc(&zero, "00000000", copy));
    assert!(
        said(
            &n,
            "partition 1 of a dos table with a zero signature, as vda and vdc have) isn't recreated: a zero signature doesn't say which disk the firmware is to look on"
        ),
        "{n}"
    );
    // On vdc alone, which the restore leaves alone: nothing said.
    let zero_vdc = with_vdc(&zero_off, "00000000", copy);
    let (_, n, _) = plan(&zero_vdc);
    assert!(!n.contains("isn't recreated"), "{n}");
    let (_, n) = both(&zero_vdc);
    assert!(
        said(
            &n,
            "partition 1 of a dos table with a zero signature, as vdc has) isn't recreated: a zero signature doesn't say which disk the firmware is to look on"
        ),
        "{n}"
    );

    // A logical partition on a shared signature: efibootmgr couldn't make
    // it with a signature of its own either, so that is what is said.
    let (_, n) = both(&with_vdc(&logical, "1f2e3d4c", copy));
    assert!(
        said(
            &n,
            "partition 5 of a dos table with the signature 0x1f2e3d4c, which vda and vdc share) isn't recreated: efibootmgr can't name that partition"
        ),
        "{n}"
    );
}

/// Audit rewrite-3: rEFInd reads `PikaOS`'s kernels from its ext4 /boot with
/// the one driver on the ESP, `ext4_x64.efi` (rEFInd has none for XFS at
/// all), so --reformat may not make that filesystem another type, as it may
/// not under GRUB.
#[test]
fn audit_rewrite3_refinds_boot_is_not_reformatted() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pikaos4/src.json"
    ))
    .unwrap();
    assert!(j.contains("EFI/refind/drivers_x64/ext4_x64.efi"));
    assert!(!j.contains("btrfs_x64.efi") && !j.contains("xfs_x64.efi"));
    let v = crate::json::parse(&j).unwrap();
    // Control: the plan without --reformat has no problem.
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);

    let mut accepted = Vec::new();
    for to in ["xfs", "btrfs"] {
        // As load does it (load/mod.rs): the layout edited, then planned.
        let r = crate::load::reformat::work_out(&v, &[("/boot".into(), to.into())]);
        let edited = crate::load::reformat::apply(v.clone(), &r).compact();
        let b = built_from(&edited, &["--reformat", &format!("/boot={to}")]);
        if b.problems.is_empty() {
            let mkfs: Vec<String> = text(b.stage(Stage::Format))
                .lines()
                .filter(|l| l.starts_with("mkfs") && l.ends_with("/dev/vdb2"))
                .map(str::to_string)
                .collect();
            accepted.push(format!("/boot={to}: no problem; {mkfs:?}"));
        }
    }
    assert!(
        accepted.is_empty(),
        "accepted, though rEFInd on the restored ESP can't read them:\n{}",
        accepted.join("\n")
    );
}

/// rEFInd and --reformat (audit rewrite-3): a type it has a driver for on
/// the ESP is let through; a filesystem it doesn't read the kernels from
/// isn't its business; with no ESP inventory, or no driver for the old type
/// either, a note says what to check, rather than a refusal.
#[test]
fn refind_reformats_with_a_driver_or_a_note() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pikaos4/src.json"
    ))
    .unwrap();
    let v = crate::json::parse(&j).unwrap();
    let work = |v: &Value, mount: &str, to: &str| {
        crate::load::reformat::work_out(v, &[(mount.into(), to.into())])
    };
    let refind_refused = |r: &crate::load::reformat::Reformat| {
        r.problems
            .iter()
            .any(|p| p.fields.iter().any(|(k, x)| k == "reason" && x.as_str() == Some("refind_reads")))
    };
    let said = |r: &crate::load::reformat::Reformat| {
        r.notes
            .iter()
            .map(|n| n.text.clone())
            .filter(|t| t.contains("rEFInd"))
            .collect::<Vec<_>>()
    };
    // As dumped: xfs and btrfs refused, by the ext4 driver alone.
    for to in ["xfs", "btrfs"] {
        let r = work(&v, "/boot", to);
        assert!(refind_refused(&r), "/boot={to}: {:?}", r.problems);
        assert!(r.changes.is_empty());
    }
    // / is XFS, and rEFInd reads the kernels from /boot: / isn't its.
    let r = work(&v, "/", "ext4");
    assert!(!refind_refused(&r) && said(&r).is_empty(), "{:?} {:?}", r.problems, r.notes);
    // A btrfs driver on the ESP (EFI/refind/drivers_x64/btrfs_x64.efi):
    // /boot=btrfs goes; xfs still doesn't.
    let with_btrfs = crate::json::parse(&j.replace(
        r#""path": "EFI/refind/drivers_x64/ext4_x64.efi""#,
        r#""path": "EFI/refind/drivers_x64/ext4_x64.efi"}, {"path": "EFI/refind/drivers_x64/btrfs_x64.efi""#,
    ))
    .unwrap();
    let r = work(&with_btrfs, "/boot", "btrfs");
    assert!(!refind_refused(&r) && r.changes.len() == 1, "{:?}", r.problems);
    assert!(refind_refused(&work(&with_btrfs, "/boot", "xfs")));
    // No inventory of the ESP: a note, not a refusal.
    let mut bare = v.clone();
    for e in bare
        .at_mut(&["boot", "esps"])
        .and_then(Value::as_array_mut)
        .unwrap()
    {
        if let Value::Obj(o) = e {
            o.retain(|(k, _)| k != "contents");
        }
    }
    let r = work(&bare, "/boot", "xfs");
    assert!(!refind_refused(&r), "{:?}", r.problems);
    assert!(
        said(&r).iter().any(|t| t.contains("doesn't list the ESP's files")),
        "{:?}",
        r.notes
    );
    // Kernels on the ESP too (a hook's copies): rEFInd may boot those; a note.
    let esp_kernel = crate::json::parse(&j.replace(
        r#""path": "EFI/refind/drivers_x64/ext4_x64.efi""#,
        r#""path": "EFI/refind/drivers_x64/ext4_x64.efi"}, {"path": "EFI/pika/vmlinuz-6.19""#,
    ))
    .unwrap();
    let r = work(&esp_kernel, "/boot", "xfs");
    assert!(!refind_refused(&r), "{:?}", r.problems);
    assert!(
        said(&r).iter().any(|t| t.contains("the ESP holds kernels of its own")),
        "{:?}",
        r.notes
    );
    // No driver for ext4 either: rEFInd reads it some other way; a note.
    let no_driver = crate::json::parse(&j.replace("ext4_x64.efi", "hfs_x64.efi")).unwrap();
    let r = work(&no_driver, "/boot", "xfs");
    assert!(!refind_refused(&r), "{:?}", r.problems);
    assert!(
        said(&r).iter().any(|t| t.contains("the ESP has no ext4 driver and no xfs driver")),
        "{:?}",
        r.notes
    );
}

/// rEFInd, --reformat and an ESP list cut short (audit list A item 13):
/// with no FROM or TO driver listed and no kernel on the ESP, a drivers
/// directory the dump didn't list whole (`truncated_drivers`), or an old
/// dump's list of 500 files or more with no `truncated` key, refuses
/// (`refind_reads`); a list cut elsewhere, a TO driver listed, or kernels
/// on the ESP decide as before.
#[test]
fn refind_reformat_refuses_when_a_drivers_directory_was_cut() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pikaos4/src.json"
    ))
    .unwrap();
    // No driver for ext4 listed: as an old dump of the D2b shape (a big
    // theme ahead of EFI/BOOT/drivers_x64) left it.
    let blind = j.replace("ext4_x64.efi", "hfs_x64.efi");
    let work = |v: &Value, to: &str| {
        crate::load::reformat::work_out(v, &[("/boot".into(), to.into())])
    };
    let refusal = |r: &crate::load::reformat::Reformat| {
        r.problems
            .iter()
            .find(|p| {
                p.fields
                    .iter()
                    .any(|(k, x)| k == "reason" && x.as_str() == Some("refind_reads"))
            })
            .map(|p| (p.code, p.text.clone()))
    };
    // CONTENTS's keys set to EXTRA's, and its files to N filler ones more.
    let with = |base: &str, extra: &[(&str, &str)], n: usize| {
        let mut v = crate::json::parse(base).unwrap();
        let c = v.at_mut(&["boot", "esps", "0", "contents"]).unwrap();
        if let Value::Obj(o) = c {
            for (k, x) in extra {
                o.retain(|(key, _)| key != k);
                o.push(((*k).to_string(), crate::json::parse(x).unwrap()));
            }
        }
        let files = c.at_mut(&["files"]).and_then(Value::as_array_mut).unwrap();
        for i in 0..n {
            files.push(
                crate::json::parse(&format!(
                    r#"{{"path": "EFI/BOOT/themes/big/icons/os_{i}.png", "size": 1}}"#
                ))
                .unwrap(),
            );
        }
        v
    };
    let listed = crate::json::parse(&blind)
        .unwrap()
        .at(&["boot", "esps", "0", "contents", "files"])
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    assert!(listed < 500);
    let cut = r#"["EFI/refind/drivers_x64"]"#;

    // A new dump that cut EFI/refind/drivers_x64: refused, by name.
    for to in ["xfs", "btrfs"] {
        let v = with(&blind, &[("truncated", "true"), ("truncated_drivers", cut)], 0);
        let r = work(&v, to);
        let (code, text) = refusal(&r).unwrap_or_else(|| panic!("{to}: {:?} {:?}", r.problems, r.notes));
        assert_eq!(code, ProblemCode::ReformatRefused);
        assert!(
            text.contains("leaves out files of EFI/refind/drivers_x64")
                && text.contains("restore without this --reformat"),
            "{text}"
        );
        assert!(r.changes.is_empty());
    }
    // An old dump (no `truncated` key) of 500 files or more: refused,
    // dump again; of fewer: the note as before.
    let r = work(&with(&blind, &[], 500 - listed), "xfs");
    let (_, text) = refusal(&r).unwrap_or_else(|| panic!("{:?}", r.notes));
    assert!(text.contains("stops at 500 files") && text.contains("dump the source again"), "{text}");
    let r = work(&with(&blind, &[], 499 - listed), "xfs");
    assert!(refusal(&r).is_none(), "{:?}", r.problems);
    assert!(r.notes.iter().any(|n| n.text.contains("the ESP has no ext4 driver and no xfs driver")));
    // Flagged truncated without the directories: as an old dump.
    let r = work(&with(&blind, &[("truncated", "true")], 0), "xfs");
    assert!(refusal(&r).is_some_and(|(_, t)| t.contains("stops at 500 files")));
    // Cut, but no drivers directory among it, or not cut at all (500
    // files and `truncated` false): the note as before.
    for extra in [
        &[("truncated", "true"), ("truncated_drivers", "[]")][..],
        &[("truncated", "false")][..],
    ] {
        let r = work(&with(&blind, extra, 500 - listed), "xfs");
        assert!(refusal(&r).is_none(), "{extra:?}: {:?}", r.problems);
        assert!(r.notes.iter().any(|n| n.text.contains("the ESP has no ext4 driver and no xfs driver")));
    }
    // A TO driver listed: let through, cut or not.
    let btrfs = blind.replace(
        r#""path": "EFI/refind/drivers_x64/hfs_x64.efi""#,
        r#""path": "EFI/refind/drivers_x64/hfs_x64.efi"}, {"path": "EFI/BOOT/drivers_x64/btrfs_x64.efi""#,
    );
    let r = work(&with(&btrfs, &[("truncated", "true"), ("truncated_drivers", cut)], 0), "btrfs");
    assert!(refusal(&r).is_none() && r.changes.len() == 1, "{:?}", r.problems);
    // Kernels on the ESP: rEFInd may boot those; the note as before.
    let kernel = blind.replace(
        r#""path": "EFI/refind/drivers_x64/hfs_x64.efi""#,
        r#""path": "EFI/refind/drivers_x64/hfs_x64.efi"}, {"path": "EFI/pika/vmlinuz-6.19""#,
    );
    let r = work(&with(&kernel, &[("truncated", "true"), ("truncated_drivers", cut)], 0), "xfs");
    assert!(refusal(&r).is_none(), "{:?}", r.problems);
    assert!(r.notes.iter().any(|n| n.text.contains("the ESP holds kernels of its own")));
    // The FROM driver listed: the refusal it always was.
    let v = with(&j, &[("truncated", "true"), ("truncated_drivers", cut)], 0);
    let (_, text) = refusal(&work(&v, "xfs")).unwrap();
    assert!(text.contains("with the ESP's ext4 driver"), "{text}");
}

/// The dump of a D2b ESP (list A item 13: a 900-icon theme in EFI/BOOT
/// named to sort ahead of its drivers_x64, ext4 drivers in both rEFInd
/// copies) put in pikaos4's dump: the drivers are listed, so --reformat
/// /boot=xfs is refused for the ext4 driver; without them on the ESP
/// at all the note stays.
#[test]
fn refind_reformat_of_a_large_theme_esp_dump() {
    use crate::testutil::Tree;
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pikaos4/src.json"
    ))
    .unwrap();
    for drivers in [true, false] {
        let t = Tree::new("refind-d2b");
        for d in ["/esp/EFI/BOOT", "/esp/EFI/refind"] {
            t.file(&format!("{d}/refind.conf"), "timeout 5\n");
            if drivers {
                t.file(&format!("{d}/drivers_x64/ext4_x64.efi"), vec![4u8; 40]);
            }
        }
        t.file("/esp/EFI/BOOT/BOOTX64.EFI", vec![1u8; 30])
            .file("/esp/EFI/refind/refind_x64.efi", vec![1u8; 30]);
        for i in 0..900 {
            t.file(&format!("/esp/EFI/BOOT/0big/icons/os_{i:04}.png"), "i");
        }
        let s = crate::sys::Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false);
        let inv = crate::boot::esp_inventory(&s, "/esp");
        assert_eq!(inv.get("truncated").and_then(Value::as_bool), Some(true));
        let mut v = crate::json::parse(&j).unwrap();
        *v.at_mut(&["boot", "esps", "0", "contents"]).unwrap() = inv;
        let r = crate::load::reformat::work_out(&v, &[("/boot".into(), "xfs".into())]);
        let refused = r.problems.iter().any(|p| {
            p.fields
                .iter()
                .any(|(k, x)| k == "reason" && x.as_str() == Some("refind_reads"))
        });
        assert_eq!(refused, drivers, "{:?} {:?}", r.problems, r.notes);
        if !drivers {
            assert!(r.notes.iter().any(|n| n.text.contains("the ESP has no ext4 driver and no xfs driver")));
        }
    }
}

/// The hibernation note is for a swap file with resume_offset= only: a
/// swap file without it (neon24's /swapfile) says nothing (audit rewrite-5).
#[test]
fn no_hibernation_note_without_resume_offset() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/neon24/src.json"
    ))
    .unwrap();
    assert!(j.contains(r#""file": "/swapfile""#));
    let b = built_from(&j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]);
    assert!(
        !b.notes.iter().any(|n| n.contains("resume_offset")),
        "{:?}",
        b.notes
    );
    let omarchy = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/omarchy/src.json"
    ))
    .unwrap();
    let b = built_from(&omarchy, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]);
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "hibernation: the source hibernates into its swap file (/swap/swapfile; resume_offset=1625636 on its kernel command line)"
        ) && n.contains("btrfs inspect-internal map-swapfile -r /swap/swapfile")),
        "{:?}",
        b.notes
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// A dump by older holt kept /proc/cmdline's trailing newline on its last
/// word, so `storage.resume_offset` could read "1625636\n": the hibernation
/// note trims it and reads as it does for a fresh dump, with no line break.
#[test]
fn hibernation_note_trims_an_old_dumps_resume_offset_newline() {
    let omarchy = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/omarchy/src.json"
    ))
    .unwrap();
    let fresh = r#""resume_offset": "1625636""#;
    assert!(omarchy.contains(fresh));
    let old = omarchy.replace(fresh, r#""resume_offset": "1625636\n""#);
    assert_ne!(old, omarchy);
    let note = |j: &str| {
        let b = built_from(j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        b.notes
            .into_iter()
            .find(|n| n.starts_with("hibernation:"))
            .expect("a hibernation note")
    };
    let (old_note, fresh_note) = (note(&old), note(&omarchy));
    assert!(!old_note.contains('\n'), "{old_note:?}");
    assert!(
        old_note.contains("(/swap/swapfile; resume_offset=1625636 on its kernel command line)"),
        "{old_note:?}"
    );
    assert_eq!(old_note, fresh_note);
}

/// Audit rewrite-5: the restore writes the swap file anew, so it is at
/// another offset, and the restored command line's `resume_offset`= (omarchy
/// hibernates into /swap/swapfile) points at the old one.  Load must write
/// the new offset or say that it didn't; --reformat refuses for this reason.
#[test]
fn audit_rewrite5_a_moved_swap_files_resume_offset_is_not_ignored() {
    use crate::json::Value;
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/omarchy/src.json"
    ))
    .unwrap();
    let v = crate::json::parse(&j).unwrap();
    assert_eq!(
        v.at(&["boot", "cmdline", "storage", "resume_offset"])
            .and_then(Value::as_str),
        Some("1625636")
    );
    assert_eq!(
        (
            v.at(&["storage", "swaps", "0", "file"])
                .and_then(Value::as_str),
            v.at(&["storage", "swaps", "0", "type"])
                .and_then(Value::as_str)
        ),
        (Some("/swap/swapfile"), Some("file"))
    );
    let b = built_from(&j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]);
    assert!(
        !b.stage(Stage::Restore).is_empty() && !b.stage(Stage::Boot).is_empty(),
        "{:?}",
        b.problems
    );
    let cmds: String = Stage::ALL.iter().map(|s| text(b.stage(*s))).collect();
    let said =
        format!("{}\n{}\n{cmds}", b.notes.join("\n"), b.problems.join("\n")).to_ascii_lowercase();
    assert!(
        [
            "resume_offset",
            "resume-offset",
            "resume offset",
            "hibernat"
        ]
        .iter()
        .any(|w| said.contains(w)),
        "no command, note or problem speaks of resume_offset=1625636\nproblems: {:?}\nnotes:\n{}\nboot stage:\n{}",
        b.problems,
        b.notes.join("\n"),
        text(b.stage(Stage::Boot))
    );
}

/// holt/tests/corpus/GUEST/src.json.
fn zfs_corpus_json(guest: &str) -> Value {
    crate::json::parse(
        &std::fs::read_to_string(format!(
            "{}/tests/corpus/{guest}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap(),
    )
    .unwrap()
}

/// The one command of B that makes the dataset DS (`zfs create` or `zfs
/// clone`), in whatever stage.
fn making<'a>(b: &'a Built, ds: &str) -> &'a [String] {
    let v: Vec<&Cmd> = b
        .stages
        .iter()
        .flat_map(|(_, c)| c)
        .filter(|c| {
            c.argv.first().is_some_and(|a| a == "zfs")
                && c.argv.get(1).is_some_and(|a| a == "create" || a == "clone")
                && c.argv.last().is_some_and(|a| a == ds)
        })
        .collect();
    assert_eq!(v.len(), 1, "one command makes {ds}: {:?}", b.problems);
    &v[0].argv
}

/// Whether ARGV has `-o PROP`.
fn has_o(argv: &[String], prop: &str) -> bool {
    argv.windows(2).any(|w| w[0] == "-o" && w[1] == prop)
}

/// A dataset of the corpus dump V, to be edited.
fn dataset_mut<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    v.at_mut(&["storage", "zfs", "tools", "datasets"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .find(|d| d.get_str("name") == Some(name))
        .unwrap_or_else(|| panic!("no dataset {name}"))
}

/// Adds to V a copy of the dataset LIKE, its fields replaced by EDITS's and
/// its `zfs get -s local` properties by PROPS.
fn add_dataset(v: &mut Value, like: &str, edits: &str, props: &str) {
    let mut d = dataset_mut(v, like).clone();
    for (k, x) in crate::json::parse(edits).unwrap().as_object().unwrap() {
        d.put(k, x.clone());
    }
    d.put("properties", crate::json::parse(props).unwrap());
    v.at_mut(&["storage", "zfs", "tools", "datasets"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .push(d);
}

/// `bectl activate` of a new BE and a dump before the reboot: the pool's
/// bootfs is the new BE (canmount=noauto, mountpoint=/, not mounted), the
/// booted one is default.  The backup holds default's files, so default
/// alone is mounted at the target's / (or the plan is refused).
#[test]
fn audit_zfs1_only_the_booted_be_is_mounted_at_the_root() {
    let new = "zroot/ROOT/14.5-RELEASE_2026-11-06_085140";
    let pairs = [("vtbd0", "vtbd1")];
    // The datasets with mountpoint=/ that the mount stage mounts, in order.
    let at_root = |b: &Built| -> Vec<String> {
        b.stage(Stage::Mount)
            .iter()
            .filter(|c| c.argv.starts_with(&["zfs".into(), "mount".into()]))
            .map(|c| c.argv.last().unwrap().clone())
            .filter(|d| d.starts_with("zroot/ROOT/"))
            .collect()
    };
    let mut v = zfs_corpus_json("freebsd14");
    let before = zfsmirror_built(&v.compact(), &pairs);
    assert!(before.problems.is_empty(), "{:?}", before.problems);
    assert_eq!(at_root(&before), ["zroot/ROOT/default"]);
    v.at_mut(&[
        "storage",
        "zfs",
        "tools",
        "imported_pools",
        "0",
        "properties",
    ])
    .unwrap()
    .put("bootfs", new);
    let b = zfsmirror_built(&v.compact(), &pairs);
    let set: Vec<String> = text(b.stage(Stage::Format))
        .lines()
        .filter(|l| l.starts_with("zpool set bootfs="))
        .map(str::to_string)
        .collect();
    let refused = b.problems.iter().any(|p| p.contains(new));
    // The new BE has no backup source (FreeBSD's have none), so it comes
    // back empty: the bootfs must be the booted one, or the machine
    // doesn't boot.
    assert!(
        refused
            || at_root(&b) == ["zroot/ROOT/default"]
                && set == ["zpool set bootfs=zroot/ROOT/default zroot"],
        "mounted at /, each over the one before: {:?}; then {set:?}; problems {:?}",
        at_root(&b),
        b.problems
    );
}

/// `zfs clone tank/secure@s tank/work` under an unencrypted pool: the clone
/// keeps its origin's key, so its encryptionroot is tank/secure, which is
/// no ancestor of it.  It comes back encrypted (or the plan is refused),
/// never as a plain dataset that the restore writes in clear.
#[test]
fn audit_zfs2_a_clone_of_an_encrypted_dataset() {
    let mut v = zfs_corpus_json("debian13-zfs");
    add_dataset(
        &mut v,
        "rpool/srv",
        r#"{"name": "rpool/secure", "mountpoint": "/secure", "encryption": "aes-256-gcm",
            "encryptionroot": "rpool/secure", "keyformat": "passphrase",
            "keylocation": "prompt", "keystatus": "available"}"#,
        r#"{"mountpoint": {"value": "/secure", "source": "local"},
            "keylocation": {"value": "prompt", "source": "local"}}"#,
    );
    add_dataset(
        &mut v,
        "rpool/srv",
        r#"{"name": "rpool/work", "mountpoint": "/work", "encryption": "aes-256-gcm",
            "encryptionroot": "rpool/secure", "keyformat": "passphrase",
            "keylocation": "none", "keystatus": "available", "origin": "rpool/secure@s"}"#,
        r#"{"mountpoint": {"value": "/work", "source": "local"}}"#,
    );
    let b = built_from(
        &v.compact(),
        &["--key-file", "rpool/secure=/root/secure.key"],
    );
    let secure = making(&b, "rpool/secure");
    assert!(has_o(secure, "encryption=aes-256-gcm"), "{secure:?}");
    let work = making(&b, "rpool/work");
    let encrypted = work[1] == "clone"
        || work
            .windows(2)
            .any(|w| w[0] == "-o" && w[1].starts_with("encryption=") && w[1] != "encryption=off");
    let refused = b.problems.iter().any(|p| p.contains("rpool/work"));
    assert!(
        encrypted || refused,
        "rpool/work is made unencrypted: {work:?}; problems {:?}; notes {:?}",
        b.problems,
        b.notes
    );
}

/// A sparse volume (`zfs create -s`, Proxmox VE's local-zfs) has
/// refreservation at its default, none, so `zfs get -s local` doesn't list
/// it.  It comes back sparse: made with -s or refreservation=none.
#[test]
fn audit_zfs4_a_sparse_zvol_stays_sparse() {
    let zvol = "rpool/data/vm-100-disk-0";
    let mut v = zfs_corpus_json("proxmox9");
    let thick = built_from(&v.compact(), &[]);
    let a = making(&thick, zvol);
    assert!(a.iter().any(|w| w.starts_with("refreservation=")), "{a:?}");
    assert!(!a.iter().any(|w| w == "-s"), "{a:?}");
    dataset_mut(&mut v, zvol).put(
        "properties",
        crate::json::parse(r#"{"volsize": {"value": "214748364800", "source": "local"}}"#).unwrap(),
    );
    dataset_mut(&mut v, zvol).put("volsize", 214_748_364_800_u64);
    let b = built_from(&v.compact(), &[]);
    let a = making(&b, zvol);
    assert!(
        a.iter().any(|w| w == "-s") || has_o(a, "refreservation=none"),
        "a sparse volume is made thick: {a:?}; problems {:?}",
        b.problems
    );
}

/// normalization, utf8only and casesensitivity are inherited from the
/// parent by a new dataset, so a child set back to the default needs them
/// said: `zfs create -o normalization=none -o utf8only=off rpool/legacy`
/// under formD (non-UTF-8 names), and a casesensitive child of a
/// case-insensitive parent.
#[test]
fn audit_zfs7_a_default_under_a_parent_that_differs() {
    let mut v = zfs_corpus_json("debian13-zfs");
    for (name, fields) in [
        (
            "rpool/legacy",
            r#""normalization": "none", "utf8only": "off""#,
        ),
        ("rpool/share", r#""casesensitivity": "insensitive""#),
        ("rpool/share/exact", r#""casesensitivity": "sensitive""#),
    ] {
        let at = name.trim_start_matches("rpool");
        add_dataset(
            &mut v,
            "rpool/srv",
            &format!(r#"{{"name": "{name}", "mountpoint": "{at}", {fields}}}"#),
            &format!(r#"{{"mountpoint": {{"value": "{at}", "source": "local"}}}}"#),
        );
    }
    let b = built_from(&v.compact(), &[]);
    let share = making(&b, "rpool/share");
    assert!(has_o(share, "casesensitivity=insensitive"), "{share:?}");
    let missing: Vec<String> = [
        ("rpool/legacy", "normalization=none"),
        ("rpool/legacy", "utf8only=off"),
        ("rpool/share/exact", "casesensitivity=sensitive"),
    ]
    .iter()
    .filter(|(ds, p)| !has_o(making(&b, ds), p))
    .map(|(ds, p)| format!("{ds} isn't made with {p}: {:?}", making(&b, ds)))
    .collect();
    assert!(missing.is_empty(), "{missing:#?}");
}

/// zfs-7's controls: a child with its parent's values is made as before
/// (formD said, as it isn't the default; the default unsaid under a parent
/// that has it too), and a field the dump has as `-` stays unsaid.
#[test]
fn zfs7_a_child_like_its_parent_is_made_as_before() {
    let mut v = zfs_corpus_json("debian13-zfs");
    for (name, fields) in [
        (
            "rpool/legacy",
            r#""normalization": "none", "utf8only": "off""#,
        ),
        (
            "rpool/legacy/old",
            r#""normalization": "none", "utf8only": "off""#,
        ),
        (
            "rpool/unknown",
            r#""normalization": "-", "utf8only": "-", "casesensitivity": "-""#,
        ),
    ] {
        let at = name.trim_start_matches("rpool");
        add_dataset(
            &mut v,
            "rpool/srv",
            &format!(r#"{{"name": "{name}", "mountpoint": "{at}", {fields}}}"#),
            &format!(r#"{{"mountpoint": {{"value": "{at}", "source": "local"}}}}"#),
        );
    }
    let b = built_from(&v.compact(), &[]);
    let srv = making(&b, "rpool/srv");
    assert!(has_o(srv, "normalization=formD") && has_o(srv, "utf8only=on"), "{srv:?}");
    let zpl = |ds: &str| -> Vec<String> {
        making(&b, ds)
            .iter()
            .filter(|w| ["normalization=", "utf8only=", "casesensitivity="].iter().any(|p| w.starts_with(p)))
            .cloned()
            .collect()
    };
    assert_eq!(zpl("rpool/legacy"), ["normalization=none", "utf8only=off"]);
    assert!(zpl("rpool/legacy/old").is_empty(), "{:?}", zpl("rpool/legacy/old"));
    assert!(zpl("rpool/unknown").is_empty(), "{:?}", zpl("rpool/unknown"));
}

// ---- Audit 2026-12-14, the crypto area (crypto-1 .. crypto-8) --------------

/// vda2's content as `bios_mbr` has it (its swap), and its fstab line.
const BIOS_SWAP: &str = r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#;
const BIOS_SWAP_FSTAB: &str = r#",
      {"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#;
const DATA_UUID: &str = "da7ada7a-0000-4000-8000-000000000002";

/// `from` replaced in `t`, which must have it.
fn swapped(t: &str, from: &str, to: &str) -> String {
    assert!(t.contains(from), "the sample changed, no {from}");
    t.replacen(from, to, 1)
}

/// A crypttab of one line, for the LUKS2 container on `under`.
fn data_crypttab(under: &str, key: Option<&str>, options: &[&str]) -> String {
    let key = key.map_or("null".into(), |k| format!("\"{k}\""));
    let options: Vec<String> = options.iter().map(|o| format!("\"{o}\"")).collect();
    format!(
        r#""crypttab": [{{"name": "data", "device": "UUID={DATA_UUID}", "key_file": {key}, "options": [{}], "resolves_to": "{under}"}}]"#,
        options.join(", ")
    )
}

/// A LUKS2 container's content, `header` its further fields, each after a
/// comma.
fn data_content(header: &str) -> String {
    format!(
        r#""content": {{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{DATA_UUID}", "label": null, "version": "2"{header}}}"#
    )
}

/// `bios_mbr` with vda2, its swap, a LUKS2 data container instead: open as
/// `data`, its ext4 on dm-0 at /srv, its crypttab line's key field `key`.
fn data_luks(header: &str, key: Option<&str>, options: &[&str]) -> String {
    let t = swapped(
        &sample::bios_mbr(),
        BIOS_SWAP,
        &format!(r#""size_bytes": 1999634432, {}"#, data_content(header)),
    );
    let t = swapped(
        &t,
        r#""dm_devices": []"#,
        r#""dm_devices": [{"name": "dm-0", "kind": "dm", "size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"], "holders": [],
            "content": {"type": "ext4", "usage": "filesystem", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "label": null, "block_size": 4096, "blocks": 484096, "size_bytes": 1982857216, "blocks_per_group": 32768, "inode_size": 256, "free_blocks": 400000, "features": ["has_journal", "extent", "64bit"]},
            "dm": {"dm_name": "data", "mapper_path": "/dev/mapper/data", "target": "crypt", "crypt_type": "LUKS2"}}]"#,
    );
    let t = swapped(
        &t,
        BIOS_SWAP_FSTAB,
        r#",
      {"spec": "/dev/mapper/data", "file": "/srv", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "dm-0"}"#,
    );
    swapped(&t, r#""crypttab": null"#, &data_crypttab("vda2", key, options))
}

fn built_pairs(json: &str, pairs: &[(&str, &str)]) -> Built {
    let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let m = Mapping {
        pairs: pairs.iter().map(|(a, b)| ((*a).into(), (*b).into())).collect(),
        ..Mapping::default()
    };
    build(&l, &o, &m)
}

/// Every step of every stage, as the text plan has them (the whys too).
fn every_step(b: &Built) -> String {
    b.stages.iter().map(|(_, c)| text(c)).collect()
}

/// The commands alone: `every_step` without its comment lines.
fn every_command(b: &Built) -> String {
    every_step(b)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// The commands that set a passphrase typed at the terminal on `dev`: a
/// luksFormat with no --key-file, or a luksAddKey naming the device alone
/// after its options.
fn typed_keyslots<'a>(b: &'a Built, dev: &str) -> Vec<&'a Cmd> {
    b.stages
        .iter()
        .flat_map(|(_, c)| c)
        .filter(|c| {
            let a = &c.argv;
            if a.len() < 3 || a[0] != "cryptsetup" || a.last().is_none_or(|l| l != dev) {
                return false;
            }
            let keyed = a.iter().any(|x| x.starts_with("--key-file="));
            (a[1] == "luksFormat" && !keyed)
                || (a[1] == "luksAddKey" && a[2..a.len() - 1].iter().all(|x| x.starts_with("--")))
        })
        .collect()
}

const ARGON2_SLOT0: &str = r#"{"id": "0", "type": "luks2", "key_bits": 512, "kdf": "argon2id", "kdf_time": 4, "kdf_memory": 1048576, "kdf_cpus": 4}"#;

/// crypto-1: a LUKS container on a partition or a whole disk that was
/// closed when the dump was made (crypttab `noauto`) gets its partition or
/// disk made anew and nothing on it, and no backup of files has what was in
/// it: load must refuse it or say so.
#[test]
fn a_closed_luks_container_off_lvm_is_not_silently_left_empty() {
    let base = swapped(&sample::bios_mbr(), BIOS_SWAP_FSTAB, "");
    let partition = swapped(&base, BIOS_SWAP, &data_content(""));
    let partition = swapped(
        &partition,
        r#""crypttab": null"#,
        &data_crypttab("vda2", None, &["luks", "noauto"]),
    );
    let whole = swapped(
        &sample::bios_mbr(),
        r#""content": null, "boot_code": {"kind": "grub2"}
    }"#,
        &format!(
            r#""content": null, "boot_code": {{"kind": "grub2"}}
    }}, {{"name": "vdc", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "model": null, "serial": null, "wwid": null, "partition_table": null, "partitions": [], {}}}"#,
            data_content("")
        ),
    );
    let whole = swapped(
        &whole,
        r#""crypttab": null"#,
        &data_crypttab("vdc", None, &["luks", "noauto"]),
    );
    let mut silent = Vec::new();
    for (what, json, src, dst, pairs) in [
        ("partition", &partition, "vda2", "/dev/vdb", &[("vda", "vdb")][..]),
        ("whole disk", &whole, "vdc", "/dev/vdd", &[("vda", "vdb"), ("vdc", "vdd")][..]),
    ] {
        let b = built_pairs(json, pairs);
        let steps = every_command(&b);
        // The target is written, and nothing makes the container.
        assert!(steps.contains(dst), "{what}: {steps}");
        assert!(!steps.contains("cryptsetup"), "{what}: {steps}");
        if !b.problems.iter().chain(&b.notes).any(|m| m.contains(src)) {
            silent.push(format!(
                "{what} ({src}): problems {:?}, notes {:?}",
                b.problems, b.notes
            ));
        }
    }
    assert!(silent.is_empty(), "nothing is said of a closed container: {silent:#?}");
}

/// crypto-2: crypttab names a key file and the source's header had two
/// keyslots no token holds (the install's passphrase and the key file's):
/// the passphrase's must be made again (asked for), or load must say that
/// it isn't.
#[test]
fn a_passphrase_keyslot_beside_a_crypttab_key_file_is_not_dropped_silently() {
    let slots = format!(
        r#", "keyslots": [{ARGON2_SLOT0}, {}], "tokens": []"#,
        ARGON2_SLOT0.replace(r#""id": "0""#, r#""id": "1""#)
    );
    let b = built_from(&data_luks(&slots, Some("/etc/keys/data.key"), &["luks"]), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let steps = every_command(&b);
    assert!(
        steps.contains(&format!("--key-file={RUN_DIR}/keys/data /dev/vdb2\n"))
            && steps.contains("cryptsetup luksRemoveKey /dev/vdb2"),
        "{steps}"
    );
    let said = b
        .problems
        .iter()
        .chain(&b.notes)
        .any(|m| m.contains("passphrase") || m.contains("keyslot"));
    assert!(
        said || !typed_keyslots(&b, "/dev/vdb2").is_empty(),
        "the source's passphrase keyslot is neither made again nor spoken of: notes {:?}\n{steps}",
        b.notes
    );
}

/// A LUKS2 root (holding /boot) with keyslots SLOTS, crypttab's key file
/// KEY (or none: a typed passphrase).  GRUB: the version of the source's
/// grub2-common ("" for none recorded), with GRUB_ENABLE_CRYPTODISK=y; None
/// when GRUB doesn't read /boot through it.
fn grub_luks_layout(slots: &str, key: Option<&str>, grub: Option<&str>) -> String {
    let t = swapped(
        &sample::luks_keyfile(),
        r#""label": null, "version": "2"}, "x""#,
        &format!(r#""label": null, "version": "2", "keyslots": [{slots}], "tokens": []}}, "x""#),
    );
    // / holds /boot: no file system of its own for it.
    let t = swapped(
        &t,
        r#",
      {"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"}"#,
        "",
    );
    let t = swapped(
        &t,
        r#""mounts": []"#,
        r#""mounts": [{"target": "/", "source": "/dev/mapper/cryptroot", "device": "dm-1", "fstype": "btrfs", "size_bytes": 14178844672, "used_bytes": 2147483648}]"#,
    );
    let t = match key {
        Some(_) => t,
        None => swapped(&t, r#""key_file": "/etc/keys/root.key""#, r#""key_file": null"#),
    };
    let packages = match grub {
        None => return t,
        Some("") => String::new(),
        Some(v) => format!(r#""packages": {{"grub2-common": "{v}"}}, "#),
    };
    swapped(
        &t,
        r#""grub": {"debconf""#,
        &format!(r#"{packages}"grub": {{"default_grub": {{"GRUB_ENABLE_CRYPTODISK": "y"}}, "debconf""#),
    )
}

/// GRUB's versions: Debian 13's, which opens PBKDF2 keyslots only, and
/// Ubuntu 26.04's, which opens argon2 ones too.
const GRUB_212: Option<&str> = Some("2.12-9+deb13u4");
const GRUB_214: Option<&str> = Some("2.14-2ubuntu2.1");

const PBKDF2_SLOT1: &str = r#"{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 2000000}"#;

/// The one command that sets a typed passphrase on the test root's
/// container (`typed_keyslots`).
fn root_passphrase(b: &Built) -> String {
    let c = typed_keyslots(b, "/dev/vdb3");
    assert_eq!(c.len(), 1, "{}", every_command(b));
    c[0].shell()
}

/// crypto-3: GRUB reading /boot through the container needs a PBKDF2
/// keyslot for the new passphrase (the source's GRUB opened it by its
/// second, argon2id first): the cost of the strongest untokened PBKDF2 one
/// (the user's decision, 2026-12-21); with none, PBKDF2 benchmarked, and a
/// note.  Without GRUB, the first untokened keyslot's, as before (A29).
/// GRUB 2.12 throughout, which opens no argon2 keyslot.
#[test]
fn a_new_passphrases_keyslot_takes_a_pbkdf_that_fits_its_use() {
    let mut wrong = Vec::new();
    let weak = PBKDF2_SLOT1
        .replace(r#""id": "1""#, r#""id": "2""#)
        .replace("2000000", "500000");
    let grub_slots = format!("{ARGON2_SLOT0}, {weak}, {PBKDF2_SLOT1}");
    for (what, key) in [("key file", Some("/etc/keys/root.key")), ("typed", None)] {
        let b = built_from(&grub_luks_layout(&grub_slots, key, GRUB_212), &[]);
        let c = root_passphrase(&b);
        let strongest = ["--pbkdf=pbkdf2 ", "--pbkdf-force-iterations=2000000 ", "--hash=sha256 "];
        if !strongest.iter().all(|x| c.contains(x)) && b.problems.is_empty() {
            wrong.push(format!("GRUB's passphrase ({what}), no problem: {c}"));
        }
    }
    // No PBKDF2 keyslot: PBKDF2 still, benchmarked, and a note.
    let b = built_from(&grub_luks_layout(ARGON2_SLOT0, None, GRUB_212), &[]);
    let c = root_passphrase(&b);
    if !c.contains("--pbkdf=pbkdf2 ") || c.contains("--pbkdf-force-iterations") || c.contains("argon2") {
        wrong.push(format!("GRUB's passphrase, no PBKDF2 keyslot: {c}"));
    }
    if !b.notes.iter().any(|n| n.contains("no PBKDF2 keyslot")) {
        wrong.push(format!("no note: {:?}", b.notes));
    }
    // GRUB not reading it: the first untokened keyslot's, as before.
    let b = built_from(&grub_luks_layout(&grub_slots, None, None), &[]);
    let c = root_passphrase(&b);
    if !c.contains("--pbkdf=argon2id ") {
        wrong.push(format!("not GRUB's: {c}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The LuksPbkdf notes of B.
fn pbkdf_notes(b: &Built) -> Vec<String> {
    b.coded_notes().iter().filter(|n| n.code == NoteCode::LuksPbkdf).map(|n| n.text.clone()).collect()
}

/// A LUKS2 keyslot ID as a dump gives it: argon2id at COST KiB of memory,
/// or PBKDF2 sha256 at COST iterations.
fn keyslot(id: u32, kdf: &str, cost: u64) -> String {
    let c = match kdf {
        "pbkdf2" => format!(r#""kdf_hash": "sha256", "kdf_iterations": {cost}"#),
        _ => format!(r#""kdf_time": 4, "kdf_memory": {cost}, "kdf_cpus": 4"#),
    };
    format!(r#"{{"id": "{id}", "type": "luks2", "key_bits": 512, "kdf": "{kdf}", {c}}}"#)
}

/// JSON with crypttab's options for the test root OPTIONS.
fn with_tab_options(json: &str, options: &[&str]) -> String {
    let mut v = crate::json::parse(json).unwrap();
    v.at_mut(&["storage", "crypttab", "0"])
        .unwrap()
        .put("options", Value::Arr(options.iter().map(|o| Value::from(*o)).collect()));
    v.compact()
}

/// What the new passphrase's keyslot of the test root gets from GRUB's
/// passphrase choice: PBKDF2 sha256 at Some(iterations), or None when they
/// are benchmarked; the notes are LuksPbkdf's.  Panics on any other cost.
fn grub_passphrase_cost(b: &Built) -> (Option<u64>, Vec<String>) {
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let c = root_passphrase(b);
    assert!(c.contains("--pbkdf=pbkdf2 ") && !c.contains("argon2"), "{c}");
    let n = c
        .split(' ')
        .find_map(|w| w.strip_prefix("--pbkdf-force-iterations="))
        .map(|n| n.parse().unwrap());
    // (With no PBKDF2 keyslot left to go by, none is said: the test root's
    // volume key digest records none.)
    assert!(c.contains("--hash=sha256 ") || (n.is_none() && !c.contains("--hash=")), "{c}");
    (n, pbkdf_notes(b))
}

/// crypto-3 with a GRUB that may open argon2 keyslots (2.14 on, or its
/// version not in the dump): with an argon2 keyslot no token names beside
/// PBKDF2 ones, the passphrase's own may be the argon2 one and the PBKDF2
/// ones key files' at any cost, so none is copied: PBKDF2 benchmarked here,
/// and a note says why.  58d3a190's review (F-R1: debian13-hostile-l2
/// without its slot 2) and 2918d3ef8's: crypttab's key file alone; a second
/// key file beside it; a key file crypttab doesn't name.  The key file's
/// own keyslot keeps its cost.
#[test]
fn a_grub_that_opens_argon2_leaves_mixed_keyslots_costs_alone() {
    let argon = keyslot(0, "argon2id", 262_144);
    let tab = Some("/etc/keys/root.key");
    let mut wrong = Vec::new();
    for grub in [GRUB_214, Some("")] {
        for (what, slots, key, named) in [
            ("one key file", vec![keyslot(1, "pbkdf2", 100_000)], tab, "keyslot 1 (PBKDF2)"),
            // The stronger is the key file's, or an old key file's cheap one.
            (
                "two key files",
                vec![keyslot(1, "pbkdf2", 100_000), keyslot(2, "pbkdf2", 1000)],
                tab,
                "keyslots 1, 2 (PBKDF2)",
            ),
            // The initramfs's own (/etc/cryptsetup-keys.d, rd.luks.key=).
            ("no key file crypttab names", vec![keyslot(1, "pbkdf2", 1000)], None, "keyslot 1 (PBKDF2)"),
        ] {
            let slots = format!("{argon}, {}", slots.join(", "));
            let b = built_from(&grub_luks_layout(&slots, key, grub), &[]);
            let (cost, notes) = grub_passphrase_cost(&b);
            let grub_said = if grub == Some("") { "GRUB (its version isn't in the dump) may open argon2" } else { "GRUB (2.14-2ubuntu2.1) may open argon2" };
            if cost.is_some()
                || notes.len() != 1
                || !["keyslot 0 (argon2)", named, grub_said, "benchmarked here"].iter().all(|x| notes[0].contains(x))
            {
                wrong.push(format!("{what}, GRUB {grub:?}: {cost:?}, {notes:?}"));
            }
            if key.is_none() {
                continue;
            }
            // The key file's own keyslot (the boot stage's), and the
            // passphrase given instead of asked for.
            let boot = boot_key_adds(&b).join("\n");
            if !boot.contains(&format!("luksAddKey --key-file={RUN_DIR}/keys/cryptroot --pbkdf=pbkdf2 --pbkdf-force-iterations=100000 ")) {
                wrong.push(format!("{what}, GRUB {grub:?}: the key file's keyslot\n{boot}"));
            }
            let b = built_from(&grub_luks_layout(&slots, key, grub), &["--key-file", "cryptroot=/k/pw"]);
            let f = luks_format_of(&b).join(" ");
            if !(f.contains("--key-file=/k/pw") && f.contains("--pbkdf=pbkdf2") && !f.contains("--pbkdf-force-iterations"))
                || pbkdf_notes(&b).len() != 1
            {
                wrong.push(format!("{what}, GRUB {grub:?}, given: {f}, {:?}", pbkdf_notes(&b)));
            }
        }
        // PBKDF2 alone: GRUB's passphrase opened one of them.
        let two = format!("{}, {}", keyslot(0, "pbkdf2", 400_000), keyslot(1, "pbkdf2", 100_000));
        let got = grub_passphrase_cost(&built_from(&grub_luks_layout(&two, tab, grub), &[]));
        if got != (Some(400_000), vec![]) {
            wrong.push(format!("PBKDF2 alone, GRUB {grub:?}: {got:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// crypto-3 with a GRUB before 2.14, which opens no argon2 keyslot: the
/// passphrase it asked for opened a PBKDF2 one, so a lone one is copied and
/// no note written, though a key file's keyslot isn't known (2918d3ef8's
/// review: slot 0 the passphrase's, slot 1 crypttab's key file's, argon2id
/// as cryptsetup's luksAddKey makes it); of more, the strongest, as before
/// (debian13-hostile-l2, whose GRUB is this one: its slot 2).
#[test]
fn a_grub_before_2_14_opened_a_pbkdf2_keyslot() {
    let tab = Some("/etc/keys/root.key");
    let l2 = format!("{}, {}, {}", keyslot(0, "argon2id", 262_144), keyslot(1, "pbkdf2", 100_000), keyslot(2, "pbkdf2", 400_000));
    for (what, slots, key) in [
        ("the key file's argon2id", format!("{}, {}", keyslot(0, "pbkdf2", 400_000), keyslot(1, "argon2id", 1_048_576)), tab),
        ("the argon2id one first", format!("{}, {}", keyslot(0, "argon2id", 1_048_576), keyslot(1, "pbkdf2", 400_000)), None),
        ("l2", l2, tab),
    ] {
        let b = built_from(&grub_luks_layout(&slots, key, GRUB_212), &[]);
        assert_eq!(grub_passphrase_cost(&b), (Some(400_000), vec![]), "{what}");
    }
}

/// crypttab's `key-slot=1` says which keyslot its key file opens, so that
/// one isn't GRUB's passphrase's: the other's cost is copied, and no note is
/// written, whatever kind the key file's is; with no PBKDF2 one left, PBKDF2
/// benchmarked, and a note that says so.  With both kinds left and a GRUB
/// that may open argon2 keyslots, nothing is copied, and the note names those
/// left alone.  The one keyslot of a container is copied still.
#[test]
fn crypttab_key_slot_places_a_grub_containers_keys() {
    let tab = Some("/etc/keys/root.key");
    let (pass, argon) = (keyslot(0, "pbkdf2", 500_000), keyslot(0, "argon2id", 262_144));
    for grub in [GRUB_212, GRUB_214, Some("")] {
        let cost = |slots: &[&str], key, options: &[&str]| {
            let t = with_tab_options(&grub_luks_layout(&slots.join(", "), key, grub), options);
            grub_passphrase_cost(&built_from(&t, &[]))
        };
        let pinned = ["luks", "key-slot=1"];
        assert_eq!(cost(&[&pass, &keyslot(1, "argon2id", 1_048_576)], tab, &pinned), (Some(500_000), vec![]), "{grub:?}");
        assert_eq!(cost(&[&pass, &keyslot(1, "pbkdf2", 100_000)], tab, &pinned), (Some(500_000), vec![]), "{grub:?}");
        let (n, notes) = cost(&[&argon, &keyslot(1, "pbkdf2", 1000)], tab, &pinned);
        assert!(n.is_none() && notes.len() == 1 && notes[0].contains("no PBKDF2 keyslot of the passphrase's") && !notes[0].contains("doesn't say"), "{grub:?}: {n:?}, {notes:?}");
        assert_eq!(cost(&[&keyslot(1, "pbkdf2", 400_000)], tab, &pinned), (Some(400_000), vec![]), "{grub:?}");
        let (n, notes) = cost(&[&argon, &keyslot(1, "pbkdf2", 1000), &keyslot(2, "pbkdf2", 400_000)], tab, &pinned);
        if grub == GRUB_212 {
            assert_eq!((n, notes), (Some(400_000), vec![]));
        } else {
            assert!(n.is_none() && notes.len() == 1 && notes[0].contains("keyslot 0 (argon2), and keyslot 2 (PBKDF2)"), "{grub:?}: {n:?}, {notes:?}");
        }
    }
}

/// `key-slot=1` with no key file in crypttab isn't the typed passphrase's
/// keyslot for that (2fce673ca's review, K1): systemd tries
/// /etc/cryptsetup-keys.d/NAME.key in it by itself, and Debian passes it to
/// a keyscript's key.  A GRUB that may open argon2 keyslots, with an argon2
/// one beside it: PBKDF2 benchmarked, however many iterations keyslot 1 has,
/// and a note.  An earlier GRUB's passphrase did open a PBKDF2 one.
#[test]
fn a_key_slot_without_a_key_file_isnt_taken_for_the_typed_passphrases() {
    for options in [&["luks", "key-slot=1"][..], &["luks", "keyscript=/usr/local/sbin/usbkey", "keyslot=1"]] {
        for iterations in [1000, 400_000] {
            let slots = format!("{}, {}", keyslot(0, "argon2id", 1_048_576), keyslot(1, "pbkdf2", iterations));
            let cost = |grub| grub_passphrase_cost(&built_from(&with_tab_options(&grub_luks_layout(&slots, None, grub), options), &[]));
            for grub in [GRUB_214, Some("")] {
                let (n, notes) = cost(grub);
                assert!(
                    n.is_none()
                        && notes.len() == 1
                        && ["keyslot 0 (argon2)", "keyslot 1 (PBKDF2)", "benchmarked here"].iter().all(|x| notes[0].contains(x)),
                    "{options:?}, GRUB {grub:?}: {n:?}, {notes:?}"
                );
            }
            assert_eq!(cost(GRUB_212), (Some(iterations), vec![]), "{options:?}");
        }
    }
}

/// A key file the dump found opening the container (`content.key_files`,
/// where crypttab gives none), with its keyslot: left out of the choice, so
/// no PBKDF2 keyslot of the passphrase's is left; with none, the choice is
/// as without the record.  The argon2 one a key file's: the PBKDF2 one is
/// the passphrase's, and its cost is copied, whatever GRUB opens.
#[test]
fn a_recorded_key_files_keyslot_isnt_a_grub_passphrases() {
    let two = format!("{}, {}", keyslot(0, "argon2id", 262_144), keyslot(1, "pbkdf2", 100_000));
    for (grub, slot, cost, says) in [
        (GRUB_212, "1", None, "no PBKDF2 keyslot of the passphrase's"),
        (GRUB_214, "1", None, "no PBKDF2 keyslot of the passphrase's"),
        (GRUB_212, "0", Some(100_000), ""),
        (GRUB_214, "0", Some(100_000), ""),
        (GRUB_212, "null", Some(100_000), ""),
        (GRUB_214, "null", None, "keyslot 1 (PBKDF2)"),
    ] {
        let mut v = crate::json::parse(&grub_luks_layout(&two, None, grub)).unwrap();
        v.at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
            .unwrap()
            .put("key_files", crate::json::parse(&format!(r#"[{{"key_file": "/crypto_keyfile.bin", "slot": {slot}}}]"#)).unwrap());
        let (n, notes) = grub_passphrase_cost(&built_from(&v.compact(), &[]));
        assert_eq!((n, notes.len()), (cost, usize::from(cost.is_none())), "{grub:?}, slot {slot}: {notes:?}");
        assert!(notes.iter().all(|x| x.contains(says)), "{grub:?}, slot {slot}: {notes:?}");
    }
}

/// PBKDF2 keyslots of several hashes, where the key file's isn't known
/// (58d3a190c's review, K2): the strongest one's sha512 may be a key file's,
/// and GRUB not open the new passphrase's keyslot by it.  Neither its hash
/// nor any iterations are copied, whatever GRUB's version, a `key-slot=`
/// with no key file in crypttab or the volume key digest's hash: PBKDF2
/// benchmarked with sha256, and a note that says why.  The key file's own
/// keyslot keeps the source's cost.  With one hash only, that one is copied.
#[test]
fn pbkdf2_keyslots_of_several_hashes_lend_a_grub_passphrase_none() {
    let sha512 = |k: String| k.replace(r#""sha256""#, r#""sha512""#);
    let tab = Some("/etc/keys/root.key");
    let (pass, file) = (keyslot(0, "pbkdf2", 400_000), sha512(keyslot(1, "pbkdf2", 2_000_000)));
    let two = format!("{pass}, {file}");
    let mut wrong = Vec::new();
    for grub in [GRUB_212, GRUB_214, Some("")] {
        for digest in ["sha256", "sha512"] {
            for (key, options) in [(tab, &["luks"][..]), (None, &["luks"]), (None, &["luks", "key-slot=1"])] {
                let t = swapped(
                    &with_tab_options(&grub_luks_layout(&two, key, grub), options),
                    r#""tokens":[]"#,
                    &format!(r#""tokens":[],"digest_hashes":["{digest}"]"#),
                );
                let b = built_from(&t, &[]);
                let (cost, c, notes) = (grub_passphrase_cost(&b).0, root_passphrase(&b), pbkdf_notes(&b));
                if cost.is_some()
                    || c.contains("sha512")
                    || notes.len() != 1
                    || !["(keyslot 0 sha256, keyslot 1 sha512)", "gets PBKDF2 with sha256", "benchmarked here"].iter().all(|x| notes[0].contains(x))
                    || notes[0].contains("argon2")
                {
                    wrong.push(format!("GRUB {grub:?}, digest {digest}, {key:?} {options:?}: {c}\n{notes:?}"));
                }
            }
        }
        // The key file's own keyslot, in the boot stage.
        let b = built_from(&with_tab_options(&grub_luks_layout(&two, tab, grub), &["luks", "key-slot=1"]), &[]);
        let boot = boot_key_adds(&b).join("\n");
        if !boot.contains("--pbkdf=pbkdf2 --pbkdf-force-iterations=2000000 --hash=sha512") {
            wrong.push(format!("GRUB {grub:?}: the key file's keyslot\n{boot}"));
        }
        // One hash, GRUB's passphrase's whichever it opened: copied.
        let one = format!("{}, {file}", sha512(pass.clone()));
        let b = built_from(&grub_luks_layout(&one, tab, grub), &[]);
        let c = root_passphrase(&b);
        if !(c.contains("--pbkdf-force-iterations=2000000 --hash=sha512 ") && pbkdf_notes(&b).is_empty()) {
            wrong.push(format!("GRUB {grub:?}, sha512 alone: {c}"));
        }
    }
    // An argon2 keyslot beside them, which GRUB 2.14 may open: both said.
    let three = format!("{two}, {}", keyslot(2, "argon2id", 262_144));
    for (grub, argon2) in [(GRUB_212, false), (GRUB_214, true)] {
        let (cost, notes) = grub_passphrase_cost(&built_from(&grub_luks_layout(&three, tab, grub), &[]));
        let said = notes.len() == 1 && notes[0].contains("keyslot 1 sha512") && notes[0].contains("keyslot 2 (argon2)") == argon2;
        if cost.is_some() || !said {
            wrong.push(format!("three, GRUB {grub:?}: {cost:?} {notes:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Where the dump (`content.key_files`) or crypttab (its key file and
/// `key-slot=`) says which keyslot is the key file's, it puts the
/// passphrase's in no doubt (8aa4dbe21's review, finding 2), fewer PBKDF2
/// iterations of the same hash or an argon2 one: the other PBKDF2 keyslot's
/// hash and iterations are copied with no note, whatever GRUB's version, and
/// the key file's own keyslot keeps its own.
#[test]
fn a_placed_key_files_keyslot_puts_a_grub_passphrases_in_no_doubt() {
    let mut wrong = Vec::new();
    for (file, its) in [
        (keyslot(1, "pbkdf2", 1000), ["--pbkdf=pbkdf2", "--pbkdf-force-iterations=1000", "--hash=sha256"]),
        (keyslot(1, "argon2id", 1_048_576), ["--pbkdf=argon2id", "--pbkdf-memory=1048576", "--pbkdf-force-iterations=4"]),
    ] {
        let slots = format!("{}, {file}", keyslot(0, "pbkdf2", 400_000));
        for grub in [GRUB_212, GRUB_214, Some("")] {
            let pinned = with_tab_options(&grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub), &["luks", "key-slot=1"]);
            let mut recorded = crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
            recorded
                .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
                .unwrap()
                .put("key_files", crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 1}]"#).unwrap());
            for (what, t) in [("crypttab", pinned), ("the dump", recorded.compact())] {
                let b = built_from(&t, &[]);
                let got = grub_passphrase_cost(&b);
                if got != (Some(400_000), vec![]) {
                    wrong.push(format!("{what}, GRUB {grub:?}, {its:?}: {got:?}"));
                }
                let boot = boot_key_adds(&b).join("\n");
                if !its.iter().all(|o| boot.contains(&format!("{o} "))) {
                    wrong.push(format!("{what}, GRUB {grub:?}: the key file's keyslot isn't at {its:?}\n{boot}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// A key file can hold the typed passphrase itself, so its keyslot, left out
/// as the dump or crypttab says, may be GRUB's passphrase's still (8aa4dbe21's
/// review, finding 3).  With more than twice the iterations of the strongest
/// PBKDF2 one left, that one may be another key's: nothing is copied, and a
/// note says why, whatever GRUB's version.  With twice as many or fewer, the
/// one left is copied, no note: two
/// benchmarked on one machine differ by chance (F1 of 904f1d11's review:
/// 2011023 beside the passphrase's 1923992).
#[test]
fn a_key_files_stronger_keyslot_leaves_the_cost_of_a_weaker_one_alone() {
    let p = |i, n| keyslot(i, "pbkdf2", n);
    let more = |a: &str, b: &str| vec![format!("{a}, left out as a key file's"), format!("has more than twice the iterations of {b}, the most of the others"), "benchmarked here".into()];
    let first = more("keyslot 0 (400000 iterations)", "keyslot 1 (1000 iterations)");
    let mut wrong = Vec::new();
    // (the keyslots, the key file's in 0; what is copied; what a note says)
    for (slots, cost, says) in [
        (vec![p(0, 400_000), p(1, 1000)], None, first),
        (
            vec![p(0, 400_000), p(1, 1000), p(2, 199_999)],
            None,
            more("keyslot 0 (400000 iterations)", "keyslot 2 (199999 iterations)"),
        ),
        (vec![p(0, 400_000), p(1, 1000), p(2, 200_000)], Some(200_000), vec![]),
        (vec![p(0, 2_011_023), p(1, 1_923_992)], Some(1_923_992), vec![]),
        (vec![p(0, 1000), p(1, 400_000)], Some(400_000), vec![]),
    ] {
        let slots = slots.join(", ");
        for grub in [GRUB_212, GRUB_214, Some("")] {
            let pinned = with_tab_options(&grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub), &["luks", "key-slot=0"]);
            let mut recorded = crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
            recorded
                .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
                .unwrap()
                .put("key_files", crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 0}]"#).unwrap());
            for (what, t) in [("crypttab", pinned), ("the dump", recorded.compact())] {
                let (got, notes) = grub_passphrase_cost(&built_from(&t, &[]));
                if got != cost || notes.len() != usize::from(cost.is_none()) || !says.iter().all(|x| notes[0].contains(x)) {
                    wrong.push(format!("{what}, GRUB {grub:?}, {slots}: {got:?}, {notes:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The key file whose keyslot was left out may hold the typed passphrase
/// itself, so another hash there puts the one that would be copied in doubt,
/// however many iterations either has (2a2d402a's review, findings 2 and 3):
/// counts of two hashes don't compare, and GRUB may know only one of the two.
/// Nothing is copied: sha256 benchmarked, and a note says why, whatever
/// GRUB's version and the volume key digest's hash.  Its argon2 keyslot does
/// so too, where the source's GRUB may open argon2 and the hash to copy is
/// neither sha256 nor the digest's: the digest's then, which GRUB checked.
/// One that is the digest's is copied, as GRUB knows it (bc3342b1's review,
/// finding 1).  Its own keyslot, in the boot stage, keeps the source's cost.
#[test]
fn a_key_files_keyslot_of_another_hash_puts_a_grub_passphrases_cost_in_doubt() {
    let p = |i, n, hash: &str| keyslot(i, "pbkdf2", n).replace("sha256", hash);
    let argon = keyslot(1, "argon2id", 1_048_576);
    let mut wrong = Vec::new();
    for digest in ["sha256", "sha512"] {
        for grub in [GRUB_212, GRUB_214, Some("")] {
            // (the passphrase's keyslot, the key file's; the new one's
            // iterations and hash; what a note says)
            let other = |f: &str, k: &str| Some(format!("keyslot 1 ({f}), left out as a key file's (as the dump found, or crypttab's key-slot= says), has another hash than keyslot 0 ({k}), whose cost would be copied"));
            let mut cases = vec![
                (p(0, 150_000, "sha512"), p(1, 300_000, "sha256"), None, "sha256", other("sha256", "sha512")),
                (p(0, 2_122_622, "sha512"), p(1, 6_689_480, "sha256"), None, "sha256", other("sha256", "sha512")),
                (p(0, 400_000, "sha512"), p(1, 1000, "sha256"), None, "sha256", other("sha256", "sha512")),
                (p(0, 1_000_000, "sha256"), p(1, 1_900_000, "sha512"), None, "sha256", other("sha512", "sha256")),
                (p(0, 400_000, "sha256"), p(1, 2_000_000, "sha512"), None, "sha256", other("sha512", "sha256")),
                (p(0, 2_000_000, "sha256"), p(1, 1000, "sha512"), None, "sha256", other("sha512", "sha256")),
                // One hash, whichever: copied.
                (p(0, 400_000, "sha512"), p(1, 400_000, "sha512"), Some(400_000), "sha512", None),
                (p(0, 400_000, "sha256"), argon.clone(), Some(400_000), "sha256", None),
            ];
            cases.push(if grub == GRUB_212 || digest == "sha512" {
                (p(0, 400_000, "sha512"), argon.clone(), Some(400_000), "sha512", None)
            } else {
                (p(0, 400_000, "sha512"), argon.clone(), None, digest, Some("GRUB may not know the hash of keyslot 0 (sha512), whose cost would be copied".into()))
            });
            for (pass, file, cost, hash, says) in cases {
                let slots = format!("{pass}, {file}");
                let f = crate::json::parse(&file).unwrap();
                let own = match f.get_u64_lenient("kdf_iterations") {
                    Some(n) => vec![format!("--pbkdf-force-iterations={n} "), format!("--hash={} ", f.get_str("kdf_hash").unwrap())],
                    None => vec!["--pbkdf=argon2id ".into(), "--pbkdf-memory=1048576 ".into()],
                };
                let digests = |t: &str| swapped(t, r#""tokens":[]"#, &format!(r#""tokens":[],"digest_hashes":["{digest}"]"#));
                let pinned = with_tab_options(&grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub), &["luks", "key-slot=1"]);
                let mut recorded = crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
                recorded
                    .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
                    .unwrap()
                    .put("key_files", crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 1}]"#).unwrap());
                for (what, t) in [("crypttab", pinned), ("the dump", recorded.compact())] {
                    let b = built_from(&digests(&t), &[]);
                    assert!(b.problems.is_empty(), "{:?}", b.problems);
                    let (c, notes) = (root_passphrase(&b), pbkdf_notes(&b));
                    let its = cost.map_or(String::new(), |n| format!("--pbkdf-force-iterations={n} "));
                    let noted = match &says {
                        None => notes.is_empty(),
                        Some(x) => notes.len() == 1 && notes[0].contains(x) && notes[0].contains(&format!("gets PBKDF2 with {hash}, which GRUB opens")),
                    };
                    let boot = boot_key_adds(&b).join("\n");
                    if !(c.contains("--pbkdf=pbkdf2 ")
                        && c.contains(&its)
                        && c.contains("--pbkdf-force-iterations") == cost.is_some()
                        && c.contains(&format!("--hash={hash} "))
                        && noted
                        && own.iter().all(|o| boot.contains(o)))
                    {
                        wrong.push(format!("{what}, GRUB {grub:?}, digest {digest}, {slots}: {c}\n{notes:?}\n{boot}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Nothing copied, but the PBKDF2 keyslots the passphrase may have opened all
/// have one hash: the new keyslot gets that one, not the volume key digest's,
/// which none of them has (F6 of 904f1d11's review: both sha256 beside a
/// sha512 digest).  Not where an argon2 keyslot may be the passphrase's and
/// the PBKDF2 ones, a key file's all, have a hash that GRUB may not know: the
/// digest's then, which it checked, as with no PBKDF2 keyslot of the
/// passphrase's at all.  The note names the hash, whichever it is.
#[test]
fn a_benchmarked_grub_passphrase_gets_the_hash_its_keyslots_agree_on() {
    let p = |i, n, hash: &str| keyslot(i, "pbkdf2", n).replace("sha256", hash);
    let argon = keyslot(0, "argon2id", 262_144);
    let mut wrong = Vec::new();
    // (the keyslots, the key file's in 1; GRUB; the digest's hash; the new
    // keyslot's)
    for (slots, grub, digest, hash) in [
        (vec![p(0, 1000, "sha256"), p(1, 400_000, "sha256")], GRUB_212, "sha512", "sha256"),
        (vec![p(0, 1000, "sha256"), p(1, 400_000, "sha256")], GRUB_214, "sha512", "sha256"),
        (vec![p(0, 1000, "sha512"), p(1, 400_000, "sha512")], GRUB_214, "sha256", "sha512"),
        (vec![p(0, 1000, "sha512"), p(1, 400_000, "sha256")], GRUB_214, "sha512", "sha256"),
        (vec![argon.clone(), p(1, 1000, "sha256"), p(2, 1000, "sha256")], GRUB_214, "sha512", "sha256"),
        (vec![argon.clone(), p(1, 1000, "sha256"), p(2, 1000, "sha512")], GRUB_214, "sha256", "sha256"),
        (vec![argon.clone(), p(1, 1000, "sha256")], GRUB_212, "sha512", "sha512"),
    ] {
        let t = swapped(
            &with_tab_options(&grub_luks_layout(&slots.join(", "), Some("/etc/keys/root.key"), grub), &["luks", "key-slot=1"]),
            r#""tokens":[]"#,
            &format!(r#""tokens":[],"digest_hashes":["{digest}"]"#),
        );
        let b = built_from(&t, &[]);
        let (c, notes) = (root_passphrase(&b), pbkdf_notes(&b));
        if !(c.contains("--pbkdf=pbkdf2 ")
            && !c.contains("--pbkdf-force-iterations")
            && c.matches("--hash=").count() == 1
            && c.contains(&format!("--hash={hash} "))
            && notes.len() == 1
            && notes[0].contains(&format!("gets PBKDF2 with {hash}, which GRUB opens")))
        {
            wrong.push(format!("GRUB {grub:?}, digest {digest}, {slots:?}: {c}\n{notes:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Nothing copied, the container keeps the volume key's size still: a
/// keyslot's that may be the passphrase's (the first), not the dump's first
/// one's, which can be unbound, its key of another size (bc3342b1's review,
/// finding 3).  With none that may be the passphrase's, the dump's first.  A
/// key luksFormat refuses (OPAL's, the cipher's and the drive's together) is
/// looked for in the same keyslot, before the wipe.
#[test]
fn a_container_whose_cost_isnt_copied_keeps_the_passphrases_keyslots_key_size() {
    let bits = |k: String, n: u32| swapped(&k, r#""key_bits": 512"#, &format!(r#""key_bits": {n}"#));
    let sha512 = |k: String| swapped(&k, r#""sha256""#, r#""sha512""#);
    let (p, a) = (|i, n| keyslot(i, "pbkdf2", n), |i| keyslot(i, "argon2id", 262_144));
    let unbound = || bits(p(0, 1000), 256);
    let tpm = |i: &str| format!(r#"{{"id": "0", "type": "systemd-tpm2", "keyslots": [{i}]}}"#);
    let deepin = r#", {"id": "1", "type": "usec-full-crypt", "keyslots": ["1"]}"#;
    let plan = |slots: &[String], tokens: &str, grub, segment: &str| {
        let mut v = crate::json::parse(&grub_luks_layout(&slots.join(", "), None, grub)).unwrap();
        let c = v.at_mut(&["storage", "disks", "0", "partitions", "2", "content"]).unwrap();
        c.put("tokens", crate::json::parse(&format!("[{tokens}]")).unwrap());
        c.put("key_files", crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 2}]"#).unwrap());
        if !segment.is_empty() {
            c.put("segments", crate::json::parse(&format!("[{segment}]")).unwrap());
        }
        built_from(&v.compact(), &[])
    };
    let mut wrong = Vec::new();
    // (the keyslots, a TPM's in 0 and a key file's in 2; the tokens; GRUB; the
    // key size; whether a cost is copied)
    for (slots, tokens, grub, size, copied) in [
        (vec![unbound(), p(1, 400_000), sha512(p(2, 400_000))], tpm(r#""0""#), GRUB_212, 512, false),
        (vec![unbound(), p(1, 1000), p(2, 400_000)], tpm(r#""0""#), GRUB_212, 512, false),
        (vec![unbound(), a(1)], tpm(r#""0""#), GRUB_212, 512, false),
        (vec![unbound(), a(1), p(3, 400_000)], tpm(r#""0""#), GRUB_214, 512, false),
        (vec![unbound(), a(1), p(3, 400_000)], tpm(r#""0""#) + deepin, GRUB_212, 512, false),
        (vec![unbound(), p(1, 400_000)], tpm(r#""0""#), GRUB_212, 512, true),
        (vec![unbound(), p(1, 400_000)], tpm(r#""0", "1""#), GRUB_212, 256, false),
    ] {
        let b = plan(&slots, &tokens, grub, "");
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let c = luks_format_of(&b).join(" ");
        if !c.contains(&format!("--key-size={size} ")) || c.matches("--key-size=").count() != 1 || pbkdf_notes(&b).is_empty() != copied {
            wrong.push(format!("GRUB {grub:?}, {tokens}, {slots:?}: {c}\n{:?}", pbkdf_notes(&b)));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    let opal = r#"{"id": "0", "type": "hw-opal-crypt", "offset": "16777216", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512}"#;
    let slots = [unbound(), bits(p(1, 400_000), 768), sha512(p(2, 400_000))];
    let codes: Vec<ProblemCode> = plan(&slots, &tpm(r#""0""#), GRUB_212, opal).coded_problems().0.iter().map(|p| p.code).collect();
    assert_eq!(codes, [ProblemCode::OpalKeySize]);
}

/// An argon2 keyslot left out as a key file's may be the typed passphrase's
/// still, when the key file holds it and GRUB opens argon2 keyslots: the
/// PBKDF2 one left lends its cost as ever, but a count too low for a
/// passphrase gets a note (F7 of 904f1d11's review: 1000).  None with a GRUB
/// before 2.14, whose passphrase opened a PBKDF2 one, nor for a count a
/// benchmark may have given, nor with no argon2 keyslot left out.
#[test]
fn a_weak_cost_beside_a_key_files_argon2_keyslot_gets_a_note() {
    let argon = keyslot(1, "argon2id", 1_048_576);
    let mut wrong = Vec::new();
    for (n, file, grub, noted) in [
        (1000, &argon, GRUB_214, true),
        (1000, &argon, Some(""), true),
        (99_999, &argon, GRUB_214, true),
        (100_000, &argon, GRUB_214, false),
        (2_000_000, &argon, GRUB_214, false),
        (1000, &argon, GRUB_212, false),
        (1000, &keyslot(1, "pbkdf2", 1000), GRUB_214, false),
    ] {
        let slots = format!("{}, {file}", keyslot(0, "pbkdf2", n));
        let pinned = with_tab_options(&grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub), &["luks", "key-slot=1"]);
        let mut recorded = crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
        recorded
            .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
            .unwrap()
            .put("key_files", crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 1}]"#).unwrap());
        for (what, t) in [("crypttab", pinned), ("the dump", recorded.compact())] {
            let (cost, notes) = grub_passphrase_cost(&built_from(&t, &[]));
            let said = [
                format!("the cost of the source's keyslot 0, {n} iterations of PBKDF2"),
                "keyslot 1 (argon2), left out as a key file's".into(),
                "cryptsetup luksConvertKey --pbkdf=pbkdf2".into(),
            ];
            if cost != Some(n) || notes.len() != usize::from(noted) || !notes.iter().all(|x| said.iter().all(|y| x.contains(y))) {
                wrong.push(format!("{what}, GRUB {grub:?}, {slots}: {cost:?}, {notes:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The keyslot deepin's usec-full-crypt token names is the typed passphrase's
/// (the user's decision, 2026-12-14), so where GRUB reads /boot through the
/// container its PBKDF2 cost and hash are copied, no note, whatever the
/// others are and whatever GRUB opens: a cheap one, a key file's with more
/// iterations or another hash, an argon2 one.  An argon2 one's cost is none
/// for PBKDF2, and no other keyslot's is taken for it: benchmarked, and a
/// note names it, as for any passphrase known to be argon2, by a GRUB that
/// opened it (2.14) or can't have (2.12).  (2a2d402a's review, finding 1:
/// every keyslot a token names was left out.)
#[test]
fn deepins_token_says_which_keyslot_is_a_grub_passphrases() {
    let sha512 = |k: String| k.replace(r#""sha256""#, r#""sha512""#);
    let p = |i, n| keyslot(i, "pbkdf2", n);
    let a = |i| keyslot(i, "argon2id", 262_144);
    let mut wrong = Vec::new();
    // (the keyslots, deepin's first; its iterations and hash, or none)
    for (slots, cost) in [
        (vec![p(0, 2_000_000)], Some((2_000_000, "sha256"))),
        (vec![p(0, 2_000_000), p(1, 1000)], Some((2_000_000, "sha256"))),
        (vec![p(0, 1000), p(1, 2_000_000)], Some((1000, "sha256"))),
        (vec![p(0, 400_000), sha512(p(1, 2_000_000))], Some((400_000, "sha256"))),
        (vec![sha512(p(0, 400_000)), p(1, 2_000_000)], Some((400_000, "sha512"))),
        (vec![p(0, 1000), a(1)], Some((1000, "sha256"))),
        (vec![sha512(p(0, 1000)), a(1)], Some((1000, "sha512"))),
        (vec![a(0), p(1, 1000)], None),
        (vec![a(0), p(1, 2_000_000)], None),
        (vec![a(0), a(1)], None),
        (vec![a(0)], None),
    ] {
        let slots = slots.join(", ");
        for grub in [GRUB_212, GRUB_214, Some("")] {
            let deepin = |t: String| {
                swapped(&t, r#""tokens":[]"#, r#""tokens":[{"id":"0","type":"usec-full-crypt","keyslots":["0"]}],"digest_hashes":["sha256"]"#)
            };
            let tab = |options: &[&str]| deepin(with_tab_options(&grub_luks_layout(&slots, Some("/etc/keys/root.key"), grub), options));
            let mut recorded = crate::json::parse(&grub_luks_layout(&slots, None, grub)).unwrap();
            recorded
                .at_mut(&["storage", "disks", "0", "partitions", "2", "content"])
                .unwrap()
                .put("key_files", crate::json::parse(r#"[{"key_file": "/crypto_keyfile.bin", "slot": 1}]"#).unwrap());
            for (what, t) in [
                ("no key file", deepin(with_tab_options(&grub_luks_layout(&slots, None, grub), &["luks"]))),
                ("crypttab's", tab(&["luks"])),
                ("crypttab's in 1", tab(&["luks", "key-slot=1"])),
                ("crypttab's in 0", tab(&["luks", "key-slot=0"])),
                ("the dump's", deepin(recorded.compact())),
            ] {
                let b = built_from(&t, &[]);
                assert!(b.problems.is_empty(), "{:?}", b.problems);
                let (c, notes) = (root_passphrase(&b), pbkdf_notes(&b));
                let ok = match cost {
                    Some((n, h)) => c.contains(&format!("--pbkdf=pbkdf2 --pbkdf-force-iterations={n} --hash={h} ")) && notes.is_empty(),
                    None => {
                        c.contains("--pbkdf=pbkdf2 ")
                            && c.contains("--hash=sha256 ")
                            && !c.contains("iterations")
                            && notes.len() == 1
                            && ["keyslot 0, the passphrase's as deepin's usec-full-crypt token says, is argon2id", "benchmarked here"].iter().all(|x| notes[0].contains(x))
                    }
                };
                if !ok {
                    wrong.push(format!("{what}, GRUB {grub:?}, {slots}: {c}\n{notes:?}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `luks_grub_passphrase_keyslot`: the strongest PBKDF2 keyslot; with a GRUB
/// that may open argon2 ones, none beside an argon2 one (both kinds' ids).
/// Tokens' and reencrypt keyslots aren't the passphrase's, nor one left out
/// of the view as a key file's, of either kind, unless it is a PBKDF2 one of
/// another hash or with more than twice the iterations, or an argon2 one that
/// GRUB may open beside another hash than sha256 and the volume key digest's.
#[test]
fn luks_grub_passphrase_keyslot_leaves_pbkdf2_beside_argon2_to_doubt() {
    let c = |slots: &[&String], tokens: &str| {
        let slots: Vec<&str> = slots.iter().map(|s| s.as_str()).collect();
        crate::json::parse(&format!(r#"{{"keyslots": [{}], "tokens": [{tokens}]}}"#, slots.join(", "))).unwrap()
    };
    // (The keyslot copied, or the reasons for none, each by its first words.)
    let id_of = |c: &Value, view: &Value, argon2: bool| {
        luks_grub_passphrase_keyslot(c, view, argon2.then_some("2.14-1"))
            .map(|k| k.get_str("id").unwrap().to_string())
            .map_err(|d| {
                let said = |w: &String| {
                    let w = w.replace(&format!("{KEY_FILES}, "), "");
                    // (Each reason's own part: from the first to the second.)
                    [
                        ("so it may be ", " a key file's"),
                        ("the same hash (", ")"),
                        ("", ", the most of the others"),
                        ("", ", whose cost would be copied: "),
                        ("", " the passphrase opened"),
                        ("the source has ", " of the passphrase's"),
                    ]
                    .iter()
                    .find_map(|(a, z)| Some(w.split_once(a)?.1.split_once(z)?.0.to_string()))
                    .unwrap_or_else(|| panic!("{w}"))
                };
                d.why.iter().map(said).collect::<Vec<_>>()
            })
    };
    let id = |c: Value, argon2| id_of(&c, &c, argon2);
    let one = |i: &str| Ok(i.to_string());
    let doubt = |a: &str, p: &str| Err(vec![format!("keyslot {a} (argon2), and {p} (PBKDF2)")]);
    let none = || Err(vec!["no PBKDF2 keyslot".to_string()]);
    let stronger = |f: &str, n: u64, p: &str, m: u64| format!("keyslot {f} ({n} iterations), has more than twice the iterations of keyslot {p} ({m} iterations)");
    let (a0, p1, p2) = (keyslot(0, "argon2id", 262_144), keyslot(1, "pbkdf2", 100_000), keyslot(2, "pbkdf2", 400_000));
    let i0 = keyslot(0, "argon2i", 262_144);
    assert_eq!(id(c(&[&a0, &p1], ""), false), one("1"));
    assert_eq!(id(c(&[&a0, &p1], ""), true), doubt("0", "keyslot 1"));
    assert_eq!(id(c(&[&i0, &p1], ""), true), doubt("0", "keyslot 1"));
    assert_eq!(id(c(&[&a0, &p1, &p2], ""), true), doubt("0", "keyslots 1, 2"));
    assert_eq!(id(c(&[&a0, &p1, &p2], ""), false), one("2"));
    // One of them left out as a key file's: the argon2 one, no doubt; a
    // weaker PBKDF2 one, the others' as if it weren't there; one more than
    // twice as strong, none is copied, unless the others are in doubt without
    // it.
    let all = c(&[&a0, &p1, &p2], "");
    assert_eq!(id_of(&all, &c(&[&p1, &p2], ""), true), one("2"));
    assert_eq!(id_of(&all, &c(&[&a0, &p2], ""), false), one("2"));
    assert_eq!(id_of(&all, &c(&[&a0, &p2], ""), true), doubt("0", "keyslot 2"));
    assert_eq!(id_of(&all, &c(&[&a0, &p1], ""), false), Err(vec![stronger("2", 400_000, "1", 100_000)]));
    assert_eq!(id_of(&all, &c(&[&a0, &p1], ""), true), doubt("0", "keyslot 1"));
    assert_eq!(id_of(&all, &c(&[&a0], ""), true), none());
    // Twice the iterations are no more than twice; a crafted dump's count
    // doubles past none.
    for (file, pass, copied) in [(200_000, 100_000, true), (200_001, 100_000, false), (u64::MAX, u64::MAX / 2 + 1, true), (u64::MAX, 1, false)] {
        let (p1, p2) = (keyslot(1, "pbkdf2", pass), keyslot(2, "pbkdf2", file));
        let got = id_of(&c(&[&p1, &p2], ""), &c(&[&p1], ""), false);
        assert_eq!(got, if copied { one("1") } else { Err(vec![stronger("2", file, "1", pass)]) }, "{file}, {pass}");
    }
    // One kind alone: no doubt.  The first of two as strong.
    assert_eq!(id(c(&[&p2, &p1], ""), true), one("2"));
    assert_eq!(id(c(&[&p1, &keyslot(3, "pbkdf2", 100_000)], ""), true), one("1"));
    assert_eq!(id(c(&[&a0], ""), true), none());
    assert_eq!(id(c(&[&a0], ""), false), none());
    // A token's keyslot (of either kind) isn't the passphrase's.
    let tpm = |i: u32| format!(r#"{{"id": "0", "type": "systemd-tpm2", "keyslots": ["{i}"]}}"#);
    assert_eq!(id(c(&[&a0, &p1, &p2], &tpm(2)), true), doubt("0", "keyslot 1"));
    assert_eq!(id(c(&[&a0, &p1, &p2], &tpm(0)), true), one("2"));
    // deepin's names the passphrase's: that one alone counts, of either kind.
    // Not when a TPM's names it too, or deepin's names two.
    let deepin = |i: &str| format!(r#"{{"id": "1", "type": "usec-full-crypt", "keyslots": [{i}]}}"#);
    for argon2 in [false, true] {
        assert_eq!(id(c(&[&a0, &p1, &p2], &deepin(r#""1""#)), argon2), one("1"));
        assert_eq!(id_of(&c(&[&a0, &p1, &p2], &deepin(r#""1""#)), &c(&[&a0, &p2], ""), argon2), one("1"));
        assert_eq!(id(c(&[&a0, &p1, &p2], &deepin(r#""0""#)), argon2), none());
        assert_eq!(id(c(&[&p1, &p2], &format!("{}, {}", deepin(r#""1""#), tpm(1))), argon2), one("2"));
        assert_eq!(id(c(&[&p1, &p2, &keyslot(3, "pbkdf2", 1000)], &deepin(r#""1", "2""#)), argon2), one("3"));
    }
    // A reencrypt keyslot is no passphrase's: not counted.
    let re = r#"{"id": "3", "type": "reencrypt", "kdf": "pbkdf2", "kdf_iterations": 900000}"#.to_string();
    assert_eq!(id(c(&[&a0, &p1, &re], ""), true), doubt("0", "keyslot 1"));
    assert_eq!(id(c(&[&a0, &p1, &re], ""), false), one("1"));
    // Several hashes among the PBKDF2 ones the passphrase may have opened:
    // none.  Not a token's, nor a reencrypt one's (its hash isn't recorded
    // here).
    let s2 = keyslot(2, "pbkdf2", 400_000).replace("sha256", "sha512");
    let two = c(&[&a0, &p1, &s2], "");
    let words = || Err(vec!["keyslot 1 sha256, keyslot 2 sha512".to_string()]);
    assert_eq!(id_of(&two, &two, false), words());
    assert_eq!(id(c(&[&a0, &p1, &s2], &tpm(2)), false), one("1"));
    // Nor one of another hash left out as a key file's, stronger or weaker;
    // one more than twice as strong of the same hash is a reason of its own.
    let other = |f: &str, p: &str| format!("keyslot {f}, has another hash than keyslot {p}");
    assert_eq!(id_of(&two, &c(&[&a0, &p1], ""), false), Err(vec![other("2 (sha512)", "1 (sha256)")]));
    assert_eq!(id_of(&two, &c(&[&a0, &s2], ""), false), Err(vec![other("1 (sha256)", "2 (sha512)")]));
    let p3 = keyslot(3, "pbkdf2", 1000);
    assert_eq!(
        id_of(&c(&[&p1, &s2, &p3], ""), &c(&[&p3], ""), false),
        Err(vec![other("2 (sha512)", "3 (sha256)"), stronger("1", 100_000, "3", 1000)])
    );
    // They aren't weighed where those left are in doubt without them.
    assert_eq!(id_of(&two, &c(&[&a0, &s2], ""), true), doubt("0", "keyslot 2"));
    assert_eq!(id_of(&c(&[&p1, &s2, &p3], ""), &c(&[&s2, &p3], ""), false), Err(vec!["keyslot 2 sha512, keyslot 3 sha256".into()]));
    // An argon2 one left out: only with a GRUB that may open it, beside
    // another hash than sha256; no PBKDF2 one of sha256 left out with it.
    let argon = || Err(vec!["keyslot 0 (argon2), may be the one".to_string()]);
    assert_eq!(id_of(&c(&[&a0, &s2], ""), &c(&[&s2], ""), true), argon());
    assert_eq!(id_of(&c(&[&a0, &s2], ""), &c(&[&s2], ""), false), one("2"));
    assert_eq!(id_of(&c(&[&a0, &p1], ""), &c(&[&p1], ""), true), one("1"));
    assert_eq!(id_of(&two, &c(&[&s2], ""), true), Err(vec![other("1 (sha256)", "2 (sha512)")]));
    // (A hash the dump doesn't record is the digest's, which GRUB checked.)
    let n2 = s2.replace(r#""kdf_hash": "sha512", "#, "");
    assert_eq!(id_of(&c(&[&a0, &n2], ""), &c(&[&n2], ""), true), one("2"));
    // Nor beside a recorded one that is the digest's.
    for (digest, want) in [("sha512", one("2")), ("sha256", argon())] {
        let mut all = c(&[&a0, &s2], "");
        all.put("digest_hashes", Value::Arr(vec![digest.into()]));
        assert_eq!(id_of(&all, &c(&[&s2], ""), true), want, "{digest}");
    }
}

/// Whether GRUB may open argon2 keyslots: from 2.14 on (2.13, its
/// development version, may), by the version of a package that is GRUB's
/// own, or LoaderInfo's when that is later; unknown, it may, a LoaderInfo
/// alone telling nothing of an earlier one (a patched build says it too).
#[test]
fn grubs_version_says_whether_it_opens_argon2() {
    let two = format!("{}, {}", keyslot(0, "argon2id", 262_144), keyslot(1, "pbkdf2", 100_000));
    let copied = |packages: &str, info: Option<&str>| {
        let mut v = crate::json::parse(&grub_luks_layout(&two, None, Some(""))).unwrap();
        let boot = v.at_mut(&["boot"]).unwrap();
        boot.put("packages", crate::json::parse(packages).unwrap());
        if let Some(i) = info {
            let efi = format!(r#"{{"loader_interface": {{"loader_info": "{i}"}}}}"#);
            boot.put("efi", crate::json::parse(&efi).unwrap());
        }
        let (n, notes) = grub_passphrase_cost(&built_from(&v.compact(), &[]));
        assert_eq!(notes.len(), usize::from(n.is_none()), "{packages} {info:?}: {notes:?}");
        n == Some(100_000)
    };
    for (old, packages, info) in [
        (true, r#"{"grub2-common": "2.12-9+deb13u4", "grub-efi-amd64-signed": "1+2.12+9+deb13u4"}"#, None),
        (true, r#"{"grub-pc": "2.06-13+deb12u2"}"#, None),
        (true, r#"{"grub": "2:2.12-3"}"#, Some("GRUB 2.12")),
        (true, r#"{"grub": "2.12_2"}"#, Some("rEFInd 0.14.2")),
        (true, r#"{"grub2-tools": "2.12-66.fc44"}"#, None),
        (false, r#"{"grub2-common": "2.14-160100.3.3"}"#, None),
        (false, r#"{"grub": "2:2.16-1"}"#, None),
        (false, r#"{"grub-common": "2.13-1"}"#, None),
        (false, r#"{"grub": "r1234.abcdef-1"}"#, None),
        // The ESP's GRUB is newer than the package.
        (false, r#"{"grub": "2:2.12-3"}"#, Some("GRUB 2.14")),
        // No package whose version is GRUB's own.
        (false, r#"{"anduinos-grub": "2.0.5+repack1-2+resolute"}"#, None),
        (false, r#"{"grub-btrfs": "4.14-1", "grub-efi-amd64-signed": "1+2.12+9+deb13u4"}"#, None),
        (false, "{}", None),
        (false, "{}", Some("GRUB 2.12")),
    ] {
        assert_eq!(copied(packages, info), old, "{packages} {info:?}");
    }
}

/// crypto-3's other half (rank 10, A29 concern 3): a cheap PBKDF2 key-file
/// keyslot listed first sets a typed passphrase's cost when GRUB doesn't
/// read the container.  The user kept the first untokened keyslot's cost
/// for those (2026-12-21).
#[test]
#[ignore = "crypto-3: rank 10's narrowing not taken, the user kept the first untokened keyslot for containers GRUB doesn't read"]
fn a_typed_passphrase_doesnt_take_a_cheap_first_keyslots_cost() {
    let cheap = PBKDF2_SLOT1
        .replace(r#""id": "1""#, r#""id": "0""#)
        .replace("2000000", "1000");
    let slow = ARGON2_SLOT0.replace(r#""id": "0""#, r#""id": "1""#);
    let b = built_from(&grub_luks_layout(&format!("{cheap}, {slow}"), None, None), &[]);
    let c = root_passphrase(&b);
    assert!(
        !c.contains("--pbkdf-force-iterations=1000 "),
        "a typed passphrase at 1000 PBKDF2 iterations: {c}"
    );
}

/// crypto-5: crypttab's `key-slot=` has cryptsetup try that slot alone, so
/// the key file's (or the passphrase's) keyslot must be made in it, or load
/// must refuse.
#[test]
fn crypttab_key_slot_is_the_slot_the_key_gets() {
    let mut wrong = Vec::new();
    for (key, slot) in [(Some("/etc/keys/data.key"), 0), (None, 1)] {
        let option = format!("key-slot={slot}");
        let b = built_from(&data_luks("", key, &["luks", &option]), &[]);
        let cryptsetup: Vec<String> = every_command(&b)
            .lines()
            .filter(|l| l.contains("cryptsetup "))
            .map(str::to_string)
            .collect();
        assert!(cryptsetup.iter().any(|l| l.contains("luksFormat")), "{cryptsetup:#?}");
        let pinned = cryptsetup.iter().any(|l| {
            [format!("key-slot={slot}"), format!("key-slot {slot}"), format!(" -S {slot}")]
                .iter()
                .any(|x| l.contains(x.as_str()))
        });
        if !pinned && !b.problems.iter().any(|p| p.contains("key-slot")) {
            wrong.push(format!(
                "{option}, key {key:?}: problems {:?}, {cryptsetup:#?}",
                b.problems
            ));
        }
    }
    assert!(wrong.is_empty(), "key-slot= isn't honoured: {wrong:#?}");
}

/// The luksFormat of the LUKS container on /dev/vdb2, as argv words.
fn luks_format_of(b: &Built) -> Vec<String> {
    b.stages
        .iter()
        .flat_map(|(_, c)| c)
        .find(|c| c.argv.get(1).is_some_and(|a| a == "luksFormat"))
        .map(|c| c.argv.clone())
        .unwrap_or_default()
}

/// The boot stage's scripts that add a keyslot.
fn boot_key_adds(b: &Built) -> Vec<String> {
    b.stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.first().is_some_and(|a| a == "sh"))
        .filter_map(|c| c.argv.last())
        .filter(|s| s.contains("luksAddKey"))
        .cloned()
        .collect()
}

/// The temporary key's removal (`temp_key_removal`, both kinds of boot
/// key step that make it) under sh with a fake cryptsetup: with the key
/// gone, no cryptsetup, exit 0 as before, and one `warning:` line naming
/// the device and how to find and remove the leftover keyslot by hand;
/// with the key there (and opening the device), luksRemoveKey and no
/// warning.
#[test]
fn temp_key_removal_warns_when_the_temporary_key_is_gone() {
    use std::os::unix::fs::PermissionsExt;
    let d = crate::testutil::TempDir::new("temp-key-removal");
    let log = d.path().join("log");
    let fake = d.path().join("cryptsetup");
    std::fs::write(&fake, format!("#!/bin/sh\necho \"cryptsetup $*\" >> {}\nexit 0\n", log.display())).unwrap();
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let tmp = d.path().join("keys/cryptdata").to_string_lossy().into_owned();
    let script = temp_key_removal(&tmp, "cryptdata", "/dev/vdb3", "/mnt/bko-target", "/crypto_keyfile.bin", " --keyfile-offset=512 --keyfile-size=4096");
    let run = || {
        std::process::Command::new("sh")
            .args(["-c", &script])
            .env("PATH", format!("{}:/usr/bin:/bin", d.path().display()))
            .output()
            .unwrap()
    };
    let o = run();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(!log.exists(), "no cryptsetup: {}", std::fs::read_to_string(&log).unwrap_or_default());
    let w: Vec<&str> = err.lines().filter(|l| l.contains("warning:")).collect();
    assert_eq!(w, [temp_key_gone_text(&tmp, "cryptdata", "/dev/vdb3", "/mnt/bko-target", "/crypto_keyfile.bin", " --keyfile-offset=512 --keyfile-size=4096")], "{err}");
    // The restored key file's keyslot (GRUB's cryptodisk, the encrypt
    // hook, crypttab unlock with it) and a token's are named to keep, the
    // key file tested with crypttab's slice, so a passphrase-only test
    // can't make either look like the leftover one.
    for part in [
        "warning: cryptdata: the temporary key ",
        "its keyslot on /dev/vdb3, if one is left, was not removed",
        "cryptsetup luksDump /dev/vdb3",
        "cryptsetup open --test-passphrase --key-slot=N /dev/vdb3",
        "cryptsetup open --test-passphrase --key-slot=N --key-file=/mnt/bko-target/crypto_keyfile.bin --keyfile-offset=512 --keyfile-size=4096 /dev/vdb3 whether the restored key file /crypto_keyfile.bin does",
        "Keep the keyslot of the restored key file: the restored system unlocks /dev/vdb3 with it.",
        "every keyslot the Tokens section of luksDump names (systemd-tpm2, systemd-fido2, clevis)",
        "cryptsetup luksKillSlot /dev/vdb3 N, giving a key that opens another keyslot (the passphrase it asks for, or --key-file=FILE)",
        "Never remove the last keyslot a key you have opens.",
    ] {
        assert!(w[0].contains(part), "{part}: {}", w[0]);
    }
    std::fs::create_dir_all(d.path().join("keys")).unwrap();
    std::fs::write(&tmp, b"k").unwrap();
    let o = run();
    let err = String::from_utf8_lossy(&o.stderr).into_owned();
    assert_eq!(o.status.code(), Some(0), "{err}");
    assert!(err.is_empty(), "{err}");
    let ran = std::fs::read_to_string(&log).unwrap();
    assert!(ran.ends_with(&format!("cryptsetup luksRemoveKey /dev/vdb3 {tmp}\n")), "{ran}");
}

/// crypto-5, what each key gets: with a key file, the key file's
/// luksAddKey takes keyslot N (and its test asks that keyslot alone),
/// while luksFormat's key, temporary or --key-file's, takes another; a
/// typed passphrase is luksFormat's, in N.  Both spellings; a keyslot the
/// header can't have, or none at all, leaves the steps as they were.
#[test]
fn crypttab_key_slot_goes_to_the_key_crypttab_opens_with() {
    let key = Some("/etc/keys/data.key");
    let slot_args = |v: &[String]| -> Vec<String> {
        v.iter().filter(|a| a.starts_with("--key-slot")).cloned().collect()
    };
    // The key file, temporary key: keyslot 0 is the key file's.
    for (option, n, other) in [("key-slot=0", 0, 1), ("keyslot=2", 2, 0), ("key-slot=1", 1, 0)] {
        let b = built_from(&data_luks("", key, &["luks", option]), &[]);
        assert!(b.problems.is_empty(), "{option}: {:?}", b.problems);
        let f = luks_format_of(&b);
        assert_eq!(slot_args(&f), [format!("--key-slot={other}")], "{option}: {f:?}");
        let adds = boot_key_adds(&b);
        assert_eq!(adds.len(), 1, "{option}: {adds:#?}");
        assert!(
            adds[0].contains(&format!(
                "cryptsetup open --test-passphrase --key-slot={n} --key-file="
            )) && adds[0].contains(&format!(
                "cryptsetup luksAddKey --key-file={RUN_DIR}/keys/data --key-slot={n} /dev/vdb2 "
            )),
            "{option}: {}",
            adds[0]
        );
    }
    // --key-file given: its key takes another keyslot, the key file's is
    // added in N beside it.
    let b = built_from(
        &data_luks("", key, &["luks", "key-slot=0"]),
        &["--key-file", "data=/root/pass"],
    );
    assert_eq!(slot_args(&luks_format_of(&b)), ["--key-slot=1"]);
    let adds = boot_key_adds(&b);
    assert_eq!(adds.len(), 1, "{adds:#?}");
    assert!(
        adds[0].contains("--test-passphrase --key-slot=0 ")
            && adds[0].contains("luksAddKey --key-file=/root/pass --key-slot=0 /dev/vdb2 "),
        "{}",
        adds[0]
    );
    // A typed passphrase (no key file): luksFormat's, in N; nothing in boot.
    let b = built_from(&data_luks("", None, &["luks", "key-slot=3"]), &[]);
    assert_eq!(slot_args(&luks_format_of(&b)), ["--key-slot=3"]);
    assert!(boot_key_adds(&b).is_empty());
    // As before: no key-slot=, or one LUKS2 hasn't (a note says so).
    for (opts, noted) in [(&["luks"][..], false), (&["luks", "key-slot=32"][..], true)] {
        for k in [key, None] {
            let b = built_from(&data_luks("", k, opts), &[]);
            // The temporary key's removal says how to test a key against
            // one keyslot (--key-slot=N) should that key be gone
            // (temp_key_gone_text): no keyslot option on any cryptsetup.
            let all = every_command(&b).replace("--key-slot=N ", "");
            assert!(!all.contains("key-slot"), "{opts:?} {k:?}: {all}");
            assert_eq!(
                b.notes.iter().any(|n| n.contains("key-slot=32")),
                noted,
                "{opts:?}: {:?}",
                b.notes
            );
        }
    }
}

/// A link refusal's text with crypttab's key-slot=N names the keyslot
/// the format stage put its key in (luksFormat's --key-slot=M) as the one
/// a temporary key is in (crate::keylink's refused_text works M out
/// on its own): with the temporary key alone (`Kept::Temp`) and beside
/// GRUB's passphrase (`Kept::TempOr`), for N 0 and not 0; and only if the
/// format stage had no --key-file, whose key M would hold instead.
#[test]
fn a_key_slot_refusal_names_the_format_stage_keyslot() {
    let key = Some("/etc/keys/data.key");
    let cryptodisk = |opt: &str| {
        let t = swapped(
            &sample::luks_keyfile(),
            r#""key_file": "/etc/keys/root.key", "options": ["luks"]"#,
            &format!(r#""key_file": "/etc/keys/root.key", "options": ["luks", "{opt}"]"#),
        );
        let t = swapped(
            &t,
            r#",
      {"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"}"#,
            "",
        );
        let t = swapped(
            &t,
            r#""mounts": []"#,
            r#""mounts": [{"target": "/", "source": "/dev/mapper/cryptroot", "device": "dm-1", "fstype": "btrfs", "size_bytes": 14178844672, "used_bytes": 2147483648}]"#,
        );
        swapped(
            &t,
            r#""grub": {"debconf""#,
            r#""grub": {"default_grub": {"GRUB_ENABLE_CRYPTODISK": "y"}, "debconf""#,
        )
    };
    for n in [0u64, 1, 2] {
        let opt = format!("key-slot={n}");
        for (kind, layout, dev, grub) in [
            ("temporary key", data_luks("", key, &["luks", &opt]), "/dev/vdb2", false),
            ("GRUB's cryptodisk", cryptodisk(&opt), "/dev/vdb3", true),
        ] {
            let tag = format!("{kind}, {opt}");
            let b = built_from(&layout, &[]);
            assert!(b.problems.is_empty(), "{tag}: {:?}", b.problems);
            let f = luks_format_of(&b);
            let m: Vec<&String> = f.iter().filter(|a| a.starts_with("--key-slot=")).collect();
            assert_eq!(m.len(), 1, "{tag}: {f:?}");
            let m = m[0].trim_start_matches("--key-slot=");
            assert_ne!(m, n.to_string(), "{tag}: {f:?}");
            let adds = boot_key_adds(&b);
            assert_eq!(adds.len(), 1, "{tag}: {adds:#?}");
            // The temporary key's removal, its own step or the end of the
            // one that adds the key file's keyslot (GRUB's cryptodisk):
            // a key step that `warns`, so the terminal has its warning
            // should the temporary key be gone (temp_key_removal).
            let removals: Vec<&Cmd> = b
                .stage(Stage::Boot)
                .iter()
                .filter(|c| c.argv.last().is_some_and(|s| s.contains("luksRemoveKey")))
                .collect();
            assert_eq!(removals.len(), 1, "{tag}: {removals:#?}");
            assert!(removals[0].warns && removals[0].key_step, "{tag}: {:?}", removals[0]);
            assert_eq!(
                adds[0].contains("else leave --key-file=OLD out and type the passphrase GRUB asks for"),
                grub,
                "{tag}: {}",
                adds[0]
            );
            assert!(
                adds[0].contains(&format!(
                    "; if the format stage had no --key-file, that boot stage also removes its temporary key from keyslot {m} while this run still has the key, else (a reboot since) the key stays in keyslot {m}: remove it then (cryptsetup luksKillSlot --key-file=FILE {dev} {m})"
                )) && adds[0].matches("luksKillSlot --key-file=FILE").count() == 1,
                "{tag}: {}",
                adds[0]
            );
        }
    }
}

/// The boot stage's --key-file key step as the plan writes it, run by sh
/// with a fake bko-holt (`BKO_HOLT`, as exec gives a key step) and
/// cryptsetup (crate::keylink::or_fail, `Kept::Given`).  Crypttab's key
/// file refused with no link on its path (3) fails the step, no key
/// tested, nothing labelled a warning.  Refused with a link (4), it gets
/// no keyslot and a warning once --key-file's key opens the container;
/// with crypttab's key-slot=0 only if it opens keyslot 0, the one the
/// restored boot tries, which the format stage left free for the key file
/// (`crypttab_key_slot_goes_to_the_key_crypttab_opens_with`): an empty
/// keyslot 0 fails the step, nothing changed.  Resolved, the key file's
/// keyslot is added beside --key-file's, in keyslot 0 with key-slot=0.
#[test]
fn a_key_file_key_step_under_sh() {
    let key = Some("/etc/keys/data.key");
    let d = crate::testutil::TempDir::new("load-key-file-step-sh");
    let log = d.path().join("log");
    let bin = fakes(
        d.path(),
        &[
            (
                "cryptsetup",
                format!(
                    "echo \"cryptsetup $*\" >> {}; case \"$*\" in *--test-passphrase*--key-slot=*--key-file=/root/pass*) exit \"${{OPENS#*:}}\" ;; *--test-passphrase*--key-file=/root/pass*) exit \"${{OPENS%%:*}}\" ;; *--test-passphrase*) exit 2 ;; esac; exit 0",
                    log.display()
                ),
            ),
            (
                "holt",
                "[ \"$CODE\" = 0 ] && { echo /t/root/k; exit 0; }; o=2; p=; for a; do case $a in --warn) p='warning: ' ;; --why-on-stdout) o=1 ;; esac; done; echo \"${p}bko-holt key-path: /etc/keys/data.key: $WHY\" >&$o; exit \"$CODE\"".into(),
            ),
        ],
    );
    let holt = format!("{bin}/holt");
    let step = |opts: &[&str]| {
        let b = built_from(&data_luks("", key, opts), &["--key-file", "data=/root/pass"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let adds: Vec<&Cmd> = b
            .stage(Stage::Boot)
            .iter()
            .filter(|c| c.key_step && c.argv.last().is_some_and(|s| s.contains("luksAddKey")))
            .collect();
        assert_eq!(adds.len(), 1, "{adds:#?}");
        assert!(adds[0].warns, "{:?}", adds[0]);
        adds[0].argv.last().unwrap().clone()
    };
    // OPENS: --key-file's test exits it, or, OPENS being A:B, A, and B
    // when one keyslot alone is asked.
    let sh = |script: &str, code: u8, opens: &str| {
        let _ = std::fs::remove_file(&log);
        let o = std::process::Command::new("/bin/sh")
            .args(["-c", script])
            .env("BKO_HOLT", &holt)
            .env("CODE", code.to_string())
            .env("WHY", if code == 4 { "leads to /gone, dangling" } else { "not in the restored tree" })
            .env("OPENS", opens)
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .output()
            .unwrap();
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    };
    for (opts, slot) in [(&["luks"][..], None), (&["luks", "key-slot=0"][..], Some(0))] {
        let script = step(opts);
        let tag = format!("{opts:?}");
        // No link: fails, no key tested, no `warning`.
        let (code, err, calls) = sh(&script, 3, "0");
        assert_eq!(code, Some(3), "{tag}: {err}");
        assert!(
            err.starts_with("bko-holt key-path: /etc/keys/data.key: not in the restored tree\n")
                && err.contains("put /etc/keys/data.key back in the restored tree")
                && !err.contains("warning"),
            "{tag}: {err}"
        );
        assert_eq!(calls, "", "{tag}");
        // A link, --key-file's key opening it (in keyslot 0 with
        // key-slot=0): a warning, no keyslot added.
        let (code, err, calls) = sh(&script, 4, "0");
        assert_eq!(code, Some(0), "{tag}: {err}");
        let tested = match slot {
            // Any keyslot first, then keyslot N alone.
            Some(n) => format!("cryptsetup open --test-passphrase --key-file=/root/pass /dev/vdb2\ncryptsetup open --test-passphrase --key-slot={n} --key-file=/root/pass /dev/vdb2"),
            None => "cryptsetup open --test-passphrase --key-file=/root/pass /dev/vdb2".into(),
        };
        assert!(
            err.starts_with("warning: bko-holt key-path: /etc/keys/data.key: leads to /gone, dangling\n")
                && err.contains("warning: data: the restored key file /etc/keys/data.key has a symbolic link on its path"),
            "{tag}: {err}"
        );
        assert_eq!(calls.trim_end(), tested, "{tag}");
        // ... not opening it (key-slot=0: it opens another keyslot, and
        // keyslot 0 is empty, exit 1, as the format stage left it): fails,
        // nothing changed, no `warning`.
        let (code, err, calls) = sh(&script, 4, if slot.is_some() { "0:1" } else { "2" });
        assert_eq!(code, Some(4), "{tag}: {err}");
        assert!(
            err.starts_with("bko-holt key-path: /etc/keys/data.key: leads to /gone, dangling\n")
                && !err.contains("warning")
                && !calls.contains("luksAddKey"),
            "{tag}: {err}{calls}"
        );
        if slot.is_some() {
            assert!(
                err.contains("Nor does --key-file's key open keyslot 0 of /dev/vdb2")
                    && err.contains("cryptsetup luksAddKey --key-slot=0 --key-file=OLD /dev/vdb2 FILE"),
                "{err}"
            );
            // --key-file unreadable (exit 1 on any keyslot): cryptsetup's
            // own exit, keyslot 0 never asked, not that it doesn't open it.
            let (code, err, calls) = sh(&script, 4, "1");
            assert_eq!(code, Some(1), "{tag}: {err}");
            assert!(
                err.contains("cryptsetup open --test-passphrase on /dev/vdb2: exit 1")
                    && !err.contains("Nor does")
                    && !err.contains("warning")
                    && !calls.contains("--key-slot=")
                    && !calls.contains("luksAddKey"),
                "{tag}: {err}{calls}"
            );
        } else {
            assert!(err.contains("Nor does --key-file's key open /dev/vdb2:"), "{err}");
        }
        // Resolved: the key file's keyslot beside --key-file's.
        let (code, err, calls) = sh(&script, 0, "0");
        assert_eq!(code, Some(0), "{tag}: {err}");
        let add = calls.lines().find(|l| l.contains("luksAddKey")).unwrap_or_default();
        assert!(
            add.starts_with("cryptsetup luksAddKey --key-file=/root/pass ")
                && add.ends_with(" /dev/vdb2 /t/root/k")
                && add.contains("--key-slot=0") == slot.is_some(),
            "{tag}: {calls}"
        );
    }
}

/// The boot stage's --key-file key step after a format stage that had no
/// --key-file (the container made with a temporary key,
/// `RUN_DIR/keys/data`), run by sh with a fake bko-holt and a fake
/// cryptsetup that keeps which keys open the device
/// (commands::given_temp_key_removal).  The temporary key there: once the
/// restored key file's keyslot is in place, and the key file (in keyslot
/// 0 with crypttab's key-slot=0) is shown to open the device right
/// before, its keyslot is removed, and the key file and --key-file's key
/// are then shown to open the device.  Gone (a format stage with
/// --key-file, or a reboot): nothing removed, no word, the cryptsetup
/// commands as before.  Holding --key-file's bytes, or no longer opening
/// the device (a run again): nothing removed.  A key that no longer opens
/// after the removal fails the step, saying so.  The key file refused
/// for a link: the temporary key goes once --key-file's key opens the
/// device, which it must still do after.  Never a removal after a
/// luksAddKey that failed (--key-file's key opening no keyslot, the plain
/// mixed case; crypttab's keyslot N taken): the step ends with its
/// status, the temporary key's keyslot kept.  The key file not opening
/// the device right before: nothing removed, the step fails.  A
/// luksRemoveKey that fails, or a test of the temporary key that fails
/// other than by not opening: the step fails there, nothing after.
#[test]
fn a_key_file_key_step_removes_the_format_stages_temporary_key() {
    let key = Some("/etc/keys/data.key");
    let d = crate::testutil::TempDir::new("load-key-file-step-tmp");
    let dir = d.path().display().to_string();
    let log = format!("{dir}/log");
    let (tmp, given) = (format!("{dir}/tmp"), format!("{dir}/pass"));
    // State: `added` once luksAddKey ran, `removed` once luksRemoveKey did.
    // The temporary key opens until removed; --key-file's key always,
    // unless BREAK=g after the removal, or BREAK=G (never); the key file
    // once added, unless BREAK=k after the removal, or BREAK=K (never).
    // FAILADD=N: luksAddKey exits N, adding nothing; FAILRM: luksRemoveKey
    // exits 1, removing nothing; TMPERR=N: the temporary key's test exits N.
    let bin = fakes(
        d.path(),
        &[
            (
                "cryptsetup",
                format!(
                    "echo \"cryptsetup $*\" >> {log}; case \"$*\" in *luksAddKey*) [ -n \"$FAILADD\" ] && exit \"$FAILADD\"; touch {dir}/added ;; *luksRemoveKey*) [ -n \"$FAILRM\" ] && exit 1; touch {dir}/removed ;; *--test-passphrase*--key-file={tmp}\\ *) [ -n \"$TMPERR\" ] && exit \"$TMPERR\"; [ -e {dir}/removed ] && exit 2; exit 0 ;; *--test-passphrase*--key-file={given}\\ *) [ \"$BREAK\" = G ] && exit 2; [ -e {dir}/removed ] && [ \"$BREAK\" = g ] && exit 2; exit 0 ;; *--test-passphrase*) [ -e {dir}/added ] || exit 2; [ \"$BREAK\" = K ] && exit 2; [ -e {dir}/removed ] && [ \"$BREAK\" = k ] && exit 2; exit 0 ;; esac; exit 0"
                ),
            ),
            (
                "holt",
                "[ \"$CODE\" = 0 ] && { echo /t/root/k; exit 0; }; echo 'bko-holt key-path: /etc/keys/data.key: leads to /gone, dangling'; exit \"$CODE\"".into(),
            ),
            // CMPERR=N: cmp exits N (127: no cmp, 2: a file it can't read).
            ("cmp", "[ -n \"$CMPERR\" ] && exit \"$CMPERR\"; exec /usr/bin/cmp \"$@\"".into()),
        ],
    );
    let holt = format!("{bin}/holt");
    let step = |opts: &[&str]| {
        let b = built_from(&data_luks("", key, opts), &["--key-file", "data=/root/pass"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let adds: Vec<&Cmd> = b
            .stage(Stage::Boot)
            .iter()
            .filter(|c| c.key_step && c.argv.last().is_some_and(|s| s.contains("luksAddKey")))
            .collect();
        assert_eq!(adds.len(), 1, "{adds:#?}");
        // One step: the temporary key goes inside it, not in a step of
        // its own.
        assert_eq!(b.stage(Stage::Boot).iter().filter(|c| c.key_step).count(), 1);
        adds[0]
            .argv
            .last()
            .unwrap()
            .replace(&format!("{RUN_DIR}/keys/data"), &tmp)
            .replace("/root/pass", &given)
    };
    // TMP: the temporary key's bytes, or none; ENV: the fake's switches
    // (FAILADD, FAILRM, TMPERR).
    let sh_env = |script: &str, code: u8, tmp_key: Option<&str>, brk: &str, env: &[(&str, &str)]| {
        for f in ["log", "added", "removed", "tmp"] {
            let _ = std::fs::remove_file(format!("{dir}/{f}"));
        }
        std::fs::write(&given, "the passphrase").unwrap();
        if let Some(b) = tmp_key {
            std::fs::write(&tmp, b).unwrap();
        }
        let mut c = std::process::Command::new("/bin/sh");
        c.args(["-c", script])
            .env("BKO_HOLT", &holt)
            .env("CODE", code.to_string())
            .env("BREAK", brk)
            .env("PATH", format!("{bin}:/usr/bin:/bin"));
        for v in ["FAILADD", "FAILRM", "TMPERR", "CMPERR"] {
            c.env_remove(v);
        }
        for (n, v) in env {
            c.env(n, v);
        }
        let o = c.output().unwrap();
        (
            o.status.code(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    };
    let sh = |script: &str, code: u8, tmp_key: Option<&str>, brk: &str| sh_env(script, code, tmp_key, brk, &[]);
    for (opts, slot) in [(&["luks"][..], ""), (&["luks", "key-slot=0"][..], " --key-slot=0")] {
        let script = step(opts);
        let tag = format!("{opts:?}");
        // The temporary key there: added, the key file tested, removed,
        // both keys still open.
        let (code, err, calls) = sh(&script, 0, Some("random"), "");
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(err.is_empty(), "{tag}: {err}");
        let want = [
            format!("cryptsetup open --test-passphrase{slot} --key-file=/t/root/k /dev/vdb2"),
            format!("cryptsetup luksAddKey --key-file={given} "),
            format!("cryptsetup open --test-passphrase --key-file={tmp} /dev/vdb2"),
            format!("cryptsetup open --test-passphrase --key-file={given} /dev/vdb2"),
            format!("cryptsetup open --test-passphrase{slot} --key-file=/t/root/k /dev/vdb2"),
            format!("cryptsetup luksRemoveKey /dev/vdb2 {tmp}"),
            format!("cryptsetup open --test-passphrase{slot} --key-file=/t/root/k /dev/vdb2"),
            format!("cryptsetup open --test-passphrase --key-file={given} /dev/vdb2"),
        ];
        let lines: Vec<&str> = calls.lines().collect();
        assert_eq!(lines.len(), want.len(), "{tag}: {calls}");
        for (l, w) in lines.iter().zip(&want) {
            assert!(l.starts_with(w.as_str()), "{tag}: {l:?} is not {w:?}: {calls}");
        }
        assert!(lines[1].contains(&format!("{slot} /dev/vdb2 /t/root/k")) || slot.is_empty(), "{tag}: {calls}");
        // No temporary key (a format stage with --key-file, or a reboot
        // since): the key file's keyslot alone, silent, as before.
        let (code, err, calls) = sh(&script, 0, None, "");
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(err.is_empty(), "{tag}: {err}");
        assert_eq!(calls.lines().count(), 2, "{tag}: {calls}");
        assert!(calls.contains("luksAddKey") && !calls.contains("luksRemoveKey") && !calls.contains(&tmp), "{tag}: {calls}");
        // --key-file holding the temporary key's bytes: its keyslot is
        // --key-file's, kept.
        let (code, err, calls) = sh(&script, 0, Some("the passphrase"), "");
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(!calls.contains("luksRemoveKey") && !calls.contains(&tmp), "{tag}: {calls}");
        // cmp failing (none on PATH, a file it can't read): nothing
        // proves --key-file's key isn't the temporary key, so its keyslot
        // stays, with a warning, the step going on.  With the temporary
        // key the only keyslot --key-file's key opens, a removal would
        // leave none of its own.
        for (cmp_err, bytes) in [("127", "the passphrase"), ("2", "random")] {
            let (code, err, calls) = sh_env(&script, 0, Some(bytes), "", &[("CMPERR", cmp_err)]);
            assert_eq!(code, Some(0), "{tag}, CMPERR={cmp_err}: {err}");
            assert!(!calls.contains("luksRemoveKey") && !calls.contains(&tmp), "{tag}, CMPERR={cmp_err}: {calls}");
            assert!(
                err.starts_with(&format!("warning: data: cmp could not compare --key-file's key with the temporary key {tmp} (exit {cmp_err}), so the temporary key's keyslot on /dev/vdb2"))
                    && err.contains("Never remove the last keyslot a key you have opens."),
                "{tag}, CMPERR={cmp_err}: {err}"
            );
        }
        // The key file no longer opening it after the removal: the step
        // fails, saying so.
        let (code, err, calls) = sh(&script, 0, Some("random"), "k");
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(
            calls.contains("luksRemoveKey")
                && err.contains(&format!("data: the temporary key {tmp}'s keyslot on /dev/vdb2 was removed"))
                && err.contains("but then the restored key file /etc/keys/data.key no longer opened /dev/vdb2")
                && err.contains("cryptsetup luksDump /dev/vdb2"),
            "{tag}: {err}"
        );
        // ... nor --key-file's key, which opened it before.
        let (code, err, _) = sh(&script, 0, Some("random"), "g");
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(err.contains("but then --key-file's key no longer opened /dev/vdb2"), "{tag}: {err}");
        // luksAddKey failing: --key-file's key opening no keyslot (the
        // plain mixed case: the temporary key the only keyslot, exit 2),
        // or crypttab's keyslot N taken (exit 1).  The step ends there,
        // with its status: no luksRemoveKey, after the luksAddKey only a
        // test of --key-file's key, the temporary key's keyslot kept.
        // --key-file's key not opening the device is said in words, and
        // the temporary key's keyslot kept while the run has it (and only
        // then); a key that opens it, cryptsetup's own word alone.
        for (fail, brk, tmp_key) in [("2", "G", Some("random")), ("2", "G", None), ("1", "", Some("random"))] {
            let (code, err, calls) = sh_env(&script, 0, tmp_key, brk, &[("FAILADD", fail)]);
            let tag = format!("{tag}, FAILADD={fail}, BREAK={brk}, tmp {}", tmp_key.is_some());
            assert_eq!(code.map(|c| c.to_string()).as_deref(), Some(fail), "{tag}: {err}");
            assert!(!calls.contains("luksRemoveKey"), "{tag}: {calls}");
            let lines: Vec<&str> = calls.trim_end().lines().collect();
            assert!(lines.len() >= 2 && lines[lines.len() - 2].contains("luksAddKey"), "{tag}: {calls}");
            assert!(lines[lines.len() - 1].starts_with(&format!("cryptsetup open --test-passphrase --key-file={given} /dev/vdb2")), "{tag}: {calls}");
            assert!(!std::path::Path::new(&format!("{dir}/removed")).exists(), "{tag}");
            let said = "data: --key-file's key does not open /dev/vdb2, so no keyslot of the restored key file /etc/keys/data.key was added and none removed. Give --key-file data=FILE with a key that opens /dev/vdb2, or run the boot stage again without --key-file, before rebooting";
            let kept = format!("data: the temporary key {tmp}'s keyslot on /dev/vdb2 (a format stage without --key-file made /dev/vdb2 with it) stays");
            if brk == "G" {
                assert!(err.contains(said), "{tag}: {err}");
                assert_eq!(err.contains(&kept), tmp_key.is_some(), "{tag}: {err}");
            } else {
                assert!(err.is_empty(), "{tag}: {err}");
            }
        }
        // The key file not opening the device right before the removal
        // (its keyslot "added", or found, but it doesn't open): nothing
        // removed, the step fails, saying so.
        let (code, err, calls) = sh(&script, 0, Some("random"), "K");
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(!calls.contains("luksRemoveKey"), "{tag}: {calls}");
        assert!(
            err.contains("data: the restored key file /etc/keys/data.key does not open /dev/vdb2, so no keyslot was removed: the temporary key")
                && err.contains("on /dev/vdb2 (a format stage without --key-file made /dev/vdb2 with it) stays."),
            "{tag}: {err}"
        );
        // luksRemoveKey failing: the step fails with its status, no test
        // after it.
        let (code, err, calls) = sh_env(&script, 0, Some("random"), "", &[("FAILRM", "1")]);
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(calls.trim_end().lines().last().is_some_and(|l| l.contains("luksRemoveKey")), "{tag}: {calls}");
        // The temporary key's test failing other than by not opening (no
        // memory for argon2): the step fails with that status, nothing
        // removed.
        let (code, err, calls) = sh_env(&script, 0, Some("random"), "", &[("TMPERR", "5")]);
        assert_eq!(code, Some(5), "{tag}: {err}");
        assert!(!calls.contains("luksRemoveKey") && err.contains("exit 5"), "{tag}: {calls}\n{err}");
        // The key file refused for a link, --key-file's key opening it
        // (keyslot 0 with key-slot=0): a warning, no keyslot of the key
        // file, the temporary key removed once --key-file's key opens it
        // right before, --key-file's key still opening after.
        let (code, err, calls) = sh(&script, 4, Some("random"), "");
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(err.contains("warning: data: the restored key file /etc/keys/data.key has a symbolic link"), "{tag}: {err}");
        assert!(!calls.contains("luksAddKey"), "{tag}: {calls}");
        let last: Vec<&str> = calls.lines().rev().take(4).collect();
        assert_eq!(
            last,
            [
                format!("cryptsetup open --test-passphrase{slot} --key-file={given} /dev/vdb2"),
                format!("cryptsetup luksRemoveKey /dev/vdb2 {tmp}"),
                format!("cryptsetup open --test-passphrase{slot} --key-file={given} /dev/vdb2"),
                format!("cryptsetup open --test-passphrase --key-file={tmp} /dev/vdb2"),
            ],
            "{tag}: {calls}"
        );
        // ... --key-file's key no longer opening it after: fails loudly.
        let (code, err, _) = sh(&script, 4, Some("random"), "g");
        assert_eq!(code, Some(1), "{tag}: {err}");
        assert!(err.contains("but then --key-file's key no longer opened /dev/vdb2"), "{tag}: {err}");
        // ... --key-file's key opening nothing: the refusal, nothing
        // removed.
        let (code, _, calls) = sh(&script, 4, Some("random"), "G");
        assert_eq!(code, Some(4), "{tag}");
        assert!(!calls.contains("luksRemoveKey"), "{tag}: {calls}");
        // ... luksRemoveKey failing: the step fails.
        let (code, _, calls) = sh_env(&script, 4, Some("random"), "", &[("FAILRM", "1")]);
        assert_eq!(code, Some(1), "{tag}");
        assert!(calls.trim_end().lines().last().is_some_and(|l| l.contains("luksRemoveKey")), "{tag}: {calls}");
        // ... cmp failing, --key-file's key a copy of the temporary key
        // (its only keyslot): nothing removed, a warning, the step going
        // on.
        let (code, err, calls) = sh_env(&script, 4, Some("the passphrase"), "", &[("CMPERR", "127")]);
        assert_eq!(code, Some(0), "{tag}: {err}");
        assert!(!calls.contains("luksRemoveKey") && !calls.contains(&tmp), "{tag}: {calls}");
        assert!(err.contains(&format!("warning: data: cmp could not compare --key-file's key with the temporary key {tmp} (exit 127)")), "{tag}: {err}");
        // ... no temporary key: the warning, nothing removed.
        let (code, _, calls) = sh(&script, 4, None, "");
        assert_eq!(code, Some(0), "{tag}");
        assert!(!calls.contains("luksRemoveKey") && !calls.contains(&tmp), "{tag}: {calls}");
    }
    // Run again after the removal (the temporary key's file still there,
    // its keyslot gone): nothing removed twice.
    let script = step(&["luks"]);
    let (code, err, _) = sh(&script, 0, Some("random"), "");
    assert_eq!(code, Some(0), "{err}");
    let _ = std::fs::remove_file(&log);
    let o = std::process::Command::new("/bin/sh")
        .args(["-c", &script])
        .env("BKO_HOLT", &holt)
        .env("CODE", "0")
        .env("BREAK", "")
        .env("PATH", format!("{bin}:/usr/bin:/bin"))
        .output()
        .unwrap();
    let calls = std::fs::read_to_string(&log).unwrap_or_default();
    assert_eq!(o.status.code(), Some(0));
    assert!(
        !calls.contains("luksRemoveKey") && !calls.contains("luksAddKey") && calls.contains(&format!("--key-file={tmp} ")),
        "{calls}"
    );
}

/// crypto-keyslot-pbkdf-cost: the restored key file's keyslot costs what
/// the source's did, not what cryptsetup benchmarks on the machine load runs
/// on (a 3 GiB rescuer gave a 1 GiB machine's key file an argon2 keyslot
/// asking for 1 GiB, which it can't open at boot: emergency mode).  Each
/// luksAddKey of the key file: beside the temporary key, beside --key-file's,
/// beside GRUB's passphrase.  crypttab's key-slot=N takes keyslot N's cost;
/// with no key-slot=, the cheapest keyslot no token names.  A header with
/// no PBKDF recorded, or only token keyslots, and LUKS1 (PBKDF2, no memory
/// cost), get no --pbkdf (a benchmark), as before.
#[test]
fn the_restored_key_files_keyslot_costs_what_the_sources_did() {
    const SMALL: &str = r#"{"id": "0", "type": "luks2", "key_bits": 512, "kdf": "argon2id", "kdf_hash": null, "kdf_time": 7, "kdf_memory": 367312, "kdf_cpus": 2, "kdf_iterations": null}"#;
    const COST: &str = "--pbkdf=argon2id --pbkdf-memory=367312 --pbkdf-parallel=2 --pbkdf-force-iterations=7";
    let big = ARGON2_SLOT0.replace(r#""id": "0""#, r#""id": "1""#);
    let key = Some("/etc/keys/data.key");
    let header = |slots: &str, tokens: &str| format!(r#", "keyslots": [{slots}], "tokens": [{tokens}]"#);
    let one = header(SMALL, "");
    // The temporary key, and --key-file's.
    for extra in [&[][..], &["--key-file", "data=/root/pass"][..]] {
        let b = built_from(&data_luks(&one, key, &["luks"]), extra);
        assert!(b.problems.is_empty(), "{extra:?}: {:?}", b.problems);
        let adds = boot_key_adds(&b);
        assert_eq!(adds.len(), 1, "{extra:?}: {adds:#?}");
        assert!(adds[0].contains(&format!(" {COST} /dev/vdb2 \"$k\"")), "{extra:?}: {}", adds[0]);
    }
    // key-slot=1: keyslot 1's own cost; keyslot 0's with key-slot=0.
    let two = header(&format!("{SMALL}, {big}"), "");
    let b = built_from(&data_luks(&two, key, &["luks", "key-slot=1"]), &[]);
    let adds = boot_key_adds(&b);
    assert!(
        adds[0].contains(" --pbkdf=argon2id --pbkdf-memory=1048576 --pbkdf-parallel=4 --pbkdf-force-iterations=4 --key-slot=1 /dev/vdb2 "),
        "{}",
        adds[0]
    );
    let b = built_from(&data_luks(&two, key, &["luks", "key-slot=0"]), &[]);
    assert!(boot_key_adds(&b)[0].contains(&format!(" {COST} --key-slot=0 /dev/vdb2 ")), "{:?}", boot_key_adds(&b));
    // No key-slot=: the cheapest of the keyslots no token names, wherever
    // it is (here second, after a dearer one).
    let rev = header(&format!("{}, {}", ARGON2_SLOT0, SMALL.replace(r#""id": "0""#, r#""id": "1""#)), "");
    let b = built_from(&data_luks(&rev, key, &["luks"]), &[]);
    assert!(boot_key_adds(&b)[0].contains(&format!(" {COST} /dev/vdb2 ")), "{:?}", boot_key_adds(&b));
    // A token's keyslot (systemd-cryptenroll's minimal PBKDF2) isn't the key file's.
    let tok = header(
        &format!(r#"{SMALL}, {{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha512", "kdf_iterations": 1000}}"#),
        r#"{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}"#,
    );
    let b = built_from(&data_luks(&tok, key, &["luks"]), &[]);
    assert!(boot_key_adds(&b)[0].contains(&format!(" {COST} /dev/vdb2 ")), "{:?}", boot_key_adds(&b));
    // Nothing recorded, or only a token's keyslot: no --pbkdf, as before.
    let only_token = header(
        r#"{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha512", "kdf_iterations": 1000}"#,
        r#"{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}"#,
    );
    let bare = header(r#"{"id": "0", "type": "luks2", "key_bits": 512}"#, "");
    for h in ["", bare.as_str(), only_token.as_str()] {
        let b = built_from(&data_luks(h, key, &["luks"]), &[]);
        let adds = boot_key_adds(&b);
        assert!(
            adds.len() == 1 && adds[0].contains(&format!("luksAddKey --key-file={RUN_DIR}/keys/data /dev/vdb2 ")),
            "{h}: {adds:#?}"
        );
    }
    // LUKS1 (PBKDF2, no memory cost): as before.
    let luks1 = data_luks(r#", "keyslot_iterations": 1075462"#, key, &["luks"]).replace(r#""version": "2""#, r#""version": "1""#);
    let b = built_from(&luks1, &[]);
    assert!(
        boot_key_adds(&b)[0].contains(&format!("luksAddKey --key-file={RUN_DIR}/keys/data /dev/vdb2 ")),
        "{:?}",
        boot_key_adds(&b)
    );
    // GRUB reads /boot through it: the key file's luksAddKey beside the
    // passphrase, with the temporary key and without (asked).
    let grub = swapped(
        &sample::luks_keyfile(),
        r#""label": null, "version": "2"}, "x""#,
        &format!(r#""label": null, "version": "2"{one}}}, "x""#),
    );
    let grub = swapped(
        &grub,
        r#",
      {"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/boot", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"}"#,
        "",
    );
    let grub = swapped(
        &grub,
        r#""mounts": []"#,
        r#""mounts": [{"target": "/", "source": "/dev/mapper/cryptroot", "device": "dm-1", "fstype": "btrfs", "size_bytes": 14178844672, "used_bytes": 2147483648}]"#,
    );
    let grub = swapped(
        &grub,
        r#""grub": {"debconf""#,
        r#""grub": {"default_grub": {"GRUB_ENABLE_CRYPTODISK": "y"}, "debconf""#,
    );
    let b = built_from(&grub, &[]);
    let adds = boot_key_adds(&b);
    assert_eq!(adds.len(), 1, "{adds:#?}");
    assert!(
        adds[0].contains(&format!("cryptsetup luksAddKey --key-file={RUN_DIR}/keys/cryptroot {COST} /dev/vdb3 "))
            && adds[0].contains(&format!("else cryptsetup luksAddKey {COST} /dev/vdb3 ")),
        "{}",
        adds[0]
    );
}

/// The boot key step's test of one keyslot (`luks_key_test_slot`), run by
/// sh with a `cryptsetup` that exits CODE: 0 runs "opens"; 1 (that keyslot
/// is empty) and 2 (it holds another key) run "not"; anything else fails
/// with that status, saying so.
#[test]
fn a_luks_key_test_of_one_keyslot_takes_an_empty_one_as_not_opening() {
    let run = |code: u8| {
        let script = luks_key_test_slot("/k", 0, "/dev/vdb3", "echo opens", "echo not");
        assert!(script.contains("--key-slot=0 --key-file=/k /dev/vdb3"), "{script}");
        let out = std::process::Command::new("sh")
            .args(["-c", &format!("cryptsetup() {{ return {code}; }}; {script}")])
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    assert_eq!(run(0), (Some(0), "opens\n".into(), String::new()));
    assert_eq!(run(1), (Some(0), "not\n".into(), String::new()));
    assert_eq!(run(2), (Some(0), "not\n".into(), String::new()));
    for code in [3, 5] {
        let (st, out, err) = run(code);
        assert_eq!((st, out.as_str()), (Some(i32::from(code)), ""), "{code}");
        assert!(err.contains(&format!("on /dev/vdb3: exit {code}")), "{err}");
    }
}

/// crypto-2's note is for a header with more keyslots than the key
/// file's: not with one, nor when --key-file gives the passphrase (which
/// keeps its keyslot), nor for a passphrase crypttab asks for.
#[test]
fn the_dropped_keyslot_note_is_only_where_one_is_dropped() {
    let one = format!(r#", "keyslots": [{ARGON2_SLOT0}], "tokens": []"#);
    let two = format!(
        r#", "keyslots": [{ARGON2_SLOT0}, {}], "tokens": []"#,
        ARGON2_SLOT0.replace(r#""id": "0""#, r#""id": "1""#)
    );
    let key = Some("/etc/keys/data.key");
    let said = |b: &Built| b.notes.iter().any(|n| n.contains("only crypttab's key file"));
    let b = built_from(&data_luks(&two, key, &["luks"]), &[]);
    let n: Vec<&String> = b.notes.iter().filter(|n| n.contains("only crypttab's key file")).collect();
    assert_eq!(n.len(), 1, "{:?}", b.notes);
    assert!(
        n[0].starts_with("data: the source's LUKS header had 2 keyslots")
            && n[0].contains("/etc/keys/data.key")
            && n[0].contains("--key-file data=FILE"),
        "{}",
        n[0]
    );
    assert!(!said(&built_from(&data_luks(&one, key, &["luks"]), &[])));
    assert!(!said(&built_from(
        &data_luks(&two, key, &["luks"]),
        &["--key-file", "data=/root/pass"]
    )));
    assert!(!said(&built_from(&data_luks(&two, None, &["luks"]), &[])));
}

/// crypto-1's note names the container's crypttab line, and none is given
/// for a container that was open (data_luks).  The close check's own
/// test of it (`status::crypt_over`) agrees.
#[test]
fn a_closed_luks_container_note_names_its_crypttab_line() {
    let base = swapped(&sample::bios_mbr(), BIOS_SWAP_FSTAB, "");
    let closed = swapped(&base, BIOS_SWAP, &data_content(""));
    let closed = swapped(
        &closed,
        r#""crypttab": null"#,
        &data_crypttab("vda2", None, &["luks", "noauto"]),
    );
    let b = built_from(&closed, &[]);
    let n: Vec<&String> = b.notes.iter().filter(|n| n.contains("was closed")).collect();
    assert_eq!(n.len(), 1, "{:?}", b.notes);
    assert!(
        n[0].starts_with("vda2: it holds a LUKS container (crypttab's data) that was closed")
            && n[0].contains("the restored crypttab's line data"),
        "{}",
        n[0]
    );
    let open = data_luks("", None, &["luks"]);
    let b = built_from(&open, &[]);
    assert!(!b.notes.iter().any(|n| n.contains("was closed")), "{:?}", b.notes);
    let l = |j: &str| Layout::from_json(crate::json::parse(j).unwrap()).unwrap();
    assert!(!crate::load::status::crypt_over(&l(&closed), "vda2", 0));
    assert!(crate::load::status::crypt_over(&l(&open), "vda2", 0));
}

/// crypto-6: KDE Linux and GNOME OS with a second disk, a LUKS2 data
/// container that crypttab opens with a key file.  It is made with a
/// temporary key, which the boot stage wipes: the key file's keyslot must
/// be added first, or load must refuse.
#[test]
#[ignore = "crypto-6: KDE Linux/GNOME OS crypttab key file gets no keyslot"]
fn a_crypttab_key_file_gets_its_keyslot_on_the_image_based_systems_too() {
    let mut wrong = Vec::new();
    for os in ["kdelinux", "gnomeos51"] {
        let j = std::fs::read_to_string(format!(
            "{}/tests/corpus/{os}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let plain = built_pairs(&j, &[("vda", "vdb")]);
        assert!(plain.problems.is_empty(), "{os}: {:?}", plain.problems);
        let mut v = crate::json::parse(&j).unwrap();
        let mut push = |section: &str, x: String| {
            let Some(Value::Arr(a)) = v.at_mut(&["storage", section]) else {
                panic!("{os}: no storage.{section}")
            };
            a.push(crate::json::parse(&x).unwrap());
        };
        push(
            "disks",
            format!(
                r#"{{"name": "vdc", "kind": "disk", "size_bytes": 1073741824, "logical_sector_size": 512, "partition_table": null, "partitions": [], {}}}"#,
                data_content("")
            ),
        );
        push(
            "dm_devices",
            r#"{"name": "dm-9", "kind": "dm", "size_bytes": 1056964608, "slaves": ["vdc"], "holders": [],
                "content": {"type": "ext4", "usage": "filesystem", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "label": null, "block_size": 4096, "blocks": 258048, "size_bytes": 1056964608, "blocks_per_group": 32768, "inode_size": 256, "free_blocks": 200000, "features": ["has_journal", "extent", "64bit"]},
                "dm": {"dm_name": "data", "mapper_path": "/dev/mapper/data", "target": "crypt", "crypt_type": "LUKS2"}}"#
                .into(),
        );
        let tab = crate::json::parse(&format!(
            "{{{}}}",
            data_crypttab("vdc", Some("/etc/keys/data.key"), &["luks"])
        ))
        .unwrap();
        v.at_mut(&["storage"])
            .unwrap()
            .put("crypttab", tab.get("crypttab").unwrap().clone());
        let b = built_pairs(&v.compact(), &[("vda", "vdb"), ("vdc", "vdd")]);
        let boot = text(b.stage(Stage::Boot));
        assert!(
            every_command(&b).contains(&format!("of={RUN_DIR}/keys/data ")),
            "{os}: {}",
            every_command(&b)
        );
        assert!(boot.contains(&format!("rm -rf {RUN_DIR}/keys\n")), "{os}: {boot}");
        let added = boot
            .lines()
            .any(|l| l.contains("luksAddKey") && l.contains("/etc/keys/data.key"));
        if !added && b.problems.is_empty() {
            wrong.push(format!(
                "{os}: the temporary key is made and wiped, the key file never added; notes {:?}",
                b.notes
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// crypto-7: a LUKS2 container with a passphrase and a systemd-tpm2 token,
/// no kept header: the new header has no token, and the text-mode load must
/// say so.
#[test]
#[ignore = "crypto-7: a dropped systemd-tpm2 token is not said in the text plan"]
fn a_dropped_tpm2_token_is_said_in_the_text_plan() {
    let header = format!(
        r#", "keyslots": [{ARGON2_SLOT0}, {{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha512", "kdf_iterations": 1000}}], "tokens": [{{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}}]"#
    );
    let b = built_from(&data_luks(&header, None, &["luks"]), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let steps = every_step(&b);
    assert!(steps.contains("cryptsetup luksFormat "), "{steps}");
    let all = format!("{steps}{}{}", b.problems.join("\n"), b.notes.join("\n")).to_lowercase();
    assert!(
        all.contains("tpm2") || all.contains("token"),
        "nothing says the TPM2 token doesn't come back: notes {:?}\n{steps}",
        b.notes
    );
}

/// crypto-8: OPAL hardware encryption (cryptsetup luksFormat --hw-opal and
/// --hw-opal-only: the segment's type, the header's requirement `opal`) is
/// either made again as such, or load says it isn't.
#[test]
#[ignore = "crypto-8: an OPAL hardware-encrypted segment is remade as software LUKS unsaid"]
fn an_opal_segment_is_not_remade_as_software_luks_silently() {
    let mut wrong = Vec::new();
    for (kind, cipher) in [
        ("hw-opal-crypt", r#", "encryption": "aes-xts-plain64", "sector_size": 512"#),
        ("hw-opal", ""),
    ] {
        let header = format!(
            r#", "segments": [{{"id": "0", "type": "{kind}", "offset": "16777216", "size": "dynamic"{cipher}}}], "config_requirements": {{"mandatory": ["opal"]}}"#
        );
        let b = built_from(&data_luks(&header, None, &["luks"]), &[]);
        let steps = every_command(&b);
        let said = b.problems.iter().chain(&b.notes).any(|m| {
            let m = m.to_lowercase();
            m.contains("opal") || m.contains("hardware encr")
        });
        if !said && !steps.contains("--hw-opal") {
            let format: Vec<&str> = steps.lines().filter(|l| l.contains("luksFormat")).collect();
            wrong.push(format!(
                "{kind}: problems {:?}, notes {:?}, {format:?}",
                b.problems, b.notes
            ));
        }
    }
    assert!(wrong.is_empty(), "OPAL comes back as software LUKS2, unsaid: {wrong:#?}");
}

/// Audit r2bsd-1: a pool whose vdev `zpool status -P` names by a GPT label,
/// gptid, diskid or glabel (/dev/gpt/*, /dev/gptid/*, /dev/diskid/*,
/// /dev/label/*) is on a partition of the layout as much as one it names by
/// the partition: load makes the pool, and doesn't refuse the dump.
#[test]
#[ignore = "r2bsd-1: a FreeBSD pool vdev named by label or id is refused"]
fn audit_r2bsd_1_a_freebsd_vdev_by_label_or_id_is_a_device_of_the_layout() {
    let j = corpus_json("freebsd14");
    assert!(
        j.contains(r#""/dev/vtbd0p3""#) && j.contains(r#""zfs0""#),
        "the corpus changed"
    );
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let mut refused = Vec::new();
    // The partition's own name first (it passes), then each other name GEOM
    // gives vtbd0p3, from what the dump records: its GPT name, its GUID, the
    // disk's ident and its glabel.
    for path in [
        "/dev/vtbd0p3",
        "/dev/gpt/zfs0",
        "/dev/gptid/bc000000-0000-4000-8000-000000000004",
        "/dev/diskid/DISK-BKOIDENT1p3",
        "/dev/label/zdisk",
    ] {
        let mut v = crate::json::parse(&j.replace("/dev/vtbd0p3", path)).unwrap();
        at_mut(&mut v, &["storage", "disks", "0"]).put("serial", "BKOIDENT1");
        if path.starts_with("/dev/label/") {
            at_mut(&mut v, &["storage", "disks", "0", "partitions", "2"]).put("glabel", "zdisk");
        }
        let b = build(
            &Layout::from_json(v).unwrap(),
            &o,
            &Mapping {
                pairs: vec![("vtbd0".into(), "vtbd4".into())],
                ..Mapping::default()
            },
        );
        let made = text(b.stage(Stage::Assemble)).contains("zpool create");
        if !b.problems.is_empty() || !made {
            refused.push(format!(
                "vdev {path}: zpool create planned: {made}, problems {:?}",
                b.problems
            ));
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

// ---- Audit 2026-12-14, round 2: recorded by dump, never applied by load -----

/// The corpus dump of GUEST.
fn corpus_dump(guest: &str) -> Value {
    let path = format!(
        "{}/tests/corpus/{guest}/src.json",
        env!("CARGO_MANIFEST_DIR")
    );
    crate::json::parse(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The content of the partition NAME in the dump V, to change.
fn partition_content<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    v.at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .filter_map(|d| d.get_mut("partitions").and_then(Value::as_array_mut))
        .flatten()
        .find(|p| p.get_str("name") == Some(name))
        .and_then(|p| p.get_mut("content"))
        .unwrap_or_else(|| panic!("the corpus changed, no {name}"))
}

/// Numbers no dump holds, in a damaged or edited layout: a problem that
/// names the place, before anything is written.
#[test]
fn numbers_no_source_has_are_problems() {
    let raid = |n: Value| {
        let mut v = corpus_dump("rocky10-raid5");
        let md = v.at_mut(&["storage", "md_arrays", "1", "md"]).unwrap();
        md.put("raid_disks", n);
        built_pairs(
            &v.compact(),
            &[("vda", "/dev/sdq"), ("vdb", "/dev/sdr"), ("vdc", "/dev/sds")],
        )
    };
    let said = |b: &Built, what: &str| b.problems.iter().filter(|p| p.contains(what)).count();
    assert_eq!(said(&raid(Value::from(1920u64)), "raid_disks"), 0);
    for n in [1921, u64::from(u32::MAX), 1 << 62] {
        let b = raid(Value::from(n));
        assert_eq!(said(&b, &format!("the layout gives it {n} devices (raid_disks), more than the 1920")), 1, "{:?}", b.problems);
        // Numbers may come as strings.
        assert_eq!(said(&raid(Value::from(n.to_string())), "raid_disks"), 1);
    }

    for ty in ["ext2", "ext3", "ext4", "xfs", "nilfs2", "btrfs"] {
        let field = if ty == "btrfs" { "sector_size" } else { "block_size" };
        let with = |bs: u64, sectors: u64| {
            let v = crate::json::parse(&format!(
                r#"{{"format": "bko-holt", "schema": 1, "privileged": true, "host": {{"hostname": "t"}},
                     "os": {{"id": "debian", "version_id": "13"}}, "storage": {{"disks": [{{"name": "vda", "kind": "disk",
                       "size_bytes": 1073741824, "logical_sector_size": 512, "partition_table": {{"type": "dos", "disk_signature": "0x00c0ffee"}},
                       "partitions": [{{"name": "vda1", "number": 1, "start_lba": 2048, "sectors": {sectors}, "type": "0x83",
                         "content": {{"type": "{ty}", "uuid": "11111111-2222-4333-8444-555555555555", "{field}": {bs}, "features": []}}}}],
                       "content": null}}]}}}}"#
            ))
            .unwrap();
            built_pairs(&v.compact(), &[("vda", "/dev/sdq")])
        };
        let zero = format!("vda1: the layout gives its {ty} a block size of 0");
        let b = with(0, 2_095_104);
        assert_eq!(said(&b, &zero), 1, "{:?}", b.problems);
        assert_eq!(said(&with(4096, 2_095_104), " of 0"), 0);
        // On a disk of the source's own size, which no fit looks at.
        let b = with(4096, 0);
        assert_eq!(said(&b, "vda: the layout gives partition 1 a size of 0"), 1, "{:?}", b.problems);
    }
}

/// Whether a problem or a note of B holds `said`.
fn told(b: &Built, said: impl Fn(&str) -> bool) -> bool {
    b.problems.iter().chain(&b.notes).any(|m| said(m))
}

/// r2fields-1: the default saved in systemd-boot's menu (`bootctl
/// set-default`: LoaderEntryDefault, in NVRAM alone) is written again by the
/// generic systemd-boot arm, or load says it isn't.
#[test]
#[ignore = "r2fields-1: systemd-boot's saved default is lost unsaid"]
fn audit_r2fields1_systemd_boots_saved_default_is_not_lost_silently() {
    let mut v = corpus_dump("endeavouros");
    v.at_mut(&["boot", "efi", "loader_interface"])
        .unwrap()
        .put("loader_entry_default", "arch-lts.conf");
    let b = built_pairs(&v.compact(), &[("vda", "sdq")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // The generic systemd-boot arm.
    let boot = text(b.stage(Stage::Boot));
    assert!(boot.contains("bootctl install --no-variables\n"), "{boot}");
    let names = |m: &str| m.contains("arch-lts.conf") || m.contains("LoaderEntryDefault");
    assert!(
        names(&every_step(&b)) || told(&b, names),
        "the saved default arch-lts.conf is neither set nor spoken of: notes {:?}\n{boot}",
        b.notes
    );
}

/// r2fields-2: a RAID1 member the source had write-mostly or failfast
/// (members[].state) gets that flag again, and it alone: mdadm's
/// --write-mostly and --failfast hold for every device named after them.
#[test]
#[ignore = "r2fields-2: md members lose write-mostly and failfast"]
fn audit_r2fields2_md_members_keep_write_mostly_and_failfast() {
    let mut lost = Vec::new();
    for (flag, state) in [
        ("writemostly", "in_sync,write_mostly"),
        ("failfast", "in_sync,failfast"),
    ] {
        let mut v = corpus_dump("fedora44-raid");
        let member = v
            .at_mut(&["storage", "md_arrays", "0", "md", "members", "1"])
            .unwrap();
        assert_eq!(member.get_str("device"), Some("vdb2"), "the corpus changed");
        member.put("state", state);
        let b = built_pairs(&v.compact(), &[("vda", "sdq"), ("vdb", "sdr")]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let steps = every_command(&b);
        let create = steps
            .lines()
            .find(|l| l.starts_with("mdadm --create ") && l.contains("/dev/sdr2"))
            .unwrap_or_else(|| panic!("no array of sdr2: {steps}"));
        let words: Vec<&str> = create.split_whitespace().collect();
        let at = |w: &str| words.iter().position(|x| *x == w);
        let option = if flag == "writemostly" {
            "--write-mostly"
        } else {
            "--failfast"
        };
        // On the create line, between the other member and this one; or
        // written to the member's md state afterwards.
        let on_create = matches!(
            (at("/dev/sdq2"), at(option), at("/dev/sdr2")),
            (Some(other), Some(o), Some(this)) if other < o && o < this
        );
        let afterwards = steps
            .lines()
            .any(|l| !l.starts_with("mdadm --create ") && l.contains(flag) && l.contains("sdr2"));
        let said = told(&b, |m| {
            m.contains(option.trim_start_matches('-'))
                || state.split(',').any(|s| s != "in_sync" && m.contains(s))
        });
        if !(on_create || afterwards || said) {
            lost.push(format!("{state}: {create}; notes {:?}", b.notes));
        }
    }
    assert!(
        lost.is_empty(),
        "the member's flag is dropped, unsaid: {lost:#?}"
    );
}

/// r2fields-4: an entry the source had disabled (`efibootmgr -A`) isn't
/// recreated active without a word, and one kept out of BootOrder isn't
/// dropped without one.
#[test]
#[ignore = "r2fields-4: UEFI entries lose inactive and out-of-order state unsaid"]
fn audit_r2fields4_uefi_entries_keep_inactive_and_out_of_order() {
    let mut v = corpus_dump("ubuntu24-uefi");
    let entry = |number: &str, desc: &str, active: bool, file: &str| {
        let e = format!(
            r#"{{"number": "{number}", "description": "{desc}", "active": {active}, "hidden": false, "category": "boot", "file": "{file}", "optional_data_bytes": 0, "partition": {{"number": 1, "table": "gpt", "device": "vda1"}}}}"#
        );
        crate::json::parse(&e).unwrap()
    };
    let efi = v.at_mut(&["boot", "efi"]).unwrap();
    let entries = efi
        .get_mut("entries")
        .and_then(Value::as_array_mut)
        .unwrap();
    entries.push(entry(
        "0007",
        "Old kernel",
        false,
        r"\\EFI\\ubuntu\\old.efi",
    ));
    entries.push(entry(
        "0008",
        "Rescue loader",
        true,
        r"\\EFI\\rescue\\rescue.efi",
    ));
    // The disabled one first, the rescue loader not in the order.
    let order = efi
        .get_mut("boot_order")
        .and_then(Value::as_array_mut)
        .unwrap();
    order.insert(0, Value::from("0007"));
    let b = built_pairs(&v.compact(), &[("vda", "sdq")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let boot = text(b.stage(Stage::Boot));
    let mut wrong = Vec::new();
    let created = boot
        .lines()
        .find(|l| l.contains("efibootmgr") && l.contains("Old kernel"));
    // Made inactive, on its create or by a later efibootmgr.
    let deactivated = boot
        .lines()
        .filter(|l| !l.starts_with('#') && l.contains("efibootmgr"))
        .flat_map(str::split_whitespace)
        .any(|w| matches!(w.trim_matches(['"', '\'', ';']), "-A" | "--inactive"));
    if !(created.is_some() && deactivated) && !told(&b, |m| m.contains("Old kernel")) {
        wrong.push(format!(
            "the disabled entry comes back active or not at all, unsaid: {created:?}"
        ));
    }
    if !boot.contains("Rescue loader") && !told(&b, |m| m.contains("Rescue loader")) {
        wrong.push("the entry outside BootOrder is neither made nor spoken of".to_string());
    }
    assert!(wrong.is_empty(), "{wrong:#?}\nnotes {:?}\n{boot}", b.notes);
}

/// r2fields-5: a RAID5 kept consistent by a partial parity log
/// (--consistency-policy=ppl) or by a write journal is made so again, or
/// load says it can't be.  A journal appended as one more device is neither:
/// mdadm refuses it once the disks are partitioned.
#[test]
#[ignore = "r2fields-5: an md array loses its ppl or write journal"]
fn audit_r2fields5_md_keeps_its_ppl_and_write_journal() {
    let pairs = [("vda", "sdq"), ("vdb", "sdr"), ("vdc", "sds")];
    let raid5 = |b: &Built| {
        every_command(b)
            .lines()
            .find(|l| l.starts_with("mdadm --create ") && l.contains("--level=raid5"))
            .map(str::to_string)
            .unwrap_or_else(|| panic!("no raid5: {}", every_command(b)))
    };
    let mut wrong = Vec::new();

    let mut v = corpus_dump("rocky10-raid5");
    for p in ["vda2", "vdb2", "vdc2"] {
        let c = partition_content(&mut v, p);
        c.put("ppl", true);
        c.put("write_intent_bitmap", false);
    }
    let b = built_pairs(&v.compact(), &pairs);
    let create = raid5(&b);
    let ppl = ["--consistency-policy=ppl", "--consistency-policy ppl"];
    let said = told(&b, |m| {
        m.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "ppl" || w == "consistency")
    });
    if !ppl.iter().any(|x| create.contains(x)) && !said {
        wrong.push(format!(
            "PPL: the array has no log and no bitmap, unsaid: {create}"
        ));
    }

    let mut v = corpus_dump("rocky10-raid5");
    let md = v.at_mut(&["storage", "md_arrays", "1", "md"]).unwrap();
    assert_eq!(md.get_str("level"), Some("raid5"), "the corpus changed");
    md.put("raid_disks", 2u64);
    let journal = md.at_mut(&["members", "2"]).unwrap();
    assert_eq!(
        journal.get_str("device"),
        Some("vdc2"),
        "the corpus changed"
    );
    journal.put("slot", "journal");
    journal.put("state", "journal");
    let b = built_pairs(&v.compact(), &pairs);
    let create = raid5(&b);
    let journalled = ["--write-journal /dev/sds2", "--write-journal=/dev/sds2"];
    if !journalled.iter().any(|x| create.contains(x))
        && !b
            .problems
            .iter()
            .any(|p| p.to_lowercase().contains("journal"))
    {
        wrong.push(format!(
            "journal: not made a journal, no problem (problems {:?}): {create}",
            b.problems
        ));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// r2fields-6: a filesystem with quotas on (XFS's quota_flags, ext4's
/// `quota` feature) has limits in its metadata that no archiver carries:
/// load puts them back or says they're gone.
#[test]
#[ignore = "r2fields-6: quota limits are lost unsaid"]
fn audit_r2fields6_quota_limits_are_not_lost_silently() {
    let speaks = |b: &Built| {
        told(b, |m| m.to_lowercase().contains("quota"))
            || every_command(b).lines().any(|l| {
                ["xfs_quota", "setquota", "edquota", "repquota"]
                    .iter()
                    .any(|t| l.contains(t))
            })
    };
    let mut silent = Vec::new();

    let mut v = corpus_dump("rocky10");
    let plain = built_pairs(&v.compact(), &[("vda", "sdq")]);
    assert!(
        plain.problems.is_empty() && !speaks(&plain),
        "{:?}",
        plain.notes
    );
    // User quotas accounted, enforced and checked (the superblock's qflags).
    partition_content(&mut v, "vda3").put("quota_flags", "0x0007");
    let b = built_pairs(&v.compact(), &[("vda", "sdq")]);
    if !speaks(&b) {
        silent.push(format!("xfs quota_flags: notes {:?}", b.notes));
    }

    let plain = built_from(&sample::bios_mbr(), &[]);
    assert!(!speaks(&plain), "{:?}", plain.notes);
    let ext4 = swapped(
        &sample::bios_mbr(),
        r#""has_journal", "#,
        r#""has_journal", "quota", "#,
    );
    let b = built_from(&ext4, &[]);
    assert!(
        every_command(&b).contains("quota"),
        "the feature is asked of mke2fs"
    );
    if !speaks(&b) {
        silent.push(format!("ext4 quota: notes {:?}", b.notes));
    }
    assert!(
        silent.is_empty(),
        "the limits come back empty, unsaid: {silent:#?}"
    );
}

/// r2fields-7: a V4 XFS without projid32bit and an asciici (case-folding)
/// XFS are asked of mkfs.xfs, whose own choice is otherwise the opposite.
#[test]
fn audit_r2fields7_mkfs_xfs_names_projid16_and_asciici() {
    let cmd = |c: &str| mkfs_xfs("/dev/x", &crate::json::parse(c).unwrap(), None).join(" ");
    let mut wrong = Vec::new();
    // RHEL 6's mkfs.xfs made these: no crc, 16-bit project IDs.
    let v4 = cmd(
        r#"{"block_size":4096,"inode_size":256,"version_flags":["attr","nlink","align","logv2","extflg","dirv2","morebits"],"features":["lazysbcount","attr2","ftype"]}"#,
    );
    assert!(v4.contains("crc=0"), "{v4}");
    if !v4.contains("projid32bit=0") {
        wrong.push(format!("projid32bit off isn't asked for: {v4}"));
    }
    let ci = cmd(
        r#"{"block_size":4096,"inode_size":512,"version_flags":["attr","nlink","align","logv2","extflg","dirv2","asciici","morebits"],"features":["lazysbcount","attr2","projid32bit","crc","ftype"]}"#,
    );
    if !ci.contains("version=ci") {
        wrong.push(format!("asciici isn't asked for: {ci}"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // A V5 one has projid32bit always (mkfs.xfs refuses it off with crc),
    // and a V4 one with it isn't asked anything new.
    assert!(!ci.contains("projid32bit"), "{ci}");
    let v4_32 = cmd(
        r#"{"block_size":4096,"version_flags":["attr","morebits"],"features":["lazysbcount","attr2","projid32bit"]}"#,
    );
    assert!(
        v4_32.contains("crc=0") && !v4_32.contains("projid32bit"),
        "{v4_32}"
    );
    assert!(!v4_32.contains("version=ci"), "{v4_32}");
}

/// cmds-5 and cmds-8: an ext4's uninit_bg (e2fsprogs 1.42's default) is
/// asked of mke2fs, but not beside metadata_csum, where mke2fs leaves it
/// off; and its errors behaviour other than continue (mke2fs's own) is
/// set (-e).  A continue one's words are as before.
#[test]
fn mke2fs_keeps_uninit_bg_and_the_errors_behaviour() {
    let cmd = |c: &str| mke2fs("/dev/x", &crate::json::parse(c).unwrap()).join(" ");
    let old = cmd(
        r#"{"type":"ext4","features":["has_journal","extent","uninit_bg"],"errors_behavior":"remount-ro"}"#,
    );
    assert!(
        old.contains(" -O none,has_journal,extent,uninit_bg "),
        "{old}"
    );
    assert!(old.contains(" -e remount-ro "), "{old}");
    let csum = cmd(
        r#"{"type":"ext4","features":["has_journal","uninit_bg","metadata_csum"],"errors_behavior":"panic"}"#,
    );
    assert!(
        csum.contains(" -O none,has_journal,metadata_csum "),
        "{csum}"
    );
    assert!(csum.contains(" -e panic "), "{csum}");
    for e in ["continue", "unknown"] {
        let plain = cmd(&format!(
            r#"{{"type":"ext4","features":["has_journal"],"errors_behavior":"{e}"}}"#
        ));
        assert_eq!(plain, "mke2fs -F -q -t ext4 -O none,has_journal /dev/x");
    }
}

/// r2fields-8: Debian on BIOS with GRUB in the root partition (debconf's
/// install_devices /dev/vda1) and a generic MBR that chainloads it: that
/// grub-install needs --force (blocklists), and the MBR's code is written
/// again, or load says it isn't.
#[test]
#[ignore = "r2fields-8: GRUB in a partition with a generic MBR gets no boot code"]
fn audit_r2fields8_grub_in_a_partition_boots_again() {
    let mut v = corpus_dump("debian13");
    v.at_mut(&["boot", "grub", "debconf"])
        .unwrap()
        .put("grub-pc/install_devices", "/dev/vda1");
    let disk = v.at_mut(&["storage", "disks", "0"]).unwrap();
    // 440 bytes of another loader's MBR, under the key write-table reads.
    let code = "M8CO0LwA".repeat(55) + "M8CO0Lw=";
    let mbr =
        format!(r#"{{"kind": "unknown", "first_bytes": "33c08ed0bc00", "code_b64": "{code}"}}"#);
    disk.put("boot_code", crate::json::parse(&mbr).unwrap());
    disk.at_mut(&["partitions", "0"]).unwrap().put(
        "boot_code",
        crate::json::parse(r#"{"kind": "grub2"}"#).unwrap(),
    );
    let b = built_pairs(&v.compact(), &[("vda", "sdq")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let steps = every_command(&b);
    let install = steps
        .lines()
        .find(|l| l.contains("grub-install ") && l.split_whitespace().any(|w| w == "/dev/sdq1"))
        .unwrap_or_else(|| panic!("no grub-install on sdq1: {steps}"));
    let mut wrong = Vec::new();
    if !install.split_whitespace().any(|w| w == "--force") {
        wrong.push(format!(
            "grub-install on a partition without --force: {install}"
        ));
    }
    // A step that writes boot code onto the whole disk (not the zeroing).
    let written = steps.lines().any(|l| {
        !l.contains("if=/dev/zero")
            && l.split(|c: char| c.is_whitespace() || c == '=' || c == '\'')
                .any(|w| w == "/dev/sdq")
            && ["bs=440", "count=440", "mbr", "boot-code", "bootcode"]
                .iter()
                .any(|x| l.contains(x))
    });
    if !written && !told(&b, |m| m.contains("MBR") || m.contains("boot code")) {
        wrong.push("the MBR's code is neither written nor spoken of".to_string());
    }
    assert!(wrong.is_empty(), "{wrong:#?}\nnotes {:?}\n{steps}", b.notes);
}

// ---- Audit 2026-12-14, integer math and sizes (r2numbers) ------------------

/// Audit r2numbers-2: a pool made on 512-byte-sector disks with the ashift
/// property 0 (automatic) has ashift 9 vdevs.  `min_auto_ashift` is only a
/// floor: OpenZFS takes a new vdev's ashift from the disk's physical sector
/// size where that is larger, so on a 512e replacement disk (logical 512,
/// physical 4096; load compares the logical sizes only) the pool comes back
/// ashift 12, and it can't be changed after.  The maximum over the vdevs
/// also raises the data vdevs to 12 where only a log vdev is 12, on disks
/// like the source's own.
///
/// The plan's `zpool create` is run by sh with a fake zpool that notes its
/// words and the module's two limits at that moment; vdev.c's rule (OpenZFS
/// 2.4.5, `vdev_open` and `vdev_ashift_optimize`) then gives the ashift of
/// the data vdev it makes.
#[test]
#[ignore = "r2numbers-2: an ashift 9 pool is made with another ashift"]
fn audit_r2numbers2_an_ashift_9_pool_is_made_ashift_9_again() {
    // debian13-zfs's dump with the pool's ashift 0 and its data vdev's 9;
    // LOG: a log vdev of that ashift on vda2 (its swap otherwise).
    let source = |log: Option<u64>| -> Value {
        let mut v = zfs_corpus_json("debian13-zfs");
        let pool = v
            .at_mut(&["storage", "zfs", "tools", "imported_pools", "0"])
            .unwrap();
        pool.at_mut(&["properties"]).unwrap().put("ashift", "0");
        match pool.at_mut(&["local_properties"]).unwrap() {
            Value::Obj(o) => o.retain(|(k, _)| k != "ashift"),
            _ => panic!("local_properties"),
        }
        let label = v
            .at_mut(&["storage", "zfs", "pools_from_labels", "0"])
            .unwrap();
        let vdevs = label
            .at_mut(&["top_level_vdevs"])
            .and_then(Value::as_array_mut)
            .unwrap();
        vdevs[0].put("ashift", 9_u64);
        if let Some(a) = log {
            vdevs.push(
                crate::json::parse(&format!(
                    r#"{{"type": "disk", "id": 1, "guid": 7, "path": "/dev/vda2", "whole_disk": 0, "ashift": {a}, "is_log": 1}}"#
                ))
                .unwrap(),
            );
            v.at_mut(&["storage", "zfs", "tools", "imported_pools", "0", "vdevs"])
                .unwrap()
                .put(
                    "logs",
                    crate::json::parse(
                        r#"{"/dev/vda2": {"vdev_type": "disk", "path": "/dev/vda2"}}"#,
                    )
                    .unwrap(),
                );
            v.at_mut(&["storage", "disks", "0", "partitions", "1"])
                .unwrap()
                .put(
                    "content",
                    crate::json::parse(r#"{"type": "zfs_member", "pool_name": "rpool"}"#).unwrap(),
                );
            v.at_mut(&["storage"])
                .unwrap()
                .put("swaps", Value::Arr(vec![]));
            v.at_mut(&["storage", "fstab"])
                .and_then(Value::as_array_mut)
                .unwrap()
                .retain(|e| e.get_str("type") != Some("swap"));
        }
        v
    };
    // The data vdev's ashift when the plan's zpool create makes it on a disk
    // of 512-byte logical and 2^PHYSICAL-byte physical sectors, and that
    // command.
    let made = |v: &Value, physical: u64| -> (u64, String) {
        let b = built_from(&v.compact(), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let cmd = b
            .stages
            .iter()
            .flat_map(|(_, c)| c)
            .map(Cmd::shell)
            .find(|c| c.contains("zpool create "))
            .expect("a zpool create");
        let t = crate::testutil::TempDir::new("audit-r2numbers2");
        let d = t.path().display().to_string();
        // The module's defaults (vdev.c).
        std::fs::write(t.path().join("zfs_vdev_min_auto_ashift"), "9\n").unwrap();
        std::fs::write(t.path().join("zfs_vdev_max_auto_ashift"), "14\n").unwrap();
        let bin = fakes(
            t.path(),
            &[(
                "zpool",
                format!(
                    "[ \"$1\" = create ] || exit 0\necho $(cat {d}/zfs_vdev_min_auto_ashift {d}/zfs_vdev_max_auto_ashift) \"$@\" >{d}/made"
                ),
            )],
        );
        let out = run_script(
            &cmd.replace("/sys/module/zfs/parameters", &d),
            &bin,
            t.path(),
            &t.path().join("tmp"),
            None,
        );
        assert!(out.status.success(), "{cmd}\n{out:?}");
        let call = std::fs::read_to_string(t.path().join("made")).expect("zpool create ran");
        let words: Vec<&str> = call.split_whitespace().collect();
        let (min, max): (u64, u64) = (words[0].parse().unwrap(), words[1].parse().unwrap());
        let asked = words
            .windows(2)
            .find(|w| w[0] == "-o" && w[1].starts_with("ashift="))
            .map_or(0, |w| w[1]["ashift=".len()..].parse::<u64>().unwrap());
        let logical = 9;
        let ashift = if asked >= logical {
            asked
        } else if logical < physical && physical <= max {
            max.max(logical).min(min.max(physical))
        } else {
            min.max(logical)
        };
        (ashift, cmd)
    };
    // Controls: the same disks as the source's (512n) get its ashift 9, and
    // a source of ashift 12 gets 12 on 512e ones.
    assert_eq!(made(&source(None), 9).0, 9);
    let mut twelve = source(None);
    twelve
        .at_mut(&[
            "storage",
            "zfs",
            "pools_from_labels",
            "0",
            "top_level_vdevs",
            "0",
        ])
        .unwrap()
        .put("ashift", 12_u64);
    assert_eq!(made(&twelve, 12).0, 12);

    let mut wrong = Vec::new();
    for (what, log, physical) in [
        ("all vdevs 9, onto a 512e disk", None, 12),
        ("data vdev 9 and log vdev 12, onto 512n disks", Some(12), 9),
    ] {
        let (ashift, cmd) = made(&source(log), physical);
        if ashift != 9 {
            wrong.push(format!(
                "{what}: the data vdev comes back ashift {ashift}\n{cmd}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Audit r2rerun-1: close run again, or run when the failure came before
/// mount, finds nothing mounted at the target.  Its first command there is a
/// bare `umount --recursive`, which exits 1 ("not mounted", util-linux
/// 2.41), so the stage ends before any closer; and a closer fails on what is
/// closed already.  Ubuntu's ZFS root (rpool, bpool): the close stage run by
/// sh, ending at its first failure as exec does, over a fake umount and a
/// fake zpool.
#[test]
fn audit_r2rerun1_close_can_be_run_again() {
    let t = crate::testutil::TempDir::new("close-again");
    let d = t.path().display().to_string();
    let (tmp, target) = (t.path().join("tmp"), format!("{d}/target"));
    let b = built_from(&corpus_json("ubuntu26-zfs"), &["--target", &target]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!(
        "set -e\n{}",
        text(b.stage(Stage::Close)).replace(&exe, "bko-holt-fake")
    );
    let (r, bp) = (
        script.find("zpool export rpool").expect(&script),
        script.find("zpool export bpool").expect(&script),
    );
    assert!(r < bp, "{script}");
    let bin = fakes(
        t.path(),
        &[
            (
                "umount",
                format!(
                    r#"for at; do :; done
[ -e {d}/mounted ] || {{ echo "umount: $at: not mounted." >&2; exit 1; }}
rm {d}/mounted"#
                ),
            ),
            (
                "zpool",
                format!(
                    r#"for p; do :; done
[ -e {d}/pool-$p ] || {{ echo "cannot open '$p': no such pool" >&2; exit 1; }}
case $1 in
export) [ ! -e {d}/busy-$p ] || {{ echo "cannot export '$p': pool is busy" >&2; exit 1; }}
    rm {d}/pool-$p ;;
esac"#
                ),
            ),
            // For a close that asks first, or takes mounts off itself.
            ("mountpoint", format!("[ -e {d}/mounted ]")),
            ("findmnt", format!("[ -e {d}/mounted ]")),
            (
                "bko-holt-fake",
                format!("[ \"$1\" != umount-tree ] || rm -f {d}/mounted"),
            ),
            ("zfs", String::new()),
            ("udevadm", String::new()),
            ("nsenter", String::new()),
            ("sleep", String::new()),
        ],
    );
    let close = || run_script(&script, &bin, t.path(), &tmp, None);
    let there = |f: &str| t.path().join(f).exists();
    let put = |f: &str| std::fs::write(t.path().join(f), "").unwrap();
    // What the mount and assemble stages leave: MOUNTED or not, both pools.
    let left = |mounted: bool| {
        let _ = std::fs::remove_file(t.path().join("mounted"));
        if mounted {
            put("mounted");
        }
        put("pool-rpool");
        put("pool-bpool");
    };
    let closed = || !there("mounted") && !there("pool-rpool") && !there("pool-bpool");

    // Control: a close with nothing in its way passes.
    left(true);
    let o = close();
    assert!(
        o.status.success() && closed(),
        "{}\n{script}",
        String::from_utf8_lossy(&o.stderr)
    );

    let mut broken = Vec::new();
    let mut again = |what: &str| {
        let o = close();
        if !o.status.success() || !closed() {
            broken.push(format!(
                "{what}: {} (rpool imported: {}, bpool imported: {})",
                String::from_utf8_lossy(&o.stderr).trim(),
                there("pool-rpool"),
                there("pool-bpool")
            ));
        }
    };
    // The format stage failed: the pools are there, nothing was mounted.
    left(false);
    again("close after a failed format");
    // An export failed once, after the unmount: rpool's, then bpool's (rpool
    // exported by then).
    for pool in ["rpool", "bpool"] {
        left(true);
        put(&format!("busy-{pool}"));
        let first = close();
        let err = String::from_utf8_lossy(&first.stderr).into_owned();
        assert!(
            !first.status.success()
                && err.contains(&format!("cannot export '{pool}': pool is busy"))
                && !there("mounted"),
            "{err}\n{script}"
        );
        std::fs::remove_file(t.path().join(format!("busy-{pool}"))).unwrap();
        again(&format!("close again after {pool}'s export failed once"));
    }
    assert!(broken.is_empty(), "{}", broken.join("\n"));
}

/// r2rerun-1's neighbours (open-findings-A 2), Ubuntu's ZFS root, its close
/// stage run by sh over fakes that log each call: a close with everything
/// there unmounts the tree with `umount --recursive` and exports both pools,
/// as before; a close run again after it does nothing and ends 0; a tree
/// that's busy fails the stage at its first command, loudly, before any
/// pool is touched, and a pool that stays busy fails it after its tries.
#[test]
fn close_again_is_quiet_and_close_of_a_busy_tree_or_pool_is_loud() {
    let t = crate::testutil::TempDir::new("close-neighbours");
    let d = t.path().display().to_string();
    let (tmp, target) = (t.path().join("tmp"), format!("{d}/target"));
    let b = built_from(&corpus_json("ubuntu26-zfs"), &["--target", &target]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!(
        "set -e\n{}",
        text(b.stage(Stage::Close)).replace(&exe, "bko-holt-fake")
    );
    let log = format!("{d}/calls");
    let bin = fakes(
        t.path(),
        &[
            (
                "umount",
                format!(
                    r#"echo "umount $*" >>{log}
for at; do :; done
[ ! -e {d}/busy-tree ] || {{ echo "umount: $at: target is busy." >&2; exit 32; }}
[ -e {d}/mounted ] || {{ echo "umount: $at: not mounted." >&2; exit 32; }}
rm {d}/mounted"#
                ),
            ),
            (
                "zpool",
                format!(
                    r#"echo "zpool $*" >>{log}
for p; do :; done
[ -e {d}/pool-$p ] || {{ echo "cannot open '$p': no such pool" >&2; exit 1; }}
case $1 in
export) [ ! -e {d}/busy-$p ] || {{ echo "cannot export '$p': pool is busy" >&2; exit 1; }}
    rm {d}/pool-$p ;;
esac"#
                ),
            ),
            ("mountpoint", format!("[ -e {d}/mounted ]")),
            (
                "bko-holt-fake",
                format!(
                    "echo \"bko-holt $*\" >>{log}\n[ \"$1\" != umount-tree ] || [ ! -e {d}/mounted ] || rm {d}/mounted"
                ),
            ),
            ("zfs", String::new()),
            ("udevadm", String::new()),
            ("nsenter", String::new()),
            ("sleep", String::new()),
        ],
    );
    let there = |f: &str| t.path().join(f).exists();
    let put = |f: &str| std::fs::write(t.path().join(f), "").unwrap();
    let gone = |f: &str| {
        let _ = std::fs::remove_file(t.path().join(f));
    };
    // Each close: its exit, stderr, and the calls it made.
    let close = || {
        gone("calls");
        let o = run_script(&script, &bin, t.path(), &tmp, None);
        let calls = std::fs::read_to_string(&log).unwrap_or_default();
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            calls,
        )
    };
    let closed = || !there("mounted") && !there("pool-rpool") && !there("pool-bpool");

    // A normal close: the tree mounted, both pools imported.
    put("mounted");
    put("pool-rpool");
    put("pool-bpool");
    let (ok, err, calls) = close();
    assert!(ok && closed(), "{err}\n{calls}\n{script}");
    assert!(
        calls.contains(&format!("umount --recursive {target}\n"))
            && !calls.contains("umount-tree")
            && calls.contains("zpool export rpool\n")
            && calls.contains("zpool export bpool\n"),
        "{calls}"
    );

    // Close run again after it: nothing to do, nothing done, 0.
    let (ok, err, calls) = close();
    assert!(ok && closed(), "close again: {err}\n{calls}");
    assert!(
        !calls.contains("umount ") && !calls.contains("zpool export"),
        "close again acts on what's closed: {calls}"
    );

    // The tree busy: the first command fails the stage; no pool is touched.
    put("mounted");
    put("pool-rpool");
    put("pool-bpool");
    put("busy-tree");
    let (ok, err, calls) = close();
    assert!(
        !ok && err.contains(&format!("umount: {target}: target is busy.")),
        "a busy tree: {err}\n{calls}"
    );
    assert!(
        there("mounted") && there("pool-rpool") && there("pool-bpool"),
        "{calls}"
    );
    assert!(!calls.contains("zpool"), "{calls}");
    gone("busy-tree");
    let (ok, err, _) = close();
    assert!(ok && closed(), "the tree no longer busy: {err}");

    // A pool that stays busy, nothing mounted (a stop in format): the
    // export is tried five times and the stage fails; the other pool is
    // left imported for the next close.
    put("pool-rpool");
    put("pool-bpool");
    put("busy-rpool");
    let (ok, err, calls) = close();
    assert!(
        !ok && err.contains("cannot export 'rpool': pool is busy"),
        "a busy pool: {err}\n{calls}"
    );
    assert_eq!(calls.matches("zpool export rpool\n").count(), 5, "{calls}");
    assert!(there("pool-rpool") && there("pool-bpool"), "{calls}");
    gone("busy-rpool");
    let (ok, err, _) = close();
    assert!(ok && closed(), "the pool no longer busy: {err}");
}

/// r2rerun-1 on md, LUKS and LVM (open-findings-A 2): debian13-stack's
/// close (its VG on md1_crypt, LUKS on md/1, md/0 for /boot), run by sh over
/// fakes.  Assemble that failed after making the arrays and before opening
/// LUKS leaves nothing mounted, no mapping and no group: close stops the
/// arrays and ends 0.  A normal close, and close run again, as before and
/// quiet; a mapping still in use fails it, the arrays left running.
#[test]
fn close_after_a_partial_assemble_of_md_luks_and_lvm() {
    let t = crate::testutil::TempDir::new("close-stack");
    let d = t.path().display().to_string();
    let (tmp, target) = (t.path().join("tmp"), format!("{d}/target"));
    let l = Layout::from_json(crate::json::parse(&corpus_json("debian13-stack")).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".into(), "--target".into(), target.clone()])
        .unwrap()
    {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdb".into()), ("vdb".into(), "vdc".into())],
        ..Mapping::default()
    };
    let b = build(&l, &o, &m);
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!(
        "set -e\n{}",
        text(b.stage(Stage::Close))
            .replace(&exe, "bko-holt-fake")
            .replace("/dev/md/", &format!("{d}/md-"))
    );
    for want in [
        " --devices /dev/mapper/md1_crypt --activate n host-1-vg;",
        "cryptsetup close md1_crypt",
        &format!("mdadm --stop {d}/md-1"),
        &format!("mdadm --stop {d}/md-0"),
    ] {
        assert!(script.contains(want), "{want}: {script}");
    }
    let log = format!("{d}/calls");
    let bin = fakes(
        t.path(),
        &[
            (
                "umount",
                format!(
                    r#"echo "umount $*" >>{log}
for at; do :; done
[ -e {d}/mounted ] || {{ echo "umount: $at: not mounted." >&2; exit 32; }}
rm {d}/mounted"#
                ),
            ),
            ("mountpoint", format!("[ -e {d}/mounted ]")),
            (
                "bko-holt-fake",
                format!(
                    "echo \"bko-holt $*\" >>{log}\n[ \"$1\" != umount-tree ] || [ ! -e {d}/mounted ] || rm {d}/mounted"
                ),
            ),
            (
                "mdadm",
                format!(
                    r#"echo "mdadm $*" >>{log}
[ "$1" = --stop ] || exit 0
[ -e "$2" ] || {{ echo "mdadm: error opening $2: No such file or directory" >&2; exit 1; }}
rm "$2""#
                ),
            ),
            (
                "cryptsetup",
                format!(
                    r#"echo "cryptsetup $*" >>{log}
case $1 in
status) [ -e {d}/open-$2 ] || {{ echo "/dev/mapper/$2 is inactive." ; exit 4; }} ;;
close) [ ! -e {d}/busy-$2 ] || {{ echo "Device $2 is still in use." >&2; exit 5; }}
    [ -e {d}/open-$2 ] || {{ echo "Device $2 not found" >&2; exit 4; }}
    rm {d}/open-$2 ;;
esac"#
                ),
            ),
            (
                "vgs",
                format!(
                    r#"echo "vgs $*" >>{log}
for vg; do :; done
[ -e {d}/open-md1_crypt ] && [ -e {d}/vg-$vg ] || {{ echo "Volume group \"$vg\" not found" >&2; exit 5; }}"#
                ),
            ),
            (
                "vgchange",
                format!(
                    r#"echo "vgchange $*" >>{log}
for vg; do :; done
[ -e {d}/open-md1_crypt ] && [ -e {d}/vg-$vg ] || {{ echo "Volume group \"$vg\" not found" >&2; exit 5; }}
rm -f {d}/active-$vg"#
                ),
            ),
            ("udevadm", String::new()),
            ("nsenter", String::new()),
            ("sleep", String::new()),
        ],
    );
    let there = |f: &str| t.path().join(f).exists();
    let put = |f: &str| std::fs::write(t.path().join(f), "").unwrap();
    let close = || {
        let _ = std::fs::remove_file(&log);
        let o = run_script(&script, &bin, t.path(), &tmp, None);
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    };
    let open_all = || {
        for f in [
            "mounted",
            "md-0",
            "md-1",
            "open-md1_crypt",
            "vg-host-1-vg",
            "active-host-1-vg",
        ] {
            put(f);
        }
    };
    let closed = || {
        !["mounted", "md-0", "md-1", "open-md1_crypt", "active-host-1-vg"]
            .iter()
            .any(|f| there(f))
    };

    // A normal close: everything open.
    open_all();
    let (ok, err, calls) = close();
    assert!(ok && closed(), "{err}\n{calls}\n{script}");
    for want in [
        "vgchange --devicesfile  --devices /dev/mapper/md1_crypt --activate n host-1-vg\n",
        "cryptsetup close md1_crypt\n",
        &format!("mdadm --stop {d}/md-1\n"),
        &format!("mdadm --stop {d}/md-0\n"),
        "bko-holt md-lbs ",
    ] {
        assert!(calls.contains(want), "{want}: {calls}");
    }

    // Close run again: nothing left to let go of, and 0.
    let (ok, err, calls) = close();
    assert!(ok && closed(), "close again: {err}\n{calls}");
    assert!(
        !calls.contains("vgchange ")
            && !calls.contains("cryptsetup close")
            && !calls.contains("mdadm --stop"),
        "close again acts on what's closed: {calls}"
    );

    // Assemble failed after both arrays, before luksFormat: no mount, no
    // mapping, no group.
    put("md-0");
    put("md-1");
    let (ok, err, calls) = close();
    assert!(ok && closed(), "after a partial assemble: {err}\n{calls}");
    assert!(
        calls.contains(&format!("mdadm --stop {d}/md-1\n"))
            && calls.contains(&format!("mdadm --stop {d}/md-0\n")),
        "{calls}"
    );

    // The mapping in use: close fails there, loudly; the arrays under it
    // are left running.
    open_all();
    put("busy-md1_crypt");
    let (ok, err, calls) = close();
    assert!(
        !ok && err.contains("Device md1_crypt is still in use."),
        "a busy mapping: {err}\n{calls}"
    );
    assert!(there("md-0") && there("md-1") && there("open-md1_crypt"), "{calls}");
    std::fs::remove_file(t.path().join("busy-md1_crypt")).unwrap();
    let (ok, err, _) = close();
    assert!(ok && closed(), "the mapping no longer in use: {err}");
}

/// Audit review I-1 (LA2's gap): debian13-stack's assemble made md/0 and
/// stopped (or failed) at md/1's `mdadm --create`, then `--only close`
/// (bko-rescue's Start again).  md/1's members hold no superblock (the
/// partition stage zeroed them), and the real `bko-holt md-lbs` exits 1
/// there ("no md v1 superblock at byte OFF"): the fakes here fail as the
/// real tools do (LA2's test faked bko-holt as always succeeding).  Close
/// skips those members, saying so, and ends 0; md/0's members are still
/// set; with both arrays made every member is set; and a superblock md-lbs
/// refuses (its checksum) still fails close.
#[test]
fn close_after_a_stop_at_the_second_md_create_ends_0() {
    let t = crate::testutil::TempDir::new("close-md-half");
    let d = t.path().display().to_string();
    let (tmp, target) = (t.path().join("tmp"), format!("{d}/target"));
    let l = Layout::from_json(crate::json::parse(&corpus_json("debian13-stack")).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".into(), "--target".into(), target.clone()])
        .unwrap()
    {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdb".into()), ("vdb".into(), "vdc".into())],
        ..Mapping::default()
    };
    let b = build(&l, &o, &m);
    // Each array's members, as assemble's create names them.
    let members = |md: &str| -> Vec<String> {
        let c = b
            .stage(Stage::Assemble)
            .iter()
            .find(|c| c.argv.starts_with(&["mdadm".into(), "--create".into(), md.into()]))
            .unwrap_or_else(|| panic!("{md}"));
        c.argv
            .iter()
            .rev()
            .take_while(|a| a.starts_with("/dev/vd"))
            .map(|a| a.trim_start_matches("/dev/").to_string())
            .collect()
    };
    let (m0, m1) = (members("/dev/md/0"), members("/dev/md/1"));
    assert!(m0.len() == 2 && m1.len() == 2, "{m0:?} {m1:?}");
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!(
        "set -e\n{}",
        text(b.stage(Stage::Close))
            .replace(&exe, "bko-holt-fake")
            .replace("/dev/md/", &format!("{d}/md-"))
    );
    let log = format!("{d}/calls");
    let bin = fakes(
        t.path(),
        &[
            ("umount", String::new()),
            ("mountpoint", "exit 1".into()),
            (
                "bko-holt-fake",
                format!(
                    r#"echo "bko-holt $*" >>{log}
[ "$1" = md-lbs ] || exit 0
b=${{2##*/}}
[ -e {d}/sb-$b ] || {{ echo "bko-holt md-lbs: $2: no md v1 superblock at byte $3" >&2; exit 1; }}
[ ! -e {d}/bad-$b ] || {{ echo "bko-holt md-lbs: $2: the superblock's checksum doesn't match; left alone" >&2; exit 1; }}"#
                ),
            ),
            (
                "mdadm",
                format!(
                    r#"echo "mdadm $*" >>{log}
case $1 in
--stop) [ -e "$2" ] || {{ echo "mdadm: error opening $2: No such file or directory" >&2; exit 1; }}
    rm "$2" ;;
--examine) b=${{2##*/}}
    [ -e {d}/sb-$b ] || {{ echo "mdadm: No md superblock detected on $2." >&2; exit 1; }} ;;
esac"#
                ),
            ),
            (
                "cryptsetup",
                r#"[ "$1" = status ] || { echo "Device $2 not found" >&2; exit 4; }
echo "/dev/mapper/$2 is inactive."; exit 4"#
                    .into(),
            ),
            ("vgs", r#"for vg; do :; done; echo "Volume group \"$vg\" not found" >&2; exit 5"#.into()),
            ("vgchange", "exit 5".into()),
            ("lvs", "exit 5".into()),
            ("lvchange", "exit 5".into()),
            ("udevadm", String::new()),
            ("nsenter", String::new()),
            ("sleep", String::new()),
        ],
    );
    let put = |f: &str| std::fs::write(t.path().join(f), "").unwrap();
    let gone = |f: &str| {
        let _ = std::fs::remove_file(t.path().join(f));
    };
    let close = || {
        let _ = std::fs::remove_file(&log);
        let o = run_script(&script, &bin, t.path(), &tmp, None);
        (
            o.status.success(),
            String::from_utf8_lossy(&o.stdout).into_owned(),
            String::from_utf8_lossy(&o.stderr).into_owned(),
            std::fs::read_to_string(&log).unwrap_or_default(),
        )
    };
    let lbs = |calls: &str, m: &str| calls.contains(&format!("bko-holt md-lbs /dev/{m} "));

    // Assemble made md/0 and stopped at md/1's create: md/1's members have
    // no superblock and there is no md/1.
    put("md-0");
    for x in &m0 {
        put(&format!("sb-{x}"));
    }
    let (ok, out, err, calls) = close();
    assert!(ok, "a stop at the second create: {err}\n{out}\n{calls}\n{script}");
    assert!(!t.path().join("md-0").exists(), "{calls}");
    for x in &m0 {
        assert!(lbs(&calls, x), "{x}: {calls}");
    }
    for x in &m1 {
        assert!(!lbs(&calls, x), "{x}: {calls}");
        assert!(
            out.contains(&format!("/dev/{x}: no md superblock (its array wasn't made), nothing to set\n")),
            "{x}: {out}"
        );
    }
    assert!(out.contains(&format!("{d}/md-1: not there, nothing to stop\n")), "{out}");

    // Both arrays made (a normal close, or a stop after the creates): every
    // member set, as before.
    put("md-0");
    put("md-1");
    for x in &m1 {
        put(&format!("sb-{x}"));
    }
    let (ok, out, err, calls) = close();
    assert!(ok, "both made: {err}\n{out}\n{calls}");
    for x in m0.iter().chain(&m1) {
        assert!(lbs(&calls, x), "{x}: {calls}");
    }
    assert!(!out.contains("nothing to set"), "{out}");

    // A superblock md-lbs won't touch still fails close, loudly.
    put(&format!("bad-{}", m1[0]));
    let (ok, out, err, calls) = close();
    assert!(
        !ok && err.contains(&format!("bko-holt md-lbs: /dev/{}: the superblock's checksum doesn't match", m1[0])),
        "a bad superblock: {err}\n{out}\n{calls}"
    );
    gone(&format!("bad-{}", m1[0]));
}

/// Audit r2rerun-4: Try again and `--through` run the whole format stage
/// again over what a failed or stopped attempt left.  The datasets it made
/// are still there (the pool is assemble's), and a bare `zfs create` of one
/// fails, "dataset already exists".  Ubuntu's ZFS root: the stage run by sh
/// over a fake zfs (a list of datasets) whose create of one of them, past
/// the first, fails once.
#[test]
#[ignore = "r2rerun-4: a failed ZFS format stage cannot be run again"]
fn audit_r2rerun4_a_failed_zfs_format_stage_can_be_run_again() {
    let t = crate::testutil::TempDir::new("zfs-format-again");
    let d = t.path().display().to_string();
    let (tmp, target) = (t.path().join("tmp"), format!("{d}/target"));
    let b = built_from(&corpus_json("ubuntu26-zfs"), &["--target", &target]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!(
        "set -e\n{}",
        text(b.stage(Stage::Format))
            .replace(&exe, "bko-holt-fake")
            .replace(RUN_DIR, &format!("{d}/run"))
    );
    let var = "rpool/ROOT/ubuntu_atq8qv/var";
    assert!(
        script.matches("zfs create ").count() > 2 && script.contains(var),
        "{script}"
    );
    let list = format!("{d}/datasets");
    let bin = fakes(
        t.path(),
        &[
            (
                "zfs",
                format!(
                    r#"L={list}
for ds; do :; done
case $1 in
create)
    ! grep -qxF -- "$ds" $L || {{ echo "cannot create '$ds': dataset already exists" >&2; exit 1; }}
    [ ! -e {d}/fail ] || [ "$ds" != {var} ] || {{ echo "cannot create '$ds': I/O error" >&2; exit 1; }}
    echo "$ds" >>$L ;;
list)
    case $ds in
    */* | rpool | bpool)
        grep -qxF -- "$ds" $L || {{ echo "cannot open '$ds': dataset does not exist" >&2; exit 1; }}
        echo "$ds" ;;
    *) cat $L ;;
    esac ;;
destroy) awk -v d="$ds" '$0 != d && index($0, d "/") != 1' $L >$L.new && mv $L.new $L ;;
esac"#
                ),
            ),
            ("mkfs.fat", String::new()),
            ("mkswap", String::new()),
            ("udevadm", String::new()),
            ("bko-holt-fake", String::new()),
        ],
    );
    let format = || run_script(&script, &bin, t.path(), &tmp, None);
    // What assemble leaves: the pools' own datasets.
    let fresh = || std::fs::write(&list, "rpool\nbpool\n").unwrap();
    let datasets = || {
        let mut v: Vec<String> = std::fs::read_to_string(&list)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        v.sort();
        v
    };

    // Control: an attempt that nothing interrupts passes.
    fresh();
    let clean = format();
    assert!(
        clean.status.success(),
        "{}\n{script}",
        String::from_utf8_lossy(&clean.stderr)
    );
    let want = datasets();

    fresh();
    std::fs::write(t.path().join("fail"), "").unwrap();
    let first = format();
    let err = String::from_utf8_lossy(&first.stderr).into_owned();
    assert!(
        !first.status.success() && err.contains(&format!("cannot create '{var}': I/O error")),
        "{err}\n{script}"
    );
    assert!(datasets().len() > 2, "some were made: {:?}", datasets());
    std::fs::remove_file(t.path().join("fail")).unwrap();
    let again = format();
    assert!(
        again.status.success(),
        "the format stage run again fails: {}",
        String::from_utf8_lossy(&again.stderr)
    );
    assert_eq!(datasets(), want);
}

/// `bios_mbr` with its btrfs on two partitions, listed vda4 first: devid 1
/// is vda3 and devid 2 vda4 (`content.device.devid`, as the probe writes
/// it), each with a GRUB environment block of its own.
fn two_device_btrfs() -> String {
    let own = |devid: u8| {
        format!(r#""device": {{"devid": {devid}}}, "grub_env_block": {{"next_entry": "{devid}"}},"#)
    };
    sample::bios_mbr()
        .replace(r#""devices": ["vda3"]"#, r#""devices": ["vda4", "vda3"]"#)
        .replace(r#""sectors": 27693056"#, r#""sectors": 13846528"#)
        .replace(r#""devid": 1,"#, &own(1))
        .replace(
            r#""block_group_tree"]}}"#,
            &format!(
                r#""block_group_tree"]}}}},
        {{"name": "vda4", "number": 4, "start_lba": 19707904, "sectors": 13846528, "type": "0x83", "bootable": false,
         "content": {{"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "label": null, {} "features": []}}}}"#,
                own(2)
            ),
        )
}

/// mkfs.btrfs numbers its devices in the order it is given them: a
/// two-device btrfs's members are given in the source's order, not the
/// order the dump happens to list them in.
#[test]
fn btrfs_members_are_made_in_the_sources_device_order() {
    let f = text(built_from(&two_device_btrfs(), &[]).stage(Stage::Format));
    let mkfs = f.lines().find(|l| l.starts_with("mkfs.btrfs ")).unwrap();
    assert!(mkfs.ends_with(" /dev/vdb3 /dev/vdb4"), "{mkfs}");
}

/// Every member of a btrfs that had a GRUB environment block gets its own
/// back, not only the first.
#[test]
fn btrfs_grub_env_block_of_every_member() {
    let b = built_from(&two_device_btrfs(), &[]);
    let got: Vec<(String, bool)> = b
        .stage(Stage::Format)
        .iter()
        .filter(|c| c.argv.iter().any(|a| a == "seek=512"))
        .map(|c| {
            let first = c.stdin.as_deref().unwrap().contains("next_entry=1\n");
            (c.argv[1].clone(), first)
        })
        .collect();
    assert_eq!(
        got,
        [
            ("of=/dev/vdb3".into(), true),
            ("of=/dev/vdb4".into(), false)
        ]
    );
}

/// Every GPT attribute bit of the source's entry is one sfdisk is told:
/// 0 to 2 by name and 48 to 63 by number (60 read-only, 62 hidden and 63
/// no-automount among them); any other is refused, not dropped.
#[test]
fn gpt_attrs_keeps_every_bit_sfdisk_can_set() {
    for (bit, name) in [
        (0, "RequiredPartition"),
        (1, "NoBlockIOProtocol"),
        (2, "LegacyBIOSBootable"),
    ] {
        assert_eq!(gpt_attrs(1 << bit), Ok(name.to_string()), "bit {bit}");
    }
    for bit in 48..64 {
        assert_eq!(gpt_attrs(1 << bit), Ok(format!("GUID:{bit}")), "bit {bit}");
    }
    for bit in 3..48 {
        assert_eq!(gpt_attrs(1 << bit), Err(bit), "bit {bit}");
    }
}

/// A LUKS2 header's label and subsystem are the source's.
#[test]
fn luks2_keeps_the_headers_label_and_subsystem() {
    let plain = r#""uuid": "a3a3a3a3-0000-4000-8000-000000000003", "label": null, "version": "2""#;
    let named = r#""uuid": "a3a3a3a3-0000-4000-8000-000000000003", "label": "vault", "subsystem": "tagged", "version": "2""#;
    let j = sample::luks_keyfile();
    assert!(j.contains(plain));
    let a = text(built_from(&j.replace(plain, named), &[]).stage(Stage::Assemble));
    let format = a
        .lines()
        .find(|l| l.starts_with("cryptsetup luksFormat "))
        .unwrap();
    assert!(
        format.contains(" --subsystem=tagged ") && format.contains(" --label=vault "),
        "{format}"
    );
}

/// The mount that stands in for an fstab line the dump couldn't resolve is
/// the one seen at the mount point: the last of two stacked there, and no
/// bind or alias of another.
#[test]
fn unresolved_fstab_fallback_takes_the_mount_seen_there() {
    let unresolved = (
        r#""passno": 1,
        "resolves_to": "vda1""#,
        r#""passno": 1,
        "resolves_to": null"#,
    );
    let mount_of =
        |repl: &[(&str, &str)]| text(built_from(&debian13_4kn_with(repl), &[]).stage(Stage::Mount));
    let want = mount_of(&[]);
    assert!(
        want.contains(" /dev/vdb1 /mnt/bko-target/boot/efi\n"),
        "{want}"
    );
    let other = r#""target": "/boot/efi", "source": "/dev/sdz1", "fstype": "vfat", "devno": "8:1", "device": "sdz1", "root": "/""#;
    // Another file system mounted there first, hidden under the ESP.
    let under = format!(r#"{other}}}, {{"target": "/boot/efi","#);
    assert_eq!(
        mount_of(&[unresolved, (r#""target": "/boot/efi","#, &under)]),
        want
    );
    // An alias listed after the ESP's own mount.
    let alias = format!(r#""available_bytes": 526209024}}, {{{other}, "alias_of": "/srv/esp""#);
    assert_eq!(
        mount_of(&[unresolved, (r#""available_bytes": 526209024"#, &alias)]),
        want
    );
}

/// A pool renamed because the system load runs on has one of its name: the
/// boot stage's `zfs set keylocation` and `zpool set cachefile` name the
/// restored pool, never the running system's.
#[test]
fn boot_stage_zfs_sets_name_the_renamed_pool() {
    let l = Layout::from_json(crate::json::parse(&zfsmirror_json()).unwrap()).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdc".into()), ("vdb".into(), "vdd".into())],
        pool_names: vec![("rpool".into(), "rpool_bko".into())],
        ..Mapping::default()
    };
    let bt = text(build(&l, &o, &m).stage(Stage::Boot));
    assert!(
        bt.contains("zfs set keylocation=file:///run/keystore/rpool/system.key rpool_bko\n"),
        "{bt}"
    );
    assert!(
        bt.contains("zpool set cachefile=/mnt/bko-target/etc/zfs/zpool.cache rpool_bko\n"),
        "{bt}"
    );
    for l in bt.lines().filter(|l| l.starts_with("zfs set") || l.starts_with("zpool set")) {
        assert!(!l.ends_with(" rpool") && !l.contains(" rpool/"), "{l}");
    }
}

/// Two NVRAM entries of one loader (two kernel command lines): NVRAM's old
/// copies are deleted once, before the first is made, so that the second
/// entry's delete can't take the first one made with it.
#[test]
fn boot_stage_dedupes_a_loader_once_for_its_entries() {
    let mut v = corpus_dump("ubuntu24-uefi");
    let entry = |n: &str, desc: &str| {
        crate::json::parse(&format!(
            r#"{{"number": "{n}", "description": "{desc}", "active": true, "hidden": false, "category": "boot", "file": "\\EFI\\ubuntu\\twice.efi", "optional_data_bytes": 0, "partition": {{"number": 1, "table": "gpt", "device": "vda1"}}}}"#
        ))
        .unwrap()
    };
    let efi = v.at_mut(&["boot", "efi"]).unwrap();
    let entries = efi.get_mut("entries").and_then(Value::as_array_mut).unwrap();
    entries.push(entry("0007", "twice one"));
    entries.push(entry("0008", "twice two"));
    efi.put(
        "boot_order",
        crate::json::parse(r#"["0007", "0008"]"#).unwrap(),
    );
    let b = built_from(&v.compact(), &[]);
    let bt = text(b.stage(Stage::Boot));
    let dedupes: Vec<usize> = bt
        .match_indices(" efi-dedupe /dev/vdb 1 '\\EFI\\ubuntu\\twice.efi'\n")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(dedupes.len(), 1, "{bt}");
    let creates: Vec<usize> = bt
        .match_indices(" --loader '\\EFI\\ubuntu\\twice.efi'\n")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(creates.len(), 2, "{bt}");
    assert!(dedupes[0] < creates[0], "{bt}");
}

/// The generic UKIs' check fails for a UKI that is missing, short or long,
/// and passes when every one has the dump's size.
#[test]
fn uki_size_check_fails_on_a_wrong_size() {
    let t = crate::testutil::TempDir::new("uki-sizes");
    std::fs::write(t.path().join("a.efi"), [0u8; 10]).unwrap();
    std::fs::write(t.path().join("b.efi"), [0u8; 20]).unwrap();
    let (a, b) = (t.path().join("a.efi"), t.path().join("b.efi"));
    let gone = t.path().join("gone.efi");
    let run = |pairs: &[(&std::path::Path, &str)]| {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", crate::load::gentoo_bls::UKI_SIZES, "sh"]);
        for (p, n) in pairs {
            c.arg(p).arg(n);
        }
        c.output().unwrap().status.success()
    };
    assert!(run(&[(&a, "10"), (&b, "20")]));
    assert!(!run(&[(&a, "11"), (&b, "20")]), "a short UKI passed");
    assert!(!run(&[(&a, "9"), (&b, "20")]), "a long UKI passed");
    // Whichever pair it is: a later good one doesn't hide an earlier bad one.
    assert!(!run(&[(&gone, "10"), (&b, "20")]), "a missing UKI passed");
}

/// A BIOS boot partition whose GRUB core the dump couldn't read
/// (`grub_core_present` null): no BIOS boot code is written over it, and the
/// plan says so.
#[test]
fn boot_stage_writes_no_bios_grub_over_an_unread_core() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/anduinos2/src.json"
    ))
    .unwrap();
    let unread = swapped(
        &j,
        r#""grub_core_present": true"#,
        r#""grub_core_present": null"#,
    );
    let b = built_from(&unread, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(!bt.contains("grub-install"), "{bt}");
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "vda has a BIOS boot partition, but the dump records no GRUB core in it"
        )),
        "{:?}",
        b.notes
    );
}

/// A LUKS2 header the dump kept is written back with the source's keyslots,
/// its key file's among them: the boot stage adds none.
#[test]
fn boot_stage_adds_no_keyslot_to_a_kept_header() {
    let j = data_luks("", Some("/etc/keys/data.key"), &["luks"]);
    let b = built_from(&j, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(bt.contains("luksAddKey"), "the sample changed: {bt}");

    let mut v = crate::json::parse(&j).unwrap();
    v.at_mut(&["storage"]).unwrap().put(
        "luks_headers",
        crate::json::parse(&format!(
            r#"[{{"device": "vda2", "uuid": "{DATA_UUID}", "file": "luks2-header-{DATA_UUID}.img", "bytes": 16777216, "sha256": "{}"}}]"#,
            "0".repeat(64)
        ))
        .unwrap(),
    );
    let b = built_from(&v.compact(), &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(!bt.contains("luksAddKey"), "{bt}");
    assert!(!bt.contains("luksRemoveKey"), "{bt}");
}

/// What `data_luks` takes for a LUKS2 header whose JSON area the dump
/// couldn't read: the binary header's fields and why (probe/luks.rs).
const LUKS2_UNREAD: &str = r#", "header_size": 16384, "sequence_id": 7, "subsystem": "tagged", "checksum_algorithm": "sha256", "json_error": "unexpected character at 0", "secondary_header": true"#;

/// B's problems and notes of the codes `luks_unread` and `luks_defaults`.
fn luks_unread_of(b: &Built) -> (Vec<Problem>, Vec<Note>) {
    (
        b.coded_problems()
            .0
            .into_iter()
            .filter(|p| p.code == ProblemCode::LuksUnread)
            .collect(),
        b.coded_notes()
            .iter()
            .filter(|n| n.code == NoteCode::LuksDefaults)
            .cloned()
            .collect(),
    )
}

/// The user's decision, 2026-12-22: a LUKS2 container load would make anew
/// whose header metadata the dump couldn't read is refused, naming it, why,
/// what would be lost and the flag; --accept-luks-defaults with its name
/// makes it with cryptsetup's defaults, and says what isn't kept.
#[test]
fn luks2_with_unread_metadata_is_refused_unless_the_defaults_are_accepted() {
    let j = data_luks(LUKS2_UNREAD, None, &["luks"]);
    let b = built_from(&j, &[]);
    let (p, n) = luks_unread_of(&b);
    assert_eq!((p.len(), n.len(), b.problems.len()), (1, 0, 1), "{:?}", b.problems);
    assert_eq!(
        p[0].text,
        "vda2: the dump couldn't read its LUKS2 header's metadata (unexpected character at 0), so what it was made with isn't known: its cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards); load would make it anew on /dev/vdb2 with cryptsetup's defaults instead (its UUID, label and subsystem are known, and kept; its data offset and sector size are worked out from the opened container's); check that header on the source (cryptsetup luksDump), then dump (with --keep-luks-header vda2 its own header is written back) and back up again, or give --accept-luks-defaults vda2 to restore with cryptsetup's defaults"
    );
    let field = |k: &str| {
        p[0].fields
            .iter()
            .find(|(n, _)| n == k)
            .and_then(|(_, v)| v.as_str())
    };
    assert_eq!(field("dev"), Some("vda2"));
    assert_eq!(field("json_error"), Some("unexpected character at 0"));

    // Accepted: the same commands, no problem, one coded note.
    let a = built_from(&j, &["--accept-luks-defaults", "vda2"]);
    let (p, n) = luks_unread_of(&a);
    assert!(p.is_empty() && a.problems.is_empty(), "{:?}", a.problems);
    assert_eq!(n.len(), 1, "{:?}", a.notes);
    assert_eq!(
        n[0].text,
        "--accept-luks-defaults: vda2 (/dev/vdb2): the dump couldn't read its LUKS2 header's metadata (unexpected character at 0), so it is made with cryptsetup's defaults: the source's cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards) aren't kept; its data offset (16777216 bytes) and sector size (512) are worked out from the opened container's; it has a new volume key and opens only with the keys this restore gives it: its old passphrases and recovery key don't open it, and a TPM2, FIDO2, PKCS#11 or clevis enrolment it had is gone (enrol it again on the restored system, with systemd-cryptenroll or clevis)"
    );
    // crypttab asks for the token: said too.
    let tpm = data_luks(LUKS2_UNREAD, None, &["luks", "tpm2-device=auto"]);
    let (_, n) = luks_unread_of(&built_from(&tpm, &["--accept-luks-defaults", "vda2"]));
    assert!(n[0].text.ends_with("; crypttab's tpm2-device=auto finds no token on it until then"), "{}", n[0].text);
    assert_eq!(every_step(&a), every_step(&b));
    assert_eq!(a.notes.len(), b.notes.len() + 1);
    assert_eq!(
        luks_format_of(&a),
        [
            "cryptsetup",
            "luksFormat",
            "--batch-mode",
            "--type=luks2",
            "--sector-size=512",
            "--offset=32768",
            "--luks2-metadata-size=16384",
            "--subsystem=tagged",
            &format!("--uuid={DATA_UUID}"),
            "/dev/vdb2",
        ]
    );
    // The filesystem inside made as another type: refused all the same.
    let r = built_from(&j, &["--reformat", "/srv=xfs"]);
    assert_eq!(luks_unread_of(&r).0.len(), 1, "{:?}", r.problems);
}

/// A header size cryptsetup makes no header of ("implausible header size"):
/// left out of luksFormat, which would refuse it after the wipe.
#[test]
fn luks2_unread_for_its_header_size_is_made_with_the_default_one() {
    let j = data_luks(
        r#", "header_size": 999, "json_error": "implausible header size 999""#,
        None,
        &["luks"],
    );
    let b = built_from(&j, &["--accept-luks-defaults", "vda2"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = luks_format_of(&b);
    assert!(!f.iter().any(|x| x.starts_with("--luks2-metadata-size")), "{f:?}");
    let n = luks_unread_of(&b).1;
    assert!(n[0].text.contains(" aren't kept, nor its header's size (recorded as 999, which cryptsetup makes none of); its data offset (16777216 bytes)"), "{}", n[0].text);
    for (h, ok) in [(0, false), (8192, false), (16384, true), (24576, false), (4 << 20, true), (8 << 20, false)] {
        assert_eq!(crate::load::luksunread::header_size_ok(h), ok, "{h}");
    }
}

/// An LV is named VG/LV, and taken by either name.
#[test]
fn luks2_with_unread_metadata_on_an_lv_is_named_as_the_lv() {
    let j = data_luks(LUKS2_UNREAD, None, &["luks"]).replacen(
        r#""slaves": ["vda2"]"#,
        r#""slaves": ["dm-5"]"#,
        1,
    );
    let c = data_content(LUKS2_UNREAD);
    let j = j.replacen(
        r#""dm_devices": ["#,
        &format!(r#""dm_devices": [{{"name": "dm-5", "kind": "dm", "size_bytes": 1999634432, "slaves": [], "holders": ["dm-0"], {c}, "dm": {{"dm_name": "vg0-data", "vg": "vg0", "lv": "data", "target": "linear"}}}}, "#),
        1,
    );
    let j = swapped(
        &j,
        r#""volume_groups": []"#,
        r#""volume_groups": [{"name": "vg0", "uuid": "x", "physical_volumes": [{"device": "vda3"}], "logical_volumes": [{"name": "data"}]}]"#,
    );
    let (p, _) = luks_unread_of(&built_from(&j, &[]));
    assert_eq!(p.len(), 1, "{p:?}");
    assert!(
        p[0].text.starts_with("vg0/data: ") && p[0].text.contains(" --accept-luks-defaults vg0/data "),
        "{}",
        p[0].text
    );
    for name in ["vg0/data", "dm-5"] {
        let b = built_from(&j, &["--accept-luks-defaults", name]);
        let (p, n) = luks_unread_of(&b);
        assert!(p.is_empty() && n.len() == 1, "{name}: {:?}", b.problems);
        assert!(!b.problems.iter().any(|x| x.starts_with("--accept-luks-defaults")), "{:?}", b.problems);
    }
}

/// What the refusal leaves alone: metadata that was read, and LUKS1.  There
/// the flag names nothing, and says so.
#[test]
fn luks_with_read_metadata_or_luks1_is_not_refused() {
    let read = format!(
        r#", "header_size": 16384, "keyslots_size": 16744448, "segments": [{{"id": "0", "type": "crypt", "offset": "16777216", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 4096}}], "keyslots": [{ARGON2_SLOT0}], "config_flags": ["allow-discards"]"#
    );
    let read = data_luks(&read, None, &["luks"]);
    let null = data_luks(r#", "json_error": null"#, None, &["luks"]);
    let luks1 = data_luks(LUKS2_UNREAD, None, &["luks"]).replacen(r#""version": "2""#, r#""version": "1""#, 1);
    for (what, j) in [("read", &read), ("null", &null), ("luks1", &luks1)] {
        assert!(what != "luks1" || j.contains(r#""version": "1""#));
        let v = crate::json::parse(j).unwrap();
        assert!(crate::load::luksunread::completed(&v, &unread_opts(&[])).is_none(), "{what}");
        let b = built_from(j, &[]);
        let (p, n) = luks_unread_of(&b);
        assert!(p.is_empty() && n.is_empty() && b.problems.is_empty(), "{what}: {:?} {:?}", b.problems, b.notes);
        let g = built_from(j, &["--accept-luks-defaults", "vda2"]);
        assert_eq!(every_step(&g), every_step(&b), "{what}");
        assert_eq!(
            g.problems,
            ["--accept-luks-defaults vda2: not a LUKS2 container load makes anew whose header metadata the dump couldn't read; this layout has none"],
            "{what}"
        );
    }
    // Another name beside one that is: those it can be.
    let b = built_from(&data_luks(LUKS2_UNREAD, None, &["luks"]), &["--accept-luks-defaults", "vda1"]);
    assert!(b.problems.iter().any(|x| x.starts_with("--accept-luks-defaults vda1: ") && x.ends_with("; those are vda2")), "{:?}", b.problems);
}

fn unread_opts(extra: &[&str]) -> Options {
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    match crate::load::parse_args(&a).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    }
}

/// `built_from`, of the layout as `load::run` completes it.
fn built_completed(json: &str, extra: &[&str]) -> Built {
    let v = crate::json::parse(json).unwrap();
    match crate::load::luksunread::completed(&v, &unread_opts(extra)) {
        Some(c) => built_from(&c.compact(), extra),
        None => built_from(json, extra),
    }
}

/// `data_luks` with HEADER, whose LUKS2 header the dump kept: its file, of
/// BYTES, in DIR (none written: MISSING).
fn data_luks_kept(header: &str, dir: &std::path::Path, bytes: &[u8], missing: bool) -> String {
    let file = format!("luks2-header-{DATA_UUID}.img");
    if !missing {
        std::fs::write(dir.join(&file), bytes).unwrap();
    }
    let mut v = crate::json::parse(&data_luks(header, None, &["luks"])).unwrap();
    v.at_mut(&["storage"]).unwrap().put(
        "luks_headers",
        crate::json::parse(&format!(
            r#"[{{"device": "vda2", "luks_uuid": "{DATA_UUID}", "file": "{file}", "bytes": {}, "sha256": "{}"}}]"#,
            bytes.len(),
            crate::bytes::sha256_hex(bytes)
        ))
        .unwrap(),
    );
    v.compact()
}

fn kept_json() -> String {
    crate::luksheader::sample::json(8 << 20, 8355840)
}

/// The adversarial review's S2-1: a kept header whose metadata the dump
/// couldn't read is written back as any other, what its volume key would
/// bring back cleared from where the header's own file says the data
/// starts: the plan is the same as with the metadata read.  The opened
/// container's size isn't asked (here it says 16 MiB, the header 8).
#[test]
fn a_kept_header_of_unread_metadata_is_read_from_its_file() {
    let t = crate::testutil::TempDir::new("kept-unread");
    let dir = t.path().to_str().unwrap().to_string();
    let extra = ["--luks-header-dir", &dir, "--key-file", "data=/k/pw"];
    let read = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": null}], "keyslots": [], "tokens": [], "config_flags": []"#;
    for first_whole in [true, false] {
        let file = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), first_whole);
        let want = built_completed(&data_luks_kept(read, t.path(), &file, false), &extra);
        assert!(want.problems.is_empty(), "{:?}", want.problems);
        let j = data_luks_kept(LUKS2_UNREAD, t.path(), &file, false);
        let got = built_completed(&j, &extra);
        assert!(got.problems.is_empty(), "{:?}", got.problems);
        assert_eq!(every_step(&got), every_step(&want));
        let c = every_command(&got);
        assert!(c.contains("luksHeaderRestore") && !c.contains("luksFormat"), "{c}");
        assert!(luks_unread_of(&got).1.is_empty());
        // Nothing to accept.
        let mut flag = extra.to_vec();
        flag.extend(["--accept-luks-defaults", "vda2"]);
        let f = built_completed(&j, &flag);
        assert_eq!(every_step(&f), every_step(&want));
        assert!(f.problems.len() == 1 && f.problems[0].ends_with("this layout has none"), "{:?}", f.problems);
    }
}

/// The kept file not there, or not the one the dump kept: that alone is
/// said, with the flag too, which is no answer to it.
#[test]
fn a_kept_header_of_unread_metadata_needs_its_file() {
    let t = crate::testutil::TempDir::new("kept-unread-gone");
    let dir = t.path().to_str().unwrap().to_string();
    let file = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), true);
    let j = data_luks_kept(LUKS2_UNREAD, t.path(), &file, true);
    for flag in [&[][..], &["--accept-luks-defaults", "vda2"]] {
        let mut extra = vec!["--luks-header-dir", &dir, "--key-file", "data=/k/pw"];
        extra.extend(flag);
        let b = built_completed(&j, &extra);
        assert!(b.problems.len() == 1 && b.problems[0].starts_with("vda2: the LUKS2 header the dump kept: "), "{:?}", b.problems);
        assert!(!every_command(&b).contains("luksFormat"));
    }
}

/// J20: a kept header is hashed by the SHA-256 the dump kept, which its
/// file is checked against, not by where the file is.  Planned from two
/// directories (two temp trees, two bko-rescue sessions), the step that
/// runs names the file in each, and `plan_sha256` is the same; another
/// header, another hash.
#[test]
fn a_kept_header_is_hashed_by_its_sha256_not_its_path() {
    let read = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": null}], "keyslots": [], "tokens": [], "config_flags": []"#;
    let (one, two) = (crate::testutil::TempDir::new("kept-hash-1"), crate::testutil::TempDir::new("kept-hash-2"));
    let system = crate::load::target::System { disks: Vec::new(), mounts: Vec::new(), pools: Vec::new(), pvs: Vec::new(), devs: Vec::new(), swaps: Vec::new() };
    let sys = crate::sys::Sys::new(one.path(), Box::new(crate::sys::FakeRunner::default()), true);
    // The plan of the header BYTES kept in DIR: its hash, and its
    // luksHeaderRestore.
    let plan = |dir: &std::path::Path, bytes: &[u8]| {
        let d = dir.to_str().unwrap();
        let b = built_completed(&data_luks_kept(read, dir, bytes, false), &["--luks-header-dir", d, "--key-file", "data=/k/pw"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let restore = b
            .stages
            .iter()
            .flat_map(|(_, c)| c)
            .find(|c| c.argv.get(1).is_some_and(|a| a == "luksHeaderRestore"))
            .cloned()
            .unwrap_or_else(|| panic!("no luksHeaderRestore: {}", every_command(&b)));
        (crate::load::jsonout::plan_sha256(&b, &Mapping::default(), &system, &sys), restore)
    };
    let file = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), true);
    let (h1, r1) = plan(one.path(), &file);
    let (h2, r2) = plan(two.path(), &file);
    // What runs reads the file where it is.
    for (r, dir) in [(&r1, &one), (&r2, &two)] {
        let at = format!("{}/luks2-header-{DATA_UUID}.img", dir.path().display());
        assert_eq!(r.argv, ["cryptsetup", "luksHeaderRestore", "--batch-mode", "/dev/vdb2", "--header-backup-file", at.as_str()]);
    }
    // The hash takes the header the dump kept.
    let sha = format!("sha256:{}", crate::bytes::sha256_hex(&file));
    assert_eq!(r1.planned_argv.as_ref().and_then(|a| a.last()), Some(&sha));
    assert_eq!(r1.planned_argv, r2.planned_argv);
    assert_eq!(h1, h2);
    // Another header (its first copy's metadata damaged): another hash.
    let other = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), false);
    assert_ne!(plan(two.path(), &other).0, h1);
}

/// The kept file's own metadata can't be read either: the coded refusal,
/// which the flag turns into a container made anew, the header not written
/// back.
#[test]
fn a_kept_header_nothing_can_read_is_made_anew_only_on_the_flag() {
    let t = crate::testutil::TempDir::new("kept-unread-both");
    let dir = t.path().to_str().unwrap().to_string();
    let mut whole = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), false);
    whole[16384 + 4096] ^= 1;
    let odd = crate::luksheader::sample::backup(DATA_UUID, &crate::luksheader::sample::json(8 << 20 | 1, 1), true);
    let other = crate::luksheader::sample::backup("0b0b0b0b-0000-4000-8000-000000000009", &kept_json(), true);
    for (file, why) in [
        (&whole, "neither copy of the header in its file can be read"),
        (&odd, "doesn't say where its data starts"),
        (&other, "has another UUID"),
    ] {
        let j = data_luks_kept(LUKS2_UNREAD, t.path(), file, false);
        let dir = ["--luks-header-dir", &dir];
        let b = built_completed(&j, &dir);
        let (p, _) = luks_unread_of(&b);
        assert!(p.len() == 1 && b.problems.len() == 1, "{:?}", b.problems);
        assert!(p[0].text.contains(why) && p[0].text.contains("isn't written back"), "{}", p[0].text);
        // It was kept: keeping it is no advice.
        assert!(p[0].text.contains("put a good backup of that header back on the source") && !p[0].text.contains("--keep-luks-header"), "{}", p[0].text);
        let c = every_command(&b);
        assert!(!c.contains("luksHeaderRestore") && !c.contains("luksFormat"), "{c}");
        let a = built_completed(&j, &[dir[0], dir[1], "--accept-luks-defaults", "vda2"]);
        assert!(a.problems.is_empty(), "{:?}", a.problems);
        assert!(luks_unread_of(&a).1[0].text.contains("isn't written back"));
        let f = luks_format_of(&a);
        assert!(f.contains(&"--offset=32768".to_string()) && f.contains(&"--sector-size=512".to_string()), "{f:?}");
        assert!(!every_command(&a).contains("luksHeaderRestore"));
    }
}

/// The adversarial review's S2-2: made anew, the container gets the data
/// offset and sector size of the one that was opened, so what was in it
/// fits; and where the dump can't show them, the flag is refused, before
/// anything is wiped.
#[test]
fn luks2_unread_keeps_its_offset_and_sector_size_or_is_refused() {
    let base = data_luks(LUKS2_UNREAD, None, &["luks"]);
    let flag = ["--accept-luks-defaults", "vda2"];
    // A 4 MiB offset, 4096-byte sectors.
    let j = swapped(&base, r#""size_bytes": 1982857216, "logical_sector_size": 512"#, r#""size_bytes": 1995440128, "logical_sector_size": 4096"#);
    for b in [built_from(&j, &flag), built_completed(&j, &flag)] {
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let f = luks_format_of(&b);
        assert!(f.contains(&"--offset=8192".to_string()) && f.contains(&"--sector-size=4096".to_string()), "{f:?}");
    }
    let dm = r#""size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"]"#;
    for (what, to) in [
        ("no sector size", r#""size_bytes": 1982857216, "slaves": ["vda2"]"#),
        ("no size", r#""logical_sector_size": 512, "slaves": ["vda2"]"#),
        ("no header room", r#""size_bytes": 1999110144, "logical_sector_size": 512, "slaves": ["vda2"]"#),
        ("as big as the device", r#""size_bytes": 1999634432, "logical_sector_size": 512, "slaves": ["vda2"]"#),
        ("bigger than it", r#""size_bytes": 2999634432, "logical_sector_size": 512, "slaves": ["vda2"]"#),
        ("not whole 4 KiB", r#""size_bytes": 1982856704, "logical_sector_size": 512, "slaves": ["vda2"]"#),
        ("another container", r#""size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"], "dm": {"dm_name": "data", "mapper_path": "/dev/mapper/data", "target": "crypt", "crypt_type": "LUKS2", "luks_uuid": "0b0b0b0b-0000-4000-8000-000000000009"}"#),
    ] {
        let j = swapped(&base, dm, to);
        for extra in [&[][..], &flag] {
            let b = built_completed(&j, extra);
            let (p, n) = luks_unread_of(&b);
            assert!(p.len() == 1 && n.is_empty(), "{what}: {:?}", b.problems);
            assert!(p[0].text.contains("--accept-luks-defaults can't make it"), "{what}: {}", p[0].text);
            assert!(p[0].fields.iter().any(|(k, v)| k == "accept" && v.as_bool() == Some(false)), "{what}");
        }
    }
}

/// The corpus's dumps with a LUKS2 container, by guest.
fn luks2_dumps() -> Vec<(String, crate::json::Value)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut out = Vec::new();
    for e in std::fs::read_dir(&dir).unwrap() {
        let e = e.unwrap();
        let Ok(t) = std::fs::read_to_string(e.path().join("src.json")) else { continue };
        if !t.contains("crypto_LUKS") {
            continue;
        }
        out.push((e.file_name().to_string_lossy().into_owned(), crate::json::parse(&t).unwrap()));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(out.len() >= 15, "{}", out.len());
    out
}

/// V with the metadata of its LUKS2 containers unread, as probe/luks.rs
/// leaves a JSON area it can't parse; their names and contents before.
fn unread_metadata(v: &crate::json::Value) -> (crate::json::Value, Vec<(String, crate::json::Value)>) {
    fn go(v: &mut crate::json::Value, was: &mut Vec<(String, crate::json::Value)>) {
        let name = v.get_str("name").unwrap_or_default().to_string();
        if let Some(c) = v.get_mut("content") {
            if c.get_str("type") == Some("crypto_LUKS") && c.get_str("version") == Some("2") && c.at(&["segments", "0"]).is_some() {
                was.push((name, c.clone()));
                if let crate::json::Value::Obj(kv) = c {
                    kv.retain(|(k, _)| {
                        !["segments", "keyslots", "tokens", "digest_hashes", "json_size", "keyslots_size", "config_flags", "config_requirements"].contains(&k.as_str())
                    });
                }
                c.put("json_error", "unexpected character at 0");
            }
        }
        if let crate::json::Value::Obj(kv) = v {
            for (k, x) in kv {
                if k != "content" {
                    go(x, was);
                }
            }
        } else if let crate::json::Value::Arr(a) = v {
            for x in a {
                go(x, was);
            }
        }
    }
    let mut out = v.clone();
    let mut was = Vec::new();
    go(out.at_mut(&["storage"]).unwrap(), &mut was);
    (out, was)
}

/// Every LUKS2 container of the corpus has the data offset and sector size
/// its opened device tells (`luksunread::geometry`).
#[test]
fn the_corpus_containers_geometry_is_what_their_headers_say() {
    let mut n = 0;
    for (guest, v) in luks2_dumps() {
        let (bad, was) = unread_metadata(&v);
        for (dev, c) in was {
            let seg = c.at(&["segments", "0"]).unwrap();
            let want = (num(seg, "offset").unwrap(), num(seg, "sector_size").unwrap());
            assert_eq!(crate::load::luksunread::geometry(&bad, &dev), Ok(want), "{guest} {dev}");
            n += 1;
        }
    }
    assert!(n >= 13, "{n}");
}

/// S2-1 on the corpus: with their kept headers' metadata unread by the
/// dump, Ubuntu Core, deepin and GNOME OS plan the same commands as with it.
/// The others' containers, made anew on the flag, keep offset and sector
/// size, and lose only what the note names.
#[test]
fn corpus_containers_of_unread_metadata_plan_as_they_were() {
    let t = crate::testutil::TempDir::new("corpus-unread");
    let dir = t.path().to_str().unwrap();
    let (mut kept, mut made) = (vec![], vec![]);
    for (guest, mut v) in luks2_dumps() {
        let headers = v.at(&["storage", "luks_headers"]).and_then(crate::json::Value::as_array).map_or(0, |a| a.len());
        let (_, was) = unread_metadata(&v);
        for i in 0..headers {
            let at = i.to_string();
            let h = v.at_mut(&["storage", "luks_headers", &at]).unwrap();
            let (_, c) = was.iter().find(|(d, _)| h.get_str("device") == Some(d)).unwrap();
            let seg = c.at(&["segments", "0"]).unwrap();
            let json = crate::luksheader::sample::json(num(seg, "offset").unwrap(), num(c, "keyslots_size").unwrap());
            let b = crate::luksheader::sample::backup(c.get_str("uuid").unwrap(), &json, false);
            std::fs::write(t.path().join(h.get_str("file").unwrap()), &b).unwrap();
            h.put("sha256", crate::bytes::sha256_hex(&b));
        }
        let (bad, _) = unread_metadata(&v);
        if was.is_empty() {
            continue;
        }
        let mut extra = vec!["--luks-header-dir".to_string(), dir.to_string()];
        for d in Layout::from_json(v.clone()).unwrap().arr(&["storage", "dm_devices"]) {
            if d.at(&["dm", "target"]).and_then(crate::json::Value::as_str) == Some("crypt") {
                extra.extend(["--key-file".into(), format!("{}=/k/pw", d.str_at(&["dm", "dm_name"]).unwrap())]);
            }
        }
        let mut accept = extra.clone();
        if headers == 0 {
            for (d, _) in &was {
                accept.extend(["--accept-luks-defaults".into(), d.clone()]);
            }
        }
        // Every disk onto one of another name.
        let plan = |v: &crate::json::Value, a: &[String]| {
            let o = unread_opts(&a.iter().map(String::as_str).collect::<Vec<_>>());
            let l = Layout::from_json(crate::load::luksunread::completed(v, &o).unwrap_or_else(|| v.clone())).unwrap();
            let pairs = l.disks.iter().enumerate().map(|(i, d)| (d.name.clone(), format!("sd{}", char::from(b'k' + u8::try_from(i).unwrap())))).collect();
            build(&l, &o, &Mapping { pairs, ..Mapping::default() })
        };
        let (want, got) = (plan(&v, &extra), plan(&bad, &accept));
        if headers > 0 {
            assert_eq!(got.problems, want.problems, "{guest}");
            assert_eq!(every_command(&got), every_command(&want), "{guest}");
            assert!(every_command(&got).contains("luksHeaderRestore"), "{guest}");
            kept.push(guest);
            continue;
        }
        assert_eq!(got.problems, want.problems, "{guest}");
        let formats = |b: &Built| {
            every_command(b)
                .lines()
                .filter(|l| l.contains(" luksFormat ") && l.contains("--type=luks2"))
                .map(|l| l.split(' ').filter(|w| ["--offset=", "--sector-size=", "--uuid=", "--luks2-metadata-size="].iter().any(|p| w.starts_with(p))).map(str::to_string).collect::<Vec<_>>())
                .collect::<Vec<_>>()
        };
        assert_eq!(formats(&got), formats(&want), "{guest}");
        assert!(formats(&got).iter().all(|f| f.len() == 4), "{guest}: {:?}", formats(&got));
        made.push(guest);
    }
    for g in ["deepin25", "gnomeos51-tpm", "uc24-fde"] {
        assert!(kept.iter().any(|k| k == g), "{kept:?}");
    }
    assert!(made.len() >= 8, "{made:?}");
}

/// --fit-largest resizes an unread container as it does one that was read:
/// from the same data offset.
#[test]
fn an_unread_container_is_fitted_as_a_read_one() {
    use crate::load::fit::{By, Target, fit_each};
    let mut n = 0;
    for (guest, v) in luks2_dumps() {
        let (bad, was) = unread_metadata(&v);
        if was.is_empty() || v.at(&["storage", "luks_headers"]).is_some() {
            continue;
        }
        let bad = crate::load::luksunread::completed(&bad, &unread_opts(&[])).unwrap();
        let to: Vec<(Target, By)> = Layout::from_json(v.clone())
            .unwrap()
            .disks
            .iter()
            .map(|d| (Target { disk: d.name.clone(), path: format!("/dev/{}", d.name), size_bytes: d.size_bytes + (8 << 30) }, By::Fill))
            .collect();
        let (a, b) = (fit_each(&v, &to), fit_each(&bad, &to));
        let texts = |f: &crate::load::fit::Fit| (f.problems.iter().map(|p| p.text.clone()).collect::<Vec<_>>(), f.notes.iter().map(|p| p.text.clone()).collect::<Vec<_>>());
        assert_eq!(texts(&a), texts(&b), "{guest}");
        n += usize::from(b.v.is_some());
    }
    assert!(n >= 5, "{n}");
}

/// GRUB reads /boot through an unread container made anew: its passphrase's
/// keyslot is PBKDF2, the only kind GRUB before 2.14 opens, typed, given or
/// beside a key file's; without that, cryptsetup's default.
#[test]
fn an_unread_container_grub_opens_gets_pbkdf2() {
    let v = luks2_dumps().into_iter().find(|(g, _)| g == "elementary8-luks").unwrap().1;
    let (bad, was) = unread_metadata(&v);
    let mut inside = bad.clone();
    inside.at_mut(&["storage", "mounts"]).unwrap().as_array_mut().unwrap().retain(|m| m.get_str("target") != Some("/boot"));
    let mut keyed = inside.clone();
    keyed.at_mut(&["storage", "crypttab", "0"]).unwrap().put("key_file", "/etc/keys/root.key");
    let flag = ["--accept-luks-defaults", was[0].0.as_str()];
    let given = [flag[0], flag[1], "--key-file", "cryptdata=/k/pw"];
    for (what, v, args, pbkdf2) in [
        ("/boot outside", &bad, &flag[..], 0),
        ("typed", &inside, &flag[..], 1),
        ("given", &inside, &given[..], 1),
        ("a key file", &keyed, &flag[..], 2),
    ] {
        let b = built_completed(&v.compact(), args);
        let slots: Vec<String> = every_command(&b)
            .lines()
            .filter(|l| l.contains("--pbkdf=pbkdf2") && (l.contains("luksFormat") || l.contains("luksAddKey")))
            .map(str::to_string)
            .collect();
        assert_eq!(slots.len(), pbkdf2, "{what}: {}", every_command(&b));
        // The unread branch alone adds it: once a line, and with no
        // crypto-3 note (that one says no PBKDF2 keyslot was found, and
        // none was read).
        for l in &slots {
            assert_eq!(l.matches("--pbkdf=pbkdf2").count(), 1, "{what}: {l}");
        }
        let pbkdf_notes: Vec<String> =
            b.coded_notes().iter().filter(|n| n.code == NoteCode::LuksPbkdf).map(|n| n.text.clone()).collect();
        assert_eq!(pbkdf_notes.len(), 0, "{what}: {pbkdf_notes:?}");
        let (p, n) = luks_unread_of(&b);
        assert!(p.is_empty(), "{what}: {p:?}");
        assert_eq!(n[0].text.contains("GRUB before 2.14 opens no other"), pbkdf2 > 0, "{what}: {}", n[0].text);
    }
    // Its metadata read, GRUB reading /boot through it: PBKDF2 (crypto-3),
    // this source having no PBKDF2 keyslot to take the cost of, so
    // benchmarked here, with the one crypto-3 note; the rest as the
    // source's own.  /boot outside it: the source's own PBKDF, as ever.
    let mut read = v.clone();
    read.at_mut(&["storage", "mounts"]).unwrap().as_array_mut().unwrap().retain(|m| m.get_str("target") != Some("/boot"));
    let (grub, outside) = (built_from(&read.compact(), &[]), built_from(&v.compact(), &[]));
    let split = |b: &Built| -> (Vec<String>, Vec<String>) { luks_format_of(b).into_iter().partition(|a| a.starts_with("--pbkdf")) };
    let ((gp, grest), (op, orest)) = (split(&grub), split(&outside));
    assert_eq!(gp, ["--pbkdf=pbkdf2"], "{:?}", luks_format_of(&grub));
    assert_eq!(grest, orest);
    assert!(op.contains(&"--pbkdf=argon2id".to_string()), "{op:?}");
    let pbkdf_notes = |b: &Built| b.coded_notes().iter().filter(|n| n.code == NoteCode::LuksPbkdf).count();
    assert_eq!((pbkdf_notes(&grub), pbkdf_notes(&outside)), (1, 0));
}

/// Ubuntu Core and GNOME OS, their kept headers' both copies unreadable: the
/// flag can't help (`accept` false: a new volume key would leave the TPM's
/// and the recovery key useless), nothing says no header was kept, or that
/// it comes back.
#[test]
fn a_sealed_systems_unreadable_kept_header_is_refused_with_the_flag_too() {
    let t = crate::testutil::TempDir::new("sealed-unread");
    let dir = t.path().to_str().unwrap();
    for (guest, os) in [("uc24-fde", "Ubuntu Core"), ("gnomeos51-tpm", "GNOME OS")] {
        let mut v = luks2_dumps().into_iter().find(|(g, _)| g == guest).unwrap().1;
        let (_, was) = unread_metadata(&v);
        for h in v.at_mut(&["storage", "luks_headers"]).unwrap().as_array_mut().unwrap() {
            let (_, c) = was.iter().find(|(d, _)| h.get_str("device") == Some(d)).unwrap();
            let mut b = crate::luksheader::sample::backup(c.get_str("uuid").unwrap(), &kept_json(), false);
            b[16384 + 4096] ^= 1;
            std::fs::write(t.path().join(h.get_str("file").unwrap()), &b).unwrap();
            h.put("sha256", crate::bytes::sha256_hex(&b));
        }
        let (bad, _) = unread_metadata(&v);
        for flag in [false, true] {
            let mut args = vec!["--luks-header-dir", dir];
            if flag {
                for (d, _) in &was {
                    args.extend(["--accept-luks-defaults", d.as_str()]);
                }
            }
            let b = built_completed(&bad.compact(), &args);
            let (p, n) = luks_unread_of(&b);
            assert!(p.len() == was.len() && n.is_empty(), "{guest}: {:?}", b.problems);
            for p in &p {
                assert!(p.fields.iter().any(|(k, v)| k == "accept" && v.as_bool() == Some(false)), "{guest}");
                assert!(p.text.contains(&format!("nor the recovery key of {os} open")), "{guest}: {}", p.text);
            }
            assert!(!b.problems.iter().any(|x| x.contains("kept no LUKS2 header")), "{guest}: {:?}", b.problems);
            assert!(!b.notes.iter().any(|x| x.contains("byte for byte") && x.contains("LUKS2 header")), "{guest}: {:?}", b.notes);
            let c = every_command(&b);
            assert!(!c.contains("luksFormat") && !c.contains("luksHeaderRestore"), "{guest}: {c}");
        }
    }
}

/// Another container on such a system, no part of what it seals (a data
/// disk on GNOME OS, its root encrypted or not, and on Ubuntu Core): the
/// flag is offered and makes it, its header kept or not, nothing says a TPM
/// or recovery key opens it, and the system's own notes stay.
#[test]
fn an_unread_data_container_on_a_sealed_system_takes_the_flag() {
    let t = crate::testutil::TempDir::new("sealed-data-unread");
    let dir = t.path().to_str().unwrap();
    let mut whole = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), false);
    whole[16384 + 4096] ^= 1;
    for (guest, own_note) in [
        ("gnomeos51", "GNOME OS (unencrypted)"),
        ("gnomeos51-tpm", "the root's LUKS2 header comes back byte for byte"),
        ("uc24-fde", "both LUKS2 headers come back byte for byte"),
    ] {
        let text = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus").join(guest).join("src.json")).unwrap();
        for kept in [false, true] {
            // `data_luks`'s container, on a disk of its own.
            let data = crate::json::parse(&data_luks_kept(LUKS2_UNREAD, t.path(), &whole, false)).unwrap();
            let mut disk = data.at(&["storage", "disks", "0"]).unwrap().clone();
            let part = disk
                .get("partitions")
                .and_then(crate::json::Value::as_array)
                .unwrap()
                .iter()
                .find(|p| p.get_str("name") == Some("vda2"))
                .unwrap()
                .clone();
            let mut part = crate::json::parse(&part.compact().replace("vda2", "vdz2")).unwrap();
            part.put("number", 2u64);
            disk = crate::json::parse(&disk.compact().replace("vda", "vdz")).unwrap();
            disk.put("partitions", crate::json::Value::Arr(vec![part]));
            let dm = data.at(&["storage", "dm_devices", "0"]).unwrap().compact();
            let dm = crate::json::parse(&dm.replace("dm-0", "dm-99").replace("vda2", "vdz2")).unwrap();
            let mut v = crate::json::parse(&text).unwrap();
            let storage = v.at_mut(&["storage"]).unwrap();
            storage.at_mut(&["disks"]).unwrap().as_array_mut().unwrap().push(disk);
            storage.at_mut(&["dm_devices"]).unwrap().as_array_mut().unwrap().push(dm);
            if kept {
                let h = data.at(&["storage", "luks_headers", "0"]).unwrap().compact().replace("vda2", "vdz2");
                let h = crate::json::parse(&h).unwrap();
                match storage.at_mut(&["luks_headers"]).and_then(crate::json::Value::as_array_mut) {
                    Some(all) => all.push(h),
                    None => storage.put("luks_headers", crate::json::Value::Arr(vec![h])),
                }
            }
            for flag in [false, true] {
                let what = format!("{guest}, kept {kept}, flag {flag}");
                let mut args = vec!["--luks-header-dir", dir];
                if flag {
                    args.extend(["--accept-luks-defaults", "vdz2"]);
                }
                let opts = unread_opts(&args);
                let l = crate::load::luksunread::completed(&v, &opts).unwrap_or_else(|| v.clone());
                let m = Mapping {
                    pairs: vec![("vda".into(), "vdb".into()), ("vdz".into(), "vdc".into())],
                    ..Mapping::default()
                };
                let b = build(&Layout::from_json(l).unwrap(), &opts, &m);
                let (p, n) = luks_unread_of(&b);
                assert_eq!((p.len(), n.len()), (usize::from(!flag), usize::from(flag)), "{what}: {:?}", b.problems);
                for p in &p {
                    assert!(p.fields.iter().any(|(k, v)| k == "accept" && v.as_bool() == Some(true)), "{what}: {}", p.text);
                    assert!(!p.text.contains("TPM") && !p.text.contains("recovery key"), "{what}: {}", p.text);
                }
                let made = every_command(&b).lines().any(|l| l.contains("luksFormat") && l.contains(DATA_UUID));
                assert!(made || !flag, "{what}: {}", every_command(&b));
                assert!(b.notes.iter().any(|x| x.contains(own_note)), "{what}: {:?}", b.notes);
            }
        }
    }
}

/// The next step the `opal` refusal gives is one that works.  hw-opal (the
/// drive's encryption alone): from a dump without the kept header load makes
/// a software-encrypted container, by a luksFormat cryptsetup takes (tried
/// on 2.7.5: --key-size=256, no cipher).  hw-opal-crypt (both): its keyslot's
/// key is the cipher's and the drive's together (768 bits), which luksFormat
/// refuses for the cipher, so only making it anew on the source helps.
#[test]
fn an_opal_kept_headers_refusal_says_what_to_do() {
    let t = crate::testutil::TempDir::new("kept-opal");
    let dir = t.path().to_str().unwrap();
    let file = crate::luksheader::sample::backup(DATA_UUID, &kept_json(), true);
    for (kind, cipher, bits, without) in [
        ("hw-opal", "", 256, true),
        ("hw-opal-crypt", r#", "encryption": "aes-xts-plain64", "sector_size": 512"#, 768, false),
        // A 256-bit XTS key and the drive's: 512, which XTS takes.
        ("hw-opal-crypt", r#", "encryption": "aes-xts-plain64", "sector_size": 512"#, 512, true),
    ] {
        for req in [r#""opal""#, r#""opal", "offline-reencrypt""#] {
            let header = format!(
                r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{{"id": "0", "type": "{kind}", "offset": "8388608", "size": "1982857216"{cipher}}}], "keyslots": [{{"id": "0", "type": "luks2", "key_bits": {bits}, "cipher": "aes-xts-plain64", "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}}], "tokens": [], "config_flags": [], "config_requirements": {{"mandatory": [{req}]}}"#
            );
            let b = built_completed(&data_luks_kept(&header, t.path(), &file, false), &["--luks-header-dir", dir, "--key-file", "data=/k/pw"]);
            let p: Vec<Problem> = b.coded_problems().0.into_iter().filter(|p| p.code == ProblemCode::KeptHeaderRequirement).collect();
            assert_eq!(p.len(), 1, "{kind}: {:?}", b.problems);
            let text = &p[0].text;
            assert_eq!(text.contains("dump again without --keep-luks-header"), without, "{kind}: {text}");
            assert_eq!(text.contains("without --hw-opal"), !without, "{kind}: {text}");
            assert_eq!(text.contains("finish the reencryption"), req.contains("offline"), "{kind}: {text}");
            if without {
                let b = built_from(&data_luks(&header, None, &["luks"]), &["--key-file", "data=/k/pw"]);
                assert!(b.problems.is_empty(), "{:?}", b.problems);
                let f = luks_format_of(&b).join(" ");
                assert!(f.contains(&format!("--key-size={bits}")) && f.contains("--cipher") == !cipher.is_empty() && !f.contains("opal"), "{f}");
            }
        }
    }
}

/// A LUKS header's UUID is raw text, which cryptsetup checks only when it
/// writes one: where load makes the container, one it would refuse after
/// the wipe is refused in the plan.  A container load doesn't make (closed
/// when the dump was made) or whose kept header is written back passes, and
/// so does a UUID in capitals.
#[test]
fn a_luks_uuid_cryptsetup_refuses_is_refused_at_plan_time() {
    let extra = ["--key-file", "data=/k/pw"];
    let open = data_luks("", None, &["luks"]);
    for bad in ["not-a-uuid", ""] {
        let b = built_from(&open.replace(DATA_UUID, bad), &extra);
        let p = b.coded_problems().0;
        assert_eq!(p.len(), 1, "{bad:?}: {:?}", b.problems);
        assert_eq!(p[0].code.as_str(), "layout_inconsistent", "{}", p[0].text);
        let dev = p[0].fields.iter().find(|(k, _)| k == "dev").map(|(_, v)| v.clone());
        assert_eq!(dev.as_ref().and_then(|v| v.as_str()), Some("vda2"));
        for want in ["vda2: ", &format!("the UUID {bad:?}"), "after the disk is wiped", "--keep-luks-header vda2"] {
            assert!(p[0].text.contains(want), "{want}: {}", p[0].text);
        }
        assert!(!every_command(&b).contains("--uuid="), "{bad:?}");
    }
    let capitals = built_from(&open.replace(DATA_UUID, &DATA_UUID.to_uppercase()), &extra);
    assert!(capitals.problems.is_empty(), "{:?}", capitals.problems);

    let closed = swapped(&sample::bios_mbr(), BIOS_SWAP_FSTAB, "");
    let closed = swapped(&closed, BIOS_SWAP, &data_content("")).replace(DATA_UUID, "not-a-uuid");
    let b = built_from(&closed, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.iter().any(|n| n.contains("was closed")), "{:?}", b.notes);

    let t = crate::testutil::TempDir::new("kept-odd-uuid");
    let dir = t.path().to_str().unwrap().to_string();
    let file = crate::luksheader::sample::backup("not-a-uuid", &kept_json(), true);
    let read = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": null}], "keyslots": [], "tokens": [], "config_flags": []"#;
    let kept = data_luks_kept(read, t.path(), &file, false).replace(DATA_UUID, "not-a-uuid");
    std::fs::rename(
        t.path().join(format!("luks2-header-{DATA_UUID}.img")),
        t.path().join("luks2-header-not-a-uuid.img"),
    )
    .unwrap();
    let b = built_completed(&kept, &["--luks-header-dir", &dir, "--key-file", "data=/k/pw"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(every_command(&b).contains("luksHeaderRestore"));
}

/// `data_luks`'s container with one segment of type KIND and cipher CIPHER,
/// and one keyslot of BITS (none: no keyslot recorded).
fn opal_luks(kind: &str, cipher: Option<&str>, bits: Option<u64>) -> String {
    let c = cipher.map_or(String::new(), |c| format!(r#", "encryption": "{c}", "sector_size": 512"#));
    let k = bits.map_or(String::new(), |b| {
        format!(r#"{{"id": "0", "type": "luks2", "key_bits": {b}, "cipher": "aes-xts-plain64", "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}}"#)
    });
    let header = format!(
        r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{{"id": "0", "type": "{kind}", "offset": "8388608", "size": "1982857216"{c}}}], "keyslots": [{k}], "tokens": [], "config_flags": [], "config_requirements": {{"mandatory": ["opal"]}}"#
    );
    data_luks(&header, None, &["luks"])
}

/// A hw-opal-crypt container without a kept header: its recorded key is the
/// cipher's and the drive's together.  Where that is more than the cipher
/// takes, luksFormat would refuse it once the disk is wiped (tried on 2.7.5:
/// XTS with 640 and 768 bits, CBC with 384 and 512, adiantum with 512), so
/// the plan does, with a step that works.
#[test]
fn an_opal_crypt_key_past_its_ciphers_is_refused_at_plan_time() {
    for (cipher, bits) in [
        ("aes-xts-plain64", 768),
        ("aes-xts-plain64", 640),
        ("serpent-xts-plain64", 768),
        ("aes-cbc-essiv:sha256", 512),
        ("aes-cbc-essiv:sha256", 384),
        ("xchacha20,aes-adiantum-plain64", 512),
    ] {
        let b = built_from(&opal_luks("hw-opal-crypt", Some(cipher), Some(bits)), &["--key-file", "data=/k/pw"]);
        let p = b.coded_problems().0;
        assert_eq!(p.len(), 1, "{cipher} {bits}: {:?}", b.problems);
        assert_eq!(p[0].code.as_str(), "opal_key_size", "{cipher} {bits}: {}", p[0].text);
        let field = |f: &str| p[0].fields.iter().find(|(k, _)| k == f).map(|(_, v)| v.clone());
        assert_eq!(field("dev").as_ref().and_then(|v| v.as_str()), Some("vda2"));
        assert_eq!(field("key_bits").as_ref().and_then(|v| v.as_u64()), Some(bits));
        for want in ["vda2", &format!("{bits} bits"), cipher, "after the disk is wiped", "without --hw-opal"] {
            assert!(p[0].text.contains(want), "{want}: {}", p[0].text);
        }
        assert!(!p[0].text.contains("--keep-luks-header"), "{}", p[0].text);
        assert!(!every_command(&b).contains("luksFormat"), "{cipher} {bits}");
    }
}

/// The OPAL containers load does make, as software ones (hw-opal alone; a
/// hw-opal-crypt key its cipher takes, as XTS's 256 bits and the drive's
/// 256), and any other container: the plan of a `crypt` segment, byte for
/// byte.
#[test]
fn an_opal_container_luksformat_takes_is_planned_as_ever() {
    let plan = |j: &str| {
        let b = built_from(j, &["--key-file", "data=/k/pw"]);
        (every_command(&b), b.problems.iter().cloned().collect::<Vec<_>>(), b.notes.iter().cloned().collect::<Vec<_>>())
    };
    for (kind, cipher, bits) in [
        ("hw-opal", None, Some(256)),
        ("hw-opal-crypt", Some("aes-xts-plain64"), Some(512)),
        ("hw-opal-crypt", Some("aes-xts-plain64"), None),
        ("hw-opal-crypt", Some("blowfish-cbc-plain64"), Some(384)),
    ] {
        let got = plan(&opal_luks(kind, cipher, bits));
        assert!(got.1.is_empty(), "{kind} {bits:?}: {:?}", got.1);
        assert_eq!(luks_formats(&got.0), 1, "{kind} {bits:?}: {}", got.0);
        assert_eq!(got, plan(&opal_luks("crypt", cipher, bits)), "{kind} {bits:?}");
    }
    // Not OPAL's: an odd key size of another container isn't judged here.
    assert_eq!(luks_formats(&plan(&opal_luks("crypt", Some("aes-xts-plain64"), Some(768))).0), 1);
}

/// cipher_null takes any key size (tried: 1024 bits), OPAL's 512 and 768 too.
#[test]
fn an_opal_container_of_cipher_null_is_planned() {
    for bits in [512, 768] {
        let b = built_from(&opal_luks("hw-opal-crypt", Some("cipher_null-ecb"), Some(bits)), &["--key-file", "data=/k/pw"]);
        assert!(b.problems.is_empty(), "{bits}: {:?}", b.problems);
        let f = luks_format_of(&b).join(" ");
        assert!(f.contains("--cipher=cipher_null-ecb") && f.contains(&format!("--key-size={bits}")), "{f}");
    }
}

/// A container with inline integrity (cryptsetup 2.8's `inline-hw-tags`):
/// where luksFormat without --integrity refuses it, the plan does; one it
/// takes, and any container without that requirement, is planned as ever.
#[test]
fn an_inline_integrity_container_luksformat_refuses_is_refused_at_plan_time() {
    let layout = |cipher: &str, bits: u64, req: &str| {
        opal_luks("crypt", Some(cipher), Some(bits)).replace(r#""mandatory": ["opal"]"#, &format!(r#""mandatory": [{req}]"#))
    };
    let build = |j: &str| built_from(j, &["--key-file", "data=/k/pw"]);
    let inline = r#""inline-hw-tags""#;
    for (cipher, bits, why) in [
        ("aes-xts-plain64", 768, "768 bits"),
        ("aes-cbc-essiv:sha256", 512, "512 bits"),
        ("aes-gcm-random", 256, "aes-gcm-random, works only with integrity"),
        ("aes-xts-random", 768, "aes-xts-random, works only with integrity"),
    ] {
        let b = build(&layout(cipher, bits, inline));
        let p = b.coded_problems().0;
        assert_eq!(p.len(), 1, "{cipher} {bits}: {:?}", b.problems);
        assert_eq!(p[0].code.as_str(), "luks_inline_integrity", "{}", p[0].text);
        assert!(p[0].fields.iter().any(|(k, v)| *k == "dev" && v.as_str() == Some("vda2")));
        for want in ["vda2", why, "after the disk is wiped", "without --integrity"] {
            assert!(p[0].text.contains(want), "{want}: {}", p[0].text);
        }
        assert!(!every_command(&b).contains("luksFormat"), "{cipher} {bits}");
        let b = build(&layout(cipher, bits, ""));
        assert!(b.problems.is_empty(), "{cipher} {bits}: {:?}", b.problems);
        assert_eq!(luks_formats(&every_command(&b)), 1);
    }
    let (a, b) = (build(&layout("aes-xts-plain64", 512, inline)), build(&layout("aes-xts-plain64", 512, "")));
    assert!(a.problems.is_empty(), "{:?}", a.problems);
    assert_eq!(every_command(&a), every_command(&b));
    // Made without its integrity: said, once, and nothing else differs.
    let notes = |b: &Built| b.coded_notes().0;
    let (with, without) = (notes(&a), notes(&b));
    let said: Vec<_> = with.iter().filter(|n| n.code.as_str() == "luks_integrity_dropped").collect();
    assert_eq!(said.len(), 1, "{:?}", a.notes);
    assert!(said[0].fields.iter().any(|(k, v)| *k == "dev" && v.as_str() == Some("vda2")));
    for want in ["vda2", "inline-hw-tags", "comes back without it", "--integrity"] {
        assert!(said[0].text.contains(want), "{want}: {}", said[0].text);
    }
    let rest: Vec<&str> = a.notes.iter().map(String::as_str).filter(|n| *n != said[0].text).collect();
    assert_eq!(rest, b.notes.iter().map(String::as_str).collect::<Vec<_>>());
    assert!(!without.iter().any(|n| n.code.as_str() == "luks_integrity_dropped"));
}

/// A LUKS2 container with dm-integrity under it (`luksFormat --integrity`):
/// its mapping sits on NAME_dif, the integrity device, not on the partition.
/// load makes no such device, so the layout is refused, whichever way the
/// dump tells that device's kind: never made without its integrity.
#[test]
fn a_dm_integrity_container_is_refused() {
    let header = r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "encryption": "aes-xts-plain64", "sector_size": 512, "integrity": "hmac(sha256)"}], "keyslots": [{"id": "0", "type": "luks2", "key_bits": 768, "cipher": "aes-xts-plain64", "kdf": "pbkdf2", "kdf_hash": "sha256", "kdf_iterations": 1000}], "tokens": [], "config_flags": []"#;
    let j = data_luks(header, None, &["luks"]);
    for dm in [r#""target": "crypt", "crypt_type": "SUBDEV""#, r#""target": "integrity""#] {
        let j = swapped(&j, r#""slaves": ["vda2"]"#, r#""slaves": ["dm-1"]"#);
        let j = swapped(
            &j,
            r#""dm_devices": ["#,
            &format!(r#""dm_devices": [{{"name": "dm-1", "kind": "dm", "size_bytes": 1982857216, "logical_sector_size": 512, "slaves": ["vda2"], "holders": ["dm-0"], "content": null, "dm": {{"dm_name": "data_dif", "mapper_path": "/dev/mapper/data_dif", {dm}}}}}, "#),
        );
        let b = built_from(&j, &["--key-file", "data=/k/pw"]);
        let said = |p: &String| p.contains("dm-0 sits on dm-1 (data_dif), a dm-integrity device") && p.contains("anew without integrity");
        assert!(b.problems.iter().any(said), "{dm}: {:?}", b.problems);
        assert!(!b.coded_notes().0.iter().any(|n| n.code.as_str() == "luks_integrity_dropped"), "{:?}", b.notes);
    }
}

fn luks_formats(commands: &str) -> usize {
    commands.matches("cryptsetup luksFormat").count()
}

/// A kept header with a requirement: one no cryptsetup restores is refused
/// before the wipe, another only said; the dump's metadata read or not.
#[test]
fn a_kept_headers_requirements_are_judged_at_plan_time() {
    let t = crate::testutil::TempDir::new("kept-req");
    let dir = t.path().to_str().unwrap();
    for (req, refused, noted) in [
        ("", false, false),
        (r#"{"mandatory":[]}"#, false, false),
        (r#"{"optional":["x"]}"#, false, false),
        (r#"{"mandatory":["opal"]}"#, true, false),
        (r#"{"mandatory":["offline-reencrypt"]}"#, true, false),
        (r#"{"mandatory":["inline-hw-tags"]}"#, false, true),
        (r#"{"mandatory":["online-reencrypt-v2"]}"#, false, false),
        (r#"{"mandatory":["future"]}"#, false, true),
        (r#"{"mandatory":["future","opal"]}"#, true, false),
    ] {
        let json = if req.is_empty() { kept_json() } else { kept_json().replacen(r#""config":{"#, &format!(r#""config":{{"requirements":{req},"#), 1) };
        let file = crate::luksheader::sample::backup(DATA_UUID, &json, false);
        let read = format!(
            r#", "header_size": 16384, "keyslots_size": "8355840", "segments": [{{"id": "0", "type": "crypt", "offset": "8388608", "size": "dynamic", "integrity": null}}], "config_requirements": {}"#,
            if req.is_empty() { "null" } else { req }
        );
        for header in [LUKS2_UNREAD, &read] {
            let b = built_completed(&data_luks_kept(header, t.path(), &file, false), &["--luks-header-dir", dir, "--key-file", "data=/k/pw"]);
            let p = b.coded_problems().0.into_iter().filter(|p| p.code == ProblemCode::KeptHeaderRequirement).count();
            let n = b.coded_notes().iter().filter(|n| n.code == NoteCode::KeptHeaderRequirement).count();
            assert_eq!((p, n, b.problems.len()), (usize::from(refused), usize::from(noted), usize::from(refused)), "{req}: {:?}", b.problems);
        }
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

/// Audit lead-2: a pool dumped during `zpool replace`, or with a hot spare
/// in use, has a replacing-N or spare-N vdev.  At the top level (no mirror
/// or raidz around it) `vdev_words` passes its kind on to `zpool create`,
/// which refuses it: "cannot open 'replacing': no such device in /dev",
/// "'spare' can be specified only once" (zpool 2.4.5, `create -n`) - at
/// assemble, the target's disks already partitioned.
#[test]
fn a_pool_mid_replace_gives_zpool_no_word_it_refuses() {
    let disk = |d: &str| {
        format!(r#""/dev/{d}3": {{"name": "/dev/{d}3", "vdev_type": "disk", "path": "/dev/{d}3"}}"#)
    };
    let mut wrong = Vec::new();
    for (ty, spares) in [("replacing", None), ("spare", Some(disk("vdb")))] {
        let mut v = corpus_value("proxmox9-mirror");
        let pool = at_mut(
            &mut v,
            &["storage", "zfs", "tools", "imported_pools", "0", "vdevs"],
        );
        *at_mut(pool, &["vdevs", "rpool", "vdevs"]) = crate::json::parse(&format!(
            r#"{{"{ty}-0": {{"name": "{ty}-0", "vdev_type": "{ty}", "vdevs": {{{}, {}}}}}}}"#,
            disk("vda"),
            disk("vdb")
        ))
        .unwrap();
        if let Some(sp) = spares {
            *at_mut(pool, &["spares"]) = crate::json::parse(&format!("{{{sp}}}")).unwrap();
        }
        let b = zfsmirror_built(&v.compact(), &[("vda", "vda"), ("vdb", "vdb")]);
        if !b.problems.is_empty() {
            continue; // refused before anything is written
        }
        for c in b.stage(Stage::Assemble) {
            if !c.argv.starts_with(&["zpool".to_string(), "create".to_string()]) {
                continue;
            }
            let count = |w: &str| c.argv.iter().filter(|a| *a == w).count();
            if count("replacing") > 0 || count("spare") > 1 {
                wrong.push(format!("{ty}-0: {}", c.argv.join(" ")));
            }
        }
    }
    assert!(wrong.is_empty(), "zpool refuses these: {wrong:#?}");
}

/// proxmox9-mirror with its root vdev tree ROOT (the members of
/// `zpool status -j`'s root) and its spares SPARES, planned onto its own
/// disks (and vdc, a copy of vdb, where ROOT names it).
fn pool_with_vdevs(root: &str, spares: Option<&str>) -> Built {
    let mut v = corpus_value("proxmox9-mirror");
    without_label_hostid(&mut v);
    let three = root.contains("vdc");
    if three {
        add_disk_like(&mut v, "vdb", "vdc");
    }
    let pool = at_mut(
        &mut v,
        &["storage", "zfs", "tools", "imported_pools", "0", "vdevs"],
    );
    *at_mut(pool, &["vdevs", "rpool", "vdevs"]) =
        crate::json::parse(&format!("{{{root}}}")).unwrap();
    if let Some(sp) = spares {
        *at_mut(pool, &["spares"]) = crate::json::parse(&format!("{{{sp}}}")).unwrap();
    }
    let mut pairs = vec![("vda", "vda"), ("vdb", "vdb")];
    if three {
        pairs.push(("vdc", "vdc"));
    }
    zfsmirror_built(&v.compact(), &pairs)
}

/// `zpool status -j`'s leaf for partition 3 of disk D.
fn leaf3(d: &str) -> String {
    format!(r#""/dev/{d}3": {{"name": "/dev/{d}3", "vdev_type": "disk", "path": "/dev/{d}3"}}"#)
}

/// rpool's `zpool create`, from its pool name on (the vdev words).
fn create_words(b: &Built) -> String {
    let c = b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| c.argv.starts_with(&["zpool".to_string(), "create".to_string()]))
        .unwrap_or_else(|| panic!("no zpool create; problems {:?}", b.problems));
    let at = c.argv.iter().position(|a| a == "rpool").unwrap();
    c.argv[at..].join(" ")
}

/// Audit lead-2: what is made of a replace in progress (the new device; the
/// old one is set aside) and of a hot spare in use (the device it stands
/// in for; the spare a spare again), said in a note each, and kept for
/// status's close check (`Built::zfs_set_aside`); in a mirror too, which
/// was refused before.  A plain mirror is as it was.
#[test]
fn a_replace_or_a_spare_in_use_is_made_as_its_end() {
    let (a, b, c) = (leaf3("vda"), leaf3("vdb"), leaf3("vdc"));
    let plain = pool_with_vdevs(
        &format!(r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, {b}}}}}"#),
        None,
    );
    assert!(plain.problems.is_empty(), "{:?}", plain.problems);
    assert_eq!(create_words(&plain), "rpool mirror /dev/vda3 /dev/vdb3");
    assert!(plain.zfs_set_aside.is_empty());
    assert!(!plain.notes.iter().any(|n| n.contains("ZFS pool rpool:")), "{:?}", plain.notes);

    let replacing = pool_with_vdevs(
        &format!(r#""replacing-0": {{"name": "replacing-0", "vdev_type": "replacing", "vdevs": {{{a}, {b}}}}}"#),
        None,
    );
    assert!(replacing.problems.is_empty(), "{:?}", replacing.problems);
    assert_eq!(create_words(&replacing), "rpool /dev/vdb3");
    assert_eq!(replacing.zfs_set_aside, ["vda3"]);
    assert!(
        replacing.notes.iter().any(|n| n.starts_with("ZFS pool rpool: replacing-0 was a replace in progress")
            && n.contains("made with vdb3")
            && n.ends_with("nothing is made on vda3")),
        "{:?}",
        replacing.notes
    );

    // The old device gone (a failed disk replaced): the new one, and
    // nothing set aside.
    let gone = r#""/dev/sdz3": {"name": "/dev/sdz3", "vdev_type": "disk", "path": "/dev/sdz3"}"#;
    let b2 = pool_with_vdevs(
        &format!(r#""replacing-0": {{"name": "replacing-0", "vdev_type": "replacing", "vdevs": {{{gone}, {b}}}}}, {a}"#),
        None,
    );
    assert!(b2.problems.is_empty(), "{:?}", b2.problems);
    assert_eq!(create_words(&b2), "rpool /dev/vdb3 /dev/vda3");
    assert!(b2.zfs_set_aside.is_empty());

    let spare = pool_with_vdevs(
        &format!(r#""spare-0": {{"name": "spare-0", "vdev_type": "spare", "vdevs": {{{a}, {b}}}}}"#),
        Some(&b),
    );
    assert!(spare.problems.is_empty(), "{:?}", spare.problems);
    assert_eq!(create_words(&spare), "rpool /dev/vda3 spare /dev/vdb3");
    assert_eq!(spare.zfs_set_aside, ["vdb3"]);
    assert!(
        spare.notes.iter().any(|n| n.starts_with("ZFS pool rpool: hot spare vdb3 stood in for vda3 (spare-0)")),
        "{:?}",
        spare.notes
    );

    // In a mirror: mirror-0 {vda3, replacing-1 {vdb3, vdc3}}.
    let in_mirror = pool_with_vdevs(
        &format!(
            r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, "replacing-1": {{"name": "replacing-1", "vdev_type": "replacing", "vdevs": {{{b}, {c}}}}}}}}}"#
        ),
        None,
    );
    assert!(in_mirror.problems.is_empty(), "{:?}", in_mirror.problems);
    assert_eq!(create_words(&in_mirror), "rpool mirror /dev/vda3 /dev/vdc3");
    assert_eq!(in_mirror.zfs_set_aside, ["vdb3"]);

    // A single disk in replace after a mirror is added after the create, as
    // any single disk there (audit cmds-2).
    let after = pool_with_vdevs(
        &format!(
            r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, {b}}}}}, "replacing-1": {{"name": "replacing-1", "vdev_type": "replacing", "vdevs": {{"/dev/sdz3": {{"name": "/dev/sdz3", "vdev_type": "disk", "path": "/dev/sdz3"}}, {c}}}}}"#
        ),
        None,
    );
    assert!(after.problems.is_empty(), "{:?}", after.problems);
    assert_eq!(create_words(&after), "rpool mirror /dev/vda3 /dev/vdb3");
    assert!(
        after
            .stage(Stage::Assemble)
            .iter()
            .any(|c| c.argv.join(" ") == "zpool add -f rpool /dev/vdc3"
                || c.argv.iter().any(|w| w.contains("zpool add -f rpool /dev/vdc3"))),
        "{:#?}",
        after.stage(Stage::Assemble).iter().map(Cmd::shell).collect::<Vec<_>>()
    );
}

/// Audit b3 lead-2-spare-gone: a hot spare in use because the device it
/// stands in for is gone (pulled, dead; the pool DEGRADED but working).
/// `zpool status -j` keeps the gone device with `not_present` and its old
/// path, which may be the spare's own name now (the disks renamed at boot).
/// The spare is made in its place and is no longer a spare: the pool
/// restores, where it was refused (old path unknown) or failed after the
/// wipe ("one or more vdevs refer to the same device").  The text form
/// (`zpool status` without -j) names the gone device by its GUID.
#[test]
fn a_spare_in_use_for_a_gone_device_takes_its_place() {
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    let gone = |key: &str, path: &str| {
        format!(
            r#""{key}": {{"name": "{key}", "vdev_type": "disk", "path": "{path}", "state": "CANT_OPEN", "not_present": 1, "was": "{path}"}}"#
        )
    };
    let spare_of = |child0: &str, spare: &str| {
        format!(r#""spare-0": {{"name": "spare-0", "vdev_type": "spare", "vdevs": {{{child0}, {spare}}}}}"#)
    };
    // The gone device's old path unknown here (vdf1 on the source).
    let unknown = pool_with_vdevs(
        &format!("{}, {a}", spare_of(&gone("9802388687636346198", "/dev/vdz3"), &b)),
        Some(&b),
    );
    assert!(unknown.problems.is_empty(), "{:?}", unknown.problems);
    assert_eq!(create_words(&unknown), "rpool /dev/vdb3 /dev/vda3");
    assert!(unknown.zfs_set_aside.is_empty(), "{:?}", unknown.zfs_set_aside);
    assert!(
        unknown.notes.iter().any(|n| n.starts_with(
            "ZFS pool rpool: hot spare vdb3 stood in for /dev/vdz3 (spare-0), which was gone when the dump was made; the pool is made with vdb3 in its place"
        ) && n.contains("vdb3 is no longer a spare")),
        "{:?}",
        unknown.notes
    );

    // Renamed: the gone device's old name is the spare's now (z5g).
    let renamed = pool_with_vdevs(
        &format!("{}, {b}", spare_of(&gone("17342617285318675244", "/dev/vda3"), &a)),
        Some(&a),
    );
    assert!(renamed.problems.is_empty(), "{:?}", renamed.problems);
    assert_eq!(create_words(&renamed), "rpool /dev/vda3 /dev/vdb3");
    assert!(renamed.zfs_set_aside.is_empty(), "{:?}", renamed.zfs_set_aside);

    // The text form: a bare GUID, no state, no not_present.
    let guid = r#""9802388687636346198": {"name": "9802388687636346198", "vdev_type": "disk", "path": "9802388687636346198"}"#;
    let text = pool_with_vdevs(&format!("{}, {a}", spare_of(guid, &b)), Some(&b));
    assert!(text.problems.is_empty(), "{:?}", text.problems);
    assert_eq!(create_words(&text), "rpool /dev/vdb3 /dev/vda3");

    // In a mirror too: mirror-0 {vda3, spare-1 {gone, vdc3}}, spare vdc3.
    let c = leaf3("vdc");
    let in_mirror = pool_with_vdevs(
        &format!(
            r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, "spare-1": {{"name": "spare-1", "vdev_type": "spare", "vdevs": {{{}, {c}}}}}}}}}"#,
            gone("1234567890123", "/dev/vdb3")
        ),
        Some(&c),
    );
    assert!(in_mirror.problems.is_empty(), "{:?}", in_mirror.problems);
    assert_eq!(create_words(&in_mirror), "rpool mirror /dev/vda3 /dev/vdc3");

    // Control: the device present, the spare a spare again (as before).
    let present = pool_with_vdevs(&spare_of(&a, &b), Some(&b));
    assert_eq!(create_words(&present), "rpool /dev/vda3 spare /dev/vdb3");
    assert_eq!(present.zfs_set_aside, ["vdb3"]);
}

/// Audit b3 lead-2-spare-gone: a vdev tree that names one device twice
/// (here a spare-N whose first device's old name is the spare's, with no
/// `not_present` to say it was gone) gets a `zpool create` that zpool
/// refuses at assemble, after the wipe: it is a plan problem instead.
#[test]
fn a_pool_naming_a_device_twice_is_refused() {
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    let stale = r#""17342617285318675244": {"name": "17342617285318675244", "vdev_type": "disk", "path": "/dev/vda3"}"#;
    let built = pool_with_vdevs(
        &format!(r#""spare-0": {{"name": "spare-0", "vdev_type": "spare", "vdevs": {{{stale}, {a}}}}}, {b}"#),
        Some(&a),
    );
    assert!(
        built
            .problems
            .iter()
            .any(|p| p.starts_with("ZFS pool rpool: its vdev tree names vda3 more than once")),
        "{:?}",
        built.problems
    );
    // A mirror naming one device twice.
    let dup = r#""x": {"name": "x", "vdev_type": "disk", "path": "/dev/vda3"}"#;
    let built = pool_with_vdevs(
        &format!(r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, {dup}}}}}"#),
        None,
    );
    assert!(
        built.problems.iter().any(|p| p.contains("names vda3 more than once")),
        "{:?}",
        built.problems
    );
}

/// Audit lead-3: during `mdadm --replace` sysfs gives the member being
/// replaced and its replacement the same slot.  `md` puts both there, the
/// later one over the earlier: one is not in `mdadm --create`, with no
/// problem or note, though the open stage still assembles the array from all
/// of them and requires each to be in it, and close's status looks for its
/// superblock.
#[test]
#[ignore = "lead-3: an md member being replaced is left out of mdadm --create unsaid"]
fn md_create_leaves_no_member_out_unsaid() {
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    at_mut(md, &["slaves"])
        .as_array_mut()
        .unwrap()
        .push("vde2".into());
    *at_mut(md, &["md", "members", "0", "state"]) = "in_sync,want_replacement".into();
    at_mut(md, &["md", "members"]).as_array_mut().unwrap().push(
        crate::json::parse(r#"{"device": "vde2", "slot": "0", "state": "spare,replacement"}"#)
            .unwrap(),
    );
    let b = zfsmirror_built(
        &v.compact(),
        &[
            ("vda", "vda"),
            ("vdb", "vdb"),
            ("vdc", "vdc"),
            ("vdd", "vdd"),
            ("vde", "vde"),
        ],
    );
    let create = &b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| {
            c.argv
                .starts_with(&["mdadm".to_string(), "--create".to_string()])
        })
        .expect("an mdadm --create")
        .argv;
    let open = text(b.stage(Stage::Open));
    let left_out: Vec<&str> = ["/dev/vda2", "/dev/vde2"]
        .into_iter()
        .filter(|d| !create.iter().any(|a| a == d))
        .collect();
    assert!(
        open.contains("mdadm --assemble") && left_out.iter().all(|d| open.contains(d)),
        "{open}"
    );
    let said = |d: &str| {
        let n = &d["/dev/".len()..];
        b.problems.iter().chain(&b.notes).any(|p| p.contains(n))
    };
    assert!(
        left_out.iter().all(|d| said(d)),
        "left out of the array, unsaid: {left_out:?}: {create:?}"
    );
}

/// Audit mut-2: the members go to mkfs.btrfs in devid order whatever their
/// node names are.  Here devid 1 is vda4 and devid 2 vda3, as after a
/// `btrfs replace` or `device add` (the probe writes `content.device.devid`,
/// never a top-level `devid`).
#[test]
#[ignore = "mut-2: btrfs members go to mkfs in node-name order, not devid order"]
fn btrfs_devids_that_do_not_follow_the_node_names_are_kept() {
    let j = two_device_btrfs()
        .replace(r#""device": {"devid": 1}"#, r#""device": {"devid": 9}"#)
        .replace(r#""device": {"devid": 2}"#, r#""device": {"devid": 1}"#)
        .replace(r#""device": {"devid": 9}"#, r#""device": {"devid": 2}"#);
    let f = text(built_from(&j, &[]).stage(Stage::Format));
    let mkfs = f.lines().find(|l| l.starts_with("mkfs.btrfs ")).unwrap();
    assert!(mkfs.ends_with(" /dev/vdb4 /dev/vdb3"), "{mkfs}");
}

/// Audit mut-3: devids 1 and 3 (2 was removed).  mkfs.btrfs numbers 1 and
/// 2, so load has to make the second 3, or say that the number changes.
#[test]
#[ignore = "mut-3: a gap in btrfs devids is neither made nor said"]
fn a_gap_in_btrfs_devids_is_made_or_said() {
    let j = two_device_btrfs().replace(r#""device": {"devid": 2}"#, r#""device": {"devid": 3}"#);
    let b = built_from(&j, &[]);
    let f = text(b.stage(Stage::Format));
    assert!(
        f.contains("btrfs replace ")
            || f.contains("btrfs device remove ")
            || b.notes.iter().chain(&b.problems).any(|n| n.contains("devid")),
        "devid 3 is made as 2 without a word: {:?}\n{f}",
        b.notes
    );
}

/// cmds-1, the members md_create_counts_a_hot_spare leaves out: a RAID5
/// write journal (sysfs slot `journal`) is given with --write-journal, not
/// counted as a raid or spare device, and is assembled with the rest; a
/// member the kernel marked faulty and took out of its slot (slot `none`)
/// is left out of both, with a note.
#[test]
fn md_create_gives_a_journal_and_leaves_out_a_faulty_member() {
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    add_disk_like(&mut v, "vdd", "vdf");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    let slaves = at_mut(md, &["slaves"]).as_array_mut().unwrap();
    slaves.push("vde2".into());
    slaves.push("vdf2".into());
    *at_mut(md, &["md", "level"]) = "raid5".into();
    *at_mut(md, &["md", "layout"]) = "2".into();
    let members = at_mut(md, &["md", "members"]).as_array_mut().unwrap();
    members.push(
        crate::json::parse(r#"{"device": "vde2", "slot": "journal", "state": "journal"}"#).unwrap(),
    );
    members.push(
        crate::json::parse(r#"{"device": "vdf2", "slot": "none", "state": "faulty"}"#).unwrap(),
    );
    let b = zfsmirror_built(
        &v.compact(),
        &[
            ("vda", "vda"),
            ("vdb", "vdb"),
            ("vdc", "vdc"),
            ("vdd", "vdd"),
            ("vde", "vde"),
            ("vdf", "vdf"),
        ],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let a = &b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| {
            c.argv
                .starts_with(&["mdadm".to_string(), "--create".to_string()])
        })
        .expect("an mdadm --create")
        .argv;
    assert!(a.contains(&"--raid-devices=4".to_string()), "{a:?}");
    assert!(a.contains(&"--write-journal=/dev/vde2".to_string()), "{a:?}");
    assert!(!a.iter().any(|x| x.starts_with("--spare-devices")), "{a:?}");
    let devices: Vec<&String> = a[3..].iter().filter(|x| !x.starts_with("--")).collect();
    assert_eq!(
        devices,
        ["/dev/vda2", "/dev/vdb2", "/dev/vdc2", "/dev/vdd2"],
        "{a:?}"
    );
    assert!(!a.iter().any(|x| x.contains("vdf2")), "{a:?}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("vdf2") && n.contains("faulty")),
        "{:?}",
        b.notes
    );
    // open assembles the journal with the members, not the faulty one.
    let all = text(b.stage(Stage::Open));
    let assemble = all
        .lines()
        .find(|l| l.contains("mdadm --assemble"))
        .expect("open's mdadm --assemble");
    assert!(assemble.contains("/dev/vde2"), "{assemble}");
    assert!(!assemble.contains("/dev/vdf2"), "{assemble}");
}

/// The member close's step C gives `bko-holt md-lbs` (guarded by `mdadm
/// --examine`, `unless_gone`), or None for another step.
fn md_lbs_dev(c: &Cmd) -> Option<String> {
    let s = c.argv.get(2)?;
    let rest = s.split(" md-lbs ").nth(1)?;
    Some(rest.split(' ').next()?.to_string())
}

/// cmds-1, the faulty member on a VM: RAID10 with a hot spare and a member
/// the kernel had marked faulty and taken out of its slot.  The faulty one
/// is left out of the create, so close gives md-lbs (which fixes a v1
/// superblock's logical block size) only the members made: one on the left
/// out member's target found no superblock and failed the load after a
/// restore that booted.  The others, the spare among them, still get it.
#[test]
fn md_close_leaves_out_a_faulty_member() {
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    add_disk_like(&mut v, "vdd", "vdf");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    let slaves = at_mut(md, &["slaves"]).as_array_mut().unwrap();
    slaves.push("vde2".into());
    slaves.push("vdf2".into());
    let members = at_mut(md, &["md", "members"]).as_array_mut().unwrap();
    members.push(
        crate::json::parse(r#"{"device": "vde2", "slot": "none", "state": "spare"}"#).unwrap(),
    );
    members.push(
        crate::json::parse(r#"{"device": "vdf2", "slot": "none", "state": "faulty"}"#).unwrap(),
    );
    let pairs = [
        ("vda", "vda"),
        ("vdb", "vdb"),
        ("vdc", "vdc"),
        ("vdd", "vdd"),
        ("vde", "vde"),
        ("vdf", "vdf"),
    ];
    let b = zfsmirror_built(&v.compact(), &pairs);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(b.md_left_out, ["vdf2"]);
    let lbs: Vec<String> = b
        .stage(Stage::Close)
        .iter()
        .filter_map(|c| md_lbs_dev(c))
        .collect();
    assert_eq!(
        lbs,
        ["/dev/vda2", "/dev/vdb2", "/dev/vdc2", "/dev/vdd2", "/dev/vde2"],
        "{lbs:?}"
    );
    // The same array with no faulty member: every member, as before.
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    at_mut(md, &["slaves"]).as_array_mut().unwrap().push("vde2".into());
    at_mut(md, &["md", "members"]).as_array_mut().unwrap().push(
        crate::json::parse(r#"{"device": "vde2", "slot": "none", "state": "spare"}"#).unwrap(),
    );
    let b = zfsmirror_built(&v.compact(), &pairs[..5]);
    assert!(b.md_left_out.is_empty(), "{:?}", b.md_left_out);
    let n = b
        .stage(Stage::Close)
        .iter()
        .filter_map(|c| md_lbs_dev(c))
        .count();
    assert_eq!(n, 5);
}

/// cmds-2: the single disk after a mirror is a `zpool add -f` right after
/// the create, by the pool's name here; under the source's ashift (the
/// pool's own property 0, the labels' 12) both run inside the one script
/// that sets zfs_vdev_min_auto_ashift, so that the added vdev gets it too.
/// A disk before the mirror needs no add.
#[test]
fn a_disk_after_a_mirror_is_added_after_the_create() {
    let disk = |d: &str| {
        format!(r#""/dev/{d}3": {{"name": "/dev/{d}3", "vdev_type": "disk", "path": "/dev/{d}3"}}"#)
    };
    let mirror = format!(
        r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{}, {}}}}}"#,
        disk("vda"),
        disk("vdb")
    );
    let build_as = |root: String, auto_ashift: bool, hostid: bool| {
        let mut v = corpus_value("proxmox9-mirror");
        if !hostid {
            without_label_hostid(&mut v);
        }
        add_disk_like(&mut v, "vdb", "vdc");
        let pool = at_mut(&mut v, &["storage", "zfs", "tools", "imported_pools", "0"]);
        *at_mut(pool, &["vdevs", "vdevs", "rpool", "vdevs"]) =
            crate::json::parse(&format!("{{{root}}}")).unwrap();
        if auto_ashift {
            if let Value::Obj(o) = at_mut(pool, &["local_properties"]) {
                o.retain(|(k, _)| k != "ashift");
            }
            *at_mut(pool, &["properties", "ashift"]) = "0".into();
        }
        let b = zfsmirror_built(&v.compact(), &[("vda", "vda"), ("vdb", "vdb"), ("vdc", "vdc")]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        b
    };
    let build = |root: String, auto_ashift: bool| build_as(root, auto_ashift, false);
    // Plain: the create, then the add.
    let b = build(format!("{mirror}, {}", disk("vdc")), false);
    let a = b.stage(Stage::Assemble);
    let create = a
        .iter()
        .position(|c| c.argv.starts_with(&["zpool".to_string(), "create".into()]))
        .expect("zpool create");
    assert!(a[create].argv.ends_with(&["rpool".into(), "mirror".into(), "/dev/vda3".into(), "/dev/vdb3".into()]), "{:?}", a[create].argv);
    assert_eq!(a[create + 1].argv, ["zpool", "add", "-f", "rpool", "/dev/vdc3"]);
    // Under the labels' ashift: both in the script.
    let b = build(format!("{mirror}, {}", disk("vdc")), true);
    let script = text(b.stage(Stage::Assemble));
    let line = script
        .lines()
        .find(|l| l.contains("zfs_vdev_min_auto_ashift"))
        .expect("the ashift script");
    assert!(
        line.contains("mirror /dev/vda3 /dev/vdb3 && zpool add -f rpool /dev/vdc3; s=$?"),
        "{line}"
    );
    // Under the labels' hostid too (F6): the create and the add in one
    // group inside `under_hostid`'s script, so that the added vdev's label
    // carries the source's hostid too and neither holds the lock's file
    // open (`9>&-`).
    let b = build_as(format!("{mirror}, {}", disk("vdc")), true, true);
    let script = text(b.stage(Stage::Assemble));
    let line = script
        .lines()
        .find(|l| l.contains("spl_hostid") && l.contains("zpool create"))
        .expect("the hostid script");
    assert!(
        line.contains("mirror /dev/vda3 /dev/vdb3 && zpool add -f rpool /dev/vdc3; } 9>&-; s=$?"),
        "{line}"
    );
    assert!(line.contains("zfs_vdev_min_auto_ashift"), "{line}");
    assert!(
        !b.stage(Stage::Assemble)
            .iter()
            .any(|c| c.argv.starts_with(&["zpool".to_string(), "add".into()])),
        "{script}"
    );
    // The disk first: one create, no add.
    let b = build(format!("{}, {mirror}", disk("vdc")), false);
    assert!(
        !b.stage(Stage::Assemble)
            .iter()
            .any(|c| c.argv.starts_with(&["zpool".to_string(), "add".into()])),
        "{}",
        text(b.stage(Stage::Assemble))
    );
}

/// cmds-3: a bigalloc ext4's mke2fs gets its cluster size (-C), and -g and
/// -E resize= in clusters a group, as mke2fs counts them (a 512 MiB ext4
/// made with -C 16384: 131072 blocks a group, 32768 clusters, 15 reserved
/// GDT blocks, which resize=33554432 gives back).  Without bigalloc the
/// words are as before.
#[test]
fn bigalloc_ext4_is_made_with_its_cluster_size() {
    let c = crate::json::parse(
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 16384, "blocks": 131072, "blocks_per_group": 131072, "reserved_gdt_blocks": 15, "descriptor_size": 64, "inodes": 32768, "features": ["has_journal", "resize_inode", "extent", "64bit", "flex_bg", "bigalloc"]}"#,
    )
    .unwrap();
    assert_eq!(ext_cluster_ratio(&c), 4);
    assert_eq!(ext_bigalloc_problem(&c), None);
    assert_eq!(resize_for(&c), Some(33_554_432));
    let a = mke2fs("/dev/x", &c).join(" ");
    assert!(a.contains(" -C 16384 "), "{a}");
    assert!(a.contains(" -g 32768 "), "{a}");
    assert!(a.contains("resize=33554432"), "{a}");
    // No bigalloc: no -C, -g in blocks, though a cluster_size is there.
    let plain = crate::json::parse(
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 16384, "blocks": 131072, "blocks_per_group": 32768, "features": ["extent"]}"#,
    )
    .unwrap();
    assert_eq!(ext_cluster_ratio(&plain), 1);
    let a = mke2fs("/dev/x", &plain).join(" ");
    assert!(!a.contains(" -C "), "{a}");
    assert!(a.contains(" -g 32768 "), "{a}");
    assert_eq!(ext_bigalloc_problem(&plain), None);
    // bigalloc without the cluster size, or with one that isn't whole
    // blocks: refused in the plan, not left to mke2fs after partitioning.
    for bad in [
        r#"{"type": "ext4", "block_size": 4096, "blocks_per_group": 131072, "features": ["bigalloc"]}"#,
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 2048, "blocks_per_group": 131072, "features": ["bigalloc"]}"#,
        r#"{"type": "ext4", "block_size": 4096, "cluster_size": 16384, "blocks_per_group": 131070, "features": ["bigalloc"]}"#,
    ] {
        let c = crate::json::parse(bad).unwrap();
        assert!(ext_bigalloc_problem(&c).is_some(), "{bad}");
    }
}

/// cmds-3: format's read-back holds a bigalloc ext4 to its cluster size.
#[test]
fn readback_holds_an_ext4_to_its_cluster_size() {
    let want = crate::json::parse(
        r#"{"type": "ext4", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "block_size": 4096, "cluster_size": 16384, "features": ["bigalloc"]}"#,
    )
    .unwrap();
    let got = crate::json::parse(
        r#"{"type": "ext4", "uuid": "e4e4e4e4-0000-4000-8000-000000000004", "block_size": 4096, "cluster_size": 65536, "features": ["bigalloc"]}"#,
    )
    .unwrap();
    let d = crate::load::readback::differences("/dev/vdb1", &want, &got);
    assert!(
        d.iter().any(|x| x.contains("cluster_size") && x.contains("16384")),
        "{d:?}"
    );
    assert!(crate::load::readback::differences("/dev/vdb1", &want, &want).is_empty());
}

/// Audit meta-1, the glob file itself: an ext4 mounted below the alias
/// /home is let through again right after `!/home/**`, and since that is
/// a glob without `!`, the file starts with `**` (else it would let
/// through nothing else); with nothing below the alias the file is as it
/// was, all exclusions.
#[test]
fn a_mount_below_an_alias_is_let_through_after_it() {
    let fs = "b7b7b7b7-0000-4000-8000-000000000003";
    let top_level_root = sample::bios_mbr()
        .replace(
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/@rootfs", "readonly": false, "properties": {"compression": "zstd"}}],"#,
            r#""subvolumes": [{"id": 256, "top_level": 5, "path": "<FS_TREE>/home", "readonly": false}],"#,
        )
        .replace(
            &format!(r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults,subvol=@rootfs", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#),
            &format!(
                r#"{{"spec": "UUID={fs}", "file": "/", "type": "btrfs", "options": "defaults", "freq": 0, "passno": 0, "resolves_to": "vda3"}},
                   {{"spec": "UUID={fs}", "file": "/mnt/oldhome", "type": "btrfs", "options": "subvol=home", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            ),
        );
    let glob_lines = |j: &str| -> Vec<String> {
        let b = built_from(j, &["--repo", "/srv/repo", "--password-file", "/run/pw"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let w = b
            .stage(Stage::Restore)
            .iter()
            .find_map(|c| {
                c.write
                    .as_ref()
                    .and(c.stdin.as_ref())
                    .filter(|s| s.contains("!/home/**"))
                    .cloned()
            })
            .expect("the glob file");
        w.lines().map(str::to_string).collect()
    };
    let plain = glob_lines(&top_level_root);
    assert!(plain.iter().all(|g| g.starts_with('!')), "{plain:?}");
    let below = glob_lines(&top_level_root.replace(
        r#""file": "/boot", "type": "ext4""#,
        r#""file": "/home/data", "type": "ext4""#,
    ));
    assert_eq!(below[0], "**", "{below:?}");
    let at = below.iter().position(|g| g == "!/home/**").unwrap();
    assert_eq!(below[at + 1..at + 3], ["/home/data/**", "/home/data"], "{below:?}");
}

/// Audit b4, zfs-pool-name-order: a data pool whose name sorts before the
/// root pool's (`dpool` beside Debian's `rpool`) was made first; its
/// `zpool create -R` mounted it at the target, the unmount after left its
/// directory there, and rpool's create (mountpoint=/, canmount=off) failed
/// with "mountpoint '/mnt/bko-target/' exists and is not empty", after the
/// partition stage had wiped every disk.  Ubuntu's dump with bpool mounted
/// by `zpool create` (canmount=on) is that shape: the assemble stage run by
/// sh over a fake zpool with OpenZFS's check, as `zpool create` does it.
/// Ubuntu's own bpool (canmount=off) keeps its place first.
#[test]
fn audit_b4_a_pool_sorting_before_the_root_pool_is_made_after_it() {
    let t = crate::testutil::TempDir::new("audit-b4-zfsorder");
    let d = t.path().display().to_string();
    let bin = fakes(
        t.path(),
        &[
            (
                "zpool",
                r#"[ "$1" = create ] || exit 0
mp= cm=on R= name=
while [ $# -gt 0 ]; do
    case $1 in
    -O) case $2 in mountpoint=*) mp=${2#mountpoint=} ;; canmount=*) cm=${2#canmount=} ;; esac; shift 2 ;;
    -R) R=$2 name=$3; shift 3 ;;
    -o | -t) shift 2 ;;
    *) shift ;;
    esac
done
[ -n "$mp" ] || mp=/$name
case $mp in none | legacy) exit 0 ;; esac
if [ -d "$R$mp" ] && [ -n "$(ls -A "$R$mp")" ]; then
    echo "mountpoint '$R$mp' exists and is not empty" >&2
    exit 1
fi
[ "$cm" = off ] || mkdir -p "$R$mp"
echo "$name" >>"$R.made""#
                    .to_string(),
            ),
            ("zfs", "[ \"$1\" != get ] || echo no".to_string()),
            ("udevadm", String::new()),
        ],
    );
    // bpool's dataset with canmount CANMOUNT and mountpoint BP, rpool's
    // with RP; the order assemble made the pools in, or its error.
    let run = |n: usize, canmount: &str, bp: &str, rp: &str| -> Result<Vec<String>, String> {
        let mut v = zfs_corpus_json("ubuntu26-zfs");
        for ds in v
            .at_mut(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array_mut)
            .unwrap()
        {
            let mp = match ds.get_str("name") {
                Some("bpool") => {
                    ds.put("canmount", canmount);
                    ds.at_mut(&["properties", "canmount"])
                        .unwrap()
                        .put("value", canmount);
                    bp
                }
                Some("rpool") => rp,
                _ => continue,
            };
            ds.put("mountpoint", mp);
            ds.at_mut(&["properties", "mountpoint"])
                .unwrap()
                .put("value", mp);
        }
        let target = format!("{d}/target{n}");
        std::fs::create_dir_all(&target).unwrap();
        let b = built_from(&v.compact(), &["--target", &target]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let script = format!("set -e\n{}", text(b.stage(Stage::Assemble)));
        let out = run_script(&script, &bin, t.path(), &t.path().join("tmp"), None);
        if !out.status.success() {
            return Err(format!(
                "{}\n{script}",
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(std::fs::read_to_string(format!("{target}.made"))
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect())
    };
    // Controls: Ubuntu's own bpool, at /boot and canmount=off, first as
    // before; so too one that mounts nowhere under rpool's.
    assert_eq!(run(0, "off", "/boot", "/").unwrap(), ["bpool", "rpool"]);
    assert_eq!(run(1, "on", "/boot", "/srv").unwrap(), ["bpool", "rpool"]);
    // A pool zpool create mounts (Debian's dpool at /dpool), under rpool's
    // mountpoint, whether that is / or another directory.
    for (n, bp, rp) in [(2, "/dpool", "/"), (3, "/boot", "/"), (4, "/srv/b", "/srv")] {
        match run(n, "on", bp, rp) {
            Ok(order) => assert_eq!(order, ["rpool", "bpool"], "bpool at {bp}, rpool at {rp}"),
            Err(e) => panic!("bpool at {bp}, rpool at {rp}: {e}"),
        }
    }
}

/// fedora44's corpus dump with the backup sources a dump of it records
/// now (the VM's, batch 6 re-check): / and /home are subvolumes `root` and
/// `home` of vda3's btrfs, both on fstab lines, /boot is vda1.
fn fedora44_with_sources() -> Value {
    let mut v = crate::json::parse(&corpus_json("fedora44")).unwrap();
    assert!(
        v.at(&["storage", "backup_sources"])
            .is_none_or(Value::is_null)
    );
    v.at_mut(&["storage"]).unwrap().put(
        "backup_sources",
        crate::json::parse(
            r#"[{"path": "/", "from": "/", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/root"},
                {"path": "/boot", "from": "/boot", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null},
                {"path": "/home", "from": "/home", "device": "vda3", "fstype": "btrfs", "source": "/dev/vda3", "subvol": "/home"}]"#,
        )
        .unwrap(),
    );
    v
}

/// Batch 6 re-check: on stock Fedora (/ and /home subvolumes of one btrfs),
/// `--reformat /=xfs` or `=ext4` drops fstab's /home line (/home is a
/// directory of / now), and cmds2-1's unlisted mounts took the backup
/// source at /home for a mount with no fstab line: the plan mounted
/// `-t btrfs -o subvol=/home` on the new xfs or ext4, and the commit
/// failed at the mount stage after partition and format had wiped the
/// target.  A filesystem --reformat makes again has no such mounts.
#[test]
fn audit_b6_recheck_a_reformatted_btrfs_subvolume_is_not_an_unlisted_mount() {
    let v = fedora44_with_sources();
    // Control: without --reformat, fstab's /home line mounts it, once.
    let b = built_from(&v.compact(), &[]);
    let m = text(b.stage(Stage::Mount));
    let home = |m: &str| {
        m.lines()
            .filter(|l| l.starts_with("mount ") && l.ends_with(" /mnt/bko-target/home"))
            .count()
    };
    assert_eq!(home(&m), 1, "{m}");
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("though fstab has no line")),
        "{:?}",
        b.notes
    );
    for to in ["xfs", "ext4"] {
        // As load does it (load/mod.rs): the layout edited, then planned.
        let r = crate::load::reformat::work_out(&v, &[("/".into(), to.into())]);
        let edited = crate::load::reformat::apply(v.clone(), &r).compact();
        let b = built_from(&edited, &["--reformat", &format!("/={to}")]);
        assert!(b.problems.is_empty(), "{to}: {:?}", b.problems);
        let m = text(b.stage(Stage::Mount));
        assert!(
            !m.contains("btrfs") && !m.contains("/mnt/bko-target/home"),
            "{to}: the mount stage mounts the old btrfs's /home on the new {to}\n{m}"
        );
        assert!(
            m.contains(&format!(
                "mount -t {to} -o defaults /dev/vdb3 /mnt/bko-target\n"
            )),
            "{to}: {m}"
        );
        assert!(
            b.notes
                .iter()
                .any(|n| n == &format!("fstab's /home: a directory of / now (--reformat /={to})")),
            "{to}: {:?}",
            b.notes
        );
        assert!(
            !b.notes
                .iter()
                .any(|n| n.contains("/home") && n.contains("no fstab line")),
            "{to}: {:?}",
            b.notes
        );
        // The restore still writes /home's files, into /'s directory.
        let rs = text(b.stage(Stage::Restore));
        assert!(!rs.contains("!/home"), "{to}: {rs}");
    }
}

/// cmds2-1's unlisted mounts under --reformat: one on another device than
/// the reformatted one is still mounted as the source had it; one on the
/// reformatted device outside the mount kept is not, and a note says so.
#[test]
fn audit_b6_recheck_unlisted_mounts_beside_a_reformat() {
    // vda1 (ext4) mounted at /mnt/pve/data with no fstab line; / (vda3,
    // btrfs, /boot inside it, so GRUB's: ext4 only) reformatted.
    let v = crate::json::parse(&bios_mbr_vda1("", Some("/mnt/pve/data"))).unwrap();
    let r = crate::load::reformat::work_out(&v, &[("/".into(), "ext4".into())]);
    let edited = crate::load::reformat::apply(v.clone(), &r).compact();
    let b = built_from(
        &edited,
        &[
            "--repo",
            "/srv/repo",
            "--password-file",
            "/run/pw",
            "--reformat",
            "/=ext4",
        ],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains("mount -t ext4 -o defaults /dev/vdb1 /mnt/bko-target/mnt/pve/data\n"),
        "{m}"
    );
    // vda1 mounted at /data by fstab and seen again at /mnt/pve/data with
    // no fstab line; --reformat /data=xfs: the second has no new mount.
    let line = r#"{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666", "file": "/data", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    let j = bios_mbr_vda1(line, Some("/mnt/pve/data")).replacen(
        r#""mounts": ["#,
        r#""mounts": [{"target": "/data", "source": "/dev/vda1", "device": "vda1", "fstype": "ext4", "root": "/", "options": "rw,relatime", "super_options": "rw"}, "#,
        1,
    );
    let v = crate::json::parse(&j).unwrap();
    // Control: without --reformat, both are mounted.
    let b = built_from(&j, &[]);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains(" /dev/vdb1 /mnt/bko-target/data\n")
            && m.contains(" /dev/vdb1 /mnt/bko-target/mnt/pve/data\n"),
        "{m}"
    );
    let r = crate::load::reformat::work_out(&v, &[("/data".into(), "xfs".into())]);
    let edited = crate::load::reformat::apply(v.clone(), &r).compact();
    let b = built_from(&edited, &["--reformat", "/data=xfs"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = text(b.stage(Stage::Mount));
    assert!(
        m.contains("mount -t xfs -o defaults /dev/vdb1 /mnt/bko-target/data\n"),
        "{m}"
    );
    assert!(!m.contains("/mnt/pve/data"), "{m}");
    assert!(
        b.notes.iter().any(|n| n.contains(
            "mounted at /mnt/pve/data with no fstab line, and --reformat makes vda1 xfs"
        )),
        "{:?}",
        b.notes
    );
}

/// cmds-5: an ext4 with `uninit_bg` (e2fsprogs 1.42's default) is made with
/// it; beside `metadata_csum`, which supersedes it, it goes unasked (mke2fs
/// would clear it).  cmds-8: the superblock's errors behaviour goes to -e,
/// but mke2fs's own continue, and one the probe couldn't name, go unsaid.
#[test]
fn ext4_keeps_uninit_bg_and_its_errors_behaviour() {
    let make = |feats: &str, errors: &str| {
        let c = crate::json::parse(&format!(
            r#"{{"type": "ext4", "block_size": 4096, "blocks": 65536, "errors_behavior": "{errors}", "features": [{feats}]}}"#
        ))
        .unwrap();
        mke2fs("/dev/x", &c)
    };
    let opt = |a: &[String], o: &str| a.iter().position(|x| x == o).map(|i| a[i + 1].clone());
    let a = make(r#""has_journal", "extent", "uninit_bg""#, "continue");
    assert_eq!(opt(&a, "-O").as_deref(), Some("none,has_journal,extent,uninit_bg"), "{a:?}");
    assert_eq!(opt(&a, "-e"), None, "{a:?}");
    let a = make(r#""has_journal", "uninit_bg", "metadata_csum""#, "continue");
    assert_eq!(opt(&a, "-O").as_deref(), Some("none,has_journal,metadata_csum"), "{a:?}");
    for e in ["remount-ro", "panic"] {
        let a = make(r#""has_journal""#, e);
        assert_eq!(opt(&a, "-e").as_deref(), Some(e), "{a:?}");
    }
    assert_eq!(opt(&make(r#""has_journal""#, "unknown"), "-e"), None);
}

/// cmds-8's follow-on: an ext whose superblock says panic (kept by format)
/// is mounted for the restore with errors=remount-ro, unless fstab names an
/// errors= of its own; the superblock's own errors behaviour is untouched.
#[test]
fn a_panicking_ext_is_mounted_for_the_restore_with_errors_remount_ro() {
    let boot = |errors: Option<&str>, options: &str| {
        let mut j = sample::bios_mbr();
        if let Some(e) = errors {
            j = j.replacen(
                r#""reserved_blocks": 12211,"#,
                &format!(r#""reserved_blocks": 12211, "errors_behavior": "{e}","#),
                1,
            );
        }
        j = j.replacen(
            r#""file": "/boot", "type": "ext4", "options": "defaults""#,
            &format!(r#""file": "/boot", "type": "ext4", "options": "{options}""#),
            1,
        );
        let b = built_from(&j, &[]);
        let mk = b
            .stage(Stage::Format)
            .iter()
            .find(|c| c.argv.first().map(String::as_str) == Some("mke2fs"))
            .map(|c| c.argv.join(" "))
            .expect("the /boot mke2fs");
        let c = b
            .stage(Stage::Mount)
            .iter()
            .find(|c| {
                c.argv.first().map(String::as_str) == Some("mount")
                    && c.argv.last().map(String::as_str) == Some("/mnt/bko-target/boot")
            })
            .cloned()
            .expect("the /boot mount");
        (c.argv[2..5].join(" "), c.why.unwrap_or_default(), mk)
    };
    let (o, why, mk) = boot(Some("panic"), "defaults");
    assert_eq!(o, "ext4 -o errors=remount-ro");
    assert!(why.contains("panic"), "{why}");
    assert!(mk.contains(" -e panic "), "{mk}");
    assert_eq!(boot(Some("panic"), "noatime").0, "ext4 -o noatime,errors=remount-ro");
    assert_eq!(boot(Some("panic"), "errors=continue").0, "ext4 -o errors=continue");
    for e in [None, Some("continue"), Some("remount-ro")] {
        let (o, why, _) = boot(e, "defaults");
        assert_eq!(o, "ext4 -o defaults", "{e:?}");
        assert!(why.is_empty(), "{e:?}: {why}");
    }
}

/// r2bugreport-4: an old dump (no `boot.package_db`) of an rpm-family
/// system whose package list has none of the names an rpm database of the
/// family records (read from dpkg's or pacman's database, installed beside
/// rpm's) is refused before anything is written.  The corpus's own dumps,
/// an old dump of a machine whose kernel flavour the list didn't record
/// then (openSUSE's kernel-default-base or kernel-longterm, EL's
/// kernel-64k-core, Mageia's kernel-linus-latest), the same dump made by
/// this bko-holt, and PCLinuxOS's are not.
#[test]
fn an_old_dumps_foreign_package_list_is_refused() {
    const WHY: &str = "the dump's package list (boot.packages) has none of the packages ";
    let read = |g: &str| {
        crate::json::parse(
            &std::fs::read_to_string(format!(
                "{}/tests/corpus/{g}/src.json",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap(),
        )
        .unwrap()
    };
    let why = |v: &Value| {
        built_from(&v.compact(), &[])
            .problems
            .into_iter()
            .filter(|p| p.starts_with(WHY))
            .collect::<Vec<_>>()
    };
    let with = |v: &Value, names: &[&str]| {
        let mut v = v.clone();
        let mut o = crate::json::Obj::new();
        for n in names {
            o = o.set(n, "1-1");
        }
        v.at_mut(&["boot"]).unwrap().put("packages", o.build());
        v
    };
    let without = |v: &Value, names: &[&str]| {
        let mut v = v.clone();
        if let Some(Value::Obj(o)) = v.at_mut(&["boot", "packages"]) {
            o.retain(|(k, _)| !names.contains(&k.as_str()));
        }
        v
    };
    let kernels = [
        "kernel-core",
        "kernel-modules",
        "kernel-default",
        "kernel-desktop-latest",
    ];
    for (g, flavour) in [
        ("fedora44-uefi", "kernel-rt-core"),
        ("rocky10", "kernel-64k-core"),
        ("leap16", "kernel-default-base"),
        ("tumbleweed", "kernel-longterm"),
        ("mageia10", "kernel-linus-latest"),
    ] {
        let v = read(g);
        assert_eq!(why(&v), Vec::<String>::new(), "{g}");
        // No name, under a generator still named (no dump wrote that: the
        // next test has the empty list as they did), or pacman's (Arch's
        // names): none of rpm's.
        for foreign in [&[][..], &["grub", "linux", "mkinitcpio", "e2fsprogs"][..]] {
            let w = why(&with(&v, foreign));
            assert_eq!(w.len(), 1, "{g} {foreign:?}: {w:?}");
            assert!(w[0].contains("dracut"), "{g}: {w:?}");
        }
        // An old dump of a machine with another kernel flavour: its list,
        // which didn't record that kernel then, is rpm's all the same.
        assert_eq!(why(&without(&v, &kernels)), Vec::<String>::new(), "{g}");
        let mut other = without(&v, &kernels);
        other
            .at_mut(&["boot", "packages"])
            .unwrap()
            .put(flavour, "1-1");
        assert_eq!(why(&other), Vec::<String>::new(), "{g} {flavour}");
        assert_eq!(
            why(&with(&v, &[flavour])),
            Vec::<String>::new(),
            "{g} {flavour}"
        );
        // The same empty list from this bko-holt's dump, which says where
        // it came from: the source's own.
        let mut new = with(&v, &[]);
        new.at_mut(&["boot"]).unwrap().put("package_db", "rpm");
        assert_eq!(why(&new), Vec::<String>::new(), "{g}");
    }
    // Every kernel flavour of the family is a name the list records now.
    for k in [
        "kernel-core",
        "kernel-64k-core",
        "kernel-rt-core",
        "kernel-debug-core",
        "kernel-modules",
        "kernel-default",
        "kernel-default-base",
        "kernel-longterm",
        "kernel-64kb",
        "kernel-rt",
        "kernel-kvmsmall",
        "kernel-desktop-latest",
        "kernel-server-latest",
        "kernel-linus-latest",
    ] {
        assert!(crate::boot::PACKAGES.contains(&k), "{k}");
    }
    // PCLinuxOS's old dumps are left out; ostree and transactional systems
    // remake no initramfs.
    for g in ["pclinuxos", "kinoite44", "microos"] {
        let v = read(g);
        assert_eq!(why(&with(&v, &[])), Vec::<String>::new(), "{g}");
    }
}

/// 06.4 (the user, 2026-12-22) for the dumps r2bugreport-4 guards: an old
/// dump (no `boot.package_db`) whose package list is empty, because `rpm -qa`
/// failed or an empty dpkg database was read before rpm's, plans as with its
/// list, with dracut assumed and a note that says so.  Still refused, with
/// nothing assumed: the empty list of a source that had an update-initramfs
/// (Debian's tool would remake the images), another package manager's names
/// with the generator they gave, and a new dump that couldn't read rpm's
/// database and found no generator's program.
#[test]
fn an_old_dumps_empty_package_list_gets_dracut() {
    const NOTE: &str = "WARNING: the backup's package list is empty: the initramfs is made again with dracut, this system's own tool; if the source had no dracut, the boot stage fails";
    const FOREIGN: &str = "the dump's package list (boot.packages) has none of the packages ";
    let plan = |v: &Value| built_from(&v.compact(), &[]);
    let stages = |b: &Built| {
        b.stages
            .iter()
            .map(|(s, c)| format!("{s:?}\n{}", text(c)))
            .collect::<Vec<_>>()
    };
    let sorted = |mut n: Vec<String>| {
        n.sort();
        n
    };
    // V's dump as one of then with the package names NAMES, which gave it
    // GENERATOR; its loader is known without a package.
    let old = |v: &Value, names: &[&str], generator: Option<&str>| {
        let mut v = v.clone();
        let mut list = crate::json::Obj::new();
        for n in names {
            list = list.set(n, "1-1");
        }
        let boot = v.at_mut(&["boot"]).unwrap();
        if let Value::Obj(o) = &mut *boot {
            o.retain(|(k, _)| k != "package_db");
        }
        boot.put("packages", list.build());
        boot.at_mut(&["initramfs"])
            .unwrap()
            .put("generator", generator.map_or(Value::Null, Value::from));
        boot.at_mut(&["loader"])
            .unwrap()
            .put("package", Value::Null);
        v
    };
    for g in [
        "fedora44-uefi",
        "rocky10",
        "leap16",
        "tumbleweed",
        "mageia10",
    ] {
        let v = corpus_value(g);
        let listed = plan(&v);
        assert_eq!(listed.problems, Vec::<String>::new(), "{g}");
        assert!(
            text(listed.stage(Stage::Boot)).contains("dracut --force"),
            "{g}"
        );
        let mut notes = listed.notes.clone();
        notes.push(NOTE.to_string());

        let empty = old(&v, &[], None);
        // The same from a dump that has `package_db`, made before a failed
        // `rpm -qa` left the list out.
        let mut with_db = empty.clone();
        with_db.at_mut(&["boot"]).unwrap().put("package_db", "rpm");
        for (what, v) in [("old", &empty), ("with package_db", &with_db)] {
            let b = plan(v);
            assert_eq!(b.problems, Vec::<String>::new(), "{g}, {what}");
            assert_eq!(stages(&b), stages(&listed), "{g}, {what}");
            assert_eq!(
                sorted(b.notes.clone()),
                sorted(notes.clone()),
                "{g}, {what}"
            );
        }

        let refused = |v: &Value, why: &str| {
            let b = plan(v);
            assert_eq!(b.problems.len(), 1, "{g}: {:?}", b.problems);
            assert!(b.problems[0].contains(why), "{g}: {:?}", b.problems);
            assert!(!b.notes.iter().any(|n| n == NOTE), "{g}: {:?}", b.notes);
            let boot = text(b.stage(Stage::Boot));
            for tool in ["dracut --force", "update-initramfs", "mkinitcpio"] {
                assert!(!boot.contains(tool), "{g}, {why}: {tool} in {boot}");
            }
        };
        let mut debians_tool = empty.clone();
        debians_tool
            .at_mut(&["boot", "initramfs"])
            .unwrap()
            .put("update_initramfs", true);
        refused(&debians_tool, FOREIGN);
        for (names, generator) in [
            (&["e2fsprogs"][..], None),
            (
                &["grub-common", "initramfs-tools", "linux-image-amd64"][..],
                Some("initramfs-tools"),
            ),
            (
                &["grub", "linux", "mkinitcpio", "e2fsprogs"][..],
                Some("mkinitcpio"),
            ),
        ] {
            refused(&old(&v, names, generator), FOREIGN);
        }
        let mut unread = with_db.clone();
        let boot = unread.at_mut(&["boot"]).unwrap();
        if let Value::Obj(o) = &mut *boot {
            o.retain(|(k, _)| k != "packages");
        }
        boot.put("packages_error", "`rpm -qa` failed");
        refused(
            &unread,
            "(the dump couldn't read the package list: `rpm -qa` failed)",
        );
    }
}

/// void-zbm's dump edited by EDIT: (the datasets the mount stage mounts at
/// the target's `/`, in order; the format stage's `zpool set bootfs=`
/// lines; the build).
fn void_zbm_roots(guest: &str, edit: &dyn Fn(&mut Value)) -> (Vec<String>, Vec<String>, Built) {
    let mut v = zfs_corpus_json(guest);
    edit(&mut v);
    let b = zfsmirror_built(&v.compact(), &[("vda", "vdb")]);
    let roots = b
        .stage(Stage::Mount)
        .iter()
        .filter(|c| c.argv.starts_with(&["zfs".into(), "mount".into()]))
        .map(|c| c.argv.last().unwrap().clone())
        .filter(|d| d.starts_with("zroot/ROOT/"))
        .collect();
    let set = text(b.stage(Stage::Format))
        .lines()
        .filter(|l| l.starts_with("zpool set bootfs="))
        .map(str::to_string)
        .collect();
    (roots, set, b)
}

/// The pool's bootfs set to the BE ZFSBootMenu didn't boot (void-zbm's
/// void-6.18, `zpool set bootfs` or the menu's default).
fn bootfs_is_the_other(v: &mut Value) {
    v.at_mut(&[
        "storage",
        "zfs",
        "tools",
        "imported_pools",
        "0",
        "properties",
    ])
    .unwrap()
    .put("bootfs", "zroot/ROOT/void-6.18");
}

/// The dump's backup source for DS left out (it had none).
fn no_source_for(v: &mut Value, ds: &str) {
    v.at_mut(&["storage", "backup_sources"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .retain(|b| b.get_str("source") != Some(ds));
}

/// Linux (zfs-1): a bootfs BE that the backup has no files for (no backup
/// source: its key wasn't loaded, ZFSBootMenu hides it, an older dump) is
/// neither mounted over the booted root nor left the bootfs, which would be
/// an empty dataset; the booted root is the bootfs, and a note says so.
#[test]
fn an_unbacked_bootfs_be_is_not_mounted_at_the_root() {
    let other = "zroot/ROOT/void-6.18";
    let booted = vec!["zroot/ROOT/void".to_string()];
    let set_booted = vec!["zpool set bootfs=zroot/ROOT/void zroot".to_string()];
    let said = |b: &Built| {
        b.notes.iter().any(|n| {
            n.starts_with(&format!(
                "ZFS pool zroot: its bootfs {other} isn't the booted root (zroot/ROOT/void)"
            ))
        })
    };
    // No source of its own.
    let (roots, set, b) = void_zbm_roots("void-zbm", &|v| {
        bootfs_is_the_other(v);
        no_source_for(v, other);
    });
    assert_eq!((&roots, &set), (&booted, &set_booted));
    assert!(said(&b), "{:?}", b.notes);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // Locked: an encryption root of its own whose key wasn't loaded.
    let (roots, set, b) = void_zbm_roots("void-zbm-enc", &|v| {
        bootfs_is_the_other(v);
        let d = dataset_mut(v, other);
        d.put("keystatus", "unavailable");
        d.put("encryptionroot", other);
        no_source_for(v, other);
    });
    assert_eq!((&roots, &set), (&booted, &set_booted));
    assert!(said(&b), "{:?}", b.notes);
    // ZFSBootMenu's org.zfsbootmenu:active=off: no BE, so no source.
    let (roots, set, b) = void_zbm_roots("void-zbm", &|v| {
        bootfs_is_the_other(v);
        let d = dataset_mut(v, other);
        let mut p = d.get("properties").cloned().unwrap();
        p.put(
            "org.zfsbootmenu:active",
            crate::json::parse(r#"{"value": "off", "source": "local"}"#).unwrap(),
        );
        d.put("properties", p);
        no_source_for(v, other);
    });
    assert_eq!((&roots, &set), (&booted, &set_booted));
    assert!(said(&b), "{:?}", b.notes);
}

/// Linux (zfs-1's second trigger): a BE mounted elsewhere when the dump was
/// made (`mount -t zfs -o zfsutil`) says mounted=yes, so the dump takes it
/// for a booted one and gives it no source.  Only the mount table's `/` is
/// mounted at the target's root, whichever is the bootfs.
#[test]
fn a_be_mounted_elsewhere_at_dump_is_not_mounted_at_the_root() {
    let other = "zroot/ROOT/void-6.18";
    let booted = vec!["zroot/ROOT/void".to_string()];
    let set_booted = vec!["zpool set bootfs=zroot/ROOT/void zroot".to_string()];
    for bootfs_other in [false, true] {
        let (roots, set, b) = void_zbm_roots("void-zbm", &|v| {
            if bootfs_other {
                bootfs_is_the_other(v);
            }
            dataset_mut(v, other).put("mounted", "yes");
            no_source_for(v, other);
        });
        assert_eq!((&roots, &set), (&booted, &set_booted), "{bootfs_other}");
        assert!(
            b.notes.iter().any(|n| n.starts_with(&format!(
                "ZFS: {other} (mountpoint /) isn't mounted for the restore: {other} isn't the booted root (zroot/ROOT/void)"
            ))),
            "{:?}",
            b.notes
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
    }
}

/// zfs-1's descendants: a child of a BE that isn't the booted root, here
/// one mounted elsewhere at dump time (no source), whose mountpoint (/var,
/// canmount=on) is the booted root's child's too, is made but not mounted
/// (mounted, it would cover the booted one's /var and take its files),
/// with a note; the booted root's own child is mounted.
#[test]
fn a_child_of_a_be_that_isnt_booted_is_not_mounted() {
    let other = "zroot/ROOT/void-6.18";
    let (mounted, _, b) = void_zbm_roots("void-zbm", &|v| {
        dataset_mut(v, other).put("mounted", "yes");
        no_source_for(v, other);
        add_dataset(
            v,
            "zroot/home",
            r#"{"name": "zroot/ROOT/void/var", "mountpoint": "/var", "canmount": "on", "mounted": "yes"}"#,
            "{}",
        );
        add_dataset(
            v,
            "zroot/home",
            r#"{"name": "zroot/ROOT/void-6.18/var", "mountpoint": "/var", "canmount": "on", "mounted": "no"}"#,
            "{}",
        );
    });
    assert_eq!(mounted, ["zroot/ROOT/void", "zroot/ROOT/void/var"]);
    making(&b, "zroot/ROOT/void-6.18/var");
    assert!(
        b.notes.iter().any(|n| n.starts_with(&format!(
            "ZFS: {other}/var (mountpoint /var) isn't mounted for the restore: {other} isn't the booted root (zroot/ROOT/void)"
        ))),
        "{:?}",
        b.notes
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// The neighbours zfs-1's fix must not move: a bootfs BE that has its own
/// backup source stays the bootfs, restored where the backup mounted it
/// (not at `/`), with no note; void-zbm as dumped mounts the booted root
/// alone and keeps it the bootfs.
#[test]
fn a_backed_up_bootfs_be_stays_the_bootfs() {
    let (roots, set, b) = void_zbm_roots("void-zbm", &bootfs_is_the_other);
    assert_eq!(roots, ["zroot/ROOT/void"]);
    assert_eq!(set, ["zpool set bootfs=zroot/ROOT/void-6.18 zroot"]);
    assert!(
        text(b.stage(Stage::Mount)).contains(
            "mount -t zfs -o zfsutil zroot/ROOT/void-6.18 /mnt/bko-target/run/bko-be/void-6.18\n"
        ),
        "{}",
        text(b.stage(Stage::Mount))
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("isn't the booted root")),
        "{:?}",
        b.notes
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (roots, set, b) = void_zbm_roots("void-zbm", &|_| {});
    assert_eq!(roots, ["zroot/ROOT/void"]);
    assert_eq!(set, ["zpool set bootfs=zroot/ROOT/void zroot"]);
    assert!(
        !b.notes.iter().any(|n| n.contains("isn't the booted root")),
        "{:?}",
        b.notes
    );
}

/// fstab's `X-mount.subdir=` (or `X-mount.idmap=`): the restore's mount
/// would leave it out with libmount's other X-* options, and the backup's
/// files under that mount point would go back at the filesystem's root:
/// a problem.  A noauto line the source hadn't mounted (not in the backup,
/// not mounted for the restore) isn't one.
#[test]
fn fstab_view_options_are_a_problem() {
    let line = r#""options": "defaults", "freq": 0, "passno": 2, "resolves_to": "vda1"},"#;
    let j = sample::bios_mbr();
    assert!(j.contains(line), "{j}");
    let sub = j.replace(
        line,
        &line.replace("\"defaults\"", "\"defaults,X-mount.subdir=data\""),
    );
    let b = built_from(&sub, &[]);
    assert_eq!(
        b.problems,
        vec!["fstab's /boot mounts with X-mount.subdir=data: a subdirectory or an ID-mapped view of its filesystem, which the restore's mount doesn't make (mount_options drops libmount's X-* options); the backup's files under /boot would go back at the filesystem's root or with other owners".to_string()]
    );
    assert!(!text(b.stage(Stage::Mount)).contains("X-mount"));
    assert!(built_from(&j, &[]).problems.is_empty());
}

/// A volume group load can't count (sizes.rs `vg_impossible`), or one
/// whose PV doesn't say where its extents start, is refused by
/// `vg_metadata` with the field named, before any command is made: never a
/// size of 0 or a wrapped one in the group's metadata (the review of og2
/// 322f48a8244e45ed's fix).
#[test]
fn volume_group_sizes_that_cannot_be_are_refused() {
    let vg = crate::probe::lvm::sample::thin_vg().compact();
    let v = |vg: &str| crate::json::parse(vg).unwrap();
    assert!(vg_metadata(&v(&vg)).is_ok());
    // VG with its first K set TO.
    let set = |k: &str, to: &str| {
        let key = format!("\"{k}\":");
        let at = vg.find(&key).unwrap() + key.len();
        let end = at + vg[at..].find([',', '}']).unwrap();
        format!("{}{to}{}", &vg[..at], &vg[end..])
    };
    let no_ext = v(&set("extent_size_bytes", "null"));
    assert_eq!(vg_metadata(&no_ext).unwrap_err(), "no extent size");
    let e = thin_of(&no_ext).unwrap_err();
    assert!(e.contains("extent size (extent_size_bytes), so the size of "), "{e}");
    let no_start = v(&set("pe_start_bytes", "null"));
    let e = vg_metadata(&no_start).unwrap_err();
    assert!(e.starts_with("the dump doesn't give where ") && e.ends_with("'s extents start (pe_start_bytes)"), "{e}");
    assert!(thin_of(&no_start).is_ok());
    let e = vg_metadata(&v(&set("pe_count", &u64::MAX.to_string()))).unwrap_err();
    assert!(e.contains("pe_count of ") && e.contains(" past 2^64 bytes"), "{e}");
}
