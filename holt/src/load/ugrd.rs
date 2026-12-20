//! Gentoo's ugrd (docs/design/gentoo-finish.md GF7, D6): each kernel's
//! initramfs remade in the chroot, as installkernel's ugrd hook makes it.
//!
//! What ugrd reads when it builds (its `hostonly` and `validate`, on by
//! default; ugrd's docs/configuration.md and src/ugrd/fs/mounts.py): the
//! root mount and its LUKS container from /proc/mounts, blkid,
//! /sys/devices/virtual/block and `cryptsetup luksDump`, the ciphers from
//! /proc/crypto, and the kernel version from `uname -r` unless `--kver`
//! names it.  /proc/mounts lists only the mounts under the reader's root,
//! by their paths there, so in load's chroot ugrd sees the restored tree's
//! mounts (the restored LUKS opened under the name the source's ugrd gave
//! it, the same UUIDs, btrfs's subvol=@) and not the rescue system's.
//! `--kver K` stands in for the rescue kernel's `uname -r`.  Its own
//! configuration (/etc/ugrd/config.toml, restored) is read as it is: no
//! option overrides it, and `--no-hostonly` or `--no-validate` aren't
//! given, so what the source's ugrd checked is checked again.
//! `--no-rotate`, as installkernel's 52-ugrd.install passes it: no `.old`
//! copy of the image is left.  ugrd writes to a new file beside the image
//! (the hook writes to installkernel's staging area too), which gets the
//! restored image's mode and owner and then replaces it: a failed run
//! leaves the restored image as it was.
//!
//! Not yet tried on a booted guest (GF7's `gentoo-ugrd`): whether ugrd's
//! validation passes in a rescue chroot (the rescue kernel's /proc/crypto
//! and /proc/cmdline) is the HoltTest1 run's to show, and the plan says so.

use super::commands::{Builder, Cmd, restorable_key_file};
use crate::json::Value;

/// `sh -c UGRD_ONE_IMAGE sh K IMAGE`: ugrd's image for kernel K, made as
/// `IMAGE`'s directory's `.bko-holt-ugrd-K`, given IMAGE's mode and owner
/// (a symlink's or a missing image's: ugrd's own), then moved over it.
/// Empty or failed, it's removed and the restored image stays.  ugrd
/// builds in `$TMPDIR/initramfs_build` (its `tmpdir`, /tmp by default)
/// and leaves it there, a copy of every key file it puts in the image
/// with it: TMPDIR is a private directory of bko-holt's own (`mktemp -d`,
/// mode 0700) under the restored /tmp, removed whatever ugrd did, so the
/// restored tree gets nothing ugrd built.  TMPDIR overrides config.toml's
/// `tmpdir` (ugrd's get_tmpdir runs after the config is read); an
/// absolute `build_dir` there is built in as the source's ugrd did.
pub(crate) const UGRD_ONE_IMAGE: &str = "k=$1; i=$2; n=\"${i%/*}/.bko-holt-ugrd-$k\"; rm -f \"$n\" || exit; \
o=; if [ -f \"$i\" ] && [ ! -h \"$i\" ]; then o=$(stat -c '%a %u:%g' \"$i\") || exit; fi; \
d=$(mktemp -d /tmp/.bko-holt-ugrd.XXXXXX) || exit; \
TMPDIR=\"$d\" ugrd --no-rotate --kver \"$k\" \"$n\"; s=$?; rm -rf \"$d\"; \
if [ \"$s\" -eq 0 ] && [ ! -s \"$n\" ]; then echo \"ugrd made no image at $n\" >&2; s=1; fi; \
if [ \"$s\" -eq 0 ] && [ -n \"$o\" ]; then { chown \"${o#* }\" \"$n\" && chmod \"${o%% *}\" \"$n\"; } || s=$?; fi; \
if [ \"$s\" -eq 0 ]; then mv -f \"$n\" \"$i\" || s=$?; fi; \
[ \"$s\" -eq 0 ] || rm -f \"$n\"; exit \"$s\"";

fn st(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

impl Builder<'_> {
    /// Gentoo's `ugrd` generator: each kernel's /boot/initramfs-K.img by
    /// `UGRD_ONE_IMAGE`, the kernels as dracut's arm walks them.  Refused
    /// when ugrd isn't installed, when a container's key file wasn't there
    /// at the dump, or for a detached LUKS header.
    pub(crate) fn gentoo_ugrd(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        if self.layout.str_at(&["boot", "packages", "ugrd"]).is_none() {
            self.problems.push("Gentoo: installkernel's initramfs generator is ugrd, but sys-kernel/ugrd isn't installed: nothing in the restored system can remake the images".into());
            return out;
        }
        for c in self
            .layout
            .arr(&["boot", "initramfs", "ugrd", "cryptsetup"])
            .to_vec()
        {
            let name = st(&c, "name").unwrap_or_default();
            if let Some(h) = st(&c, "header_file") {
                self.problems.push(format!("Gentoo: ugrd opens {name} with the detached LUKS header {h}, which bko-holt load doesn't make"));
                continue;
            }
            // A key_type (its own, or config.toml's cryptsetup_key_type):
            // the key is what that type's key_command makes of the file
            // (gpg's: `gpg --decrypt`), not the file's bytes, so no keyslot
            // can be made of it.  Only --key-file's key (the decrypted
            // one) makes a container the restored image opens.
            if let (Some(kt), Some(k)) = (st(&c, "key_type"), st(&c, "key_file")) {
                let path = k.strip_suffix(":ugrd-key-type").unwrap_or(&k);
                let how = if kt == "gpg" {
                    format!("decrypts {path} with gpg at boot")
                } else {
                    format!("unlocks it with what key_type {kt}'s key_command makes of {path}")
                };
                if self.opts.key_file(&name).is_some() {
                    self.notes.push(format!("Gentoo: ugrd's initramfs {how}: {name} is made with --key-file's key, which must be that key, and the restored {path} stays as it was"));
                } else {
                    self.problems.push(format!("Gentoo: ugrd's initramfs {how} (key_type {kt}) to open {name}: bko-holt can't make a keyslot of that key from the file, so the remade image couldn't unlock {name}: give --key-file {name}=FILE with the key itself"));
                }
                continue;
            }
            let Some(k) = st(&c, "key_file").filter(|k| restorable_key_file(k)) else {
                continue;
            };
            if c.get("key_present").and_then(Value::as_bool) == Some(false) {
                self.problems.push(format!("Gentoo: ugrd's config.toml puts the key file {k} for {name} in the initramfs, but it wasn't there when the dump was made: ugrd would refuse to build, and the restored container would have no keyslot of it"));
            }
        }
        for l in self
            .layout
            .arr(&["boot", "initramfs", "ugrd", "unread_lines"])
            .iter()
            .filter_map(Value::as_str)
        {
            self.notes.push(format!("Gentoo: ugrd's config.toml line {l:?} sets up its LUKS containers in a way bko-holt doesn't read: a key file it names gets no keyslot of its own"));
        }
        let mut with_image = 0;
        for k in self.layout.arr(&["boot", "kernels", "installed"]).to_vec() {
            let Some(v) = st(&k, "version") else { continue };
            if k.get("dir").is_some_and(|d| !d.is_null()) || k.get("initrd_bytes").is_none_or(Value::is_null) {
                continue;
            }
            with_image += 1;
            if k.get("modules_installed").and_then(Value::as_bool) != Some(true) {
                self.notes.push(format!("Gentoo: kernel {v} has no /lib/modules/{v}, so ugrd can't remake its initramfs; the restored one stays"));
                continue;
            }
            out.push(
                Cmd::new(&["chroot", t, "sh", "-c", UGRD_ONE_IMAGE, "sh", &v, &format!("/boot/initramfs-{v}.img")])
                    .why(format!("kernel {v}'s initramfs, by ugrd as installkernel runs it (--no-rotate), from the restored /etc/ugrd/config.toml and the restored system's mounts, with the restored image's mode and owner")),
            );
        }
        if with_image == 0 {
            self.problems.push("Gentoo: the initramfs generator is ugrd, but no kernel in /boot has an initramfs to remake".into());
        } else {
            self.notes.push("Gentoo: ugrd remakes the initramfs in the rescue system's chroot, host-only and validated against the restored mounts; untested on a booted restore until the gentoo-ugrd guest's HoltTest1 passes (gentoo-finish.md GF7)".into());
        }
        out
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
        std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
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
