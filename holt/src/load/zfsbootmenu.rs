//! `load`'s boot stage for a system booted by `ZFSBootMenu`
//! (docs/design/zfsbootmenu.md, decisions 3, 5-7; boot.zfsbootmenu,
//! `crate::zfsbootmenu`).  `ZFSBootMenu` is a standalone EFI image the OS
//! doesn't manage; it imports the pool, lists every boot environment (BE)
//! and kexecs the newest kernel in the chosen BE's own /boot.  So:
//!
//! 1. no loader is installed: the images came back with the ESP (fstab's
//!    /boot/efi), and a note names each with its version and SHA-256 as the
//!    dump read them;
//! 2. the booted BE's initramfs is remade by the boot stage's generator
//!    step (dracut on Void, for each kernel in its /lib/modules), with the
//!    restored /etc/hostid and key file in it;
//! 3. the inactive BEs, restored through their own backup sources
//!    (`load/zfs_be.rs`) and unmounted when the stage starts, keep their
//!    /boot as restored (decision 6): their initramfs hold the same hostid,
//!    and `ZFSBootMenu` imports the pool by name;
//! 4. `efi_entries` makes the source's NVRAM entries again, in its order.
//!
//! Refused in the plan: a BE pool missing from the layout, a pool whose
//! bootfs isn't among its datasets, and no image on an ESP that fstab
//! mounts and the layout makes.  Without NVRAM entries (--no-nvram,
//! --removable) a copy finds `ZFSBootMenu` only at the firmware's fallback
//! path (EFI/BOOT/BOOTX64.EFI on x86-64).
//!
//! Also here, for any ZFS encryption root, not `ZFSBootMenu`'s only: a key
//! file inside the restored tree (keylocation=file:///etc/zfs/zroot.key on
//! a dataset of the pool), whose content --key-file gave; after the restore
//! the restored file, a link on its path followed inside the target
//! (`bko-holt key-path`), must be that key, or the initramfs would carry
//! one that doesn't open the pool.

use super::commands::{Builder, Cmd};
use super::shell_quote;
use crate::json::Value;
use crate::keylink;
use std::collections::HashSet;

/// The shell test that key file R holds the key in file K (shell words:
/// quoted already, or a variable, `keylink::VAR`), else MSG on stderr and
/// exit 1.  A raw key (RAW) is read whole, 32 bytes, so it must be the same
/// byte for byte.  A passphrase or hex key is read by libzfs's
/// `get_key_material_raw` (`lib/libzfs/libzfs_crypto.c`, `OpenZFS` 2.4.4)
/// with `getline()`, which drops one '\n' at the end and nothing else ("\r"
/// stays): so the two files may also differ by one '\n' at the end of either
/// (a key file written by `echo PASSPHRASE >`, as the `ZFSBootMenu` guide
/// has it).  Any other difference fails.
fn key_file_check(k: &str, r: &str, raw: bool, msg: &str) -> String {
    // autoreviewed: original kept
    let same = if raw {
        format!("cmp -s {k} {r}")
    } else {
        // The same, or K is R and a newline, or R is K and a newline.
        format!(
            "cmp -s {k} {r} || echo | cat {r} - | cmp -s {k} - || echo | cat {k} - | cmp -s - {r}"
        )
    };
    format!("{same} || {{ echo {} >&2; exit 1; }}", shell_quote(msg))
}

/// What the check of a restored key file says when it can't pass.
struct KeyFileTexts {
    /// `bko-holt key-path` refused the file, and said why itself.
    refused: String,
    /// `bko-holt key-path` couldn't be run; its exit status comes after this.
    not_run: String,
    /// The file isn't the key.
    another_key: String,
}

impl KeyFileTexts {
    /// Those on Linux, where the step fails, for encryption root NAME: PATH is
    /// its key file on the restored system, KEY the file --key-file gave.
    fn errors(name: &str, path: &str, key: &str) -> Self {
        // autorewritten
        Self {
            refused: format!(
                "ZFS encryption root {name}: bko-holt key-path refused the restored key file {path} (above), so it can't be checked against the key --key-file {name}={key} gave, and the initramfs may carry no key that opens the pool. Nothing was changed: the pool opens with that key. To go on, put {path} (or the file a symbolic link on its path leads to, on a filesystem the restore brings back) back in the restored tree as the source had it, and run the boot stage again"
            ),
            not_run: format!(
                "ZFS encryption root {name}: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so the restored key file {path} was not checked; exit status"
            ),
            another_key: format!(
                "ZFS encryption root {name}: the restored {path} is not the key --key-file {name}={key} gave, so the initramfs would carry a key that does not open the pool; give the key the source kept there"
            ),
        }
    }

    /// Those on the other systems, where the step only warns.
    fn warnings(name: &str, path: &str, key: &str) -> Self {
        // autorewritten
        Self {
            refused: format!(
                "warning: ZFS encryption root {name}: the restored key file {path} can't be checked (above): if it isn't the key --key-file {name}={key} gave, {name} stays locked"
            ),
            not_run: format!(
                "warning: ZFS encryption root {name}: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so the restored key file {path} was not checked; exit status"
            ),
            another_key: format!(
                "warning: ZFS encryption root {name}: the restored {path}, where the restored system looks for its key, is not the key --key-file {name}={key} gave: put that key there, or {name} stays locked"
            ),
        }
    }
}

/// The note on IMAGE, one of boot.zfsbootmenu's, as the dump read it (point
/// 1 of this module's doc).
fn zbm_image_note(image: &Value) -> String {
    // autorewritten
    let path = image.get_str("path").unwrap_or_default();
    let esp = image.get_str("esp_mount").unwrap_or_default();
    let version = match (image.get_str("version"), image.get_str("osrel")) {
        (Some(version), _) => format!("version {version}"),
        (None, Some(osrel)) => {
            format!("version not recorded (its .osrel is its build system's, {osrel})")
        }
        (None, None) => "version not recorded".to_string(),
    };
    let kernel = image
        .get_str("kernel")
        .map(|k| format!(", kernel {k}"))
        .unwrap_or_default();
    // Null when the dump couldn't read it ("" from a dump before ext-audit
    // 007).
    let sha256 = image
        .get_str("sha256")
        .filter(|sum| !sum.is_empty())
        .unwrap_or("not recorded");
    format!(
        "ZFSBootMenu: its image {path} on the ESP at {esp} ({version}{kernel}, SHA-256 {sha256}) comes back with the ESP; nothing is installed"
    )
}

impl Builder<'_> {
    /// boot.zfsbootmenu, when the source booted (or holds) `ZFSBootMenu`.
    pub(crate) fn zbm(&self) -> Option<&Value> {
        self.layout
            .v
            .at(&["boot", "zfsbootmenu"])
            .filter(|v| v.as_object().is_some())
    }

    /// The path of encryption root DS's key file when it lies inside the
    /// restored tree: keylocation=file://PATH and the deepest of the
    /// source's mounts above PATH is a ZFS dataset (not a keystore on
    /// another filesystem, which `keystores()` fills).
    pub(crate) fn key_file_in_tree(&self, ds: &Value) -> Option<String> {
        self.key_file_and_dataset(ds)
            .map(|(path, _)| path.to_string())
    }

    /// Where DS's `key_file_in_tree` is, to say with it why load can't take
    /// the key from there: the file is restored after the datasets are made.
    pub(crate) fn key_file_kept(&self, ds: &Value) -> Option<String> {
        // autorewritten
        let (path, dataset) = self.key_file_and_dataset(ds)?;
        // Encrypted, unless the dump says otherwise.
        let unencrypted = self
            .dataset(dataset)
            .is_some_and(|d| matches!(d.get_str("encryption"), Some("off" | "-")));
        Some(if unencrypted {
            format!("{path}, which is restored after the datasets are made")
        } else {
            format!("{path}, inside the encrypted datasets")
        })
    }

    /// DS's `key_file_in_tree`, and the dataset that holds it.
    fn key_file_and_dataset<'v>(&'v self, ds: &'v Value) -> Option<(&'v str, &'v str)> {
        // autorewritten
        let path = ds.get_str("keylocation")?.strip_prefix("file://")?;
        let above_path = |dir: &str| {
            dir == "/"
                || path
                    .strip_prefix(dir.trim_end_matches('/'))
                    .is_some_and(|rest| rest.starts_with('/'))
        };
        let (_, fstype, dataset) = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .filter_map(|m| {
                let source = m.get_str("source").unwrap_or_default();
                Some((m.get_str("target")?, m.get_str("fstype")?, source))
            })
            .filter(|(target, ..)| above_path(target))
            // The deepest; of two at one place the last, which covers the
            // other.
            .max_by_key(|(target, ..)| target.len())?;
        (fstype == "zfs").then_some((path, dataset))
    }

    /// The boot stage's check of each encryption root whose key file is in
    /// the tree restored at T and whose key --key-file gave: the restored
    /// file is that key, byte for byte but for the one newline at the end
    /// libzfs drops from a passphrase or hex key (`key_file_check`).  It is
    /// never rewritten.
    ///
    /// On Linux the step fails on another key, on a file that `bko-holt
    /// key-path` refuses and when key-path can't be run: the initramfs made
    /// after it carries the file.  Elsewhere no initramfs does, and each of
    /// these is only a warning.
    pub(crate) fn zfs_key_file_checks(&self, t: &str) -> Vec<Cmd> {
        self.layout
            .arr(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .filter_map(|ds| self.zfs_key_file_step(t, ds))
            .collect()
    }

    /// `zfs_key_file_checks`' step for dataset DS, if it needs one.
    fn zfs_key_file_step(&self, t: &str, ds: &Value) -> Option<Cmd> {
        // autorewritten
        let name = ds.get_str("name").unwrap_or_default();
        if ds.get_str("encryptionroot") != Some(name) {
            return None;
        }
        let key = self.opts.key_file(name)?;
        let path = self.key_file_in_tree(ds)?;
        let raw = ds.get_str("keyformat") == Some("raw");

        // PATH as the restored system reads it (its initramfs, a chroot at
        // T's root): resolved inside T (docs/design/geli-zfs-key-link.md),
        // never followed in the rescue system, where an absolute link or
        // `..` past / would compare the rescuer's file.  After a refusal the
        // restored file can't be shown to be the key, so the script fails.
        let script = |texts: &KeyFileTexts| {
            format!(
                "k=$({}) || {{ s=$?; case $s in {}|{}) echo {} >&2 ;; *) echo {} \"$s\" >&2 ;; esac; exit $s; }}; {}",
                keylink::call(t, &path, false, keylink::Why::Stderr),
                keylink::REFUSED,
                keylink::REFUSED_LINK,
                shell_quote(&texts.refused),
                shell_quote(&texts.not_run),
                key_file_check(&shell_quote(key), keylink::VAR, raw, &texts.another_key),
            )
        };
        let step = |script: &str| {
            Cmd::new(&["sh", "-c", script]).why(format!(
                "{name}: the restored key file {path} must be the key it was made with"
            ))
        };
        // (Linux has no `Family`.)
        Some(if self.fam.is_none() {
            step(&script(&KeyFileTexts::errors(name, &path, key)))
        } else {
            let script = script(&KeyFileTexts::warnings(name, &path, key));
            step(&format!("( {script} ) || :")).warns()
        })
    }

    /// The zfsbootmenu boot arm's notes and refusals (it runs nothing: the
    /// initramfs step and `efi_entries` are the stage's own).
    pub(crate) fn zfsbootmenu_boot_cmds(&mut self) -> Vec<Cmd> {
        let images: Vec<String> = self.zbm_list("images").iter().map(zbm_image_note).collect();
        self.notes.extend(images);
        self.problems.extend(self.zbm_pool_problems());
        self.problems.extend(self.zbm_no_image_problem());
        self.notes.extend(self.zbm_inactive_bes_note());
        self.notes.extend(self.zbm_no_fallback_note());
        Vec::new()
    }

    /// boot.zfsbootmenu's list KEY, empty when the dump has none.
    fn zbm_list(&self, key: &str) -> &[Value] {
        self.zbm().map_or(&[], |zbm| zbm.arr_at(&[key]))
    }

    /// The refusals of the pools `ZFSBootMenu` finds its BEs on: the layout
    /// lacks the pool, or its bootfs.
    fn zbm_pool_problems(&self) -> Vec<String> {
        // autorewritten
        let names = |list: &str| -> HashSet<&str> {
            let entries = self.layout.arr(&["storage", "zfs", "tools", list]);
            entries.iter().filter_map(|e| e.get_str("name")).collect()
        };
        let pools = names("imported_pools");
        let datasets = names("datasets");
        let mut problems = Vec::new();
        for pool in self.zbm_list("pools") {
            let name = pool.get_str("name").unwrap_or_default();
            if !pools.contains(name) {
                problems.push(format!("ZFSBootMenu: its boot environments' pool {name} isn't in the layout, so nothing it boots would be restored"));
            } else if let Some(bootfs) = pool.get_str("bootfs").filter(|b| !datasets.contains(b)) {
                problems.push(format!("ZFSBootMenu: pool {name}'s bootfs {bootfs} isn't among the layout's datasets, so ZFSBootMenu would have no default boot environment"));
            }
        }
        problems
    }

    /// The refusal when none of the images comes back (point 1 of this
    /// module's doc): that takes an ESP that fstab mounts and this layout
    /// makes.
    fn zbm_no_image_problem(&self) -> Option<String> {
        // autorewritten
        let images = self.zbm_list("images");
        let fstab = self.layout.arr(&["storage", "fstab"]);
        let comes_back = |esp: &str| {
            fstab.iter().any(|line| {
                line.get_str("file") == Some(esp)
                    && line
                        .get_str("resolves_to")
                        .is_some_and(|device| self.names.dev(device).is_some())
            })
        };
        let mut esps = images.iter().filter_map(|i| i.get_str("esp_mount"));
        if esps.any(comes_back) {
            return None;
        }
        let listed: Vec<String> = images
            .iter()
            .map(|image| {
                let path = image.get_str("path").unwrap_or_default();
                let esp = image.get_str("esp_mount").unwrap_or_default();
                format!("{path} on {esp}")
            })
            .collect();
        let listed = if listed.is_empty() {
            "the dump lists none".to_string()
        } else {
            listed.join(", ")
        };
        Some(format!(
            "ZFSBootMenu: no image of it is on an ESP that fstab mounts and this layout makes ({listed}), so the restore wouldn't bring it back"
        ))
    }

    /// The note on the inactive BEs restored, whose /boot isn't touched
    /// (point 3 of this module's doc).
    fn zbm_inactive_bes_note(&self) -> Option<String> {
        // autorewritten
        let restored = self.restored_bes();
        if restored.is_empty() {
            return None;
        }
        let names: Vec<&str> = restored.iter().map(|be| be.name.as_str()).collect();
        Some(format!(
            "ZFSBootMenu: only the booted boot environment's initramfs is remade; {}'s /boot stay as restored (each holds the same /etc/hostid, and ZFSBootMenu imports the pool by name)",
            names.join(", ")
        ))
    }

    /// The note when the options leave out the NVRAM entries and no image is
    /// where the firmware looks without one.  Nothing is written there: the
    /// ESP keeps what the source had (decision 7).
    fn zbm_no_fallback_note(&self) -> Option<String> {
        // autorewritten
        // The source machine's path, not the rescue system's.
        let fallback = crate::arch::names_of_dump(&self.layout.v).fallback;
        let left_out = if self.opts.no_nvram {
            "--no-nvram: no NVRAM entry is made".to_string()
        } else if self.opts.removable {
            format!("--removable: nothing is copied to {fallback}")
        } else {
            return None;
        };
        // (The ESP is FAT, which ignores case.)
        let mut paths = self
            .zbm_list("images")
            .iter()
            .filter_map(|i| i.get_str("path"));
        if paths.any(|path| path.eq_ignore_ascii_case(fallback)) {
            return None;
        }
        Some(format!(
            "ZFSBootMenu: {left_out}, and the ESP has no ZFSBootMenu image at {fallback} (the source had none), so firmware without the source's NVRAM entries won't boot the copy by itself; add an entry for its image (efibootmgr --create --loader) or copy it to that path"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::key_file_check;

    /// An image the dump couldn't hash (null, or "" from an older dump):
    /// its note says the SHA-256 was not recorded (ext-audit 007).
    #[test]
    fn unhashed_image_sha256_not_recorded() {
        use crate::load::layout::Layout;
        use crate::load::target::Mapping;
        let h = r#""sha256": "d4c2af93db661730e74d923c712a699c3d9f05681329c4db4d3ca2bfb6cdf84b""#;
        let src = include_str!("../../tests/corpus/void-zbm/src.json");
        assert_eq!(src.matches(h).count(), 2);
        let src = src
            .replacen(h, r#""sha256": null"#, 1)
            .replacen(h, r#""sha256": """#, 1);
        let l = Layout::from_json(crate::json::parse(&src).unwrap()).unwrap();
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()])
        else {
            unreachable!()
        };
        let b = crate::load::commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "sdq".into())],
                ..Mapping::default()
            },
        );
        let zbm: Vec<&String> = b
            .notes
            .iter()
            .filter(|n| n.starts_with("ZFSBootMenu: its image "))
            .collect();
        assert_eq!(zbm.len(), 2, "{:?}", b.notes);
        for n in zbm {
            assert!(n.contains(", SHA-256 not recorded) comes back"), "{n}");
        }
    }

    /// The key file check run by sh on real files: the same key passes, and
    /// so does one '\n' more at the end of either file (what libzfs drops
    /// from a passphrase); "\r\n", two newlines more, a different key or a
    /// missing file fail.  A raw key passes only byte for byte.
    #[test]
    fn key_file_check_allows_the_newline_libzfs_drops() {
        let dir = crate::testutil::TempDir::new("zbm-key");
        let (k, r) = (
            dir.path().join("disk passphrase"),
            dir.path().join("zroot.key"),
        );
        let run = |key: &[u8], restored: Option<&[u8]>, raw: bool| -> (bool, String) {
            std::fs::write(&k, key).unwrap();
            let _ = std::fs::remove_file(&r);
            if let Some(b) = restored {
                std::fs::write(&r, b).unwrap();
            }
            let o = std::process::Command::new("sh")
                .arg("-c")
                .arg(key_file_check(
                    &crate::load::shell_quote(k.to_str().unwrap()),
                    &crate::load::shell_quote(r.to_str().unwrap()),
                    raw,
                    "zroot: not the key",
                ))
                .output()
                .unwrap();
            assert_eq!(
                std::fs::read(&k).unwrap(),
                key,
                "the given key is left as it was"
            );
            if let Some(b) = restored {
                assert_eq!(
                    std::fs::read(&r).unwrap(),
                    b,
                    "the restored key file is left as it was"
                );
            }
            (
                o.status.success(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
            )
        };
        for (key, restored) in [
            (&b"SomeKeyphrase"[..], &b"SomeKeyphrase"[..]),
            (b"SomeKeyphrase", b"SomeKeyphrase\n"),
            (b"SomeKeyphrase\n", b"SomeKeyphrase"),
            (b"SomeKeyphrase\n", b"SomeKeyphrase\n"),
            (b"two words", b"two words\n"),
        ] {
            let (ok, err) = run(key, Some(restored), false);
            assert!(ok && err.is_empty(), "{key:?} {restored:?}: {err}");
        }
        for (key, restored) in [
            (&b"SomeKeyphrase"[..], &b"SomeKeyphrase\r\n"[..]),
            (b"SomeKeyphrase", b"SomeKeyphrase\n\n"),
            (b"SomeKeyphrase\n\n", b"SomeKeyphrase"),
            (b"SomeKeyphrase", b"SomeKeyphrase "),
            (b"SomeKeyphrase", b"SomeKeyphras\n"),
            (b"SomeKeyphrase", b"OtherKeyphrase"),
            (b"SomeKeyphrase", b"\nSomeKeyphrase"),
            (b"SomeKeyphrase", b""),
            (b"SomeKeyphrase", b"\n"),
        ] {
            let (ok, err) = run(key, Some(restored), false);
            assert!(
                !ok && err == "zroot: not the key\n",
                "{key:?} {restored:?}: {err}"
            );
        }
        let (ok, err) = run(b"SomeKeyphrase", None, false);
        assert!(!ok && err.ends_with("zroot: not the key\n"), "{err}");
        // Raw: 32 bytes read whole, so a newline more is a different key.
        let rawkey: Vec<u8> = (0u8..32).collect();
        assert!(run(&rawkey, Some(&rawkey), true).0);
        let mut nl = rawkey.clone();
        nl.push(b'\n');
        assert!(!run(&rawkey, Some(&nl), true).0);
        assert!(!run(&nl, Some(&rawkey), true).0);
    }
}
