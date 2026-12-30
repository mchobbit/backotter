//! `storage.backup_sources`: the filesystems a whole-system backup reads,
//! and where each is mounted for it.

use crate::covered::bare;
use crate::json::{Obj, Value};
use crate::mounts::{self, Mount};
use std::collections::BTreeMap;

/// One filesystem a whole-system backup reads: its place in the backup's tree
/// (`path`, fstab's mount point), where the running system has it mounted
/// (`from`), and what it is.
///
/// One that the running system doesn't mount (`ABRoot`'s `init` and other
/// root, `crate::abroot`; an inactive ZFS boot environment's datasets,
/// `crate::zfs_be`) has no `from`: its `mount` says how a backup mounts it at
/// `path`, read-only, and its `note` says so in words.
///
/// (The raw volumes and partitions, `crate::qubes` and `crate::rawpart`,
/// are JSON of their own in the list: neither `from` nor `mount`.)
#[derive(Debug, Clone, PartialEq)]
pub struct BackupSource {
    pub path: String,
    pub from: Option<String>,
    pub device: Option<String>,
    pub fstype: String,
    pub source: String,
    pub subvol: Option<String>,
    pub mount: Option<MountHint>,
    pub note: Option<String>,
}

/// The mount a backup makes for a `BackupSource` without a `from`:
/// `mount -t FSTYPE -o OPTIONS DEVICE PATH` (`mount -F` on illumos), unless
/// `command` has it.
#[derive(Debug, Clone, PartialEq)]
pub struct MountHint {
    pub device: String,
    pub fstype: String,
    pub options: String,
    /// The whole command, where the system's mount won't do it:
    ///   - `bko-holt zfs-mount -r DATASET PATH` for an illumos boot
    ///     environment's dataset whose mountpoint isn't `legacy`
    ///     (`crate::load::zfsmount`);
    ///   - `bko-holt ro-mount DEVICE PATH` for an XFS, ext3, ext4 or btrfs,
    ///     whose `options` (no log replay) read stale files if it wasn't
    ///     cleanly unmounted (`crate::rolog`);
    ///   - `bko-holt xfs-mount DEVICE PATH` for an offline Tiny Hat's XFS
    ///     (`crate::xfslog`).
    ///
    /// Its last word is always the mount point: a backup that mounts
    /// elsewhere puts its own there.
    pub command: Option<Vec<String>>,
}

impl BackupSource {
    /// The source as layout.json has it: null for what there is none of, but
    /// no `mount` or `note` then.
    pub fn to_json(&self) -> Value {
        // autorewritten
        Obj::new()
            .set("path", self.path.as_str())
            .set("from", self.from.as_deref())
            .set("device", self.device.as_deref())
            .set("fstype", self.fstype.as_str())
            .set("source", self.source.as_str())
            .set("subvol", self.subvol.as_deref())
            .set_some("mount", self.mount.as_ref().map(MountHint::to_json))
            .set_some("note", self.note.as_deref())
            .build()
    }
}

impl MountHint {
    /// A source's `mount`; `command` is left out when there is none.
    fn to_json(&self) -> Value {
        Obj::new()
            .set("device", self.device.as_str())
            .set("fstype", self.fstype.as_str())
            .set("options", self.options.as_str())
            .set_some("command", self.command.clone())
            .build()
    }
}

/// `storage.backup_sources`: the filesystems a whole-system backup reads,
/// laid out as fstab mounts them, one per path, sorted by path (parents
/// first).
///
/// MOUNTS are without those that another hides, whose files aren't what is
/// read there (`crate::covered::is_source`).  Aliases (`mounts::alias_of`) are
/// left out here: their files are in the mount they're a directory of.  When
/// two mounts share a path, the later one (the one on top) wins.
///
/// The path is the mount's own target, but on an ostree system the mount point
/// of the fstab entry that the mount is, if there is one: the two differ there
/// (fstab's `/` is the running /sysroot, `/home` is /var/home), and `load`
/// mounts the tree from fstab (docs/design/bazzite.md, "One tree convention").
///
/// DEVICE gives the device a mount is on; FSTAB is each entry with the device
/// it resolves to.
pub fn backup_sources(
    mounts: &[&Mount],
    device: &dyn Fn(&Mount) -> Option<String>,
    fstab: &[(&mounts::FstabEntry, Option<String>)],
    ostree: bool,
) -> Vec<BackupSource> {
    // autorewritten
    let mut by_path = BTreeMap::new();
    for m in mounts {
        if mounts::alias_of(m, mounts).is_some() {
            continue;
        }
        let device = device(m);
        // Only an ostree system's mounts take their entries' paths.
        let entry = fstab.iter().find(|(e, resolved)| {
            ostree && device.is_some() && *resolved == device && is_entry_of(e, m)
        });
        let path = without_end_slashes(entry.map_or(&m.target, |(e, _)| &e.file)).to_string();
        let source = BackupSource {
            path: path.clone(),
            from: Some(m.target.clone()),
            device,
            fstype: m.fstype.clone(),
            source: m.source.clone(),
            subvol: (m.fstype == "btrfs").then(|| m.btrfs_subvol()).flatten(),
            mount: None,
            note: None,
        };
        by_path.insert(path, source);
    }
    by_path.into_values().collect()
}

/// Whether the fstab entry E, of the device that M is on, mounts what M shows
/// of it: the same subvolume of a btrfs, the root of any other filesystem.
fn is_entry_of(e: &mounts::FstabEntry, m: &Mount) -> bool {
    // autorewritten
    if e.vfstype == "swap" || !e.file.starts_with('/') {
        return false;
    }
    if m.fstype != "btrfs" {
        return m.root == "/";
    }
    let options = mounts::unescape(&e.options);
    let mounted = m.btrfs_subvol();
    // With both options in fstab, the name decides.
    if let Some(name) = mounts::last_value(&options, "subvol=") {
        mounted.is_some_and(|subvol| bare(&subvol) == name.trim_matches('/'))
    } else if let Some(id) = mounts::last_value(&options, "subvolid=") {
        m.super_options
            .split(',')
            .any(|o| o.strip_prefix("subvolid=") == Some(id))
    } else {
        // The default subvolume: the top level, unless one was set.
        mounted.is_some_and(|subvol| subvol.trim_matches('/').is_empty())
    }
}

/// The fstab entries `backup_sources` has no path for: each one a running
/// system mounts (a filesystem, not swap, `noauto`, a bind or a pseudo
/// filesystem) whose mount point no source took, as `FILE (SPEC -> DEVICE)`.
/// On an ostree system each is a mount that stays at its running path (or a
/// filesystem that isn't mounted), so the backup's tree isn't fstab's.
pub fn unmatched_fstab(
    sources: &[BackupSource],
    fstab: &[(&mounts::FstabEntry, Option<String>)],
) -> Vec<String> {
    // autorewritten
    let is_mounted_at_boot = |e: &mounts::FstabEntry| {
        e.file.starts_with('/')
            && e.vfstype != "swap"
            && !mounts::PSEUDO.contains(&e.vfstype.as_str())
            && !e
                .options
                .split(',')
                .any(|o| matches!(o, "noauto" | "bind" | "rbind"))
    };
    let has_source = |e: &mounts::FstabEntry| {
        let path = without_end_slashes(&e.file);
        sources.iter().any(|s| s.path == path)
    };
    fstab
        .iter()
        .filter(|(e, _)| is_mounted_at_boot(e) && !has_source(e))
        .map(|(e, resolved)| {
            let device = resolved.as_deref().unwrap_or("unresolved");
            format!("{} ({} -> {device})", e.file, e.spec)
        })
        .collect()
}

/// PATH as `BackupSource::path` has it, without slashes at its end; `/` stays.
/// (`//` would become empty, but neither the kernel nor `mounts::parse_fstab`
/// gives such a mount point.)
fn without_end_slashes(path: &str) -> &str {
    if path == "/" {
        path
    } else {
        path.trim_end_matches('/')
    }
}

/// Takes out of SOURCES the mounts that aren't backup sources after all:
///   - with --only-disk (`ONLY_DISK`), a block device's mount that isn't on a
///     kept disk (its device isn't in the dump: the backup drive, a USB
///     stick), as `BackShot1`'s own tree (bs1-common `internal_mounts`) leaves
///     them out;
///   - a runtime store of ZFS key files (`runtime_keystores`) whose device is
///     in the dump: Ubuntu's keystore, LUKS on the zvol POOL/keystore, which
///     the initramfs mounts at /run/keystore/POOL.  Load writes a new key there
///     (load/commands.rs `keystores()`, which writes keys only where this
///     leaves the mount out, and otherwise asks for --key-file), so the old key
///     isn't backed up, nor restored into the root's /run.  Such a mount
///     anywhere else (a .mount unit at /keys) is backed up.
pub fn not_backed_up(
    sources: &mut Vec<BackupSource>,
    only_disk: bool,
    zfs_tools: &Value,
    fstab: &[(&mounts::FstabEntry, Option<String>)],
) {
    // autorewritten
    // Of all the mounts, those of other disks too: a key on a USB stick
    // mounted inside another mount isn't in that other one.
    let paths: Vec<String> = sources.iter().map(|s| s.path.clone()).collect();
    let fstab: Vec<String> = fstab.iter().map(|(e, _)| e.file.clone()).collect();
    let keystores = runtime_keystores(&paths, zfs_tools, &fstab);
    // A dataset stays: load's `keystores()` writes a key only to a filesystem
    // that it makes on a device, and otherwise asks for --key-file.
    sources.retain(|s| {
        let on_other_disk = only_disk && s.device.is_none() && s.source.starts_with("/dev/");
        let is_keystore = s.device.is_some()
            && s.fstype != "zfs"
            && keystores.iter().any(|k| k == s.path.trim_end_matches('/'));
        !on_other_disk && !is_keystore
    });
}

/// Of the mount points PATHS, the runtime stores of ZFS key files that
/// `not_backed_up` leaves out: under /run, none of FSTAB's mount points, and
/// the deepest of PATHS above the raw or hex key file (`keylocation`
/// file://...) of an encryption root among the datasets of `ZFS_TOOLS`.  One
/// that has several keys is there once for each.
pub(crate) fn runtime_keystores(
    paths: &[String],
    zfs_tools: &Value,
    fstab: &[String],
) -> Vec<String> {
    // autorewritten
    // Without end slashes `/` is empty, and so above every key like any other.
    let deepest_above = |key: &str| {
        paths
            .iter()
            .map(|p| p.trim_end_matches('/'))
            .filter(|p| {
                key.strip_prefix(p)
                    .is_some_and(|rest| rest.starts_with('/'))
            })
            .max_by_key(|p| p.len())
    };
    zfs_tools
        .get("datasets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(key_file)
        .filter_map(deepest_above)
        .filter(|&p| p == "/run" || p.starts_with("/run/"))
        .filter(|&p| !fstab.iter().any(|f| f.trim_end_matches('/') == p))
        .map(str::to_string)
        .collect()
}

/// The raw or hex key file of DATASET, if it is an encryption root (the others
/// have their root's key) that has one.  A key whose format the dump doesn't
/// have counts, a passphrase doesn't.
fn key_file(dataset: &Value) -> Option<&str> {
    // autorewritten
    let root = dataset.get("encryptionroot")?;
    let format = dataset.get_str("keyformat");
    if dataset.get("name") != Some(root) || !matches!(format, Some("raw" | "hex") | None) {
        return None;
    }
    let file = dataset.get_str("keylocation")?.strip_prefix("file://")?;
    // Which mount a path with `..` is on can't be told from its text.
    let is_plain = !file.contains('\0') && !file.split('/').any(|name| name == "..");
    is_plain.then_some(file)
}

/// openKylin's /backup (docs/design/openkylin.md, "bko-holt support";
/// the user's decision, 2026-12-13): the backup LV (ext4 `KYLIN-BACKUP`)
/// the installer's `set_backup` fills (`backup/current`, `backup/snapshots`)
/// and kylin's backup tool writes to.  Fstab mounts it `noauto`, so nothing
/// has it mounted at dump time: like `ABRoot`'s init LV (`crate::abroot`) it is
/// a source with no `from`, but with the read-only mount a backup makes at
/// /backup.  Load mounts it from fstab for the restore.
///
/// Only on openKylin (`OS_ID`, os-release's ID, is `openkylin`), for the first
/// `noauto` /backup of FSTAB whose device resolved, when none of SOURCES has
/// /backup already.  `FS_OF` gives that device's (node, type) when it holds a
/// filesystem that nothing mounts.
pub fn kylin_backup(
    os_id: Option<&str>,
    fstab: &[(&mounts::FstabEntry, Option<String>)],
    sources: &[BackupSource],
    fs_of: &dyn Fn(&str) -> Option<(String, String)>,
) -> Option<BackupSource> {
    // autorewritten
    const AT: &str = "/backup";
    const NOTE: &str = "openKylin's /backup (kylin's backup tool's LV), which fstab mounts noauto: \
        not mounted on the running system; a backup mounts it read-only here as `mount` says \
        (its `command`, `bko-holt ro-mount`, for an ext4: the options alone read stale files \
        if it wasn't cleanly unmounted), reads it, and unmounts it; load mounts it from fstab \
        for the restore";
    // DECISION(openkylin-backup-volume): openKylin's own /backup volume is in the backup, though it
    // isn't mounted. Alternative: leave it out, as it holds backups of the same system.
    // User, 2026-12-13.
    if os_id != Some("openkylin") || sources.iter().any(|s| s.path == AT) {
        return None;
    }
    let is_noauto = |e: &mounts::FstabEntry| e.options.split(',').any(|o| o == "noauto");
    let device = fstab
        .iter()
        .filter(|(e, _)| e.file.trim_end_matches('/') == AT && is_noauto(e))
        .find_map(|(_, resolved)| resolved.clone())?;
    let (node, fstype) = fs_of(&device)?;
    let mount = MountHint {
        device: node.clone(),
        fstype: fstype.clone(),
        options: crate::rolog::clean_options(&fstype).to_string(),
        command: crate::rolog::hint_command(&fstype, &node, AT),
    };
    Some(BackupSource {
        path: AT.to_string(),
        from: None,
        device: Some(device),
        fstype,
        source: node,
        subvol: None,
        mount: Some(mount),
        note: Some(NOTE.to_string()),
    })
}

/// A ZFS dataset mounted at more than one path, its whole tree each time
/// (`TrueNAS`'s boot-pool/.system/cores, at /var/db/system/cores and
/// /var/lib/systemd/coredump): backed up once, at its first path, whose
/// note names the others; load mounts it there only (the restored system
/// mounts it again where it wants it).  SOURCES has one source for a path.
pub fn zfs_mounted_twice(sources: &mut Vec<BackupSource>) {
    // autorewritten
    let mut i = 0;
    while i < sources.len() {
        let dataset = sources[i].source.clone();
        let is_dataset = |s: &BackupSource| s.fstype == "zfs" && s.source == dataset;
        let is_mounted = |s: &BackupSource| is_dataset(s) && s.from.is_some();
        let others: Vec<String> = sources[i + 1..]
            .iter()
            .filter(|s| is_mounted(s))
            .map(|s| s.path.clone())
            .collect();
        if is_mounted(&sources[i]) && !others.is_empty() {
            sources.retain(|s| !(is_dataset(s) && others.contains(&s.path)));
            sources[i].note = Some(format!(
                "ZFS dataset {dataset} is also mounted at {}: backed up here only, once",
                others.join(", ")
            ));
        }
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// openKylin's noauto /backup gets a source with a read-only mount
    /// hint; not on another system, not without `noauto`, not when its
    /// device holds no unmounted file system, not when a source has
    /// /backup already, not when fstab's spec didn't resolve.
    #[test]
    fn kylin_backup_only_for_openkylins_noauto_backup() {
        let e = |file: &str, opts: &str| mounts::FstabEntry {
            spec: "UUID=f9111213-1415-1617-1819-1a1b1c1d1e1f".into(),
            file: file.into(),
            vfstype: "ext4".into(),
            options: opts.into(),
            freq: 0,
            passno: 0,
        };
        let noauto = e("/backup", "noauto");
        let auto = e("/backup", "defaults");
        let fs = |k: &str| {
            (k == "dm-3").then(|| {
                (
                    "/dev/mapper/kylin--vg-backup".to_string(),
                    "ext4".to_string(),
                )
            })
        };
        let none = |_: &str| None;
        let tab = vec![(&noauto, Some("dm-3".to_string()))];
        let kb = kylin_backup(Some("openkylin"), &tab, &[], &fs).unwrap();
        assert_eq!(
            (
                kb.path.as_str(),
                kb.from.as_deref(),
                kb.device.as_deref(),
                kb.fstype.as_str()
            ),
            ("/backup", None, Some("dm-3"), "ext4")
        );
        let m = kb.mount.unwrap();
        assert_eq!(m.device, "/dev/mapper/kylin--vg-backup");
        assert_eq!(m.options, crate::rolog::clean_options("ext4"));
        assert_eq!(
            m.command.unwrap(),
            [
                "bko-holt",
                "ro-mount",
                "/dev/mapper/kylin--vg-backup",
                "/backup"
            ]
        );
        assert!(kylin_backup(Some("debian"), &tab, &[], &fs).is_none());
        assert!(kylin_backup(None, &tab, &[], &fs).is_none());
        assert!(
            kylin_backup(Some("openkylin"), &[(&auto, Some("dm-3".into()))], &[], &fs).is_none()
        );
        assert!(kylin_backup(Some("openkylin"), &[(&noauto, None)], &[], &fs).is_none());
        assert!(kylin_backup(Some("openkylin"), &tab, &[], &none).is_none());
        let other = e("/srv", "noauto");
        assert!(
            kylin_backup(
                Some("openkylin"),
                &[(&other, Some("dm-3".into()))],
                &[],
                &fs
            )
            .is_none()
        );
        let have = BackupSource {
            path: "/backup".into(),
            from: Some("/backup".into()),
            device: Some("dm-3".into()),
            fstype: "ext4".into(),
            source: "/dev/mapper/kylin--vg-backup".into(),
            subvol: None,
            mount: None,
            note: None,
        };
        assert!(kylin_backup(Some("openkylin"), &tab, &[have], &fs).is_none());
    }
}
