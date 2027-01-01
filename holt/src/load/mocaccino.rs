//! `load` for `MocaccinoOS` (docs/design/mocaccino.md, "bko-holt").  Its
//! boot stage is Linux's (crypttab's and `install_items`' key files, GRUB,
//! the boot entries) but for the initramfs.
//!
//! The initramfs is remade by `mocaccino-dracut --rebuild-all`
//! (`MOCACCINO_DRACUT`), under `MocaccinoOS`'s own name for it,
//! `/boot/initramfs-TYPE-ARCH-K`.  `MocaccinoOS` has /etc/gentoo-release too,
//! but its os id wins: Gentoo's arm (`gentoo_initramfs`) would make a
//! `/boot/initramfs-K.img`.
//!
//! GRUB needs nothing of its own here:
//! - format keeps the LUKS UUID, which the GRUB image's `cryptomount -u` and
//!   `rd.luks.uuid=` name;
//! - the UEFI arm runs grub-install into the NVRAM entry's directory
//!   (`EFI/Mocaccino_Linux`, `bootloader_id`), with `GRUB_ENABLE_CRYPTODISK=y`
//!   as restored, renews the fallback copy that the dump saw
//!   (`EFI/boot/bootx64.efi`), remakes grub.cfg, and makes the boot entry
//!   again (`efi_entries`).

use super::commands::{Builder, Cmd, MOCACCINO_DRACUT};
use super::layout::Layout;
use crate::boot::{MOCACCINO_DRACUT as PROGRAM, MOCACCINO_DRACUT_CONF as CONF};
use crate::json::Value;

/// The variable of mocaccino-dracut's that holds dracut's arguments.
const COMMON_ARGS: &str = "MOCACCINO_DRACUT_COMMON_ARGS";

impl Builder<'_> {
    /// Whether the source is `MocaccinoOS` (os-release's `ID=mocaccinoos`).
    pub(crate) fn is_mocaccino(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("mocaccinoos")
    }

    /// `MocaccinoOS`'s initramfs step in the chroot at T: one command, or
    /// none and a problem that says why the plan refuses.
    pub(crate) fn mocaccino_initramfs(&mut self, t: &str) -> Vec<Cmd> {
        match self.mocaccino_rebuild(t) {
            Ok(rebuild) => vec![rebuild],
            Err(refused) => {
                self.problems.push(refused);
                Vec::new()
            }
        }
    }

    /// `MOCACCINO_DRACUT` in the chroot at T, or why it's refused.
    ///
    /// It remakes the image of each kernel in /boot that has one, and then
    /// checks each new image against the restored one: what that had of
    /// dracut's crypt module, etc/crypttab, the key file that dracut's
    /// `install_items` carries, and its resume=, the new one must have too.
    fn mocaccino_rebuild(&mut self, t: &str) -> Result<Cmd, String> {
        // autorewritten
        let layout = self.layout;
        if layout.v.bool_at(&["boot", "initramfs", "mocaccino_dracut"]) == Some(false) {
            return Err(format!(
                "MocaccinoOS: the dump found no {PROGRAM}, which makes its initramfs (/boot/initramfs-TYPE-ARCH-K); bko-holt load remakes it with that only"
            ));
        }
        let images = images_to_remake(layout);
        if images.is_empty() {
            return Err("MocaccinoOS: no kernel in /boot (kernel-TYPE-ARCH-K, K ending in -mocaccino) has an initramfs-TYPE-ARCH-K, which mocaccino-dracut remakes".into());
        }
        if conf_sets_arguments(layout)? {
            self.notes.push(format!("MocaccinoOS: {CONF} sets {COMMON_ARGS}, dracut's arguments; mocaccino-dracut runs with them as the source's did, and each image is checked after"));
        }
        let paths = paths_to_check(layout)?;
        self.notes.push("MocaccinoOS: the initramfs is remade by its own mocaccino-dracut (dracut without its systemd modules), under the restored image's name; GRUB's 10_linux pairs it with its kernel".into());
        let mut argv = vec!["chroot", t, "sh", "-c", MOCACCINO_DRACUT, "sh"];
        argv.extend(paths.iter().map(String::as_str));
        Ok(Cmd::new(&argv).why(format!(
            "MocaccinoOS: {} remade by mocaccino-dracut --rebuild-all (each kernel with an image, under its own type; none made for a kernel without one), as its installer makes it, with each restored image's kernel modules, resume module and resume= kept; each must then be new and hold what the restored one held of dracut's crypt module, {}, and /boot have no new initramfs-*",
            images.join(", "),
            paths.join(" and ")
        )))
    }
}

/// The images that mocaccino-dracut remakes: `/boot/initramfs-TYPE-ARCH-K` of
/// each `/boot/kernel-TYPE-ARCH-K` that has one, K ending in `-mocaccino`.
/// The dump's version of such a kernel is TYPE-ARCH-K, and its dir is null:
/// it's in /boot itself.
fn images_to_remake(layout: &Layout) -> Vec<String> {
    // autorewritten
    let there = |kernel: &Value, key: &str| kernel.get(key).is_some_and(|v| !v.is_null());
    layout
        .arr(&["boot", "kernels", "installed"])
        .iter()
        .filter(|kernel| !there(kernel, "dir") && there(kernel, "initrd_bytes"))
        .filter_map(|kernel| kernel.get_str("version"))
        // Three dashes at least: after TYPE, after ARCH, and K's own.
        .filter(|name| name.ends_with("-mocaccino") && name.matches('-').count() >= 3)
        .map(|name| format!("/boot/initramfs-{name}"))
        .collect()
}

/// Whether /etc/mocaccino-dracut.conf sets dracut's arguments, which is fine.
/// Refused is a file that sets, or may set, anything else (the images' place
/// or names, or the kernels'), or that the dump couldn't read: the step finds
/// the images only at the defaults.
///
/// The dump lists the variables of mocaccino-dracut's that the file names
/// (`crate::boot::MOCACCINO_DRACUT_VARS`), and `source` where it reads another
/// file or runs `eval`.  It has null for a file that it couldn't read, and
/// nothing where there is none.
fn conf_sets_arguments(layout: &Layout) -> Result<bool, String> {
    // autorewritten
    let set: Vec<&str> = match layout.v.at(&["boot", "initramfs", "mocaccino_dracut_conf"]) {
        // The source has no such file.
        None => return Ok(false),
        Some(Value::Arr(names)) => names.iter().filter_map(Value::as_str).collect(),
        Some(_) => {
            return Err(format!(
                "MocaccinoOS: the dump couldn't read {CONF}, which can move or rename mocaccino-dracut's images; bko-holt load remakes them only at its defaults"
            ));
        }
    };
    let others: Vec<&str> = set
        .iter()
        .copied()
        .filter(|name| *name != COMMON_ARGS)
        .collect();
    if !others.is_empty() {
        return Err(format!(
            "MocaccinoOS: {CONF} sets {} (or may: bash sources it), which can move or rename mocaccino-dracut's images and kernels; bko-holt load remakes them, and checks them, only at its defaults (/boot/initramfs-TYPE-ARCH-K beside /boot/kernel-TYPE-ARCH-K, K ending in -mocaccino)",
            others.join(", ")
        ));
    }
    Ok(set.contains(&COMMON_ARGS))
}

/// The files that a remade image must hold where the restored one did:
/// /etc/crypttab, and the key file that dracut's `install_items` carries
/// (`boot.initramfs.dracut_key`).  The key file only if it was there at the
/// dump: else the restore has none to put in.
///
/// The script takes a path as it is, so one that would mean something else
/// there is refused: glob or case pattern bytes, a backslash (`awk -v` reads
/// escapes), white space (word splitting).  So is one that isn't absolute,
/// or is `/`.
fn paths_to_check(layout: &Layout) -> Result<Vec<String>, String> {
    // autorewritten
    let mut paths = vec!["/etc/crypttab".to_string()];
    // (The file, whether it was there, its containers, whether it's dracut's.)
    let Some((file, true, _, true)) = layout.encrypt_hook_key() else {
        return Ok(paths);
    };
    let special = |c: char| c.is_whitespace() || "*?[]|\\".contains(c);
    if !file.starts_with('/') || file == "/" || file.contains(special) {
        return Err(format!(
            "MocaccinoOS: the key file dracut's install_items carries, {file:?}, has white space or one of * ? [ ] | \\ in its path, which the image check after mocaccino-dracut can't take as it is"
        ));
    }
    if !paths.contains(&file) {
        paths.push(file);
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::MOCACCINO_DRACUT;
    use crate::json::{Value, parse};
    use crate::load::commands::{Built, Cmd, build};
    use crate::load::{Options, Stage, layout::Layout, target::Mapping};
    use std::path::Path;
    use std::process::{Command, Output, Stdio};

    /// A fake lsinitrd's start: `lsinitrd -f FILE IMAGE` prints nothing
    /// (no 95resume.conf, no 01-default.conf).
    const NOF: &str = "case $1 in -f) exit 0 ;; esac; ";
    const KNAME: &str = "vanilla-x86_64-6.18.65-mocaccino";
    const K: &str = "6.18.65-mocaccino";

    /// Fake programs (sh scripts) in a new directory under DIR, each
    /// written by a child (no fd of this process open for writing when
    /// another test forks: ETXTBSY), as load's other script tests do.
    fn fakes(dir: &Path, n: usize, fakes: &[(&str, String)]) -> String {
        use std::io::Write;
        let bin = dir.join(format!("bin{n}"));
        std::fs::create_dir_all(&bin).unwrap();
        for (name, body) in fakes {
            let mut c = Command::new("/bin/sh")
                .args(["-c", "cat > \"$1\" && chmod 755 \"$1\"", "sh"])
                .arg(bin.join(name))
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            c.stdin.take().unwrap().write_all(format!("#!/bin/sh\n{body}\n").as_bytes()).unwrap();
            assert!(c.wait().unwrap().success());
        }
        bin.display().to_string()
    }

    /// SCRIPT by sh with BIN first on PATH, $R the chroot's /, TMPDIR for
    /// mktemp, and the image checks' paths as its arguments.
    fn run(script: &str, bin: &str, r: &Path, tmp: &Path) -> Output {
        std::fs::create_dir_all(tmp).unwrap();
        Command::new("/bin/sh")
            .args(["-c", script, "sh", "/etc/crypttab", "/crypto_keyfile.bin"])
            .env("R", r)
            .env("TMPDIR", tmp)
            .env("PATH", format!("{bin}:/usr/bin:/bin"))
            .output()
            .unwrap()
    }

    fn age(p: &Path) -> std::time::SystemTime {
        assert!(Command::new("touch").args(["-t", "202001020304.05"]).arg(p).status().unwrap().success());
        std::fs::metadata(p).unwrap().modified().unwrap()
    }

    fn mtime(p: &Path) -> std::time::SystemTime {
        std::fs::metadata(p).unwrap().modified().unwrap()
    }

    /// An image's listing as lsinitrd prints it: dracut's modules, then
    /// the files.
    fn listing(k: &str, modules: &[&str], files: &[&str]) -> String {
        let mut l = format!("Image: /boot/initramfs-vanilla-x86_64-{k}: 18M\n========================================================================\ndracut modules:\n");
        for m in modules {
            l.push_str(&format!("{m}\n"));
        }
        l.push_str("========================================================================\n");
        for f in files {
            l.push_str(&format!("-rw-------   1 root     root         2048 Dec 12 10:00 {f}\n"));
        }
        l.push_str("========================================================================\n");
        l
    }

    /// `MOCACCINO_DRACUT` by sh over a fake tree: mocaccino-dracut run once
    /// with the restored image's modules (still in the tree) and resume
    /// module in a drop-in, which goes after with dracut.conf.d's mtime
    /// back; the image must come out newer, with what the restored one had
    /// of crypt, etc/crypttab and the key file; no kernel image, no
    /// mocaccino-dracut, an image not remade or missing one of those fail
    /// the step.  With two kernels, only the modules both have.
    #[test]
    fn mocaccino_dracut_script() {
        let t = crate::testutil::TempDir::new("mocaccino-dracut");
        let r = t.path().join("root");
        let tmp = t.path().join("tmp");
        let confd = r.join("etc/dracut.conf.d");
        let conf = confd.join("zz-bko-holt-keep.conf");
        let img = r.join(format!("boot/initramfs-{KNAME}"));
        let script = MOCACCINO_DRACUT
            .replace("/boot/", "$R/boot/")
            .replace("=/etc/", "=$R/etc/")
            .replace(" /etc", " $R/etc")
            .replace("\"/$p\"", "\"$R/$p\"");
        assert_eq!(script.matches("$R/etc").count(), 3, "{script}");
        let full = ["crypt", "resume"];
        let files = [
            format!("usr/lib/modules/{K}/kernel/fs/xfs/xfs.ko.zst"),
            format!("usr/lib/modules/{K}/kernel/drivers/gone.ko.zst"),
            "etc/crypttab".into(),
            "crypto_keyfile.bin".into(),
        ];
        let f: Vec<&str> = files.iter().map(String::as_str).collect();
        let old = listing(K, &full, &f);
        std::fs::create_dir_all(t.path().join("l")).unwrap();
        let write_l = |name: &str, text: &str| {
            let p = t.path().join("l").join(name);
            std::fs::write(&p, text).unwrap();
            p.display().to_string()
        };
        let old_l = write_l("old", &old);
        // lsinitrd: the restored image's listing, or NEW's for an image
        // mocaccino-dracut wrote ("new").
        let lsinitrd = |new: &str| format!("{NOF}if [ \"$(cat \"$1\")\" = new ]; then cat '{new}'; else cat '{old_l}'; fi");
        let new_full = write_l("new", &old);
        // mocaccino-dracut: its arguments and the drop-in printed, the
        // kernel's image written.
        let md = |write: bool| {
            format!(
                "echo \"mocaccino-dracut $*\"; [ ! -e '{c}' ] || cat '{c}'; {w}",
                c = conf.display(),
                w = if write { format!("echo new > '{}'", img.display()) } else { ":".into() }
            )
        };
        let reset = || {
            std::fs::create_dir_all(r.join("boot")).unwrap();
            std::fs::write(r.join(format!("boot/kernel-{KNAME}")), "k").unwrap();
            std::fs::write(&img, "old").unwrap();
            age(&img);
            std::fs::create_dir_all(&confd).unwrap();
            age(&confd)
        };
        let p = r.join(format!("usr/lib/modules/{K}/kernel/fs/xfs/xfs.ko.zst"));
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, "").unwrap();
        let keep = "add_drivers+=\" xfs \"\nadd_dracutmodules+=\" resume \"\n";
        let mut n = 0;
        let mut bin = |f: &[(&str, String)]| {
            n += 1;
            fakes(t.path(), n, f)
        };
        let err = |o: &Output| String::from_utf8_lossy(&o.stderr).into_owned();
        let out = |o: &Output| String::from_utf8_lossy(&o.stdout).into_owned();

        // Remade, with everything it had.
        let dir_mtime = reset();
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", lsinitrd(&new_full))]);
        let o = run(&script, &b, &r, &tmp);
        assert!(o.status.success(), "{}", err(&o));
        assert_eq!(out(&o), format!("mocaccino-dracut --rebuild-all\n{keep}"));
        assert_eq!(std::fs::read_to_string(&img).unwrap(), "new\n");
        assert!(!conf.exists());
        assert_eq!(mtime(&confd), dir_mtime);
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);

        // The remade image without the key file, or without crypt: fails.
        for (what, l) in [
            ("crypto_keyfile.bin", listing(K, &full, &f[..3])),
            ("crypt", listing(K, &["resume"], &f)),
        ] {
            let dir_mtime = reset();
            let nl = write_l(&format!("new-{what}"), &l);
            let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", lsinitrd(&nl))]);
            let o = run(&script, &b, &r, &tmp);
            assert_eq!(o.status.code(), Some(1), "{what}");
            assert!(err(&o).contains(&format!("has no {what}, which the restored one had")), "{}", err(&o));
            assert!(!conf.exists());
            assert_eq!(mtime(&confd), dir_mtime);
        }
        // What the restored one hadn't, the remade one needn't have.
        reset();
        let ol = write_l("old-bare", &listing(K, &[], &f[..2]));
        let nl = write_l("new-bare", &listing(K, &[], &[]));
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", format!("{NOF}if [ \"$(cat \"$1\")\" = new ]; then cat '{nl}'; else cat '{ol}'; fi"))]);
        let o = run(&script, &b, &r, &tmp);
        assert!(o.status.success(), "{}", err(&o));
        assert_eq!(out(&o), "mocaccino-dracut --rebuild-all\nadd_drivers+=\" xfs \"\n");

        // Not remade (mocaccino-dracut exits 0 and writes nothing).
        reset();
        let b = bin(&[("mocaccino-dracut", md(false)), ("lsinitrd", lsinitrd(&new_full))]);
        let o = run(&script, &b, &r, &tmp);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("wasn't remade"), "{}", err(&o));
        // Its own failure is the step's; the drop-in still goes.
        let dir_mtime = reset();
        let b = bin(&[("mocaccino-dracut", "exit 3".into()), ("lsinitrd", lsinitrd(&new_full))]);
        assert_eq!(run(&script, &b, &r, &tmp).status.code(), Some(3));
        assert!(!conf.exists());
        assert_eq!(mtime(&confd), dir_mtime);
        // No mocaccino-dracut: nothing runs (PATH without it).
        reset();
        let b = bin(&[("lsinitrd", lsinitrd(&new_full))]);
        let o = Command::new("/bin/sh")
            .args(["-c", &script, "sh"])
            .env("R", &r)
            .env("TMPDIR", &tmp)
            .env("PATH", format!("{b}:/bin:/usr/bin"))
            .output()
            .unwrap();
        if !Path::new("/bin/mocaccino-dracut").exists() && !Path::new("/usr/bin/mocaccino-dracut").exists() {
            assert_eq!(o.status.code(), Some(1));
            assert!(err(&o).contains("no mocaccino-dracut"), "{}", err(&o));
        }
        assert_eq!(std::fs::read_to_string(&img).unwrap(), "old");
        // No kernel with an image: nothing to remake, a failure.
        reset();
        std::fs::remove_file(&img).unwrap();
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", lsinitrd(&new_full))]);
        let o = run(&script, &b, &r, &tmp);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("no image of mocaccino-dracut's to remake"), "{}", err(&o));
        assert_eq!(out(&o), "");

        // Two kernels: only the modules modinfo finds for both.
        let k2 = "6.12.60-mocaccino";
        let kname2 = format!("lts-x86_64-{k2}");
        let img2 = r.join(format!("boot/initramfs-{kname2}"));
        reset();
        std::fs::write(r.join(format!("boot/kernel-{kname2}")), "k").unwrap();
        std::fs::write(&img2, "old").unwrap();
        age(&img2);
        let p2 = r.join(format!("usr/lib/modules/{k2}/kernel/fs/ext4/ext4.ko.zst"));
        std::fs::create_dir_all(p2.parent().unwrap()).unwrap();
        std::fs::write(&p2, "").unwrap();
        let ol2 = write_l("old2", &listing(k2, &full, &[&format!("usr/lib/modules/{k2}/kernel/fs/ext4/ext4.ko.zst"), "etc/crypttab", "crypto_keyfile.bin"]));
        let ls2 = format!("{NOF}if [ \"$(cat \"$1\")\" = new ]; then cat '{new_full}'; else case $1 in *lts*) cat '{ol2}' ;; *) cat '{old_l}' ;; esac; fi");
        let both = format!(
            "echo \"mocaccino-dracut $*\"; cat '{c}'; echo new > '{}'; echo new > '{}'",
            img.display(),
            img2.display(),
            c = conf.display()
        );
        // modinfo -k K NAME: xfs in both kernels, ext4 in the LTS one only.
        let modinfo = format!("case \"$2 $3\" in \"{K} xfs\" | \"{k2} xfs\" | \"{k2} ext4\") exit 0 ;; esac; exit 1");
        let b = bin(&[("mocaccino-dracut", both), ("lsinitrd", ls2), ("modinfo", modinfo)]);
        let o = run(&script, &b, &r, &tmp);
        assert!(o.status.success(), "{}", err(&o));
        assert_eq!(out(&o), format!("mocaccino-dracut --rebuild-all\n{keep}"));
        assert!(!conf.exists());

        // Two kernels with different resume= in their images: one drop-in
        // can't keep both, nothing runs.
        reset();
        std::fs::write(&img2, "old").unwrap();
        let ls_res2 = format!(
            "case $1 in -f) case $3 in *lts*) echo resume=UUID=aaaa-0001 ;; *) echo resume=UUID=aaaa-0002 ;; esac; exit 0 ;; esac; case $1 in *lts*) cat '{ol2}' ;; *) cat '{old_l}' ;; esac"
        );
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", ls_res2), ("modinfo", "exit 0".into())]);
        let o = run(&script, &b, &r, &tmp);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("etc/cmdline.d/95resume.conf differ"), "{}", err(&o));
        assert_eq!(out(&o), "");

        // A kernel without an image (the LTS one's image gone): nothing is
        // made for it (no --force) and the step passes; should an image
        // for it appear all the same, the step fails.
        std::fs::remove_file(&img2).unwrap();
        let dir_mtime = reset();
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", lsinitrd(&new_full))]);
        let o = run(&script, &b, &r, &tmp);
        assert!(o.status.success(), "{}", err(&o));
        assert_eq!(out(&o), format!("mocaccino-dracut --rebuild-all\n{keep}"));
        assert!(!img2.exists());
        assert_eq!(mtime(&confd), dir_mtime);
        reset();
        let forced = format!("echo \"mocaccino-dracut $*\"; echo new > '{}'; echo new > '{}'", img.display(), img2.display());
        let b = bin(&[("mocaccino-dracut", forced), ("lsinitrd", lsinitrd(&new_full))]);
        let o = run(&script, &b, &r, &tmp);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains(&format!("{} is new: mocaccino-dracut made an image the restored system hadn't", img2.display())), "{}", err(&o));
        assert!(!err(&o).contains(&format!("{} is new", img.display())), "{}", err(&o));
        std::fs::remove_file(&img2).unwrap();
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);

        // The restored image's 95resume.conf: kept by kernel_cmdline+= in
        // the drop-in, and the remade image must have each word of it on
        // its command line (95resume.conf or 01-default.conf).
        let res = |new95: &str, new01: &str, old95: &str| {
            format!(
                "case $1 in -f) n=; [ \"$(cat \"$3\")\" = new ] && n=1; case $2 in etc/cmdline.d/95resume.conf) if [ -n \"$n\" ]; then printf '%s' '{new95}'; else printf '%s\\n' '{old95}'; fi ;; etc/cmdline.d/01-default.conf) [ -z \"$n\" ] || printf '%s' '{new01}' ;; esac; exit 0 ;; esac; if [ \"$(cat \"$1\")\" = new ]; then cat '{new_full}'; else cat '{old_l}'; fi"
            )
        };
        let resume = "resume=UUID=40c0-5a5a resume_offset=34816";
        let keep_res = format!("{keep}kernel_cmdline+=\" {resume} \"\n");
        let dir_mtime = reset();
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", res("", &format!(" {resume} "), resume))]);
        let o = run(&script, &b, &r, &tmp);
        assert!(o.status.success(), "{}", err(&o));
        assert_eq!(out(&o), format!("mocaccino-dracut --rebuild-all\n{keep_res}"));
        assert!(!conf.exists());
        assert_eq!(mtime(&confd), dir_mtime);
        // In host-only dracut's own 95resume.conf: as good.
        reset();
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", res(&format!("{resume}\n"), "", resume))]);
        assert!(run(&script, &b, &r, &tmp).status.success());
        // Not on the remade image's command line: fails.
        reset();
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", res("resume=UUID=40c0-5a5a", "", resume))]);
        let o = run(&script, &b, &r, &tmp);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("has no resume_offset=34816 on its command line (etc/cmdline.d), which the restored one had"), "{}", err(&o));
        // A 95resume.conf with shell bytes: not put in the drop-in.
        reset();
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", res("", "", "resume=$(reboot)"))]);
        let o = run(&script, &b, &r, &tmp);
        assert_eq!(o.status.code(), Some(1));
        assert!(err(&o).contains("has more than letters, digits, spaces"), "{}", err(&o));
        assert_eq!(out(&o), "");
        assert!(!conf.exists());
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    }

    /// The plan of a system with os-release's ID, on one disk; BOOT is its
    /// dump's `boot`.
    fn plan(id: &str, boot: &str) -> Built {
        // autorewritten
        let dump = format!(
            r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "mocaccinoos"}}, "boot": {boot},
                "storage": {{"disks": [{{"name": "sda", "size_bytes": 1073741824}}]}}}}"#
        );
        let mut layout = Layout::from_json(parse(&dump).unwrap()).unwrap();
        // Only now, since `from_json` refuses the ID of a system that isn't
        // supported.
        layout.v.get_mut("os").unwrap().put("id", id);
        let mapping = Mapping {
            pairs: vec![("sda".into(), "sda".into())],
            ..Mapping::default()
        };
        build(&layout, &Options::new("l.json"), &mapping)
    }

    /// `MocaccinoOS`'s, with one image; INITRAMFS is boot.initramfs's fields.
    fn plan_with(initramfs: &str) -> Built {
        plan(
            "mocaccinoos",
            &format!(
                r#"{{"kernels": {{"installed": [{{"version": "{KNAME}", "initrd_bytes": 9}}]}}, "initramfs": {{{initramfs}}}}}"#
            ),
        )
    }

    fn step(b: &Built) -> Option<&Cmd> {
        let mut steps = b.stage(Stage::Boot).iter();
        steps.find(|c| c.argv.iter().any(|w| w == MOCACCINO_DRACUT))
    }

    fn ours(said: &[String]) -> Vec<&str> {
        let ours = said.iter().filter(|s| s.starts_with("MocaccinoOS: "));
        ours.map(String::as_str).collect()
    }

    const REMADE: &str = "MocaccinoOS: the initramfs is remade by its own mocaccino-dracut (dracut without its systemd modules), under the restored image's name; GRUB's 10_linux pairs it with its kernel";
    const UNREAD: &str = "MocaccinoOS: the dump couldn't read /etc/mocaccino-dracut.conf, which can move or rename mocaccino-dracut's images; bko-holt load remakes them only at its defaults";
    const ARGS: &str = "MocaccinoOS: /etc/mocaccino-dracut.conf sets MOCACCINO_DRACUT_COMMON_ARGS, dracut's arguments; mocaccino-dracut runs with them as the source's did, and each image is checked after";

    /// The plan has no step, this one refusal, and only NOTES.
    fn refused(b: &Built, why: &str, notes: &[&str]) {
        assert_eq!(ours(&b.problems), [why]);
        assert_eq!(ours(&b.notes), notes, "{why}");
        assert!(step(b).is_none(), "{why}");
    }

    /// The files the step looks for in the images: its last arguments.
    fn checked(b: &Built) -> Vec<&str> {
        assert!(ours(&b.problems).is_empty(), "{:?}", b.problems);
        let argv = &step(b).unwrap().argv;
        argv[6..].iter().map(String::as_str).collect()
    }

    /// The whole step, for the images of mocaccino-dracut's names in /boot
    /// itself, in the dump's order.
    #[test]
    fn the_step_and_its_images() {
        // autorewritten
        let b = plan(
            "mocaccinoos",
            r#"{"initramfs": {"mocaccino_dracut": true}, "kernels": {"installed": [
                {"version": "vanilla-x86_64-6.18.65-mocaccino", "initrd_bytes": 0, "dir": null},
                {"version": "in-another-dir-mocaccino", "initrd_bytes": 9, "dir": "/boot/efi"},
                {"version": "without-an-image-mocaccino", "initrd_bytes": null},
                {"version": "nor-has-this-mocaccino"},
                {"version": "x86_64-6.18.65-mocaccino", "initrd_bytes": 9},
                {"version": "vanilla-x86_64-6.18.65-mocaccino.old", "initrd_bytes": 9},
                {"version": null, "initrd_bytes": 9},
                {"version": "lts-x86_64-6.12.60-mocaccino", "initrd_bytes": 9}]}}"#,
        );
        let step = step(&b).unwrap();
        assert_eq!(
            step.argv,
            [
                "chroot",
                "/mnt/bko-target",
                "sh",
                "-c",
                MOCACCINO_DRACUT,
                "sh",
                "/etc/crypttab"
            ]
        );
        assert_eq!(
            step.why.as_deref(),
            Some(
                "MocaccinoOS: /boot/initramfs-vanilla-x86_64-6.18.65-mocaccino, /boot/initramfs-lts-x86_64-6.12.60-mocaccino remade by mocaccino-dracut --rebuild-all (each kernel with an image, under its own type; none made for a kernel without one), as its installer makes it, with each restored image's kernel modules, resume module and resume= kept; each must then be new and hold what the restored one held of dracut's crypt module, /etc/crypttab, and /boot have no new initramfs-*"
            )
        );
        assert_eq!(ours(&b.notes), [REMADE]);
        assert!(ours(&b.problems).is_empty(), "{:?}", b.problems);
    }

    /// One refusal at a time: the program, the images, the conf, the key file.
    #[test]
    fn the_first_refusal_is_the_only_one() {
        // autorewritten
        const BAD: &str = r#""mocaccino_dracut_conf": null, "generator": "dracut", "dracut_key": {"file": "k", "present": true}"#;
        let no_program = "MocaccinoOS: the dump found no /usr/bin/mocaccino-dracut, which makes its initramfs (/boot/initramfs-TYPE-ARCH-K); bko-holt load remakes it with that only";
        let no_image = "MocaccinoOS: no kernel in /boot (kernel-TYPE-ARCH-K, K ending in -mocaccino) has an initramfs-TYPE-ARCH-K, which mocaccino-dracut remakes";
        let bare = |initramfs: &str| {
            plan(
                "mocaccinoos",
                &format!(r#"{{"initramfs": {{{initramfs}}}}}"#),
            )
        };
        refused(
            &bare(&format!(r#""mocaccino_dracut": false, {BAD}"#)),
            no_program,
            &[],
        );
        refused(&bare(BAD), no_image, &[]);
        refused(&plan_with(BAD), UNREAD, &[]);
        // A dump that doesn't say whether the program was there: no refusal.
        assert_eq!(
            checked(&plan_with(r#""mocaccino_dracut": null"#)),
            ["/etc/crypttab"]
        );
    }

    #[test]
    fn the_conf_may_set_dracuts_arguments_only() {
        // autorewritten
        let with = |conf: &str| plan_with(&format!(r#""mocaccino_dracut_conf": {conf}"#));
        for (conf, notes) in [
            ("[]", &[REMADE][..]),
            ("[7]", &[REMADE]),
            (
                r#"["MOCACCINO_DRACUT_COMMON_ARGS", "MOCACCINO_DRACUT_COMMON_ARGS"]"#,
                &[ARGS, REMADE],
            ),
        ] {
            let b = with(conf);
            assert_eq!(checked(&b), ["/etc/crypttab"], "{conf}");
            assert_eq!(ours(&b.notes), notes, "{conf}");
        }
        let sets = "MocaccinoOS: /etc/mocaccino-dracut.conf sets source, MOC_ARCH, MOCACCINO_DRACUT_ARGS (or may: bash sources it), which can move or rename mocaccino-dracut's images and kernels; bko-holt load remakes them, and checks them, only at its defaults (/boot/initramfs-TYPE-ARCH-K beside /boot/kernel-TYPE-ARCH-K, K ending in -mocaccino)";
        // The last is made up: a name that only begins like the one allowed.
        refused(
            &with(
                r#"["source", "MOCACCINO_DRACUT_COMMON_ARGS", "MOC_ARCH", "MOCACCINO_DRACUT_ARGS"]"#,
            ),
            sets,
            &[],
        );
        refused(&with(r#""MOC_ARCH""#), UNREAD, &[]);
    }

    /// The key file is looked for where dracut carries it and it was there at
    /// the dump, by a path that the script takes as it is.
    #[test]
    fn the_key_file_in_the_images() {
        // autorewritten
        let with = |generator: &str, field: &str, file: &str, present: bool| {
            plan_with(&format!(
                r#""mocaccino_dracut_conf": ["MOCACCINO_DRACUT_COMMON_ARGS"], "generator": "{generator}",
                   "{field}": {{"file": {}, "present": {present}}}"#,
                Value::from(file).compact()
            ))
        };
        let dracuts = |file: &str| with("dracut", "dracut_key", file, true);
        for file in ["/k", "/etc/a'b$c{d}\"&;#.bin"] {
            let b = dracuts(file);
            assert_eq!(checked(&b), ["/etc/crypttab", file]);
            let both = format!("dracut's crypt module, /etc/crypttab and {file}, and /boot");
            assert!(
                step(&b).unwrap().why.as_ref().unwrap().contains(&both),
                "{file}"
            );
        }
        assert_eq!(checked(&dracuts("/etc/crypttab")), ["/etc/crypttab"]);
        assert_eq!(
            checked(&with("dracut", "dracut_key", "/no such", false)),
            ["/etc/crypttab"]
        );
        assert_eq!(
            checked(&with("mkinitcpio", "encrypt_key", "/k", true)),
            ["/etc/crypttab"]
        );
        for file in [
            "",
            "/",
            "etc/key",
            "/a b",
            "/a\tb",
            "/a\u{a0}b",
            "/a*",
            "/a?",
            "/[a",
            "/a]",
            "/a|b",
            "/a\\b",
        ] {
            let why = format!(
                "MocaccinoOS: the key file dracut's install_items carries, {file:?}, has white space or one of * ? [ ] | \\ in its path, which the image check after mocaccino-dracut can't take as it is"
            );
            refused(&dracuts(file), &why, &[ARGS]);
        }
    }

    /// The os id alone says it: another system with the same record has no
    /// such step.
    #[test]
    fn another_system_has_no_such_step() {
        // autorewritten
        let boot = format!(
            r#"{{"kernels": {{"installed": [{{"version": "{KNAME}", "initrd_bytes": 9}}]}}, "initramfs": {{"mocaccino_dracut": true}}}}"#
        );
        assert!(step(&plan("mocaccinoos", &boot)).is_some());
        for id in ["gentoo", "mocaccino"] {
            let b = plan(id, &boot);
            assert!(step(&b).is_none(), "{id}");
            assert!(ours(&b.notes).is_empty(), "{id}");
            assert!(ours(&b.problems).is_empty(), "{id}");
        }
    }
}
