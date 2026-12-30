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
///
/// So does a file that can't be read, as nothing and a newline are the same as
/// a file with only a newline: both are read to their end before a newline is
/// added to either (cat says on stderr why it can't).  A K that is no regular
/// file (`<(...)`) has been read up by the first cmp.  Nor is one on stdin
/// (`/dev/stdin`) compared again, as a pipe is stdin there: with one newline
/// more or less it fails.
fn key_file_check(k: &str, r: &str, raw: bool, msg: &str) -> String {
    // autorewritten
    let same = if raw {
        format!("cmp -s {k} {r}")
    } else {
        // The same, or K is R and a newline, or R is K and a newline.
        format!(
            "cmp -s {k} {r} || {{ [ -f {k} ] && cat {k} {r} >/dev/null && {{ echo | cat {r} - | cmp -s {k} - || echo | cat {k} - | cmp -s - {r}; }}; }} </dev/null"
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
    use crate::json::{Value, parse};
    use crate::load::commands::{Built, Cmd, build};
    use crate::load::layout::Layout;
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args};
    use crate::testutil::{TempDir, executable};
    use std::ops::Range;
    use std::process::Command;

    /// Void as `ZFSBootMenu`'s guide installs it, from the corpus: two images
    /// on the ESP, the BE void booted, void-6.18 not; and the same on an
    /// encrypted pool, its key file in the BE.
    const VOID: &str = include_str!("../../tests/corpus/void-zbm/src.json");
    const VOID_ENC: &str = include_str!("../../tests/corpus/void-zbm-enc/src.json");

    const IMAGES: &str = "boot/zfsbootmenu/images";
    const POOLS: &str = "boot/zfsbootmenu/pools";
    const DATASETS: &str = "storage/zfs/tools/datasets";
    const MOUNTS: &str = "storage/mounts";
    const KEYLOCATION: &str = "storage/zfs/tools/datasets/0/keylocation";
    const KEYFORMAT: &str = "storage/zfs/tools/datasets/0/keyformat";

    /// A change to a dump: the path of a field, and its new value in JSON.
    type Change<'a> = (&'a str, &'a str);

    fn changed(dump: &str, changes: &[Change<'_>]) -> Value {
        let mut dump = parse(dump).unwrap();
        for (path, json) in changes {
            let (parent, field) = path.rsplit_once('/').unwrap();
            let parent: Vec<&str> = parent.split('/').collect();
            let value = parse(json).unwrap();
            dump.at_mut(&parent).unwrap().put(field, value);
        }
        dump
    }

    fn plan(dump: &Value, args: &[&str]) -> Built {
        let args = [&["l.json"], args].concat();
        let args: Vec<String> = args.into_iter().map(String::from).collect();
        let Ok(Parsed::Run(opts)) = parse_args(&args) else {
            panic!("{args:?}")
        };
        let mut mapping = Mapping::default();
        mapping.pairs.push(("vda".into(), "sdq".into()));
        build(&Layout::from_json(dump.clone()).unwrap(), &opts, &mapping)
    }

    /// What LINES, a plan's notes or problems, say of `ZFSBootMenu`.
    fn of_zbm(lines: &[String]) -> Vec<&str> {
        let texts = lines.iter().map(|l| l.strip_prefix("ZFSBootMenu: "));
        texts.flatten().collect()
    }

    /// The boot stage's checks of the restored key files.
    fn checks(b: &Built) -> Vec<&Cmd> {
        let is_check = |c: &&Cmd| c.argv.iter().any(|word| word.contains("cmp -s"));
        b.stage(Stage::Boot).iter().filter(is_check).collect()
    }

    /// A stand-in for bko-holt in DIR.  It leaves its words in a file, then
    /// names the file $FOUND, or fails with the status $CODE if that isn't 0.
    fn stand_in(dir: &TempDir) -> String {
        const SCRIPT: &str = r#"#!/bin/sh
printf '%s|' "$@" > "$0.asked"
[ "$CODE" = 0 ] && echo "$FOUND" && exit
echo why >&2
exit "$CODE"
"#;
        let holt = dir.path().join("bko-holt");
        std::fs::write(&holt, SCRIPT).unwrap();
        executable(&holt);
        holt.to_str().unwrap().to_string()
    }

    /// STEP, a key file's check, run by sh with bko-holt HOLT ("": the one in
    /// DIR, by PATH), which names the file FOUND or fails with CODE: its exit
    /// status, and what it says.
    fn run(step: &Cmd, dir: &TempDir, holt: &str, code: u8, found: &str) -> (Option<i32>, String) {
        let path = format!("{}:/usr/bin:/bin", dir.path().display());
        let code = code.to_string();
        let mut sh = Command::new("/bin/sh");
        sh.args(&step.argv[1..]).env_clear();
        sh.env("PATH", path).env("BKO_HOLT", holt);
        sh.env("CODE", code).env("FOUND", found);
        let out = sh.output().unwrap();
        assert_eq!(out.stdout, b"");
        (out.status.code(), String::from_utf8(out.stderr).unwrap())
    }

    /// Each image's note, in the dump's order, then the other two notes.  One
    /// the dump couldn't hash (null, or "" from an older dump) has no SHA-256
    /// (ext-audit 007).
    #[test]
    fn a_note_for_each_image_then_the_others() {
        const IN_ORDER: &str = r#"[
            {"path": "EFI/ZBM/A.EFI", "esp_mount": "/boot/efi", "version": "3.1.0", "osrel": "ZFSBootMenu", "kernel": "6.12.63_1", "sha256": "d4c2"},
            {"path": "EFI/é 'b'.EFI", "esp_mount": "/efi", "version": null, "osrel": "Void Linux", "kernel": "6.18", "sha256": null},
            {"path": "C.EFI", "esp_mount": "/efi", "version": 3, "osrel": null, "kernel": null, "sha256": ""},
            {}]"#;
        let b = plan(&changed(VOID, &[(IMAGES, IN_ORDER)]), &["--no-nvram"]);
        let expected = [
            "its image EFI/ZBM/A.EFI on the ESP at /boot/efi (version 3.1.0, kernel 6.12.63_1, SHA-256 d4c2) comes back with the ESP; nothing is installed",
            "its image EFI/é 'b'.EFI on the ESP at /efi (version not recorded (its .osrel is its build system's, Void Linux), kernel 6.18, SHA-256 not recorded) comes back with the ESP; nothing is installed",
            "its image C.EFI on the ESP at /efi (version not recorded, SHA-256 not recorded) comes back with the ESP; nothing is installed",
            "its image  on the ESP at  (version not recorded, SHA-256 not recorded) comes back with the ESP; nothing is installed",
            "only the booted boot environment's initramfs is remade; void-6.18's /boot stay as restored (each holds the same /etc/hostid, and ZFSBootMenu imports the pool by name)",
            "--no-nvram: no NVRAM entry is made, and the ESP has no ZFSBootMenu image at EFI/BOOT/BOOTX64.EFI (the source had none), so firmware without the source's NVRAM entries won't boot the copy by itself; add an entry for its image (efibootmgr --create --loader) or copy it to that path",
        ];
        assert_eq!(of_zbm(&b.notes), expected);
    }

    #[test]
    fn refused_without_its_pool_bootfs_or_image() {
        const NONE: &str = "no image of it is on an ESP that fstab mounts and this layout makes (the dump lists none), so the restore wouldn't bring it back";
        const BOTH: &str = "no image of it is on an ESP that fstab mounts and this layout makes (EFI/ZBM/VMLINUZ-BACKUP.EFI on /boot/efi, EFI/ZBM/VMLINUZ.EFI on /boot/efi), so the restore wouldn't bring it back";
        const ELSEWHERE: &str = "no image of it is on an ESP that fstab mounts and this layout makes ( on , A.EFI on /efi), so the restore wouldn't bring it back";
        const NO_TANK: &str = "its boot environments' pool tank isn't in the layout, so nothing it boots would be restored";
        const NO_HOME: &str = "its boot environments' pool zroot/home isn't in the layout, so nothing it boots would be restored";
        const UNNAMED: &str = "its boot environments' pool  isn't in the layout, so nothing it boots would be restored";
        const BOOTFS_GONE: &str = "pool zroot's bootfs zroot/ROOT/gone isn't among the layout's datasets, so ZFSBootMenu would have no default boot environment";
        const BOOTFS_EMPTY: &str = "pool zroot's bootfs  isn't among the layout's datasets, so ZFSBootMenu would have no default boot environment";
        #[rustfmt::skip]
        let rows: &[(&[Change<'_>], &[&str])] = &[
            (&[], &[]),
            (&[(POOLS, r#"[{"name": "zroot", "bootfs": null}, {"name": "zroot", "bootfs": "zroot/home"}]"#)], &[]),
            // A pool that isn't there is said without its bootfs.
            (&[(POOLS, r#"[{"name": "tank", "bootfs": "tank/void"}, {"name": "zroot", "bootfs": "zroot/ROOT/gone"}]"#)], &[NO_TANK, BOOTFS_GONE]),
            // A dataset's name, or one that begins as the pool's, is no pool's.
            (&[(POOLS, r#"[{"name": "zroot/home"}]"#)], &[NO_HOME]),
            (&[(POOLS, r#"[{"bootfs": "zroot/home"}, {"name": "zroot", "bootfs": ""}]"#), (IMAGES, "[]")], &[UNNAMED, BOOTFS_EMPTY, NONE]),
            (&[("boot/zfsbootmenu", r#""3.1.0""#)], &[NONE]),
            (&[("storage/fstab/1/file", r#""/boot/efi/""#)], &[BOTH]),
            (&[("storage/fstab/1/resolves_to", "null")], &[BOTH]),
            (&[("storage/fstab/1/resolves_to", r#""vdz1""#)], &[BOTH]),
            (&[(IMAGES, r#"[{}, {"path": "A.EFI", "esp_mount": "/efi"}]"#)], &[ELSEWHERE]),
            // One image that comes back is enough, by any line of fstab.
            (&[(IMAGES, r#"[{"path": "A.EFI", "esp_mount": "/efi"}, {"esp_mount": "/boot/efi"}]"#)], &[]),
            (&[("storage/fstab", r#"[{"file": "/boot/efi", "resolves_to": null}, {"file": "/boot/efi", "resolves_to": "vda1"}]"#)], &[]),
        ];
        for (changes, expected) in rows {
            let b = plan(&changed(VOID, changes), &[]);
            assert_eq!(of_zbm(&b.problems), *expected, "{changes:?}");
        }
    }

    /// The note on the inactive BEs names those the backup has a source for.
    #[test]
    fn the_restored_boot_environments_are_named() {
        let kept = |dump| {
            let mut notes = plan(dump, &[]).notes;
            notes.retain(|n| n.contains("'s /boot stay as restored"));
            notes.join("\n")
        };
        let mut dump = changed(VOID, &[]);
        for list in [DATASETS, "storage/backup_sources"] {
            let list: Vec<&str> = list.split('/').collect();
            let list = dump.at_mut(&list).and_then(Value::as_array_mut).unwrap();
            let third = list[3].compact().replace("void-6.18", "void-6.12");
            list.push(parse(&third).unwrap());
        }
        let both = kept(&dump);
        assert!(both.contains("; void-6.12, void-6.18's /boot"), "{both}");
        let unsaved = changed(VOID, &[("storage/backup_sources/3/path", r#""/gone""#)]);
        assert_eq!(kept(&unsaved), "");
    }

    /// Without NVRAM entries the firmware looks at the fallback path of the
    /// source's machine alone.
    #[test]
    fn no_image_at_the_fallback_path_is_noted() {
        const NO_NVRAM: &str = "--no-nvram: no NVRAM entry is made";
        const X64: &str = "EFI/BOOT/BOOTX64.EFI";
        const AA64: &str = "EFI/BOOT/BOOTAA64.EFI";
        // The options, the source's machine and its path, an image's, and
        // what the options leave out if that is noted.
        #[rustfmt::skip]
        let rows: &[(&[&str], _, _, _, _)] = &[
            (&[], "x86_64", X64, "B.EFI", None),
            (&["--no-nvram"], "x86_64", X64, "B.EFI", Some(NO_NVRAM)),
            (&["--removable"], "x86_64", X64, "B.EFI", Some("--removable: nothing is copied to EFI/BOOT/BOOTX64.EFI")),
            (&["--no-nvram", "--removable"], "x86_64", X64, "B.EFI", Some(NO_NVRAM)),
            (&["--no-nvram"], "x86_64", X64, "efi/Boot/bootx64.efi", None),
            (&["--no-nvram"], "x86_64", X64, "/EFI/BOOT/BOOTX64.EFI", Some(NO_NVRAM)),
            (&["--removable"], "aarch64", AA64, X64, Some("--removable: nothing is copied to EFI/BOOT/BOOTAA64.EFI")),
            (&["--no-nvram"], "aarch64", AA64, AA64, None),
        ];
        for (args, machine, fallback, path, left_out) in rows {
            let images = format!(r#"[{{"path": "A.EFI"}}, {{"path": "{path}"}}]"#);
            let machine = format!(r#""{machine}""#);
            let dump = changed(VOID, &[(IMAGES, &images), ("os/machine", &machine)]);
            let b = plan(&dump, args);
            let mut notes = of_zbm(&b.notes);
            notes.retain(|n| n.contains("firmware"));
            let expected = left_out.map(|left_out| format!("{left_out}, and the ESP has no ZFSBootMenu image at {fallback} (the source had none), so firmware without the source's NVRAM entries won't boot the copy by itself; add an entry for its image (efibootmgr --create --loader) or copy it to that path"));
            assert_eq!(notes, Vec::from_iter(expected), "{args:?} {machine} {path}");
        }
    }

    /// Asked for a key, load says where the source keeps it when that is a
    /// file the restore brings back: on the deepest mount above it, a dataset.
    #[test]
    fn the_key_file_the_source_keeps_is_named() {
        const LOCKED: &str = ", inside the encrypted datasets";
        const LATER: &str = ", which is restored after the datasets are made";
        const ROOT: &str = "storage/zfs/tools/datasets/2/encryption";
        const ZFS: &str = r#""zfs""#;
        const BTRFS: &str = r#""btrfs""#;
        // The source's mounts, of datasets the dump doesn't name.
        let mounts = |list: &[(&str, &str)]| {
            let list = list
                .iter()
                .map(|(target, fstype)| format!(r#"{{"target": "{target}", "fstype": {fstype}}}"#));
            format!("[{}]", list.collect::<Vec<_>>().join(", "))
        };
        #[rustfmt::skip]
        let rows = [
            (ROOT, r#""aes-256-gcm""#, Some(LOCKED)),
            (ROOT, "null", Some(LOCKED)),
            (ROOT, r#""off""#, Some(LATER)),
            (ROOT, r#""-""#, Some(LATER)),
            (KEYLOCATION, "null", None),
            (KEYLOCATION, r#""prompt""#, None),
            (KEYLOCATION, r#""https:///etc/zfs/keyfile1.key""#, None),
            (MOUNTS, "[]", None),
            (MOUNTS, &mounts(&[("/", ZFS)]), Some(LOCKED)),
            (MOUNTS, &mounts(&[("/etc/zfs/", BTRFS), ("/etc", ZFS)]), None),
            (MOUNTS, &mounts(&[("/etc/zfs", ZFS), ("/", BTRFS)]), Some(LOCKED)),
            // Beside the path, not above it.
            (MOUNTS, &mounts(&[("/", ZFS), ("/etc/z/", BTRFS), ("/etc/zfs/keyfile1.key", BTRFS)]), Some(LOCKED)),
            // Of two at one place the last counts; one of no type doesn't.
            (MOUNTS, &mounts(&[("/etc", ZFS), ("/etc", BTRFS)]), None),
            (MOUNTS, &mounts(&[("/etc", BTRFS), ("/etc", ZFS)]), Some(LOCKED)),
            (MOUNTS, &mounts(&[("/", ZFS), ("/etc", "null")]), Some(LOCKED)),
            (MOUNTS, &mounts(&[("/", ZFS), ("//", BTRFS)]), None),
        ];
        for (path, json, kept) in rows {
            let mut found = plan(&changed(VOID_ENC, &[(path, json)]), &[]).problems;
            found.retain(|p| p.contains("with --key-file"));
            let kept = kept.map(|on| format!(" (the source keeps its passphrase in /etc/zfs/keyfile1.key{on}: give that passphrase)")).unwrap_or_default();
            let asks = "ZFS encryption root zroot: give its new key with --key-file zroot=FILE";
            assert_eq!(found, [format!("{asks}{kept}")], "{path}: {json}");
        }
    }

    /// Each encryption root with a key of --key-file and its key file in the
    /// restored tree has its check, in the dump's order, against its own key.
    #[test]
    fn the_roots_whose_key_file_is_checked() {
        type Row<'a> = (&'a [Change<'a>], Range<usize>, &'a [(&'a str, &'a str)]);
        const FIRST: &str = "/etc/zfs/keyfile1.key";
        let dir = TempDir::new("zbm-roots");
        let holt = stand_in(&dir);
        let given = ["zroot", "zroot/ROOT", "zroot/home"].map(|root| {
            let key = dir.path().join(root.replace('/', " "));
            std::fs::write(&key, root).unwrap();
            let key = key.to_str().unwrap().to_string();
            (root, format!("{root}={key}"), key)
        });
        #[rustfmt::skip]
        let home: &[Change<'_>] = &[
            ("storage/zfs/tools/datasets/4/encryptionroot", r#""zroot/home""#),
            ("storage/zfs/tools/datasets/4/keylocation", r#""file:///home/k""#),
            // Not a root, whatever it says.
            ("storage/zfs/tools/datasets/1/keylocation", r#""file:///k""#),
        ];
        let home_on_ext4 = [home, &[("storage/mounts/1/fstype", r#""ext4""#)]].concat();
        let zroot_twice = [home, &[("storage/zfs/tools/datasets/1/name", r#""zroot""#)]].concat();
        // The changes, which of the keys are given, and the checks.
        #[rustfmt::skip]
        let rows: [Row<'_>; 6] = [
            (home, 0..3, &[("zroot", FIRST), ("zroot/home", "/home/k")]),
            (home, 1..3, &[("zroot/home", "/home/k")]),
            (home, 0..2, &[("zroot", FIRST)]),
            (&home_on_ext4, 0..3, &[("zroot", FIRST)]),
            (&zroot_twice, 0..3, &[("zroot", FIRST), ("zroot", "/k"), ("zroot/home", "/home/k")]),
            (&[(KEYLOCATION, r#""file://k""#)], 0..3, &[("zroot", "k")]),
        ];
        for (changes, keys, expected) in rows {
            let words = given[keys.clone()].iter().map(|(_, word, _)| &**word);
            let args: Vec<&str> = words.flat_map(|word| ["--key-file", word]).collect();
            let b = plan(&changed(VOID_ENC, changes), &args);
            let steps = checks(&b);
            let whys: Vec<_> = steps.iter().filter_map(|c| c.why.clone()).collect();
            let expected_whys = expected.iter().map(|(root, path)| {
                format!("{root}: the restored key file {path} must be the key it was made with")
            });
            let expected_whys: Vec<_> = expected_whys.collect();
            assert_eq!(whys, expected_whys, "{changes:?} {keys:?}");
            for (step, (root, _)) in steps.iter().zip(expected) {
                for (other, _, found) in &given {
                    let (ended, said) = run(step, &dir, &holt, 0, found);
                    let status = i32::from(other != root);
                    assert_eq!(ended, Some(status), "{root}, found {other}'s: {said}");
                }
            }
        }
    }

    /// The whole step: on Linux it fails when the restored file isn't the key
    /// or can't be shown to be, elsewhere it only warns.
    #[test]
    fn a_key_file_that_isnt_the_key_fails_the_step_on_linux() {
        const PATH: &str = "/etc/zfs/it's a key";
        let dir = TempDir::new("zbm-check");
        let at = |name: &str| dir.path().join(name).to_str().unwrap().to_string();
        let [target, key, restored, gone] =
            ["the target", "it's the $key", "restored", "gone"].map(at);
        let holt = stand_in(&dir);

        let gave = format!("--key-file zroot={key} gave");
        // What each says: the file refused, key-path not run, another key.
        #[rustfmt::skip]
        let systems = [
            ("null", [
                format!("ZFS encryption root zroot: bko-holt key-path refused the restored key file {PATH} (above), so it can't be checked against the key {gave}, and the initramfs may carry no key that opens the pool. Nothing was changed: the pool opens with that key. To go on, put {PATH} (or the file a symbolic link on its path leads to, on a filesystem the restore brings back) back in the restored tree as the source had it, and run the boot stage again\n"),
                format!("ZFS encryption root zroot: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so the restored key file {PATH} was not checked; exit status"),
                format!("ZFS encryption root zroot: the restored {PATH} is not the key {gave}, so the initramfs would carry a key that does not open the pool; give the key the source kept there\n"),
            ]),
            (r#""freebsd""#, [
                format!("warning: ZFS encryption root zroot: the restored key file {PATH} can't be checked (above): if it isn't the key {gave}, zroot stays locked\n"),
                format!("warning: ZFS encryption root zroot: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so the restored key file {PATH} was not checked; exit status"),
                format!("warning: ZFS encryption root zroot: the restored {PATH}, where the restored system looks for its key, is not the key {gave}: put that key there, or zroot stays locked\n"),
            ]),
        ];
        let location = format!(r#""file://{PATH}""#);
        let asked = format!("key-path|{target}|{PATH}|");
        let (same, other) = ("Some words", "Other words");
        std::fs::write(&key, same).unwrap();
        let args = ["--target", &target, "--key-file", &format!("zroot={key}")];

        for (family, [refused, not_run, another]) in &systems {
            // The restored file, BKO_HOLT and its exit status; the step's
            // on Linux, and what it says.
            #[rustfmt::skip]
            let rows = [
                (same, &holt, 0, 0, ""),
                (other, &holt, 0, 1, another),
                (same, &holt, 3, 3, &format!("why\n{refused}")),
                (same, &holt, 4, 4, &format!("why\n{refused}")),
                (same, &holt, 2, 2, &format!("why\n{not_run} 2\n")),
                (same, &gone, 0, 127, &format!("{not_run} 127\n")),
                // The one on PATH.
                (other, &String::new(), 0, 1, another),
            ];
            for (content, holt, code, status, says) in rows {
                let row = format!("{family} {content:?} {holt:?} {code}");
                let changes = [("os/family", *family), (KEYLOCATION, &location)];
                let b = plan(&changed(VOID_ENC, &changes), &args);
                let steps = checks(&b);
                assert_eq!(steps.len(), 1, "{row}: {steps:#?}");
                let on_linux = *family == "null";
                assert!(steps[0].key_step && steps[0].warns != on_linux, "{row}");
                std::fs::write(&restored, content).unwrap();
                let (ended, said) = run(steps[0], &dir, holt, code, &restored);
                let status = if on_linux { status } else { 0 };
                assert_eq!(ended, Some(status), "{row}: {said}");
                if *holt == gone {
                    // After sh's own words.
                    assert!(said.ends_with(&format!("\n{says}")), "{row}: {said}");
                } else {
                    assert_eq!(said, says, "{row}");
                    let words = std::fs::read_to_string(at("bko-holt.asked")).unwrap();
                    assert_eq!(words, asked, "{row}");
                }
            }
        }
    }

    /// The comparison: one '\n' more at the end of either file is the same key
    /// (what libzfs drops from a passphrase), anything else another.  A raw
    /// key passes only byte for byte.
    #[test]
    fn key_file_check_allows_the_newline_libzfs_drops() {
        type Row<'a> = (&'a str, &'a [u8], Option<&'a [u8]>, bool);
        const PASS: &str = r#""passphrase""#;
        const RAW: &str = r#""raw""#;
        let dir = TempDir::new("zbm-key");
        let holt = stand_in(&dir);
        let [key, restored] = ["disk passphrase", "zroot.key"]
            .map(|name| dir.path().join(name).to_str().unwrap().to_string());
        let args = ["--key-file", &format!("zroot={key}")];
        let raw_key: Vec<u8> = (0..32).collect();
        let raw_line = [&raw_key[..], b"\n"].concat();
        // The key's format, the given key, the restored file, whether the same.
        let rows: &[Row<'_>] = &[
            (PASS, b"Some words", Some(b"Some words"), true),
            (PASS, b"Some words", Some(b"Some words\n"), true),
            (PASS, b"Some words\n", Some(b"Some words"), true),
            (PASS, b"Some words\n", Some(b"Some words\n"), true),
            (PASS, b"Some words", Some(b"Some words\r\n"), false),
            (PASS, b"Some words", Some(b"Some words\n\n"), false),
            (PASS, b"Some words\n\n", Some(b"Some words"), false),
            (PASS, b"Some words", Some(b"Some words "), false),
            (PASS, b"Some words", Some(b"Some word\n"), false),
            (PASS, b"Some words", Some(b"\n"), false),
            (PASS, b"Some words", None, false),
            (r#""hex""#, b"00ff", Some(b"00ff\n"), true),
            ("null", b"Some words", Some(b"Some words\n"), true),
            (RAW, &raw_key, Some(&raw_key), true),
            (RAW, &raw_key, Some(&raw_line), false),
            (RAW, &raw_line, Some(&raw_key), false),
        ];
        for (format, given, content, same) in rows {
            let row = format!("{format} {given:?} {content:?}");
            std::fs::write(&key, given).unwrap();
            let _ = std::fs::remove_file(&restored);
            if let Some(content) = content {
                std::fs::write(&restored, content).unwrap();
            }
            let b = plan(&changed(VOID_ENC, &[(KEYFORMAT, format)]), &args);
            let (ended, said) = run(checks(&b)[0], &dir, &holt, 0, &restored);
            assert_eq!(ended, Some(i32::from(!same)), "{row}: {said}");
            assert_eq!(said.is_empty(), *same, "{row}: {said}");
            assert_eq!(std::fs::read(&key).unwrap(), *given, "{row}");
            assert_eq!(std::fs::read(&restored).ok().as_deref(), *content, "{row}");
        }
    }

    /// Every pair of what can be at the two paths: a file that can't be read
    /// is no key, and passes for none (it passed for a key that is one '\n').
    #[test]
    fn a_key_file_that_cannot_be_read_never_passes() {
        const MISSING: &str = "nothing";
        const DIRECTORY: &str = "a directory";
        let dir = TempDir::new("zbm-pairs");
        let holt = stand_in(&dir);
        let [key, restored] =
            ["given", "restored"].map(|name| dir.path().join(name).to_str().unwrap().to_string());
        let args = ["--key-file", &format!("zroot={key}")];
        let put = |path: &str, what: &str| {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_dir(path);
            match what {
                MISSING => {}
                DIRECTORY => std::fs::create_dir(path).unwrap(),
                content => std::fs::write(path, content).unwrap(),
            }
        };
        let there = [
            MISSING, DIRECTORY, "", "\n", "\n\n", "\r", "key", "key\n", "key\n\n", "key\r",
            "key\r\n",
        ];
        for format in ["passphrase", "hex", "raw"] {
            let json = format!(r#""{format}""#);
            let b = plan(&changed(VOID_ENC, &[(KEYFORMAT, &json)]), &args);
            let step = checks(&b)[0];
            for given in there {
                for found in there {
                    put(&key, given);
                    put(&restored, found);
                    let read = ![given, found]
                        .iter()
                        .any(|w| [MISSING, DIRECTORY].contains(w));
                    let one_more = |a: &str, b: &str| a.strip_suffix('\n') == Some(b);
                    let but_a_newline =
                        format != "raw" && (one_more(given, found) || one_more(found, given));
                    let same = read && (given == found || but_a_newline);
                    let row = format!("{format}: {given:?}, {found:?}");
                    let (ended, said) = run(step, &dir, &holt, 0, &restored);
                    assert_eq!(ended, Some(i32::from(!same)), "{row}: {said}");
                    let another = said.contains("is not the key --key-file zroot=");
                    assert_eq!((said.is_empty(), another), (same, !same), "{row}: {said}");
                }
            }
        }
    }

    /// A key given through a pipe can be read only once: it's compared, and
    /// what is left of it, nothing, isn't.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_key_from_a_pipe_is_compared_once() {
        let dir = TempDir::new("zbm-pipe");
        let holt = stand_in(&dir);
        let restored = dir.path().join("restored").to_str().unwrap().to_string();
        let b = plan(&changed(VOID_ENC, &[]), &["--key-file", "zroot=/dev/fd/3"]);
        let mut step = checks(&b)[0].clone();
        let script = super::shell_quote(&step.argv[2]);
        step.argv[2] = format!("printf 'Some words' | sh -c {script} 3<&0");
        for (found, same) in [("Some words", true), ("\n", false), ("Other", false)] {
            std::fs::write(&restored, found).unwrap();
            let (ended, said) = run(&step, &dir, &holt, 0, &restored);
            assert_eq!(ended, Some(i32::from(!same)), "{found:?}: {said}");
        }

        // On stdin, a file too: beside a pipe it was compared with that pipe,
        // itself, and any key passed.
        let key = dir.path().join("key");
        std::fs::write(&key, "Some words").unwrap();
        for stdin in ["/dev/stdin", "/proc/self/fd/0"] {
            let b = plan(
                &changed(VOID_ENC, &[]),
                &["--key-file", &format!("zroot={stdin}")],
            );
            let mut step = checks(&b)[0].clone();
            let script = super::shell_quote(&step.argv[2]);
            step.argv[2] = format!("sh -c {script} <{}", key.display());
            for (found, same) in [
                ("Some words", true),
                ("Other", false),
                ("Some words\n", false),
            ] {
                std::fs::write(&restored, found).unwrap();
                let (ended, said) = run(&step, &dir, &holt, 0, &restored);
                assert_eq!(ended, Some(i32::from(!same)), "{stdin} {found:?}: {said}");
            }
        }
    }
}
