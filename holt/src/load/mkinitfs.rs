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
    use crate::testutil::TempDir;
    use std::fs::{self, Metadata, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::{Duration, UNIX_EPOCH};

    /// The scripts run in an empty folder of a tree of their own, whose paths
    /// are these.  CONF stands in for /etc/mkinitfs/mkinitfs.conf; the blanks
    /// in it are there to find a missing quote.
    const CONF: &str = "../etc/mkinitfs/the  file.conf";
    const FEATURES_D: &str = "../etc/mkinitfs/features.d";
    const MODULES: &str = "../lib/modules/";
    const OWN: &str = "../own";

    /// The tree's kernels, in the order their images are made.
    const KERNELS: [&str; 2] = ["6.1-lts", "6.2  virt"];

    /// The mkinitfs of the runs: it sources the file as the real one does, and
    /// prints the kernel it is asked for and the features.
    const MKINITFS: &str = "mkinitfs() { (unset features; [ ! -f \"$CONF\" ] || . \"$CONF\" >/dev/null 2>&1; echo \"$1: $(echo $features)\"); }; ";

    /// The mtime, in seconds, of a file that no run has written yet.
    const OLD: i64 = 1_000_000_000;

    const NOT_THERE: &str = "that file isn't there";
    const NO_FEATURE: &str = "this mkinitfs has no such feature";
    const NO_LINE: &str = "it has no single features=\"...\" line to add it to safely";
    const FAILED: &str = "adding it failed";

    /// The line that says WORD was added.
    fn added(word: &str) -> String {
        format!(
            "bko-holt: warning: {CONF}'s features had no {word}, which the disk restored onto needs: added\n"
        )
    }

    /// The line that says WORD couldn't be added, and WHY.
    fn cant(word: &str, why: &str) -> String {
        format!(
            "bko-holt: warning: the disk restored onto needs the mkinitfs feature {word}, which {CONF} doesn't name, and {why}: left as it is; the restored system may not find its root\n"
        )
    }

    #[derive(Clone, Copy, Debug)]
    struct Shell {
        argv: &'static [&'static str],
        /// What it runs before the script.
        first: &'static str,
    }

    impl Shell {
        /// The command that runs TEXT.
        fn command(self, text: &str) -> Command {
            let mut c = Command::new(self.argv[0]);
            c.args(&self.argv[1..]).args(["-c", text]);
            c
        }
    }

    /// The shells installed here.  busybox's runs its own grep and sed, as
    /// Alpine's does.
    fn shells() -> Vec<Shell> {
        // autorewritten
        let plain = |argv| Shell { argv, first: "" };
        let busybox = Shell {
            argv: &["busybox", "sh"],
            first: "grep() { busybox grep \"$@\"; }; sed() { busybox sed \"$@\"; }; ",
        };
        let works = |shell: &Shell| {
            let ran = shell.command("true").output();
            ran.is_ok_and(|o| o.status.success())
        };
        [plain(&["/bin/sh"]), plain(&["bash"]), busybox]
            .into_iter()
            .filter(works)
            .collect()
    }

    /// What a run gave.
    #[derive(Debug, PartialEq)]
    struct Ran {
        status: i32,
        out: String,
        err: String,
    }

    /// A run that made every kernel's image, with FEATURES in the file, and
    /// said SAID.
    fn made(features: &str, said: &str) -> Ran {
        Ran {
            status: 0,
            out: KERNELS.map(|k| format!("{k}: {features}\n")).concat(),
            err: said.into(),
        }
    }

    struct Tree(TempDir);

    impl Tree {
        /// The two KERNELS, the features `nvme` and `mmc`, and a file that
        /// holds TEXT, last written at OLD.
        fn new(text: &str) -> Self {
            let tree = Self::without_conf();
            fs::write(tree.path(CONF), text).unwrap();
            tree.age();
            tree
        }

        fn without_conf() -> Self {
            // autorewritten
            let tree = Self(TempDir::new("mkinitfs"));
            fs::create_dir(tree.cwd()).unwrap();
            for kernel in KERNELS {
                fs::create_dir_all(tree.path(MODULES).join(kernel)).unwrap();
            }
            fs::create_dir_all(tree.path(FEATURES_D)).unwrap();
            // The .modules file makes the feature: without it, nvme.files
            // doesn't.
            for file in ["nvme.modules", "nvme.files", "mmc.modules"] {
                fs::write(tree.path(FEATURES_D).join(file), "").unwrap();
            }
            tree
        }

        fn cwd(&self) -> PathBuf {
            self.0.path().join("cwd")
        }

        fn path(&self, p: &str) -> PathBuf {
            self.cwd().join(p)
        }

        fn age(&self) {
            let conf = fs::File::options().write(true).open(self.path(CONF));
            let old = UNIX_EPOCH + Duration::from_secs(OLD.unsigned_abs());
            conf.unwrap().set_modified(old).unwrap();
        }

        fn text(&self) -> String {
            fs::read_to_string(self.path(CONF)).unwrap()
        }

        fn stat(&self) -> Metadata {
            fs::metadata(self.path(CONF)).unwrap()
        }

        /// The script for FEATURES in SHELL, with this MKINITFS.
        fn run_with(&self, mkinitfs: &str, shell: Shell, features: &[&str]) -> Ran {
            // autorewritten
            let script = script(features)
                .replace("/etc/mkinitfs/mkinitfs.conf", "$CONF")
                .replace("/etc/mkinitfs/features.d", FEATURES_D)
                .replace("/lib/modules/", MODULES);
            let o = shell
                .command(&format!("{}{mkinitfs}{script}", shell.first))
                .current_dir(self.cwd())
                .env("CONF", CONF)
                // Only what the file sets counts, not the caller's environment.
                .env("features", "nvme mmc")
                .env("features_dir", OWN)
                .env("features_dirs", OWN)
                .output()
                .unwrap();
            let strays = fs::read_dir(self.cwd()).unwrap().count();
            assert_eq!(strays, 0, "files made in the current directory");
            Ran {
                status: o.status.code().unwrap(),
                out: String::from_utf8(o.stdout).unwrap(),
                err: String::from_utf8(o.stderr).unwrap(),
            }
        }

        fn run(&self, shell: Shell, features: &[&str]) -> Ran {
            self.run_with(MKINITFS, shell, features)
        }

        /// A run for `nvme` that leaves the file alone and says SAID; the
        /// images are made all the same.
        fn stays(&self, shell: Shell, said: &str) {
            let text = self.text();
            let Ran { status, out, err } = self.run(shell, &["nvme"]);
            assert_eq!((status, err.as_str()), (0, said), "{shell:?}: {text}");
            assert_eq!(self.text(), text, "{shell:?}");
            assert_eq!(self.stat().mtime(), OLD, "written, {shell:?}: {text}");
            let made = out.lines().filter_map(|l| Some(l.split_once(':')?.0));
            assert!(made.eq(KERNELS), "{shell:?}: {text}: {out}");
        }
    }

    #[test]
    fn features_only_for_nvme_and_mmc() {
        let f = |t: &[&str]| features_of(t.iter().copied());
        assert!(f(&[]).is_empty());
        assert!(f(&["sda", "vdb", "xvda", "md0", "dm-nvme-mmcblk"]).is_empty());
        assert!(f(&["nvm0", "NVME0n1", "mmc0", "mmcbl0", "MMCBLK0"]).is_empty());
        assert_eq!(f(&["sda", "nvme2n1", "nvme1n1"]), ["nvme"]);
        assert_eq!(f(&["mmcblk1", "vda"]), ["mmc"]);
        assert_eq!(f(&["mmcblk0", "nvme0n1"]), ["nvme", "mmc"]);
    }

    #[test]
    fn the_step_says_what_it_adds() {
        // autorewritten
        let step = |script: &str| Cmd::new(&["chroot", "/t", "sh", "-c", script]);
        // Nothing to add: the plain loop, and no reason to give.
        assert_eq!(script(&[]), EACH_KERNEL);
        assert_eq!(initramfs("/t", &[]), step(EACH_KERNEL));

        for (features, words) in [
            (&["nvme"][..], "nvme"),
            (&["nvme", "mmc"][..], "nvme and mmc"),
        ] {
            let script = script(features);
            // It leaves the kernel command line alone.
            assert!(!script.contains("modules=") && !script.contains("grub"));
            let why = format!(
                "{words} added to /etc/mkinitfs/mkinitfs.conf's features if it isn't there: a disk restored onto needs it"
            );
            assert_eq!(initramfs("/t", features), step(&script).why(why).warns());
        }
    }

    #[test]
    fn the_missing_word_is_added_in_place() {
        // autorewritten
        for shell in shells() {
            // Other lines, a comment that names features, and the last line's
            // missing newline stay as they are.
            let old = "# features=\"old\"\nfeatures=\"ata base  ext4\"\n\n x='a  b'";
            let tree = Tree::new(old);
            fs::set_permissions(tree.path(CONF), Permissions::from_mode(0o640)).unwrap();
            let was = tree.stat();
            assert_eq!(
                tree.run(shell, &["nvme"]),
                made("ata base ext4 nvme", &added("nvme")),
                "{shell:?}"
            );
            let new = old.replace("ext4\"", "ext4 nvme\"");
            assert_eq!(tree.text(), new, "{shell:?}");
            let now = tree.stat();
            assert_eq!(
                (now.ino(), now.mode(), now.uid(), now.gid()),
                (was.ino(), was.mode(), was.uid(), was.gid())
            );
            assert!(now.mtime() > OLD, "the edit's own time");
            // Beside it only features.d, as before.
            let beside = fs::read_dir(tree.path(CONF).parent().unwrap());
            assert_eq!(beside.unwrap().count(), 2, "{shell:?}");

            // Again: nothing written, nothing said.
            tree.age();
            tree.stays(shell, "");

            // Both kinds of disk, one word there already.
            assert_eq!(
                tree.run(shell, &["nvme", "mmc"]),
                made("ata base ext4 nvme mmc", &added("mmc")),
                "{shell:?}"
            );
            assert_eq!(tree.text(), new.replace("nvme", "nvme mmc"));
        }
    }

    #[test]
    fn each_word_is_added_or_not_by_itself() {
        // autorewritten
        for shell in shells() {
            let tree = Tree::new("features='ata'\n\n");
            assert_eq!(
                tree.run(shell, &["nvme", "mmc"]),
                made("ata nvme mmc", &(added("nvme") + &added("mmc"))),
                "{shell:?}"
            );
            assert_eq!(tree.text(), "features='ata nvme mmc'\n\n");

            let tree = Tree::new("features='ata'\n");
            fs::remove_file(tree.path(FEATURES_D).join("nvme.modules")).unwrap();
            assert_eq!(
                tree.run(shell, &["nvme", "mmc"]),
                made("ata mmc", &(cant("nvme", NO_FEATURE) + &added("mmc"))),
                "{shell:?}"
            );
            assert_eq!(tree.text(), "features='ata mmc'\n");
        }
    }

    #[test]
    fn a_file_that_needs_nothing_is_not_written() {
        // autorewritten
        for shell in shells() {
            for conf in [
                "features=\"ata base nvme ext4\"\n",
                "features='nvme'\n",
                "features=nvme\n",
                "features=\"ata\n  nvme\text4\"\n",
                "features=\"ata base\"\nfeatures=\"$features nvme\"\n",
            ] {
                let tree = Tree::new(conf);
                tree.stays(shell, "");
                // Whether mkinitfs has the feature is then not asked.
                fs::remove_dir_all(tree.path(FEATURES_D)).unwrap();
                tree.stays(shell, "");
            }
            // No such disk: the file isn't even looked at.
            let tree = Tree::new("features=\"ata\"\n");
            assert_eq!(tree.run(shell, &[]), made("ata", ""), "{shell:?}");
            assert_eq!(tree.stat().mtime(), OLD);
        }
    }

    #[test]
    fn other_ways_to_write_the_line() {
        // autorewritten
        for shell in shells() {
            // What is before the added word, and after it.
            for (before, after) in [
                ("features=\"", "\"\n"),
                ("features='", "'\n"),
                // A word that only contains the name isn't the name.
                ("features='ata nvme-tcp my-nvme", "'\n"),
                ("features=\"ata", "\" # my disks: features=\"x\"\n"),
                ("features='ata", "'\t# my disks: features='x'\n"),
                ("features=\"ata", "\"  #\n"),
                (" features='ata", "' \t\n"),
                ("export features='ata", "'\t#x"),
                ("\texport \t features=\"ata", "\"\n"),
                ("if true; then\n\t features=\"ata", "\"  \nfi\n"),
                // The shell expands nothing in single quotes.
                ("features='ata $x `y` \"z\"", "'\n"),
                ("features=\"ata 'x'", "\"\n"),
                // Text that printf or sed would change, were it a format or a
                // replacement.
                ("# 100%s \\n \\\\ & /\nfeatures=\"ata", "\"\n"),
                // What looks like the line and isn't.
                (
                    "disable_features=\"a\"\n  # features='b'\n#features='c'\nfeatures=\"ata",
                    "\"\nmy2features='d'\nexportfeatures='e'\nFEATURES='f'\nx=1 # features='g'\n",
                ),
                // What the file itself prints is no feature, and isn't shown.
                ("echo ' nvme '; echo ' nvme ' >&2\nfeatures=\"ata", "\"\n"),
            ] {
                let tree = Tree::new(&format!("{before}{after}"));
                let Ran { status, out, err } = tree.run(shell, &["nvme"]);
                assert_eq!((status, err), (0, added("nvme")), "{shell:?}: {before}");
                assert_eq!(tree.text(), format!("{before} nvme{after}"), "{shell:?}");
                assert_eq!(out.lines().count(), KERNELS.len(), "{out}");
                assert!(out.lines().all(|l| l.ends_with(" nvme")), "{out}");
            }
        }
    }

    #[test]
    fn the_files_features_dirs_are_looked_in() {
        // autorewritten
        for shell in shells() {
            for (dirs, has) in [
                ("\"$features_dirs ../own\"", true),
                ("\"../own $features_dirs\"", true),
                (OWN, true),
                (FEATURES_D, false),
                // Set by nobody but the environment.
                ("\"$features_dir\"", false),
            ] {
                let conf = format!("features_dirs={dirs}\nfeatures=\"ata\"\n");
                let tree = Tree::new(&conf);
                fs::create_dir(tree.path(OWN)).unwrap();
                fs::rename(
                    tree.path(FEATURES_D).join("nvme.modules"),
                    tree.path(OWN).join("nvme.modules"),
                )
                .unwrap();
                if has {
                    let ran = tree.run(shell, &["nvme"]);
                    assert_eq!(ran, made("ata nvme", &added("nvme")), "{dirs}");
                    assert_eq!(tree.text(), conf.replace("ata", "ata nvme"));
                } else {
                    tree.stays(shell, &cant("nvme", NO_FEATURE));
                }
            }
        }
    }

    #[test]
    fn a_file_it_cannot_edit_is_left_with_a_warning() {
        // autorewritten
        for shell in shells() {
            for conf in [
                // No such line.
                "",
                "# features=\"ata\"\n",
                "features=ata\n",
                "features+=\"ata\"\n",
                // One over several lines.
                "features=\"ata\n  ext4\"\n",
                "features=\"ata 'x'\n\"\n",
                // More on the line than the one assignment.
                "if true; then features=\"ata\"; fi\n",
                "x=1; features=\"ata\"\n",
                "x=1; features='ata'\n",
                "features=\"ata\"; x=1\n",
                "features=\"ata\" x=1\n",
                "features=\"ata\"#x\n",
                "features='ata'#x\n",
                "features=\"ata\"\" ext4\"\n",
                "features='ata'' ext4'\n",
                // More than one assignment.
                "features=\"ata\"\nexport features='ata ext4'\n",
                "features=\"ata\"\nfeatures=\"$features ext4\"\n",
                "features=\"ata\"\nfeatures+=\" ext4\"\n",
                "features=\"ata\"\nx=1;features=ata\n",
                // Something the shell expands.
                "features=\"ata $extra\"\n",
                "features=\"ata `echo x`\"\n",
                "features=\"ata ext\\4\"\n",
            ] {
                Tree::new(conf).stays(shell, &cant("nvme", NO_LINE));
            }
            // No such feature in this mkinitfs.
            let tree = Tree::new("features=\"ata\"\n");
            fs::remove_file(tree.path(FEATURES_D).join("nvme.modules")).unwrap();
            tree.stays(shell, &cant("nvme", NO_FEATURE));
            // No file: none is made, and each word is warned of.
            let tree = Tree::without_conf();
            let ran = made("", &(cant("nvme", NOT_THERE) + &cant("mmc", NOT_THERE)));
            assert_eq!(tree.run(shell, &["nvme", "mmc"]), ran, "{shell:?}");
            assert!(!tree.path(CONF).exists());
            // A folder is no file.
            fs::create_dir(tree.path(CONF)).unwrap();
            assert_eq!(tree.run(shell, &["nvme", "mmc"]), ran, "{shell:?}");
        }
    }

    /// The line can be edited, but the word doesn't come through.
    #[test]
    fn an_edit_that_does_not_help_is_undone() {
        // autorewritten
        for shell in shells() {
            for (conf, features) in [
                ("if false; then\n  features=\"ata  base\"\nfi", ""),
                ("# 50%s \\n\nfeatures=\"ata\"\nunset features\n\n\n", ""),
                // A DOS line end becomes part of the last word.
                ("features=\"ata\"\r\n", "ata\r"),
            ] {
                let tree = Tree::new(conf);
                assert_eq!(
                    tree.run(shell, &["nvme"]),
                    made(features, &cant("nvme", FAILED)),
                    "{shell:?}"
                );
                assert_eq!(tree.text(), conf, "{shell:?}");
            }
        }
    }

    #[test]
    fn a_failed_image_ends_the_script() {
        // autorewritten
        for shell in shells() {
            for features in [&[][..], &["nvme"]] {
                let ran = Tree::new("features=nvme\n").run_with(
                    "mkinitfs() { echo \"$1\"; return 3; }; ",
                    shell,
                    features,
                );
                let first = Ran {
                    status: 3,
                    out: format!("{}\n", KERNELS[0]),
                    err: String::new(),
                };
                assert_eq!(ran, first, "{shell:?}");
            }
        }
    }
}
