//! `load` for `MocaccinoOS` (docs/design/mocaccino.md, "bko-holt"): its
//! boot stage is Linux's (crypttab's and `install_items`' key files, GRUB,
//! the boot entries) but for the initramfs, which
//! `mocaccino-dracut --rebuild-all --force` remakes under `MocaccinoOS`'s own name,
//! `/boot/initramfs-TYPE-ARCH-K` (`MOCACCINO_DRACUT`), never the
//! `/boot/initramfs-K.img` Gentoo's arm (`gentoo_initramfs`) would make:
//! `MocaccinoOS` has /etc/gentoo-release, but its os id wins.
//!
//! GRUB needs nothing of its own here: format keeps the LUKS UUID that the
//! GRUB image's `cryptomount -u` and `rd.luks.uuid=` name, the UEFI arm runs
//! grub-install into the NVRAM entry's directory (`EFI/Mocaccino_Linux`,
//! `bootloader_id`) with `GRUB_ENABLE_CRYPTODISK=y` as restored, renews the
//! fallback copy the dump saw (`EFI/boot/bootx64.efi`), remakes grub.cfg,
//! and makes the boot entry again (`efi_entries`).

use super::commands::{Builder, Cmd, MOCACCINO_DRACUT};
use crate::json::Value;

impl Builder<'_> {
    /// Whether the source is `MocaccinoOS` (os-release's `ID=mocaccinoos`).
    pub(crate) fn is_mocaccino(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("mocaccinoos")
    }

    /// `MocaccinoOS`'s initramfs step: `MOCACCINO_DRACUT` in the chroot, for
    /// the kernels in /boot with an image (`kernel-TYPE-ARCH-K` and
    /// `initramfs-TYPE-ARCH-K`, K ending in `-mocaccino`), checking after
    /// that each remade image still has dracut's crypt module, etc/crypttab
    /// and the key file dracut's `install_items` carries
    /// (`boot.initramfs.dracut_key`), each as the restored one had it.
    /// Refused at plan time when the dump found no mocaccino-dracut or no
    /// such image.
    pub(crate) fn mocaccino_initramfs(&mut self, t: &str) -> Vec<Cmd> {
        if self.layout.v.at(&["boot", "initramfs", "mocaccino_dracut"]) == Some(&Value::Bool(false)) {
            self.problems.push(format!("MocaccinoOS: the dump found no {}, which makes its initramfs (/boot/initramfs-TYPE-ARCH-K); bko-holt load remakes it with that only", crate::boot::MOCACCINO_DRACUT));
            return Vec::new();
        }
        let images: Vec<String> = self
            .layout
            .arr(&["boot", "kernels", "installed"])
            .iter()
            .filter(|k| k.get("dir").is_none_or(Value::is_null) && k.get("initrd_bytes").is_some_and(|b| !b.is_null()))
            .filter_map(|k| k.get("version").and_then(Value::as_str))
            .filter(|v| v.ends_with("-mocaccino") && v.matches('-').count() >= 3)
            .map(|v| format!("/boot/initramfs-{v}"))
            .collect();
        if images.is_empty() {
            self.problems.push("MocaccinoOS: no kernel in /boot (kernel-TYPE-ARCH-K, K ending in -mocaccino) has an initramfs-TYPE-ARCH-K, which mocaccino-dracut remakes".into());
            return Vec::new();
        }
        let mut paths = vec!["/etc/crypttab".to_string()];
        if let Some((file, _, _, true)) = self.layout.encrypt_hook_key() {
            if file.len() > 1 && file.starts_with('/') && !file.contains(char::is_whitespace) && !paths.contains(&file) {
                paths.push(file);
            }
        }
        self.notes.push("MocaccinoOS: the initramfs is remade by its own mocaccino-dracut (dracut without its systemd modules), under the restored image's name; GRUB's 10_linux pairs it with its kernel".into());
        let mut argv: Vec<&str> = vec!["chroot", t, "sh", "-c", MOCACCINO_DRACUT, "sh"];
        argv.extend(paths.iter().map(String::as_str));
        vec![Cmd::new(&argv).why(format!(
            "MocaccinoOS: {} remade by mocaccino-dracut --rebuild-all --force, as its installer makes it, with each restored image's kernel modules and resume module kept; each must then be new and hold what the restored one held of dracut's crypt module, {}",
            images.join(", "),
            paths.join(" and ")
        ))]
    }
}

#[cfg(test)]
mod tests {
    use super::MOCACCINO_DRACUT;
    use std::path::Path;
    use std::process::{Command, Output, Stdio};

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
        let lsinitrd = |new: &str| format!("if [ \"$(cat \"$1\")\" = new ]; then cat '{new}'; else cat '{old_l}'; fi");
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
        assert_eq!(out(&o), format!("mocaccino-dracut --rebuild-all --force\n{keep}"));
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
        let b = bin(&[("mocaccino-dracut", md(true)), ("lsinitrd", format!("if [ \"$(cat \"$1\")\" = new ]; then cat '{nl}'; else cat '{ol}'; fi"))]);
        let o = run(&script, &b, &r, &tmp);
        assert!(o.status.success(), "{}", err(&o));
        assert_eq!(out(&o), "mocaccino-dracut --rebuild-all --force\nadd_drivers+=\" xfs \"\n");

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
        let ls2 = format!("if [ \"$(cat \"$1\")\" = new ]; then cat '{new_full}'; else case $1 in *lts*) cat '{ol2}' ;; *) cat '{old_l}' ;; esac; fi");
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
        assert_eq!(out(&o), format!("mocaccino-dracut --rebuild-all --force\n{keep}"));
        assert!(!conf.exists());
    }
}
