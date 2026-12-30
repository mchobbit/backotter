//! Gentoo's ugrd (docs/design/gentoo-finish.md GF7, D6): each kernel's
//! initramfs remade in the chroot, as installkernel's ugrd hook makes it.
//!
//! What ugrd looks at when it builds (its `hostonly` and `validate`, on by
//! default; ugrd's docs/configuration.md and src/ugrd/fs/mounts.py): the
//! root mount and its LUKS container, from /proc/mounts, blkid,
//! /sys/devices/virtual/block and `cryptsetup luksDump`; the ciphers, from
//! /proc/crypto; and the kernel version, from `uname -r` unless `--kver`
//! names it.
//!
//! /proc/mounts lists only the mounts under the reader's root, by their
//! paths there.  So in load's chroot ugrd sees the restored tree's mounts,
//! not the rescue system's: the restored LUKS container, opened under the
//! name the source's ugrd gave it, the same UUIDs, btrfs's subvol=@.
//! `--kver K` stands in for the rescue kernel's `uname -r`.
//!
//! ugrd's own configuration, the restored /etc/ugrd/config.toml, is used as
//! it is: no option overrides it, and neither `--no-hostonly` nor
//! `--no-validate` is given, so what the source's ugrd checked is checked
//! again.  `--no-rotate`, as installkernel's 52-ugrd.install passes it,
//! leaves no `.old` copy of the image.
//!
//! ugrd writes to a new file beside the image (the hook, too, has it write
//! elsewhere, to installkernel's staging area).  That file gets the restored
//! image's mode, owner, ACL, xattrs and SELinux label and then replaces it, so
//! a failed run leaves the restored image as it was.
//!
//! ugrd's validation passes in a rescue chroot, with the rescue kernel's
//! /proc/crypto and /proc/cmdline: the `gentoo-ugrd` guest's HoltTest1 has
//! shown it (gentoo-finish.md, GF7).  The plan's note says so, and that no
//! real machine has shown it yet.

use super::commands::{Builder, Cmd, restorable_key_file};
use crate::json::Value;

/// `sh -c UGRD_ONE_IMAGE sh K IMAGE`: IMAGE remade by ugrd for kernel K.
/// ugrd writes `.bko-holt-ugrd-K` in IMAGE's directory, which is moved over
/// IMAGE.  When a step fails, or ugrd's file is empty, IMAGE stays as it was,
/// and the script fails.  Where IMAGE is a symlink, it stays, and all this is
/// done to the file it leads to, under the restored system's root as the
/// script runs in its chroot.  That must be a regular file, and not in one of
/// the rescue system's file systems that load binds there (/dev, /proc, /sys
/// and /run): else the script fails and changes nothing.  Where two kernels'
/// images lead to one file, it ends up as the last one's.
///
/// ugrd builds in `$TMPDIR/initramfs_build` (its `tmpdir`, /tmp by default)
/// and leaves that there, with a copy of every key file it puts in the image.
/// So TMPDIR is a private directory (`mktemp -d`, mode 0700) in the restored
/// /tmp, removed whatever ugrd did: nothing of the build stays in the
/// restored tree.  TMPDIR wins over config.toml's `tmpdir` (ugrd's
/// get_tmpdir runs after the config is read); with an absolute `build_dir`
/// there, ugrd builds in that, as the source's did.
///
/// TMPDIR and ugrd's file go on every exit: by an EXIT trap, and by HUP's,
/// INT's and TERM's own (129, 130 and 143), as dash runs no EXIT trap on a
/// fatal signal.  Those call the clean-up themselves and don't just exit: a
/// second signal (a hang-up sends two) that came between that exit and the
/// EXIT trap's first command would end the script with nothing cleaned up.
/// The clean-up ignores the three from its start; if it fails, so does the
/// script.  A SIGKILL (bko-holt's, `TERM_GRACE` after a stop that ugrd
/// outlasts) or a power cut runs no trap: a run again first removes what the
/// last one left, in /tmp only directories (not symlinks) by TMPDIR's name
/// that belong to whoever runs it.
///
/// Before the move, ugrd's file gets all attributes of a regular IMAGE but
/// the times: mode, owner, ACL, xattrs and SELinux label (without one,
/// ugrd's own stay).  GNU cp with `--attributes-only` leaves the contents of a
/// file that is there alone.  It takes the label as the xattr it is where the
/// rescue kernel runs without SELinux, else by the context.  An xattr or a
/// label that can't be set is a message on stderr, not a failure; a file
/// system without them (a vfat /boot) is neither.  An owner, mode or ACL that
/// can't be set fails the script.  A cp built without xattr or ACL support
/// leaves them out and says nothing.  An ACL that ugrd's file gets from its
/// directory's default stays where IMAGE has none.
pub(crate) const UGRD_ONE_IMAGE: &str = concat!(
    "k=$1; i=$2; ",
    // A link: from here on i is the file it leads to, j.
    r#"if [ -h "$i" ]; then j=$(readlink -f "$i"); "#,
    r#"case $j in /dev/* | /proc/* | /sys/* | /run/*) f=; ;; *) f=$j ;; esac; "#,
    r#"[ -f "$f" ] || { echo "ugrd: $i is a link to ${j:-nothing}, not to a regular file "#,
    r#"of the restored system: its image isn't remade" >&2; exit 1; }; i=$j; fi; "#,
    // n: ugrd's file, beside the restored one, so that mv only renames it.
    r#"n="${i%/*}/.bko-holt-ugrd-$k"; "#,
    // The clean-up.  d: TMPDIR, once there is one.
    r#"u() { trap '' HUP INT TERM; rm -rf "$n" ${d:+"$d"} || [ "$1" -ne 0 ] || exit 1; exit "$1"; }; "#,
    r#"d=; trap 'u $?' EXIT; trap 'u 129' HUP; trap 'u 130' INT; trap 'u 143' TERM; "#,
    // What a killed run left.
    r#"rm -f "$n" || exit; "#,
    r#"for l in /tmp/.bko-holt-ugrd.*; do if [ -d "$l" ] && [ ! -h "$l" ] && [ -O "$l" ]; then "#,
    r#"rm -rf "$l" || exit; fi; done; "#,
    r#"d=$(mktemp -d /tmp/.bko-holt-ugrd.XXXXXX) || exit; "#,
    r#"TMPDIR="$d" ugrd --no-rotate --kver "$k" "$n" || exit; "#,
    r#"[ -s "$n" ] || { echo "ugrd made no image at $n" >&2; exit 1; }; "#,
    r#"if [ -f "$i" ] && [ ! -h "$i" ]; then "#,
    r#"cp -a --no-preserve=timestamps --attributes-only "$i" "$n" || exit; fi; "#,
    r#"mv -f "$n" "$i" || exit"#,
);

/// The text at key `k` of the dump's object `v`.
fn st(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// The version of `kernel` (one of `boot.kernels.installed`) if it has an
/// initramfs in /boot itself, not in a directory of its own.
fn version_with_image(kernel: &Value) -> Option<String> {
    let is_set = |key: &str| kernel.get(key).is_some_and(|v| !v.is_null());
    st(kernel, "version").filter(|_| is_set("initrd_bytes") && !is_set("dir"))
}

impl Builder<'_> {
    /// Gentoo's `ugrd` generator: `UGRD_ONE_IMAGE` for each kernel's
    /// /boot/initramfs-K.img, in the chroot `t`.  Refused when ugrd isn't
    /// installed, for a LUKS container that the remade image couldn't open
    /// (`ugrd_container`), or without an image to remake.
    pub(crate) fn gentoo_ugrd(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let layout = self.layout;
        if layout.str_at(&["boot", "packages", "ugrd"]).is_none() {
            self.problems.push("Gentoo: installkernel's initramfs generator is ugrd, but sys-kernel/ugrd isn't installed: nothing in the restored system can remake the images".into());
            return Vec::new();
        }
        for container in layout.arr(&["boot", "initramfs", "ugrd", "cryptsetup"]) {
            self.ugrd_container(container);
        }
        let unread = layout.arr(&["boot", "initramfs", "ugrd", "unread_lines"]);
        for line in unread.iter().filter_map(Value::as_str) {
            self.notes.push(format!("Gentoo: ugrd's config.toml line {line:?} sets up its LUKS containers in a way bko-holt doesn't read: a key file it names gets no keyslot of its own"));
        }
        self.ugrd_images(t)
    }

    /// The problem or the note, if any, on a LUKS container (`container`, a
    /// `[cryptsetup.NAME]` of config.toml) that ugrd's initramfs opens: a
    /// detached header, a key file that isn't the key itself, or one that
    /// wasn't there at the dump.
    fn ugrd_container(&mut self, container: &Value) {
        // autorewritten
        let name = st(container, "name").unwrap_or_default();
        if let Some(header) = st(container, "header_file") {
            self.problems.push(format!("Gentoo: ugrd opens {name} with the detached LUKS header {header}, which bko-holt load doesn't make"));
            return;
        }
        let Some(key_file) = st(container, "key_file") else {
            return;
        };
        if let Some(key_type) = st(container, "key_type") {
            self.ugrd_typed_key(&name, &key_type, &key_file);
        } else if restorable_key_file(&key_file) && container.get_bool("key_present") == Some(false)
        {
            self.problems.push(format!("Gentoo: ugrd's config.toml puts the key file {key_file} for {name} in the initramfs, but it wasn't there when the dump was made: ugrd would refuse to build, and the restored container would have no keyslot of it"));
        }
    }

    /// The container `name` has a key_type, its own or config.toml's
    /// cryptsetup_key_type: its key is what that type's key_command makes of
    /// `key_file` (gpg's: `gpg --decrypt`), not the file's bytes, so no
    /// keyslot can be made from the file.  Only a container made with the key
    /// itself, --key-file's, is one that the restored image opens.
    fn ugrd_typed_key(&mut self, name: &str, key_type: &str, key_file: &str) {
        // autorewritten
        // The dump marks such a key file so (boot/ugrd.rs).
        let path = key_file.strip_suffix(":ugrd-key-type").unwrap_or(key_file);
        let how = if key_type == "gpg" {
            format!("decrypts {path} with gpg at boot")
        } else {
            format!("unlocks it with what key_type {key_type}'s key_command makes of {path}")
        };
        if self.opts.key_file(name).is_some() {
            self.notes.push(format!("Gentoo: ugrd's initramfs {how}: {name} is made with --key-file's key, which must be that key, and the restored {path} stays as it was"));
        } else {
            self.problems.push(format!("Gentoo: ugrd's initramfs {how} (key_type {key_type}) to open {name}: bko-holt can't make a keyslot of that key from the file, so the remade image couldn't unlock {name}: give --key-file {name}=FILE with the key itself"));
        }
    }

    /// `UGRD_ONE_IMAGE` for each kernel in /boot itself that has an
    /// initramfs, as for dracut (`gentoo_initramfs`).  One whose modules are
    /// missing keeps its restored image, with a note.
    fn ugrd_images(&mut self, t: &str) -> Vec<Cmd> {
        // autorewritten
        let mut cmds = Vec::new();
        let mut with_image = false;
        for kernel in self.layout.arr(&["boot", "kernels", "installed"]) {
            let Some(version) = version_with_image(kernel) else {
                continue;
            };
            with_image = true;
            if kernel.get_bool("modules_installed") != Some(true) {
                self.notes.push(format!("Gentoo: kernel {version} has no /lib/modules/{version}, so ugrd can't remake its initramfs; the restored one stays"));
                continue;
            }
            let image = format!("/boot/initramfs-{version}.img");
            cmds.push(
                Cmd::new(&["chroot", t, "sh", "-c", UGRD_ONE_IMAGE, "sh", &version, &image])
                    .why(format!("kernel {version}'s initramfs, by ugrd as installkernel runs it (--no-rotate), from the restored /etc/ugrd/config.toml and the restored system's mounts, with the restored image's mode, owner, ACL, xattrs and label")),
            );
        }
        if with_image {
            self.notes.push("Gentoo: ugrd remakes the initramfs in the rescue system's chroot, host-only and validated against the restored mounts; tried on the gentoo-ugrd guest (LUKS2, btrfs), whose restored system booted (HoltTest1, 2026-12-26), not yet on a real machine (gentoo-finish.md GF7)".into());
        } else {
            self.problems.push("Gentoo: the initramfs generator is ugrd, but no kernel in /boot has an initramfs to remake".into());
        }
        cmds
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::commands::build;
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args};
    use crate::testutil::{TempDir, executable};
    use std::io::{BufRead, BufReader, Read};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::PathBuf;
    use std::process::{Command, ExitStatus, Output, Stdio};

    const TARGET: &str = "/mnt/t";

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap_or_else(|e| panic!("{e}: {text}"))
    }

    #[test]
    fn st_is_the_text_of_a_string() {
        let v = json(r#"{"a": "x", "empty": "", "n": 1, "null": null}"#);
        assert_eq!(st(&v, "a").as_deref(), Some("x"));
        assert_eq!(st(&v, "empty").as_deref(), Some(""));
        for none in ["n", "null", "missing"] {
            assert_eq!(st(&v, none), None, "{none}");
        }
        assert_eq!(st(&json("[]"), "a"), None);
    }

    // ---- the plan

    /// Gentoo with ugrd 2.2.0 and one kernel, 6.1, with its image in /boot.
    const UGRD: &str = r#"{
        "schema": 1, "os": {"id": "gentoo"},
        "boot": {
            "loader": {"name": "systemd-boot", "firmware": "uefi"},
            "packages": {"ugrd": "2.2.0"},
            "initramfs": {"generator": "ugrd", "ugrd": {"cryptsetup": [], "unread_lines": []}},
            "kernels": {"installed": [{"version": "6.1", "initrd_bytes": 9, "modules_installed": true}]}
        }
    }"#;
    const KERNELS: [&str; 3] = ["boot", "kernels", "installed"];
    const CONTAINERS: [&str; 4] = ["boot", "initramfs", "ugrd", "cryptsetup"];

    const TRIED: &str = "Gentoo: ugrd remakes the initramfs in the rescue system's chroot, host-only and validated against the restored mounts; tried on the gentoo-ugrd guest (LUKS2, btrfs), whose restored system booted (HoltTest1, 2026-12-26), not yet on a real machine (gentoo-finish.md GF7)";

    /// Gentoo's part of the plan for `UGRD` with the values at these paths
    /// set: its problems, its notes, and the initramfs step's commands.
    fn plan(changes: &[(&[&str], &str)], args: &[&str]) -> (Vec<String>, Vec<String>, Vec<Cmd>) {
        // autorewritten
        let mut dump = json(UGRD);
        dump.put("format", crate::report::FORMAT);
        for (path, value) in changes {
            let (key, parents) = path.split_last().unwrap();
            dump.at_mut(parents).unwrap().put(key, json(value));
        }
        let layout = Layout::from_json(dump).unwrap();
        let args = [&["l.json", "--target", TARGET], args].concat();
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        let Ok(Parsed::Run(options)) = parse_args(&args) else {
            panic!("{args:?}");
        };
        let built = build(&layout, &options, &Mapping::default());
        let gentoo = |texts: &[String]| {
            let of_it = texts.iter().filter(|text| text.starts_with("Gentoo"));
            of_it.cloned().collect()
        };
        // What the stage runs from the mounts to systemd-boot's install.
        let stage = built.stage(Stage::Boot);
        let has = |c: &Cmd, word: &str| c.argv.iter().any(|a| a == word);
        let start = stage.iter().rposition(|c| has(c, "--rbind")).unwrap() + 1;
        let end = stage.iter().position(|c| has(c, "bootctl")).unwrap();
        let cmds = stage[start..end].to_vec();
        (gentoo(&built.problems), gentoo(&built.notes), cmds)
    }

    fn remade(version: &str) -> Cmd {
        let image = format!("/boot/initramfs-{version}.img");
        Cmd::new(&["chroot", TARGET, "sh", "-c", UGRD_ONE_IMAGE, "sh", version, &image])
            .why(format!("kernel {version}'s initramfs, by ugrd as installkernel runs it (--no-rotate), from the restored /etc/ugrd/config.toml and the restored system's mounts, with the restored image's mode, owner, ACL, xattrs and label"))
    }

    fn texts(texts: &[&str]) -> Vec<String> {
        texts.iter().map(ToString::to_string).collect()
    }

    /// Each kernel in /boot itself with an image, in the dump's order; one
    /// without its modules keeps the image.
    #[test]
    fn kernels_remade() {
        // autorewritten
        assert_eq!(
            plan(&[], &[]),
            (vec![], texts(&[TRIED]), vec![remade("6.1")])
        );
        let installed = r#"[
            {"version": "6.4", "dir": null, "initrd_bytes": 0, "modules_installed": true},
            {"version": "6.3", "dir": "/boot/x", "initrd_bytes": 9, "modules_installed": true},
            {"version": "6.2", "initrd_bytes": null, "modules_installed": true},
            {"version": "6.1", "modules_installed": true},
            {"initrd_bytes": 9, "modules_installed": true},
            {"version": "6.0", "initrd_bytes": 9, "modules_installed": false},
            {"version": "5.9", "initrd_bytes": 9},
            {"version": "5.8", "initrd_bytes": 9, "modules_installed": true}
        ]"#;
        let stays = ["6.0", "5.9"].map(|v| {
            format!("Gentoo: kernel {v} has no /lib/modules/{v}, so ugrd can't remake its initramfs; the restored one stays")
        });
        let notes = texts(&[&stays[0], &stays[1], TRIED]);
        let got = plan(&[(&KERNELS, installed)], &[]);
        assert_eq!(got, (vec![], notes, vec![remade("6.4"), remade("5.8")]));
        // An image, though none to remake.
        let one = r#"[{"version": "6.0", "initrd_bytes": 9}]"#;
        let notes = texts(&[&stays[0], TRIED]);
        assert_eq!(plan(&[(&KERNELS, one)], &[]), (vec![], notes, vec![]));
        let problem = "Gentoo: the initramfs generator is ugrd, but no kernel in /boot has an initramfs to remake";
        for none in ["[]", r#"[{"version": "6.0"}]"#, r#"[{"initrd_bytes": 9}]"#] {
            let got = plan(&[(&KERNELS, none)], &[]);
            assert_eq!(got, (texts(&[problem]), vec![], vec![]), "{none}");
        }
    }

    /// Without ugrd nothing else is looked at.
    #[test]
    fn ugrd_not_installed() {
        let problem = "Gentoo: installkernel's initramfs generator is ugrd, but sys-kernel/ugrd isn't installed: nothing in the restored system can remake the images";
        let container = r#"[{"name": "root", "header_file": "/h"}]"#;
        let got = plan(
            &[(&["boot", "packages"], "{}"), (&CONTAINERS, container)],
            &[],
        );
        assert_eq!(got, (texts(&[problem]), vec![], vec![]));
    }

    /// The containers that the remade image couldn't open, and the lines of
    /// config.toml that the dump couldn't read; the images are planned all
    /// the same.
    #[test]
    fn containers_refused_or_noted() {
        // autorewritten
        let header = |name: &str| {
            format!(
                "Gentoo: ugrd opens {name} with the detached LUKS header /h, which bko-holt load doesn't make"
            )
        };
        let missing = |name: &str, key: &str| {
            format!(
                "Gentoo: ugrd's config.toml puts the key file {key} for {name} in the initramfs, but it wasn't there when the dump was made: ugrd would refuse to build, and the restored container would have no keyslot of it"
            )
        };
        let gpg = "decrypts /k.gpg with gpg at boot";
        let command = "unlocks it with what key_type tpm's key_command makes of /k";
        let refused = |name: &str, how: &str, key_type: &str| {
            format!(
                "Gentoo: ugrd's initramfs {how} (key_type {key_type}) to open {name}: bko-holt can't make a keyslot of that key from the file, so the remade image couldn't unlock {name}: give --key-file {name}=FILE with the key itself"
            )
        };
        let given = |name: &str, how: &str, path: &str| {
            format!(
                "Gentoo: ugrd's initramfs {how}: {name} is made with --key-file's key, which must be that key, and the restored {path} stays as it was"
            )
        };
        // ok3's and ok4's key files aren't ones that the restore brings back
        // (`restorable_key_file`), so that they weren't there says nothing.
        let containers = r#"[
            {"name": "a", "key_file": "/k", "key_present": false},
            {"name": "b", "header_file": "/h", "key_file": "/k:ugrd-detached-header", "key_type": "gpg", "key_present": false},
            {"name": "c", "key_file": "/k.gpg:ugrd-key-type", "key_type": "gpg", "key_present": false},
            {"name": "d", "key_file": "/k", "key_type": "tpm"},
            {"name": "e", "key_file": "/k", "key_type": "gpg", "key_present": false},
            {"header_file": "/h"},
            {"name": "ok1", "key_file": "/k", "key_present": true},
            {"name": "ok2", "key_file": "/k", "key_present": null},
            {"name": "ok3", "key_file": "/k:ugrd-not-in-image", "key_present": false},
            {"name": "ok4", "key_file": "/dev/sdb", "key_present": false},
            {"name": "ok5", "key_type": "gpg", "key_present": false},
            {"name": "ok6", "key_present": false},
            {"name": "ok7", "key_file": "/k"},
            {"key_file": "/k2", "key_present": false}
        ]"#;
        let unread = r#"["key = [1]", "a \"quoted\" one", 7]"#;
        let lines = [r#""key = [1]""#, r#""a \"quoted\" one""#].map(|line| {
            format!("Gentoo: ugrd's config.toml line {line} sets up its LUKS containers in a way bko-holt doesn't read: a key file it names gets no keyslot of its own")
        });
        let changes: [(&[&str], &str); 2] = [
            (&CONTAINERS, containers),
            (&["boot", "initramfs", "ugrd", "unread_lines"], unread),
        ];
        let cmds = vec![remade("6.1")];
        let mut problems = vec![
            missing("a", "/k"),
            header("b"),
            refused("c", gpg, "gpg"),
            refused("d", command, "tpm"),
            refused("e", "decrypts /k with gpg at boot", "gpg"),
            header(""),
            missing("", "/k2"),
        ];
        let notes = texts(&[&lines[0], &lines[1], TRIED]);
        assert_eq!(plan(&changes, &[]), (problems.clone(), notes, cmds.clone()));

        // --key-file answers for its own container's key_type alone.
        let keys = ["a", "b", "c"].map(|name| format!("{name}=/root/k"));
        let args = [
            "--key-file",
            &keys[0],
            "--key-file",
            &keys[1],
            "--key-file",
            &keys[2],
        ];
        problems.remove(2);
        let notes = texts(&[&given("c", gpg, "/k.gpg"), &lines[0], &lines[1], TRIED]);
        assert_eq!(
            plan(&changes, &args),
            (problems.clone(), notes, cmds.clone())
        );
        problems.remove(2);
        let notes = [given("c", gpg, "/k.gpg"), given("d", command, "/k")];
        let notes = [&notes[..], &lines, &texts(&[TRIED])].concat();
        let args = [&args[..], &["--key-file", "d=/root/k"]].concat();
        assert_eq!(plan(&changes, &args), (problems, notes, cmds));
    }

    // ---- the script

    /// Stand-ins for the programs of `UGRD_ONE_IMAGE`, in a folder with a
    /// `the boot` for the images and a `tmp` in place of the script's /tmp.
    struct Bench {
        dir: TempDir,
    }

    /// One run: its status, its stderr, and what is in the image's folder
    /// then, as `NAME MODE: TEXT` (`NAME -> LINK` for a symlink).
    type Ran = (i32, String, Vec<String>);

    impl Bench {
        /// Each does what the real one does and notes its call in `log`, but
        /// their `$FAIL`th call in all fails instead.  ugrd leaves a build
        /// with a key file in its `$TMPDIR`, notes that in `tmpdirs`, and then
        /// runs `$UGRD`, with the file to write as `$n`.  For `stopped`, the
        /// `$STOP`th call says so when it is done and waits.
        fn new() -> Self {
            // autorewritten
            const STAND_IN: &str = r#"#!/bin/sh
                top=${0%/*}/..; name=${0##*/}; echo "$name $*" >>"$top/log"; PATH=/usr/bin:/bin
                c=0; while read -r _; do c=$((c + 1)); done <"$top/log"
                stop() { [ "$1" != "$STOP" ] || { echo stopped >&2; read -r _; exit "${s:-1}"; }; }
                [ "$c" != 1 ] || stop 0; [ "$FAIL" != "$c" ] || exit 9
                if [ "$name" = ugrd ]; then
                    echo "$(stat -c %a "$TMPDIR") $TMPDIR" >>"$top/tmpdirs"
                    mkdir -p "$TMPDIR/initramfs_build/etc" && echo secret >"$TMPDIR/initramfs_build/etc/root.key"
                    n=$4; (umask 077; eval "$UGRD")
                else "$name" "$@"; fi
                s=$?; stop "$c"; exit "$s""#;
            let dir = TempDir::new("load-ugrd");
            let bin = dir.path().join("bin");
            for d in ["bin", "the boot", "tmp"] {
                std::fs::create_dir(dir.path().join(d)).unwrap();
            }
            std::fs::write(bin.join("stand-in"), STAND_IN).unwrap();
            executable(bin.join("stand-in"));
            let tools = [
                "chmod", "chown", "cp", "mktemp", "mv", "readlink", "rm", "stat", "ugrd",
            ];
            for tool in tools {
                symlink("stand-in", bin.join(tool)).unwrap();
            }
            Self { dir }
        }

        fn boot(&self, name: &str) -> PathBuf {
            self.dir.path().join("the boot").join(name)
        }

        /// A bench with the image `i.img`, "old" and of mode 0640.
        fn with_image() -> Self {
            let b = Self::new();
            std::fs::write(b.boot("i.img"), "old").unwrap();
            let mode = std::fs::Permissions::from_mode(0o640);
            std::fs::set_permissions(b.boot("i.img"), mode).unwrap();
            b
        }

        /// The script for kernel 6.1 and `i.img`.
        fn command(&self, ugrd: &str) -> Command {
            let _ = std::fs::remove_file(self.dir.path().join("log"));
            let dir = self.dir.path().to_str().unwrap();
            // The script has no quotes around it.
            assert!(!dir.contains(' '), "{dir}");
            let name = "/tmp/.bko-holt-ugrd.";
            assert!(UGRD_ONE_IMAGE.contains(name));
            let script = UGRD_ONE_IMAGE.replace(name, &format!("{dir}{name}"));
            // A cargo under nohup would hand its ignored HUP on.
            let mut sh = Command::new("env");
            sh.args(["--default-signal=HUP,INT,TERM", "sh", "-c", &script])
                .args(["sh", "6.1"])
                .arg(self.boot("i.img"))
                .env("PATH", format!("{dir}/bin:/usr/bin:/bin"))
                .env("UGRD", ugrd);
            sh
        }

        fn run(&self, ugrd: &str) -> Ran {
            self.run_failing(ugrd, 0)
        }

        /// `run`, in which the stand-ins' call `fail` fails.
        fn run_failing(&self, ugrd: &str, fail: usize) -> Ran {
            let out = self.command(ugrd).env("FAIL", fail.to_string()).output();
            let Output { status, stderr, .. } = out.unwrap();
            let said = String::from_utf8(stderr).unwrap();
            (status.code().unwrap(), said, self.images())
        }

        fn images(&self) -> Vec<String> {
            let left = std::fs::read_dir(self.boot("")).unwrap().map(|entry| {
                let path = entry.unwrap().path();
                let name = path.file_name().unwrap().display();
                if let Ok(to) = std::fs::read_link(&path) {
                    return format!("{name} -> {}", to.display());
                }
                let mode = path.metadata().unwrap().mode() & 0o7777;
                format!(
                    "{name} {mode:o}: {}",
                    std::fs::read_to_string(&path).unwrap()
                )
            });
            let mut left: Vec<String> = left.collect();
            left.sort();
            left
        }

        /// The names in the script's /tmp.
        fn tmp(&self) -> Vec<String> {
            let names = std::fs::read_dir(self.dir.path().join("tmp")).unwrap();
            let mut names: Vec<String> = names
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        /// The script gets `signals` while the stand-ins' call `stop` waits,
        /// done (0: the first, before it does anything): how it ended.  None
        /// if there was no such call.
        fn stopped(&self, stop: usize, signals: &[&str]) -> Option<ExitStatus> {
            let mut sh = self
                .command(WRITES)
                .env("STOP", stop.to_string())
                .stdin(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            let mut stderr = BufReader::new(sh.stderr.take().unwrap());
            let mut said = String::new();
            stderr.read_line(&mut said).unwrap();
            let stopped = said == "stopped\n";
            if stopped {
                let sent = Command::new("sh")
                    .args([
                        "-c",
                        r#"p=$1; shift; for s; do kill -s "$s" "$p" || exit; done"#,
                    ])
                    .args(["sh", &sh.id().to_string()])
                    .args(signals)
                    .status();
                assert!(sent.unwrap().success());
            }
            // This closes its stdin, for which the stand-in waits.
            let ended = sh.wait().unwrap();
            // To the end: until the stand-in is gone too.
            stderr.read_to_string(&mut said).unwrap();
            stopped.then_some(ended)
        }

        fn lines(&self, file: &str) -> Vec<String> {
            let text = std::fs::read_to_string(self.dir.path().join(file)).unwrap_or_default();
            text.lines().map(str::to_string).collect()
        }

        /// The last run's calls, the image's folder as B, ugrd's TMPDIR as
        /// TMP.
        fn calls(&self) -> Vec<String> {
            // autorewritten
            let boot = self.dir.path().join("the boot").display().to_string();
            let tmpdirs = self.lines("tmpdirs");
            let short = |call: String| {
                let call = call.replace(&boot, "B");
                tmpdirs
                    .iter()
                    .filter_map(|line| line.split_once(' '))
                    .fold(call, |call, (_mode, dir)| call.replace(dir, "TMP"))
            };
            self.lines("log").into_iter().map(short).collect()
        }
    }

    const WRITES: &str = r#"printf new >"$n""#;

    /// ugrd's image replaces the old one with its attributes, and is never in
    /// its place before it has them.
    #[test]
    fn one_image_remade() {
        // autorewritten
        let b = Bench::with_image();
        let ran = b.run(WRITES);
        assert_eq!(ran, (0, String::new(), texts(&["i.img 640: new"])));
        let n = "B/.bko-holt-ugrd-6.1";
        let tmp = b.dir.path().join("tmp").display().to_string();
        let calls = [
            format!("rm -f {n}"),
            format!("mktemp -d {tmp}/.bko-holt-ugrd.XXXXXX"),
            format!("ugrd --no-rotate --kver 6.1 {n}"),
            format!("cp -a --no-preserve=timestamps --attributes-only B/i.img {n}"),
            format!("mv -f {n} B/i.img"),
            format!("rm -rf {n} TMP"),
        ];
        assert_eq!(b.calls(), calls);
    }

    /// The new image has the old one's xattrs and ACL (where the file system
    /// and the programs to set them with are there), but ugrd's mtime.
    #[test]
    fn one_image_attributes() {
        let b = Bench::with_image();
        let did = |program: &str, args: &[&str]| {
            let mut tool = Command::new(program);
            let out = tool.args(args).arg(b.boot("i.img")).output();
            out.is_ok_and(|out| out.status.success())
        };
        let xattr = did("setfattr", &["-n", "user.bko", "-v", "x"]);
        let acl = did("setfacl", &["-m", &format!("u:{}:r", owner(&b))]);
        if !xattr || !acl {
            crate::skip::skip("no user xattrs or no ACLs here: only the rest is checked");
        }
        let attributes = || {
            let shown = |program: &str, args: &[&str]| {
                let mut tool = Command::new(program);
                let out = tool.args(args).arg(b.boot("i.img")).output();
                out.map(|out| String::from_utf8(out.stdout).unwrap())
                    .unwrap_or_default()
            };
            let mode = b.boot("i.img").metadata().unwrap().mode();
            let xattrs = shown("getfattr", &["-d", "--absolute-names"]);
            (mode, xattrs, shown("getfacl", &["-p"]))
        };
        let old = attributes();
        assert!(!xattr || old.1.contains("user.bko=\"x\""), "{old:?}");
        assert!(!acl || old.2.contains("mask::r--"), "{old:?}");
        let writes = r#"printf new >"$n" && touch -d @1500000000 "$n""#;
        let (status, said, _) = b.run(writes);
        assert_eq!((status, &*said), (0, ""));
        assert_eq!(attributes(), old);
        assert_eq!(b.boot("i.img").metadata().unwrap().mtime(), 1_500_000_000);
        assert_eq!(std::fs::read(b.boot("i.img")).unwrap(), b"new");
    }

    fn owner(b: &Bench) -> u32 {
        b.boot("i.img").metadata().unwrap().uid()
    }

    /// When ugrd fails, or makes no image, its status or 1 is the script's,
    /// the old image stays the same file, and no part of a new one is left.
    #[test]
    fn one_image_kept_on_failure() {
        // autorewritten
        for (ugrd, status) in [
            ("exit 3", 3),
            (r#"printf part >"$n"; exit 4"#, 4),
            ("", 1),
            (r#": >"$n""#, 1),
        ] {
            let b = Bench::with_image();
            let new = b.boot(".bko-holt-ugrd-6.1");
            symlink("earlier", &new).unwrap();
            let inode = || b.boot("i.img").metadata().unwrap().ino();
            let old = inode();
            let said = if status == 1 {
                format!("ugrd made no image at {}\n", new.display())
            } else {
                String::new()
            };
            let want = (status, said, texts(&["i.img 640: old"]));
            assert_eq!(b.run(ugrd), want, "{ugrd}");
            assert_eq!(inode(), old, "{ugrd}");
            assert_eq!(b.tmp(), [""; 0], "{ugrd}");
        }
    }

    /// Whichever command fails, the script does, with the old image or the
    /// whole new one in place, and run again it remakes the image and leaves
    /// nothing.
    #[test]
    fn one_image_any_command_fails() {
        for fail in 1.. {
            let b = Bench::with_image();
            let (status, _, left) = b.run_failing(WRITES, fail);
            let calls = b.calls();
            if calls.len() < fail {
                assert!(fail > 5, "{calls:#?}");
                break;
            }
            // Only the clean-up after all the rest comes after the mv.
            let moved = calls[..fail - 1].iter().any(|call| call.starts_with("mv "));
            let image = if moved {
                "i.img 640: new"
            } else {
                "i.img 640: old"
            };
            assert_eq!(left, [image], "{calls:#?}");
            assert_eq!(status, if moved { 1 } else { 9 }, "{calls:#?}");
            assert!(moved || b.tmp().is_empty(), "{calls:#?}");
            let again = (0, String::new(), texts(&["i.img 640: new"]));
            assert_eq!(b.run(WRITES), again, "{calls:#?}");
            assert_eq!(b.tmp(), [""; 0], "{calls:#?}");
        }
    }

    /// Without a restored image to go by, the new one is as ugrd made it.
    #[test]
    fn one_image_missing() {
        let b = Bench::new();
        let made = (0, String::new(), texts(&["i.img 600: new"]));
        assert_eq!(b.run(WRITES), made);
        let calls = b.lines("log").into_iter();
        let names: Vec<String> = calls
            .map(|call| call.split(' ').next().unwrap().into())
            .collect();
        assert_eq!(names, ["rm", "mktemp", "ugrd", "mv", "rm"]);
    }

    /// ugrd builds in a new private directory each time, which is gone
    /// afterwards, whatever ugrd did, with the key file copied into it.
    #[test]
    fn one_image_leaves_no_build() {
        // autorewritten
        let b = Bench::with_image();
        for ugrd in [WRITES, "exit 3", ""] {
            b.run(ugrd);
            assert_eq!(b.tmp(), [""; 0], "{ugrd}");
        }
        let mut dirs = b.lines("tmpdirs");
        let tmp = b
            .dir
            .path()
            .join("tmp/.bko-holt-ugrd.")
            .display()
            .to_string();
        for line in &dirs {
            let dir = line.strip_prefix("700 ").expect(line);
            assert!(dir.starts_with(&tmp), "{line}");
        }
        dirs.sort();
        dirs.dedup();
        assert_eq!(dirs.len(), 3, "{dirs:?}");
    }

    /// HUP, INT and TERM, and two of them at once: once ugrd is done, or
    /// whichever command runs, the script ends with nothing of it left, the old
    /// image or the whole new one in place.
    #[test]
    fn one_image_signalled_anywhere() {
        for (signals, statuses) in [
            (&["HUP"][..], &[129][..]),
            (&["INT"], &[130]),
            (&["TERM"], &[143]),
            (&["HUP", "TERM"], &[129, 143]),
            (&["TERM", "INT"], &[143, 130]),
        ] {
            for stop in 0.. {
                let b = Bench::with_image();
                let Some(ended) = b.stopped(stop, signals) else {
                    assert!(stop > 5);
                    break;
                };
                let calls = b.calls();
                // The clean-up, the last call, ignores the signal.
                let ignored = stop == calls.len();
                let want = if ignored { &[0][..] } else { statuses };
                let status = ended.code().unwrap();
                assert!(want.contains(&status), "{status} {signals:?} {calls:#?}");
                let moved = calls.iter().any(|call| call.starts_with("mv "));
                let image = if moved {
                    "i.img 640: new"
                } else {
                    "i.img 640: old"
                };
                assert_eq!(b.images(), [image], "{signals:?} {calls:#?}");
                assert_eq!(b.tmp(), [""; 0], "{signals:?} {calls:#?}");
            }
        }
    }

    /// Killed (kill -9, a power cut) after any command, or before the first,
    /// it is run again: what the first run left goes, and nothing else by its
    /// name in /tmp.
    #[test]
    fn one_image_killed_anywhere() {
        for stop in 0.. {
            let b = Bench::with_image();
            let tmp = b.dir.path().join("tmp");
            std::fs::create_dir(tmp.join("kept")).unwrap();
            std::fs::write(tmp.join("kept/key"), "x").unwrap();
            std::fs::write(tmp.join(".bko-holt-ugrd.file"), "x").unwrap();
            symlink("kept", tmp.join(".bko-holt-ugrd.link")).unwrap();
            let others = b.tmp();
            if b.stopped(stop, &["KILL"]).is_none() {
                assert!(stop > 5);
                break;
            }
            let calls = b.calls();
            let images = b.images();
            let whole = ["i.img 640: old", "i.img 640: new"];
            assert!(
                whole.contains(&images.last().unwrap().as_str()),
                "{images:?}"
            );
            let again = (0, String::new(), texts(&["i.img 640: new"]));
            assert_eq!(b.run(WRITES), again, "{calls:#?}");
            assert_eq!(b.tmp(), others, "{calls:#?}");
            assert!(tmp.join("kept/key").exists(), "{calls:#?}");
        }
    }

    /// An image that is a symlink stays one, and the file it leads to, by
    /// however many links, gets the new image with its own mode, with ugrd's
    /// file beside it.
    #[test]
    fn one_image_a_link() {
        let b = Bench::with_image();
        std::fs::create_dir(b.dir.path().join("real")).unwrap();
        let real = b.dir.path().join("real/i.img");
        std::fs::rename(b.boot("i.img"), &real).unwrap();
        symlink("../real/i.img", b.boot("next")).unwrap();
        symlink("next", b.boot("i.img")).unwrap();
        let links = texts(&["i.img -> next", "next -> ../real/i.img"]);
        let writes = r#"echo "$n" >"$TMPDIR/../../beside"; printf new >"$n""#;
        assert_eq!(b.run(writes), (0, String::new(), links));
        let mode = real.metadata().unwrap().mode() & 0o7777;
        assert_eq!(
            (std::fs::read_to_string(&real).unwrap(), mode),
            ("new".into(), 0o640)
        );
        let beside = real.parent().unwrap().canonicalize().unwrap();
        let beside = beside.join(".bko-holt-ugrd-6.1").display().to_string();
        assert_eq!(b.lines("beside"), [beside]);
        assert_eq!(real.parent().unwrap().read_dir().unwrap().count(), 1);
    }

    /// A link that leads to no regular file of the restored system is
    /// refused, and nothing is changed.
    #[test]
    fn one_image_a_link_elsewhere() {
        for to in [
            "gone",
            "gone/further",
            "i.img",
            ".",
            "/dev/null",
            "/proc/self/status",
        ] {
            let b = Bench::new();
            symlink(to, b.boot("i.img")).unwrap();
            let (status, said, left) = b.run(WRITES);
            assert_eq!(
                (status, left),
                (1, texts(&[&format!("i.img -> {to}")])),
                "{to}"
            );
            let link = b.boot("i.img").display().to_string();
            let refusal = "of the restored system: its image isn't remade\n";
            assert!(
                said.starts_with(&format!("ugrd: {link} is a link to ")),
                "{said}"
            );
            assert!(said.ends_with(refusal), "{said}");
            assert!(
                !b.lines("log")
                    .iter()
                    .any(|call| !call.starts_with("readlink ")),
                "{to}"
            );
        }
    }
}
