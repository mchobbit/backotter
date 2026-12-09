//! `load`'s side of the boot filesystems the installed system never mounts
//! (docs/design/stick-stacks.md, D9, the user 2026-12-08).
//!
//! - The ESPs a stick backup has in its tree under
//!   `crate::boot::TREE_ESP_DIR` (a RAID's ESP copies, proxmox-boot-tool's;
//!   `bko-holt source open` mounted them there): the mount stage mounts each
//!   restored one at its path under the target, so the archiver fills it
//!   from the backup; the boot stage unmounts them first and removes the
//!   directories, and puts the restored /run's times back as the backup
//!   had them, as `crate::load::zfs_be` does /run/bko-be.
//! - An ESP that no fstab line mounts but a dump made in an opened source
//!   has at /efi or /boot, marked `gpt_auto` in boot.esps (source open put
//!   it where systemd's gpt-auto would), with a backup source there:
//!   mounted there for the restore, so its files go back on it, not into
//!   the root's directory.  A running dump's ESP there is left as before
//!   (its files restored into the root's directory): changing that needs
//!   the user's approval and an fsmeta/judge comparison.  The systems with their
//!   own tree (Solus, GNOME OS, KDE Linux, `SteamOS`, Ubuntu Core, Tiny Hat)
//!   mount theirs in their own modules and are left alone here.

use super::commands::{Builder, Cmd, mount_options, safe_target_subpath};
use super::shell_quote;
use crate::json::Value;
use std::fmt::Write as _;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// Whether PATH is one directory right under `TREE_ESP_DIR`, of the names
/// source open gives them (a PARTUUID, a kernel name).
pub(crate) fn is_tree_esp_path(path: &str) -> bool {
    path.strip_prefix(crate::boot::TREE_ESP_DIR)
        .and_then(|r| r.strip_prefix('/'))
        .is_some_and(|k| {
            !k.is_empty()
                && k != "."
                && k != ".."
                && k.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        })
}

impl Builder<'_> {
    /// The backup sources of ESPs under `TREE_ESP_DIR`: (path, the dump's
    /// device, the options the backup read it with), by path.
    fn tree_esp_sources(&self) -> Vec<(String, String, String)> {
        let mut v: Vec<(String, String, String)> = self
            .layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .filter(|b| b.get("from").is_none_or(Value::is_null))
            .filter(|b| s(b, "fstype").as_deref() == Some("vfat"))
            .filter_map(|b| {
                let o = b
                    .get("mount")
                    .and_then(|m| s(m, "options"))
                    .unwrap_or_default();
                Some((s(b, "path")?, s(b, "device")?, o))
            })
            .filter(|(p, _, _)| is_tree_esp_path(p) && safe_target_subpath(p))
            .collect();
        v.sort();
        v
    }

    /// The tree ESPs this plan mounts: those whose device is restored.
    pub(crate) fn tree_esp_mounted(&self) -> Vec<(String, String)> {
        self.tree_esp_sources()
            .into_iter()
            .filter(|(_, d, _)| !self.unmade.contains(d))
            .filter_map(|(p, d, _)| self.names.dev(&d).map(|x| (p, x)))
            .collect()
    }

    /// The mount stage's mounts of the ESPs under `TREE_ESP_DIR`.
    pub(crate) fn tree_esp_mounts(&mut self) -> Vec<(String, Cmd)> {
        if self.fam.is_some() {
            return Vec::new();
        }
        let t = self.opts.target.clone();
        let mut out = Vec::new();
        for (path, dev, opts) in self.tree_esp_sources() {
            if self.unmade.contains(&dev) {
                continue;
            }
            let Some(to) = self.names.dev(&dev) else {
                self.notes.push(format!(
                    "the ESP {dev} the backup has at {path} (one the installed system never mounts) isn't restored: its files aren't either"
                ));
                continue;
            };
            // The options the backup read it with (D11's), less `ro`: the
            // names it writes are the ones it read.
            let o = mount_options(&opts);
            out.push((
                path.clone(),
                Cmd::new(&["mount", "-t", "vfat", "-o", &o, &to, &format!("{t}{path}")])
                    .why(format!(
                        "{dev}: an ESP the installed system never mounts (a RAID's copy, proxmox-boot-tool's), filled from the backup's {path}; unmounted again before the boot stage"
                    )),
            ));
        }
        out
    }

    /// The mount stage's mount of an ESP no fstab line mounts at /efi or
    /// /boot (gpt-auto's), when a dump made in an opened source marks it
    /// `gpt_auto` and the backup has its files there.  HAVE: the mount
    /// points the stage has already.
    pub(crate) fn gpt_auto_esp_mounts(&mut self, have: &[String]) -> Vec<(String, Cmd)> {
        if self.fam.is_some() {
            return Vec::new();
        }
        let t = self.opts.target.clone();
        let fstab_files: Vec<String> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter_map(|e| s(e, "file"))
            .map(|f| f.trim_end_matches('/').to_string())
            .collect();
        let sources = self.layout.arr(&["storage", "backup_sources"]).to_vec();
        let esps = self.layout.arr(&["boot", "esps"]).to_vec();
        let mut out: Vec<(String, Cmd)> = Vec::new();
        for e in &esps {
            let (Some(at), Some(dev)) = (s(e, "mounted_at"), s(e, "device")) else {
                continue;
            };
            if e.get("gpt_auto").and_then(Value::as_bool) != Some(true)
                || !matches!(at.as_str(), "/efi" | "/boot")
                || have.contains(&at)
                || out.iter().any(|(p, _)| *p == at)
                || fstab_files.contains(&at)
                || !sources.iter().any(|b| {
                    s(b, "path").as_deref() == Some(at.as_str())
                        && s(b, "device").as_deref() == Some(dev.as_str())
                })
                || self.unmade.contains(&dev)
            {
                continue;
            }
            let Some(to) = self.names.dev(&dev) else {
                continue;
            };
            self.notes.push(format!(
                "the ESP {dev} is mounted at {at} for the restore, though fstab has no line for it (systemd's gpt-auto mounts it there)"
            ));
            // The options the source had it mounted with, less `ro`.
            let o = self
                .layout
                .arr(&["storage", "mounts"])
                .iter()
                .find(|m| s(m, "target").as_deref() == Some(at.as_str()))
                .map_or_else(
                    || "defaults".into(),
                    |m| {
                        mount_options(&format!(
                            "{},{}",
                            s(m, "options").unwrap_or_default(),
                            s(m, "super_options").unwrap_or_default()
                        ))
                    },
                );
            out.push((
                at.clone(),
                Cmd::new(&["mount", "-t", "vfat", "-o", &o, &to, &format!("{t}{at}")]),
            ));
        }
        out
    }

    /// The boot stage's first steps: the tree ESPs unmounted, their
    /// directories and `TREE_ESP_DIR` removed, the restored /run's times
    /// put back as the archiver set them.
    pub(crate) fn tree_esp_unmount_cmds(&self) -> Vec<Cmd> {
        if self.fam.is_some() {
            return Vec::new();
        }
        let mounted = self.tree_esp_mounted();
        if mounted.is_empty() {
            return Vec::new();
        }
        let t = self.opts.target.clone();
        let mut out = Vec::new();
        for (path, _) in mounted.iter().rev() {
            let d = shell_quote(&format!("{t}{path}"));
            out.push(Cmd::new(&[
                "sh",
                "-c",
                &format!("! mountpoint -q {d} || umount {d}"),
            ]));
        }
        let run = shell_quote(&format!("{t}/run"));
        let mut rm = String::new();
        for (path, _) in &mounted {
            let d = shell_quote(&format!("{t}{path}"));
            let _ = write!(rm, "[ ! -d {d} ] || rmdir {d}; ");
        }
        let top = shell_quote(&format!("{t}{}", crate::boot::TREE_ESP_DIR));
        let _ = write!(rm, "[ ! -d {top} ] || rmdir {top}");
        out.push(Cmd::new(&[
            "sh",
            "-c",
            &format!(
                "[ -d {run} ] && [ ! -L {run} ] || exit 0; r=$(mktemp) || exit 1; touch -r {run} \"$r\" || {{ rm -f \"$r\"; exit 1; }}; {{ {rm}; }}; s=$?; touch -c -r \"$r\" {run}; rm -f \"$r\"; exit $s"
            ),
        ]));
        if let Some(c) = out.first_mut() {
            c.why = Some(format!(
                "the ESPs the installed system never mounts, restored: unmounted, {t}{} removed, {t}/run's times kept",
                crate::boot::TREE_ESP_DIR
            ));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tree_esp_paths() {
        assert!(is_tree_esp_path(
            "/run/bko-esp/0b0b0b0b-0000-4000-8000-000000000001"
        ));
        assert!(is_tree_esp_path("/run/bko-esp/sdb1"));
        assert!(!is_tree_esp_path("/run/bko-esp"));
        assert!(!is_tree_esp_path("/run/bko-esp/"));
        assert!(!is_tree_esp_path("/run/bko-esp/.."));
        assert!(!is_tree_esp_path("/run/bko-esp/a/b"));
        assert!(!is_tree_esp_path("/run/bko-espx/a"));
        assert!(!is_tree_esp_path("/boot/efi"));
    }
}
