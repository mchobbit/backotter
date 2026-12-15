//! What a restore would make anew with nothing of the backup to put in it
//! (docs/design/clonezilla-lessons.md CL1; audit 2026-12-14 r2stacks-3,
//! r2bugreport-1, -2 and -5).
//!
//! A backup of files has only what its sources were: the mounts, or on a
//! system whose backup is its own tree (KDE Linux, Tiny Hat, Puppy,
//! `EasyOS`, Ubuntu Core) that tree alone.  A filesystem the dump saw but
//! no source covers (mounted nowhere: no fstab line, `noauto`, an idle
//! automount; or left out of an own tree) is made again by format, under
//! its own UUID, and nothing is restored into it.  On the source's own
//! disks that erases the only copy.  So it is never done unsaid:
//!
//!   - a filesystem: a WARNING note, `not_restored` (`unbacked_note`, from
//!     format);
//!   - on an own-tree system, a whole other disk none of the tree is on: a
//!     plan problem, as `SteamOS`'s (the user's call of 2026-12-03,
//!     docs/design/steamos.md), with `--leave-out-disk` to leave it
//!     untouched (`other_disk_problems`; layout.rs `leave_out_disks`).
//!
//! `SteamOS` has its own of both (load/steamos.rs `steamos_layout_problems`).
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

/// A system whose backup is its own tree, not its mounts: its name and what
/// that tree is (as its dump's warnings say).  Not `SteamOS`, which has its
/// own checks.
pub(crate) fn own_tree(v: &Value) -> Option<(&'static str, &'static str)> {
    if super::kdelinux::of(v).is_some() {
        Some(("KDE Linux", "the btrfs top level and the ESP only"))
    } else if super::tinyhat::of(v).is_some() {
        Some((
            "Tiny Hat",
            "the three Tiny Hat partitions only (TINYHAT, the ESP, THDATA)",
        ))
    } else if super::puppy::of(v).is_some() {
        Some(("Puppy", "the frugal install's partition and the ESP only"))
    } else if super::easyos::of(v).is_some() {
        Some(("EasyOS", "the working partition and the FAT only"))
    } else if super::snapcore::of(v).is_some() {
        Some(("Ubuntu Core", "the gadget's four partitions only"))
    } else {
        None
    }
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

/// Whether the used disk DISK holds none of the backup's sources (nothing
/// of an own tree is on it).
pub(crate) fn holds_no_source(layout: &Layout, devs: &[String], disk: &str) -> bool {
    let d = [disk.to_string()];
    !devs.iter().any(|x| layout.on_disks(x, &d, 0))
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
    /// On an own-tree system, a plan problem for each used disk that holds
    /// none of the tree: its files aren't in the backup, and a restore would
    /// erase its target and leave it empty.  `--leave-out-disk` leaves it
    /// out of the layout, and so out of this check.
    pub(crate) fn other_disk_problems(&mut self) {
        let Some((os, tree)) = own_tree(&self.layout.v) else {
            return;
        };
        let devs = source_devices(self.layout);
        let mut others = Vec::new();
        let mut system = Vec::new();
        for d in self.layout.disks.iter().filter(|d| d.used) {
            if holds_no_source(self.layout, &devs, &d.name) {
                others.push((d.name.clone(), d.describe()));
            } else {
                system.push(d.name.clone());
            }
        }
        // No disk holds the tree: the dump's own problems say why (its
        // refusals); every filesystem gets the note below.
        if others.is_empty() || system.is_empty() {
            return;
        }
        let names: Vec<&str> = others.iter().map(|(n, _)| n.as_str()).collect();
        let what: Vec<&str> = others.iter().map(|(_, d)| d.as_str()).collect();
        self.problems.push(format!(
            "{os}: the dump has {} too, which holds nothing of the backup's tree: its files aren't in the backup ({tree}), so a restore would erase its target and leave it empty; to leave it out (no target, nothing erased or written there), give load --leave-out-disk {}; or dump again with --only-disk {}",
            what.join("; "),
            names.join(" --leave-out-disk "),
            system.join(" --only-disk ")
        ));
    }

    /// SRC, a filesystem C format makes (not an LV: `unmounted_lv_note`),
    /// when no backup source has it: mounted nowhere when the dump was made,
    /// or, on an own-tree system, not in the tree.  Its devices (a btrfs's
    /// all), where it was mounted and whether it was.  None where the dump
    /// doesn't record what was mounted (`mounted_at`: Linux's dumps have
    /// it) or what a backup has (`backup_sources`: Sculpt's has none), nor
    /// on `SteamOS`, which says it itself.
    fn unbacked(&self, src: &str, c: &Value) -> Option<(Vec<String>, Vec<String>, bool)> {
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
        let at = mounted_at(src)?;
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
        if mounted && own_tree(&self.layout.v).is_none() {
            return None;
        }
        Some((devs, at, mounted))
    }

    /// A WARNING note, `not_restored`, for SRC (content C) when `unbacked`
    /// finds no backup source has it.
    pub(crate) fn unbacked_note(&mut self, src: &str, c: &Value) {
        let Some((devs, at, mounted)) = self.unbacked(src, c) else {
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
        let (why, what) = match own_tree(&self.layout.v) {
            Some((os, tree)) if mounted => (
                format!(
                    "it was mounted at {} when the dump was made, but the backup of {os} is its own tree, {tree}",
                    at.join(", ")
                ),
                "not_in_tree",
            ),
            _ => {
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
                (
                    format!("it was mounted nowhere when the dump was made{line}"),
                    "unmounted_fs",
                )
            }
        };
        let text = format!(
            "{src}: WARNING: its {ty}{label} is made anew, EMPTY: {why}, so no backup of files has what was on it, and whatever the target holds there is erased; if it holds data, mount it and back up again (or back it up another way) before restoring onto that disk"
        );
        let mut n = Note::new(NoteCode::NotRestored, text)
            .with("device", src)
            .with("what", what);
        if let Some((file, _)) = fstab.first() {
            n = n.with("mount", file.as_str());
        }
        self.coded_note(n);
    }
}
