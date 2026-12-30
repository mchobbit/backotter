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
//! image's mode and owner and then replaces it, so a failed run leaves the
//! restored image as it was.
//!
//! ugrd's validation passes in a rescue chroot, with the rescue kernel's
//! /proc/crypto and /proc/cmdline: the `gentoo-ugrd` guest's HoltTest1 has
//! shown it (gentoo-finish.md, GF7).  The plan's note still says "untested".

use super::commands::{Builder, Cmd, restorable_key_file};
use crate::json::Value;

/// `sh -c UGRD_ONE_IMAGE sh K IMAGE`: IMAGE remade by ugrd for kernel K.
/// ugrd writes `.bko-holt-ugrd-K` in IMAGE's directory, which gets IMAGE's
/// mode and owner (ugrd's own stay where IMAGE is a symlink or missing) and
/// is moved over it.  When a step fails, or ugrd's file is empty, that file
/// is removed, IMAGE stays, and the script fails.
///
/// ugrd builds in `$TMPDIR/initramfs_build` (its `tmpdir`, /tmp by default)
/// and leaves that there, with a copy of every key file it puts in the image.
/// So TMPDIR is a private directory (`mktemp -d`, mode 0700) in the restored
/// /tmp, removed whatever ugrd did: nothing of the build stays in the
/// restored tree.  TMPDIR wins over config.toml's `tmpdir` (ugrd's
/// get_tmpdir runs after the config is read); with an absolute `build_dir`
/// there, ugrd builds in that, as the source's did.
pub(crate) const UGRD_ONE_IMAGE: &str = concat!(
    // n: ugrd's file, beside the restored one, so that mv only renames it.
    r#"k=$1; i=$2; n="${i%/*}/.bko-holt-ugrd-$k"; rm -f "$n" || exit; "#,
    // o: IMAGE's "MODE UID:GID".
    r#"o=; if [ -f "$i" ] && [ ! -h "$i" ]; then o=$(stat -c '%a %u:%g' "$i") || exit; fi; "#,
    r#"d=$(mktemp -d /tmp/.bko-holt-ugrd.XXXXXX) || exit; "#,
    r#"TMPDIR="$d" ugrd --no-rotate --kver "$k" "$n"; s=$?; rm -rf "$d"; "#,
    r#"if [ "$s" -eq 0 ] && [ ! -s "$n" ]; then echo "ugrd made no image at $n" >&2; s=1; fi; "#,
    // The owner first: chown can clear bits of the mode.
    r#"if [ "$s" -eq 0 ] && [ -n "$o" ]; then "#,
    r#"{ chown "${o#* }" "$n" && chmod "${o%% *}" "$n"; } || s=$?; fi; "#,
    r#"if [ "$s" -eq 0 ]; then mv -f "$n" "$i" || s=$?; fi; "#,
    r#"[ "$s" -eq 0 ] || rm -f "$n"; exit "$s""#,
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
                    .why(format!("kernel {version}'s initramfs, by ugrd as installkernel runs it (--no-rotate), from the restored /etc/ugrd/config.toml and the restored system's mounts, with the restored image's mode and owner")),
            );
        }
        if with_image {
            self.notes.push("Gentoo: ugrd remakes the initramfs in the rescue system's chroot, host-only and validated against the restored mounts; untested on a booted restore until the gentoo-ugrd guest's HoltTest1 passes (gentoo-finish.md GF7)".into());
        } else {
            self.problems.push("Gentoo: the initramfs generator is ugrd, but no kernel in /boot has an initramfs to remake".into());
        }
        cmds
    }
}

#[cfg(test)]
mod tests {
    use super::UGRD_ONE_IMAGE;
    use std::process::Command;

    /// UGRD_ONE_IMAGE with a stand-in ugrd on PATH (its arguments and
    /// TMPDIR logged, a key copied into $TMPDIR/initramfs_build as ugrd's
    /// build does, writing FILL to its output): the restored image's mode
    /// survives, a failure or an empty image leaves it as it was, no
    /// temporary is left, nor the build directory.
    #[test]
    fn ugrd_one_image_keeps_mode_and_the_old_image_on_failure() {
        let d = std::env::temp_dir().join(format!("bko-ugrd-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("bin")).unwrap();
        std::fs::create_dir_all(d.join("boot")).unwrap();
        let fake = d.join("bin/ugrd");
        std::fs::write(
            &fake,
            format!(
                "#!/bin/sh\necho \"$*\" >> {0}/args\necho \"$TMPDIR $(stat -c %a \"$TMPDIR\")\" >> {0}/tmpdirs\n\
                 mkdir -p \"$TMPDIR/initramfs_build/etc/keys\" && echo secret > \"$TMPDIR/initramfs_build/etc/keys/root.key\"\n\
                 [ \"$FILL\" = fail ] && exit 3\nprintf '%s' \"$FILL\" > \"$4\"\n",
                d.display()
            ),
        )
        .unwrap();
        let img = d.join("boot/initramfs-6.18.1.img");
        let run = |fill: &str| {
            Command::new("sh")
                .args(["-c", UGRD_ONE_IMAGE, "sh", "6.18.1", img.to_str().unwrap()])
                .env("PATH", format!("{}:/usr/bin:/bin", d.join("bin").display()))
                .env("FILL", fill)
                .status()
                .unwrap()
        };
        use std::os::unix::fs::PermissionsExt;
        crate::testutil::executable(&fake);
        std::fs::write(&img, "old").unwrap();
        std::fs::set_permissions(&img, std::fs::Permissions::from_mode(0o640)).unwrap();
        assert!(run("new").success());
        assert_eq!(std::fs::read_to_string(&img).unwrap(), "new");
        assert_eq!(std::fs::metadata(&img).unwrap().permissions().mode() & 0o7777, 0o640);
        assert!(!run("fail").success());
        assert!(!run("").success());
        assert_eq!(std::fs::read_to_string(&img).unwrap(), "new");
        let left: Vec<_> = std::fs::read_dir(d.join("boot")).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left.len(), 1, "{left:?}");
        let args = std::fs::read_to_string(d.join("args")).unwrap();
        assert_eq!(
            args.lines().next(),
            Some(format!("--no-rotate --kver 6.18.1 {}/boot/.bko-holt-ugrd-6.18.1", d.display()).as_str())
        );
        // Each run's TMPDIR: a fresh private directory, gone afterwards
        // with ugrd's build directory (and the key copied into it), on
        // success and on failure alike.
        let tmps = std::fs::read_to_string(d.join("tmpdirs")).unwrap();
        assert_eq!(tmps.lines().count(), 3, "{tmps}");
        for l in tmps.lines() {
            let (dir, mode) = l.rsplit_once(' ').unwrap();
            assert!(dir.starts_with("/tmp/.bko-holt-ugrd."), "{l}");
            assert_eq!(mode, "700", "{l}");
            assert!(!std::path::Path::new(dir).exists(), "{l}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
