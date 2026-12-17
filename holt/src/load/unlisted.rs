//! The mount stage beyond fstab's lines, both ways (audit cmds2-1, cmds2-7):
//!
//! - A filesystem the source had mounted though no fstab line names it (a
//!   systemd `.mount` unit, Proxmox VE's directory storage
//!   `mnt-pve-NAME.mount`, gpt-auto's /home or /srv, one mounted by hand) is
//!   a backup source: the backup holds its files under its path, and format
//!   makes it.  It is mounted there for the restore, as the source had it,
//!   so its files go back on it, not into the filesystem below, where the
//!   restored system's own mount of it would hide them.  One load can't
//!   mount as the source had it is said in a note.  The running dump's
//!   gpt-auto ESP at /efi or /boot is left as before, with a note (only a
//!   dump made in an opened source marks it, and load/espdir.rs mounts that
//!   one; the rest needs the user's approval: docs/design/stick-stacks.md
//!   D9).  A filesystem --reformat makes again is not: its fstab lines
//!   for the other mounts of it are gone because the new type has no such
//!   roots (a btrfs's subvolumes), and what is below the mount kept goes
//!   back into its directories.
//! - A `noauto` fstab line the source hadn't mounted when it was dumped
//!   (nothing in storage.mounts or the backup sources at its path) has no
//!   files in the backup: what the backup has under its path is the
//!   filesystem below's own.  It isn't mounted for the restore, so those
//!   go back where the source had them; a note says it comes back empty.
//!   /boot, the ESPs and what is below /boot are mounted all the same (the
//!   boot stage writes the loader there), with a note that the backup has
//!   none of their files.  A dump without backup sources (an older one)
//!   can't tell: mounted, as before.

use super::commands::{Builder, Cmd, mount_options, safe_target_subpath};
use crate::json::Value;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// P without its trailing slashes (`/` stays).
fn trim(p: &str) -> String {
    let t = p.trim_end_matches('/');
    if t.is_empty() && p.starts_with('/') {
        "/".into()
    } else {
        t.to_string()
    }
}

/// The filesystems the mount stage mounts with no fstab line, as the
/// source had them: those load makes on Linux.
const MOUNTABLE: &[&str] = &[
    "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "nilfs2", "jfs", "vfat", "msdos",
];

impl Builder<'_> {
    /// Fstab entry E at FILE, on SRC (a source name): whether it is a
    /// `noauto` line (no x-systemd.automount, which the restored system
    /// mounts at the first access) that the source hadn't mounted when it
    /// was dumped: `Some(true)` for /boot, the ESPs and what is below /boot,
    /// mounted for the restore all the same, `Some(false)` for the rest,
    /// not mounted for the restore.  Says nothing (`noauto_unmounted`
    /// does): btrfs_plans asks it too.
    pub(crate) fn noauto_unmounted_kind(&self, e: &Value, file: &str, src: &str) -> Option<bool> {
        let opts = s(e, "options").unwrap_or_default();
        let opts: Vec<&str> = opts.split(',').collect();
        if !opts.contains(&"noauto") || opts.contains(&"x-systemd.automount") {
            return None;
        }
        let sources = self
            .layout
            .v
            .at(&["storage", "backup_sources"])
            .and_then(Value::as_array)?;
        let at = trim(file);
        let here = |v: &Value, k: &str| s(v, k).is_some_and(|p| trim(&p) == at);
        if sources.iter().any(|b| here(b, "path"))
            || self
                .layout
                .arr(&["storage", "mounts"])
                .iter()
                .any(|m| here(m, "target"))
        {
            return None;
        }
        let esp = self
            .layout
            .arr(&["boot", "esps"])
            .iter()
            .any(|x| s(x, "device").as_deref() == Some(src));
        Some(at == "/boot" || at.starts_with("/boot/") || at == "/efi" || esp)
    }

    /// `noauto_unmounted_kind`, said in a note; true when the line isn't
    /// mounted for the restore.  A btrfs subvolume that another mount of
    /// the same btrfs shows (its top level at /mnt/pool, say) is in the
    /// backup there, and the note says where (`btrfs_plans`).
    pub(crate) fn noauto_unmounted(&mut self, e: &Value, file: &str, src: &str) -> bool {
        let Some(anyway) = self.noauto_unmounted_kind(e, file, src) else {
            return false;
        };
        let at = trim(file);
        if anyway {
            self.notes.push(format!(
                "fstab's {at} ({src}) is noauto and wasn't mounted when the source was dumped: the backup has none of its files, and it is made empty; mounted for the restore all the same, since the boot stage writes there"
            ));
            return false;
        }
        if let Some((subvol, via)) = self.noauto_btrfs.get(&at).cloned() {
            self.notes.push(format!(
                "fstab's {at} ({src}, btrfs subvolume {subvol}) is noauto and wasn't mounted when the source was dumped, so it isn't mounted for the restore: its files come back through {via}, where the backup has them; what the backup has under {at} is the filesystem below's own, and goes back there"
            ));
            return true;
        }
        self.notes.push(format!(
            "fstab's {at} ({src}) is noauto and wasn't mounted when the source was dumped: the backup has none of its files, so it is made empty and not mounted for the restore; what the backup has under {at} is the filesystem below's own, and goes back there"
        ));
        true
    }

    /// Whether the mount stage mounts the backup sources no fstab line
    /// names: on generic Linux.  The systems with a tree of their own
    /// (KDE Linux, GNOME OS, `SteamOS`, Ubuntu Core, Tiny Hat, Puppy,
    /// `EasyOS`), `ABRoot` and the BSDs mount theirs in their own modules.
    pub(crate) fn unlisted_applies(&self) -> bool {
        let v = &self.layout.v;
        self.fam.is_none()
            && super::kdelinux::of(v).is_none()
            && super::gnomeos::of(v).is_none()
            && super::steamos::of(v).is_none()
            && super::snapcore::of(v).is_none()
            && super::tinyhat::of(v).is_none()
            && super::puppy::of(v).is_none()
            && super::easyos::of(v).is_none()
            && super::abroot::of(v).is_none()
    }

    /// What the mount stage does with backup source B (the module doc),
    /// from the dump alone: whether its device is restored is the caller's
    /// to ask.
    fn unlisted_one(&self, b: &Value) -> Unlisted {
        // The running system's own mounts only: the others (raw images,
        // boot environments, the tree's ESPs, ABRoot's) have their own
        // mounts, and ZFS's datasets are mounted by name.
        let (Some(path), Some(from), Some(dev)) = (s(b, "path"), s(b, "from"), s(b, "device"))
        else {
            return Unlisted::Skip;
        };
        let ty = s(b, "fstype").unwrap_or_default();
        let path = trim(&path);
        let fstab = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| s(e, "type").as_deref() != Some("swap"))
            .filter_map(|e| s(e, "file"))
            .any(|f| trim(&f) == path);
        // --pools' left-out disks: not restored, and said so (layout.rs).
        let left_out = self
            .layout
            .arr(&["storage", "zfs", "left_out_paths"])
            .iter()
            .filter_map(Value::as_str)
            .any(|p| trim(p) == path);
        if ty == "zfs"
            || ty == "raw"
            || path == "/"
            || !safe_target_subpath(&path)
            || fstab
            || left_out
            || self.is_raw_volume(&dev)
            || self.is_raw_partition(&dev)
        {
            return Unlisted::Skip;
        }
        let below = "its files are restored into the filesystem below, under that directory, where the restored system's own mount of it would hide them";
        // A filesystem --reformat makes again (`reformat::apply` marked its
        // device): the source's mounts of it, a btrfs's other subvolumes
        // above all, have no root of their own on the new type, and its
        // fstab lines for them are gone because of that, not because the
        // source had them with none (Fedora's /home on the root's btrfs:
        // VM re-check of batch 6).  Below the mount kept, the backup's
        // files go back into its directories, as --reformat's notes say.
        if let Some(to) = super::layout::find_device(&self.layout.v, &dev)
            .filter(|d| d.at(&["content", "reformatted_from"]).is_some())
            .and_then(|d| d.at(&["content", "type"]).and_then(Value::as_str))
        {
            let kept = self
                .layout
                .arr(&["storage", "fstab"])
                .iter()
                .filter(|e| {
                    s(e, "resolves_to").as_deref() == Some(dev.as_str())
                        && s(e, "type").as_deref() != Some("swap")
                })
                .filter_map(|e| s(e, "file"))
                .map(|f| trim(&f))
                .any(|m| m == "/" || path == m || path.starts_with(&format!("{m}/")));
            if kept {
                return Unlisted::Skip;
            }
            return Unlisted::Say(format!(
                "the source had {dev} ({ty}) mounted at {from} with no fstab line, and --reformat makes {dev} {to}, where that mount has no root of its own, so it isn't mounted for the restore: its files are restored into the filesystem below, under that directory, and the restored system's own mount of it (a .mount unit, say) needs changing for {to}"
            ));
        }
        if super::ostree::of(&self.layout.v).is_some() {
            return Unlisted::Say(format!(
                "the source had {dev} ({ty}) mounted at {from}, which no fstab line names; on an ostree system load mounts fstab's lines only, so it isn't mounted for the restore: {below}"
            ));
        }
        // The running dump's gpt-auto ESP (the module doc).
        if matches!(path.as_str(), "/efi" | "/boot")
            && self
                .layout
                .arr(&["boot", "esps"])
                .iter()
                .any(|e| s(e, "device").as_deref() == Some(dev.as_str()))
        {
            return Unlisted::Say(format!(
                "the ESP {dev} the source had at {path} with no fstab line (systemd's gpt-auto mounts it there) isn't mounted for the restore, as before for a running system's dump: its files are restored into the root's {path} directory, which the restored system's gpt-auto mounts the new ESP over (docs/design/stick-stacks.md D9)"
            ));
        }
        if !MOUNTABLE.contains(&ty.as_str()) {
            return Unlisted::Say(format!(
                "the source had {dev} ({ty}) mounted at {path} with no fstab line; load mounts no {ty} that fstab doesn't name, so {below}"
            ));
        }
        // The filesystem's own root (a subvolume's, for btrfs), as the
        // source had it there: not a directory of it.
        let subvol = s(b, "subvol").map(|v| format!("/{}", v.trim_matches('/')));
        let m = self.layout.arr(&["storage", "mounts"]).iter().rfind(|m| {
            s(m, "target").is_some_and(|x| trim(&x) == trim(&from))
                && s(m, "device").as_deref() == Some(dev.as_str())
        });
        let whole = m.is_some_and(|m| {
            let root = s(m, "root").unwrap_or_default();
            match &subvol {
                Some(v) if ty == "btrfs" => trim(&root) == *v,
                _ => root == "/",
            }
        });
        let Some(m) = m.filter(|_| whole) else {
            return Unlisted::Say(format!(
                "the source had {dev} ({ty}) mounted at {from} with no fstab line, but the dump's mounts don't show that filesystem's own root there (a directory of it, bound there?), so it isn't mounted for the restore: {below}"
            ));
        };
        Unlisted::Mount {
            path,
            dev,
            subvol: subvol.filter(|_| ty == "btrfs"),
            ty,
            src_opts: format!(
                "{},{}",
                s(m, "options").unwrap_or_default(),
                s(m, "super_options").unwrap_or_default()
            ),
        }
    }

    /// The btrfs subvolumes the mount stage mounts with no fstab line, for
    /// the btrfs plans (shared.rs), which go by the mounts the stage makes:
    /// (path, subvolume as fstab's `subvol=` names it, the dump's device).
    pub(crate) fn unlisted_btrfs(&self) -> Vec<(String, String, String)> {
        if !self.unlisted_applies() {
            return Vec::new();
        }
        self.layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .filter_map(|b| match self.unlisted_one(b) {
                Unlisted::Mount {
                    path,
                    dev,
                    ty,
                    subvol: Some(sv),
                    ..
                } if ty == "btrfs" => Some((path, sv, dev)),
                _ => None,
            })
            .collect()
    }

    /// The mount stage's mounts of the backup sources no fstab line names
    /// (the module doc), on generic Linux.  HAVE: the mount points the
    /// stage has already.
    pub(crate) fn unlisted_mounts(&mut self, have: &[String]) -> Vec<(String, Cmd)> {
        if !self.unlisted_applies() {
            return Vec::new();
        }
        let t = self.opts.target.clone();
        let sources = self.layout.arr(&["storage", "backup_sources"]).to_vec();
        let mut out: Vec<(String, Cmd)> = Vec::new();
        for b in &sources {
            // Mounted already (Solus's ESP at /boot, the opened source's
            // gpt-auto ESP): nothing to say either.
            if s(b, "path").is_some_and(|p| {
                let p = trim(&p);
                have.iter().any(|h| trim(h) == p) || out.iter().any(|(o, _)| *o == p)
            }) {
                continue;
            }
            let (path, dev, ty, subvol, src_opts) = match self.unlisted_one(b) {
                Unlisted::Skip => continue,
                Unlisted::Say(n) => {
                    self.notes.push(n);
                    continue;
                }
                Unlisted::Mount {
                    path,
                    dev,
                    ty,
                    subvol,
                    src_opts,
                } => (path, dev, ty, subvol, src_opts),
            };
            // Nothing recognised there and --accept-empty given
            // (load/unrecognised.rs, which says so).
            if self.unmade.contains(&dev) {
                continue;
            }
            let Some(node) = self.names.dev(&dev) else {
                self.notes.push(format!(
                    "the source had {dev} ({ty}) mounted at {path} with no fstab line, and {dev} isn't restored: its files are restored into the filesystem below, under that directory"
                ));
                continue;
            };
            let mut why = format!(
                "{dev}: the source had it mounted at {path} with no fstab line; the backup has its files there"
            );
            let opts = match ty.as_str() {
                // The names it writes are those it read (codepage,
                // iocharset, shortname), as for the ESPs load/espdir.rs
                // mounts.
                "vfat" | "msdos" => mount_options(&src_opts),
                "btrfs" => {
                    // Its subvolume by path (the new btrfs needn't give it
                    // the source's ID), and the source's compression, which
                    // what is written takes.
                    let mut o: Vec<String> = subvol.iter().map(|v| format!("subvol={v}")).collect();
                    let compress = src_opts
                        .split(',')
                        .find(|x| x.starts_with("compress=") || x.starts_with("compress-force="));
                    if let Some(c) = compress {
                        o.push(c.to_string());
                    } else if self
                        .btrfs_fs_on(&dev)
                        .is_some_and(|fs| self.btrfs_forces_zstd(&fs))
                    {
                        o.push("compress-force=zstd".into());
                        why.push_str("; compress-force=zstd: the source's btrfs is zstd-compressed, and no property or fstab option says so");
                    }
                    if o.is_empty() {
                        "defaults".into()
                    } else {
                        o.join(",")
                    }
                }
                _ => "defaults".into(),
            };
            self.notes.push(format!(
                "{dev} is mounted at {path} for the restore, though fstab has no line for it: the source had it mounted there (a systemd .mount unit, gpt-auto, or by hand), and the backup has its files there"
            ));
            out.push((
                path.clone(),
                Cmd::new(&[
                    "mount",
                    "-t",
                    &ty,
                    "-o",
                    &opts,
                    &node,
                    &format!("{t}{path}"),
                ])
                .why(why),
            ));
        }
        out
    }
}

/// What `Builder::unlisted_one` makes of a backup source.
enum Unlisted {
    /// Not the mount stage's to mount here: fstab's, or another module's.
    Skip,
    /// Not mounted, the note says why.
    Say(String),
    /// Mounted at `path`, as the source had it: `dev`'s filesystem of type
    /// `ty`, at its btrfs `subvol` (`/NAME`), with `src_opts` (the source's
    /// mount's options and `super_options`).
    Mount {
        path: String,
        dev: String,
        ty: String,
        subvol: Option<String>,
        src_opts: String,
    },
}
