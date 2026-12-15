//! What a restore would make anew with nothing of the backup to put in it
//! (docs/design/clonezilla-lessons.md CL1; audit 2026-12-14 r2stacks-3 and
//! r2bugreport-5).
//!
//! A backup of files has only what its sources were: the mounts.  A
//! filesystem the dump saw but no source covers (mounted nowhere: no fstab
//! line, `noauto`, an idle automount) is made again by format, under its
//! own UUID, and nothing is restored into it.  On the source's own disks
//! that erases the only copy.  So it is never done unsaid: a WARNING note,
//! `not_restored` (`unbacked_note`, from format).
//!
//! `SteamOS` has its own (load/steamos.rs `steamos_layout_problems`).
//! An LV has its own note (rawvol.rs `unmounted_lv_note`).  An ESP is
//! left to the boot stage, which puts the boot loader back into it (an
//! unmounted one is the rule on Proxmox, `TrueNAS` and a mirror's other
//! ESPs); an fstab one that wasn't mounted is said by the dump.

use super::codes::{Note, NoteCode};
use super::commands::Builder;
use super::layout::Layout;
use crate::json::Value;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// The devices the backup's sources are on (`storage.backup_sources`'
/// `device`s).
pub(crate) fn source_devices(layout: &Layout) -> Vec<String> {
    layout
        .arr(&["storage", "backup_sources"])
        .iter()
        .filter_map(|b| s(b, "device"))
        .collect()
}

/// Whether the partition D is an ESP by its type (GPT's or MBR's 0xef).
pub(crate) fn is_esp(d: &Value) -> bool {
    d.get("type")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
        .is_some_and(|t| matches!(t.as_str(), crate::parttable::ESP | "0xef" | "ef"))
}

/// What format makes and then fills from the backup: a filesystem it
/// records (`Builder::filesystems`), swap aside.
pub(crate) const FILLED: [&str; 11] = [
    "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "bcachefs", "nilfs2", "jfs", "vfat", "msdos",
];

impl Builder<'_> {
    /// SRC, a filesystem C format makes (not an LV: `unmounted_lv_note`),
    /// when no backup source has it: mounted nowhere when the dump was made.
    /// Its devices (a btrfs's all).  None where the dump
    /// doesn't record what was mounted (`mounted_at`: Linux's dumps have
    /// it) or what a backup has (`backup_sources`: Sculpt's has none), nor
    /// on `SteamOS`, which says it itself.
    fn unbacked(&self, src: &str, c: &Value) -> Option<Vec<String>> {
        let ty = s(c, "type").unwrap_or_default();
        if !FILLED.contains(&ty.as_str()) || super::steamos::of(&self.layout.v).is_some() {
            return None;
        }
        let d = self.layout.device(src)?;
        // Something sitting on it (bcache, a member whose array's data
        // starts at its start) is what holds the files, as the dump has it.
        // An ESP: the boot stage puts the boot loader back into it
        // (Proxmox's, TrueNAS's, a mirror's other ESPs are mounted nowhere
        // as a rule).
        let held = d
            .get("holders")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if held
            || d.at(&["dm", "target"]).and_then(Value::as_str) == Some("lvm")
            || d.get("esp_image").is_some()
            || is_esp(d)
        {
            return None;
        }
        let mounted_at = |n: &str| -> Option<Vec<String>> {
            self.layout
                .device(n)?
                .get("mounted_at")?
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
        };
        mounted_at(src)?;
        self.layout
            .v
            .at(&["storage", "backup_sources"])
            .and_then(Value::as_array)?;
        // Every device of a btrfs of several.
        let uuid = s(c, "uuid");
        let mut devs = vec![src.to_string()];
        if ty == "btrfs" {
            devs.extend(
                self.layout
                    .arr(&["storage", "btrfs"])
                    .iter()
                    .filter(|f| uuid.is_some() && s(f, "uuid") == uuid)
                    .filter_map(|f| f.get("devices").and_then(Value::as_array))
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .filter(|x| x != src),
            );
        }
        if source_devices(self.layout).iter().any(|x| devs.contains(x)) {
            return None;
        }
        let mounted = devs
            .iter()
            .any(|n| mounted_at(n).is_some_and(|a| !a.is_empty()))
            || self
                .layout
                .arr(&["storage", "mounts"])
                .iter()
                .any(|m| s(m, "device").is_some_and(|n| devs.contains(&n)));
        // Elsewhere a mount is a backup source, or left out on purpose
        // (report/sources.rs `not_backed_up`).
        if mounted {
            return None;
        }
        Some(devs)
    }

    /// A WARNING note, `not_restored`, for SRC (content C) when `unbacked`
    /// finds no backup source has it.
    pub(crate) fn unbacked_note(&mut self, src: &str, c: &Value) {
        let Some(devs) = self.unbacked(src, c) else {
            return;
        };
        let ty = s(c, "type").unwrap_or_default();
        let label = s(c, "label")
            .map(|l| format!(" \"{l}\""))
            .unwrap_or_default();
        let fstab: Vec<(String, String)> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| s(e, "resolves_to").is_some_and(|r| devs.contains(&r)))
            .filter_map(|e| Some((s(e, "file")?, s(e, "options").unwrap_or_default())))
            .collect();
        let line = match fstab.first() {
            Some((file, opts)) => {
                let o: Vec<&str> = opts.split(',').collect();
                let how = if o.contains(&"x-systemd.automount") {
                    ", an automount nothing had used"
                } else if o.contains(&"noauto") {
                    ", noauto"
                } else {
                    ""
                };
                format!(" (fstab's line for {file}{how})")
            }
            None => String::new(),
        };
        let why = format!("it was mounted nowhere when the dump was made{line}");
        let text = format!(
            "{src}: WARNING: its {ty}{label} is made anew, EMPTY: {why}, so no backup of files has what was on it, and whatever the target holds there is erased; if it holds data, mount it and back up again (or back it up another way) before restoring onto that disk"
        );
        let mut n = Note::new(NoteCode::NotRestored, text)
            .with("device", src)
            .with("what", "unmounted_fs");
        if let Some((file, _)) = fstab.first() {
            n = n.with("mount", file.as_str());
        }
        self.coded_note(n);
    }
}
