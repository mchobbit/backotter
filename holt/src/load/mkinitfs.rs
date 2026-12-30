//! Alpine's mkinitfs on a disk the source didn't have.
//!
//! mkinitfs puts a disk driver in the initramfs only if `features` in
//! /etc/mkinitfs/mkinitfs.conf names it, and setup-disk names `nvme` or `mmc`
//! only when it installs onto such a disk.  So a system restored from a SATA
//! or virtio disk onto an NVMe one stopped in its initramfs, with no root
//! ("Mounting root failed": Q40's alpine324-luks on NVMe).  Onto such a disk
//! the boot stage adds the one word the features lack, then remakes the
//! initramfs (the user's decision, 2026-12-14: the source's own configuration
//! changes only where the restored system couldn't boot without it).
//!
//! What stays: the file is written in place, so its inode, mode, owner,
//! `SELinux` label, ACLs and other xattrs are the restore's, and only the word
//! is new in it.  Its mtime is the edit's, as for every file load edits
//! (`rewrite.rs`): the source's time would claim the source's content.  A file
//! that has the word is not written, so a second run changes nothing.
//!
//! What it edits: a file with one `features="..."` or `features='...'` line,
//! which may be indented, exported or followed by a comment.  Any other (no
//! such line, more than one assignment to `features`, an expansion in it) is
//! left as it is, with a warning, which bko-stick-restore repeats with its
//! result.
//!
//! The kernel command line (`modules=`) is never changed.

use crate::load::commands::Cmd;

/// Remakes every kernel's initramfs, under the name mkinitfs gives it
/// (/boot/initramfs-FLAVOR).
const EACH_KERNEL: &str = "for k in /lib/modules/*; do mkinitfs \"${k##*/}\" || exit; done";

/// Defines `add WORD`: mkinitfs.conf's features name WORD from now on, or a
/// warning says why not.
///
/// The text is shown in the restore plan and is part of its SHA-256.
/// `testvm/test2/tests/test_stick_restore_stacks.py` reads the literals from
/// this file: each stays on a line of its own, indented by four spaces.
const ADD_FEATURE: &str = concat!(
    "f=/etc/mkinitfs/mkinitfs.conf; ",
    // has WORD: the features name it, as mkinitfs reads them: it sources the file.
    "has() { ",
    "case \" $(unset features; . \"$f\" >/dev/null 2>&1; echo $features) \" in *\" $1 \"*) return 0 ;; esac; ",
    "return 1; }; ",
    // cant WORD WHY: the warning.
    "cant() { ",
    "echo \"bko-holt: warning: the disk restored onto needs the mkinitfs feature $1, which $f doesn't name, ",
    "and $2: left as it is; the restored system may not find its root\" >&2; }; ",
    // there WORD: a directory mkinitfs looks in has the feature.  The file may set features_dirs.
    "there() { ",
    "(unset features_dir; features_dirs=/etc/mkinitfs/features.d; . \"$f\" >/dev/null 2>&1; ",
    "for d in $features_dirs; do [ ! -e \"$d/$1.modules\" ] || exit 0; done; exit 1); }; ",
    // The line that can be edited, in double quotes (dq: no expansion or escape in them) or
    // single ones (sq).  \1 is all before the closing quote, \3 all after it: blanks, a comment.
    "s='[[:space:]]'; ",
    "p=\"$s*(export$s+)?features=\"; ",
    "c=\"(($s+#.*)?$s*)\\$\"; ",
    "dq=\"^($p\\\"[^\\\"\\$\\`\\\\\\\\]*)\\\"$c\"; ",
    "sq=\"^($p'[^']*)'$c\"; ",
    "add() { ",
    "[ -f \"$f\" ] || { cant \"$1\" \"that file isn't there\"; return; }; ",
    "has \"$1\" && return; ",
    "there \"$1\" || { cant \"$1\" \"this mkinitfs has no such feature\"; return; }; ",
    // One assignment outside comments, of any form, and one that can be edited.
    "[ \"$(grep -cE '^([^#]*[^#_[:alnum:]])?features[+]?=' \"$f\")\" = 1 ] && ",
    "[ \"$(grep -cE -e \"$dq\" -e \"$sq\" \"$f\")\" = 1 ] || ",
    "{ cant \"$1\" \"it has no single features=\\\"...\\\" line to add it to safely\"; return; }; ",
    // The x keeps the file's last newlines, which $() would drop.
    "old=$(cat \"$f\"; echo x); ",
    "new=$(sed -E -e \"s/$dq/\\1 $1\\\"\\3/\" -e \"s/$sq/\\1 $1'\\3/\" \"$f\"; echo x); ",
    "if printf %s \"${new%x}\" >\"$f\" && has \"$1\"; then ",
    "echo \"bko-holt: warning: $f's features had no $1, which the disk restored onto needs: added\" >&2; ",
    // The word has no effect (the line isn't reached, or something later undoes it), or the
    // write failed: the old text again.
    "else printf %s \"${old%x}\" >\"$f\"; cant \"$1\" \"adding it failed\"; fi; }; ",
);

/// The script that names FEATURES in mkinitfs.conf, then remakes every
/// kernel's initramfs.
pub(crate) fn script(features: &[&str]) -> String {
    if features.is_empty() {
        return EACH_KERNEL.into();
    }
    let adds: String = features
        .iter()
        .map(|word| ["add ", word, "; "].concat())
        .collect();
    format!("{ADD_FEATURE}{adds}{EACH_KERNEL}")
}

/// The features that the disks TARGETS (kernel names) need beyond the ones
/// every Alpine has (setup-disk's ata, scsi, usb, virtio).
pub(crate) fn features_of<'a>(targets: impl Iterator<Item = &'a str>) -> Vec<&'static str> {
    let targets: Vec<&str> = targets.collect();
    [("nvme", "nvme"), ("mmcblk", "mmc")]
        .into_iter()
        .filter(|(disk, _)| targets.iter().any(|t| t.starts_with(disk)))
        .map(|(_, feature)| feature)
        .collect()
}

/// The boot stage's step, in the chroot at T: every initramfs remade, with
/// FEATURES.  It warns of each word that it adds to mkinitfs.conf, and of each
/// that it can't add.
pub(crate) fn initramfs(t: &str, features: &[&str]) -> Cmd {
    // autorewritten
    let step = Cmd::new(&["chroot", t, "sh", "-c", &script(features)]);
    if features.is_empty() {
        return step;
    }
    let words = features.join(" and ");
    step.why(format!(
        "{words} added to /etc/mkinitfs/mkinitfs.conf's features if it isn't there: a disk restored onto needs it"
    ))
    .warns()
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};

    const STOCK: &str = "features=\"ata base ide scsi usb virtio ext4 lvm cryptsetup cryptkey\"\n";

    #[test]
    fn features_only_for_nvme_and_mmc() {
        let f = |t: &[&str]| features_of(t.iter().copied());
        assert!(f(&["sda", "vdb", "xvda", "md0"]).is_empty());
        assert!(f(&[]).is_empty());
        assert_eq!(f(&["sda", "nvme0n1", "nvme1n1"]), ["nvme"]);
        assert_eq!(f(&["mmcblk0"]), ["mmc"]);
        assert_eq!(f(&["mmcblk0", "nvme0n1"]), ["nvme", "mmc"]);
        // Nothing to add: the step as it always was, byte for byte.
        assert_eq!(script(&[]), EACH_KERNEL);
        let c = initramfs("/t", &[]);
        assert_eq!(c.argv, ["chroot", "/t", "sh", "-c", EACH_KERNEL]);
        assert!(c.why.is_none() && !c.warns);
        let c = initramfs("/t", &["nvme"]);
        assert!(c.argv[4].ends_with(EACH_KERNEL) && c.why.is_some() && c.warns);
        // It leaves the kernel command line alone.
        assert!(!c.argv[4].contains("modules=") && !c.argv[4].contains("grub"));
    }

    struct Root {
        dir: crate::testutil::TempDir,
    }

    impl Root {
        /// A tree with CONF, features.d/nvme.modules and mmc.modules, two
        /// kernels, and a mkinitfs that prints its argument and the features.
        fn new(name: &str, conf: Option<&str>) -> Self {
            let dir = crate::testutil::TempDir::new(name);
            let r = dir.path();
            for d in [
                "etc/mkinitfs/features.d",
                "lib/modules/6.1-lts",
                "lib/modules/6.2-virt",
                "bin",
            ] {
                std::fs::create_dir_all(r.join(d)).unwrap();
            }
            for w in ["nvme", "mmc"] {
                std::fs::write(
                    r.join(format!("etc/mkinitfs/features.d/{w}.modules")),
                    "x\n",
                )
                .unwrap();
            }
            if let Some(c) = conf {
                std::fs::write(r.join("etc/mkinitfs/mkinitfs.conf"), c).unwrap();
            }
            Self { dir }
        }

        fn conf(&self) -> PathBuf {
            self.dir.path().join("etc/mkinitfs/mkinitfs.conf")
        }

        fn read(&self) -> String {
            std::fs::read_to_string(self.conf()).unwrap()
        }

        /// The script on this tree in SH: (stdout, stderr).
        fn run(&self, sh: &[&str], features: &[&str]) -> (String, String) {
            let r = self.dir.path().to_string_lossy().into_owned();
            let s = script(features)
                .replace("/etc/mkinitfs/", &format!("{r}/etc/mkinitfs/"))
                .replace("/lib/modules/", &format!("{r}/lib/modules/"));
            // A function, not a file: nothing just written is executed.
            let s = format!(
                "mkinitfs() {{ (c={r}/etc/mkinitfs/mkinitfs.conf; [ ! -e \"$c\" ] || . \"$c\"; echo \"$1:\" $features); }}; {s}"
            );
            let o = std::process::Command::new(sh[0])
                .args(&sh[1..])
                .args(["-c", &s])
                .env("features", "nvme mmc from the environment")
                .output()
                .unwrap();
            assert!(o.status.success(), "{sh:?}: {o:?}");
            (
                String::from_utf8(o.stdout).unwrap(),
                String::from_utf8(o.stderr).unwrap(),
            )
        }
    }

    fn shells() -> Vec<Vec<&'static str>> {
        [vec!["/bin/sh"], vec!["bash"], vec!["busybox", "sh"]]
            .into_iter()
            .filter(|s| {
                std::process::Command::new(s[0])
                    .args(&s[1..])
                    .args(["-c", "true"])
                    .output()
                    .is_ok_and(|o| o.status.success())
            })
            .collect()
    }

    fn age(p: &Path) {
        std::fs::File::options()
            .write(true)
            .open(p)
            .unwrap()
            .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000))
            .unwrap();
    }

    #[test]
    fn the_missing_word_is_added_in_place() {
        for sh in shells() {
            // Other lines, comments that name features and the last line's
            // missing newline stay as they are.
            let conf = format!("# features=\"old\"\n{STOCK}disable_trigger=no");
            let r = Root::new("mkinitfs-add", Some(&conf));
            std::fs::set_permissions(r.conf(), std::fs::Permissions::from_mode(0o640)).unwrap();
            age(&r.conf());
            let was = std::fs::metadata(r.conf()).unwrap();
            let (out, err) = r.run(&sh, &["nvme"]);
            assert_eq!(
                r.read(),
                conf.replace("cryptkey\"", "cryptkey nvme\""),
                "{sh:?}"
            );
            let now = std::fs::metadata(r.conf()).unwrap();
            assert_eq!(
                (now.ino(), now.mode(), now.uid(), now.gid()),
                (was.ino(), was.mode(), was.uid(), was.gid())
            );
            assert!(now.mtime() > was.mtime(), "the edit's own time");
            assert!(
                err.lines().count() == 1
                    && err.contains("warning:")
                    && err.contains("had no nvme")
                    && err.contains(": added"),
                "{err}"
            );
            // Every kernel's image is made after the edit.
            assert_eq!(out.lines().count(), 2, "{out}");
            assert!(out.lines().all(|l| l.ends_with(" cryptkey nvme")), "{out}");
            // Again: nothing written, nothing said.
            age(&r.conf());
            let before = (r.read(), std::fs::metadata(r.conf()).unwrap().mtime());
            let (_, err) = r.run(&sh, &["nvme"]);
            assert_eq!(
                (r.read(), std::fs::metadata(r.conf()).unwrap().mtime()),
                before
            );
            assert!(err.is_empty(), "{err}");
            // Both kinds of disk: each lacking one.
            let (_, err) = r.run(&sh, &["nvme", "mmc"]);
            assert!(r.read().contains(" cryptkey nvme mmc\""), "{}", r.read());
            assert!(
                err.lines().count() == 1 && err.contains("had no mmc"),
                "{err}"
            );
        }
    }

    #[test]
    fn a_file_that_needs_nothing_is_not_written() {
        for sh in shells() {
            for conf in [
                "features=\"ata base nvme ext4\"\n",
                "features='nvme'\n",
                "features=\"ata\n  nvme\text4\"\n",
                "features=\"ata base\"\nfeatures=\"$features nvme\"\n",
            ] {
                let r = Root::new("mkinitfs-has", Some(conf));
                age(&r.conf());
                let (_, err) = r.run(&sh, &["nvme"]);
                assert_eq!(r.read(), conf);
                assert_eq!(std::fs::metadata(r.conf()).unwrap().mtime(), 1_000_000_000);
                assert!(err.is_empty(), "{sh:?} {conf}: {err}");
            }
            // Not an NVMe target: the file isn't even looked at.
            let r = Root::new("mkinitfs-sata", Some(STOCK));
            age(&r.conf());
            let (out, err) = r.run(&sh, &[]);
            assert_eq!((r.read().as_str(), err.as_str()), (STOCK, ""));
            assert_eq!(std::fs::metadata(r.conf()).unwrap().mtime(), 1_000_000_000);
            assert_eq!(out.lines().count(), 2);
        }
    }

    #[test]
    fn other_ways_to_write_the_line() {
        for sh in shells() {
            for (conf, want) in [
                // A word that only contains the name isn't the name.
                (
                    "features='ata nvme-tcp'\n",
                    "features='ata nvme-tcp nvme'\n",
                ),
                (
                    "features=\"ata\" # my disks: features=\"x\"\n",
                    "features=\"ata nvme\" # my disks: features=\"x\"\n",
                ),
                (
                    "export features='ata'\t#x",
                    "export features='ata nvme'\t#x",
                ),
                (
                    "if true; then\n\t features=\"ata\"  \nfi\n",
                    "if true; then\n\t features=\"ata nvme\"  \nfi\n",
                ),
                (
                    "disable_features=\"a\"\n  # features='b'\nfeatures=\"ata\"\nkmod_features='c'\n",
                    "disable_features=\"a\"\n  # features='b'\nfeatures=\"ata nvme\"\nkmod_features='c'\n",
                ),
                ("features=\"\"\n", "features=\" nvme\"\n"),
            ] {
                let r = Root::new("mkinitfs-forms", Some(conf));
                let (out, err) = r.run(&sh, &["nvme"]);
                assert_eq!(r.read(), want, "{sh:?}: {err}");
                assert!(err.lines().count() == 1 && err.contains(": added"), "{err}");
                assert_eq!(
                    out.lines().filter(|l| l.ends_with(" nvme")).count(),
                    2,
                    "{out}"
                );
            }
        }
    }

    #[test]
    fn the_files_features_dirs_are_looked_in() {
        for sh in shells() {
            let r = Root::new("mkinitfs-dirs", None);
            let d = r.dir.path().to_string_lossy().into_owned();
            std::fs::create_dir_all(r.dir.path().join("own")).unwrap();
            std::fs::rename(
                r.dir.path().join("etc/mkinitfs/features.d/nvme.modules"),
                r.dir.path().join("own/nvme.modules"),
            )
            .unwrap();
            // In a directory the file adds to mkinitfs's own.
            let conf = format!("features_dirs=\"$features_dirs {d}/own\"\nfeatures=\"ata\"\n");
            std::fs::write(r.conf(), &conf).unwrap();
            let (_, err) = r.run(&sh, &["nvme"]);
            assert_eq!(r.read(), conf.replace("ata", "ata nvme"), "{err}");
            // Not in the only one it names.
            let conf = format!("features_dirs={d}/own\nfeatures=\"ata\"\n");
            std::fs::write(r.conf(), &conf).unwrap();
            let (_, err) = r.run(&sh, &["mmc"]);
            assert_eq!(r.read(), conf);
            assert!(err.contains("has no such feature"), "{err}");
        }
    }

    #[test]
    fn a_file_it_cannot_edit_is_left_with_a_warning() {
        for sh in shells() {
            for conf in [
                "features=\"ata 'x'\n\"\n",
                "if true; then features=\"ata\"; fi\n",
                "features='ata'#x\n",
                "features=\"ata\"\nexport features='ata ext4'\n",
                "features=\"ata $extra\"\n",
                "features=\"ata\"\nfeatures=\"$features ext4\"\n",
                "features=\"ata\n  ext4\"\n",
                "features=\"ata `echo x`\"\n",
                "features=ata\n",
                "# features=\"ata\"\n",
                "",
            ] {
                let r = Root::new("mkinitfs-cant", Some(conf));
                age(&r.conf());
                let (out, err) = r.run(&sh, &["nvme"]);
                assert_eq!(r.read(), conf, "{sh:?}");
                assert_eq!(std::fs::metadata(r.conf()).unwrap().mtime(), 1_000_000_000);
                assert!(
                    err.lines().count() == 1
                        && err.contains("warning:")
                        && err.contains("left as it is"),
                    "{sh:?} {conf}: {err}"
                );
                // The images are remade all the same.
                assert_eq!(out.lines().count(), 2, "{out}");
            }
            // No such feature in this mkinitfs; no configuration at all.
            let r = Root::new("mkinitfs-nofeature", Some(STOCK));
            std::fs::remove_file(r.dir.path().join("etc/mkinitfs/features.d/nvme.modules"))
                .unwrap();
            let (_, err) = r.run(&sh, &["nvme"]);
            assert_eq!(r.read(), STOCK);
            assert!(err.contains("has no such feature"), "{err}");
            let r = Root::new("mkinitfs-noconf", None);
            let (_, err) = r.run(&sh, &["nvme"]);
            assert!(!r.conf().exists());
            assert!(err.contains("isn't there"), "{err}");
        }
    }
}
