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
    use crate::json;
    use crate::mounts::FstabEntry;
    use std::cell::RefCell;

    /// Calls F with the entries of TEXT, an fstab with a device before each
    /// line: what its spec resolves to (`?`: nothing).
    fn with_fstab<R>(text: &str, f: impl FnOnce(&[(&FstabEntry, Option<String>)]) -> R) -> R {
        // autorewritten
        let lines = text
            .lines()
            .map(|line| line.trim().split_once(' ').unwrap());
        let entries: Vec<(FstabEntry, Option<String>)> = lines
            .map(|(device, line)| {
                let device = (device != "?").then(|| device.to_string());
                (mounts::parse_fstab(line).remove(0), device)
            })
            .collect();
        let entries: Vec<_> = entries.iter().map(|(e, on)| (e, on.clone())).collect();
        f(&entries)
    }

    /// A source that is mounted at PATH; DEVICE as in `with_fstab`.
    fn source(path: &str, device: &str, fstype: &str, source: &str) -> BackupSource {
        // autorewritten
        BackupSource {
            path: path.into(),
            from: Some(path.into()),
            device: (device != "?").then(|| device.into()),
            fstype: fstype.into(),
            source: source.into(),
            subvol: None,
            mount: None,
            note: None,
        }
    }

    #[test]
    fn json_leaves_out_only_mount_command_and_note() {
        // autorewritten
        let mut s = source("/home", "?", "btrfs", "/dev/sda2");
        assert_eq!(
            s.to_json().compact(),
            r#"{"path":"/home","from":"/home","device":null,"fstype":"btrfs","source":"/dev/sda2","subvol":null}"#
        );
        let mut hint = MountHint {
            device: "/dev/sda3".into(),
            fstype: "xfs".into(),
            options: "ro".into(),
            command: None,
        };
        s.from = None;
        s.device = Some("sda2".into());
        s.subvol = Some("/home".into());
        s.note = Some("why".into());
        for (command, json) in [
            (None, ""),
            (Some(vec![]), r#","command":[]"#),
            (
                Some(vec!["mnt".into(), "/home".into()]),
                r#","command":["mnt","/home"]"#,
            ),
        ] {
            hint.command = command;
            s.mount = Some(hint.clone());
            assert_eq!(
                s.to_json().compact(),
                format!(
                    r#"{{"path":"/home","from":null,"device":"sda2","fstype":"btrfs","source":"/dev/sda2","subvol":"/home","mount":{{"device":"/dev/sda3","fstype":"xfs","options":"ro"{json}}},"note":"why"}}"#
                )
            );
        }
    }

    /// `backup_sources` of a mountinfo and an fstab (`with_fstab`), each as
    /// `PATH < FROM DEVICE SUBVOL FSTYPE SOURCE` (`-`: none).  The device of a
    /// mount is its source's name in /dev, and /dev/lost has none.  It is asked
    /// of each mount but the aliases, once and in their order.
    fn laid_out(mountinfo: &str, fstab: &str, ostree: bool) -> Vec<String> {
        // autorewritten
        let all = mounts::parse_mountinfo(mountinfo);
        assert_eq!(all.len(), mountinfo.lines().count(), "{mountinfo}");
        let all: Vec<&Mount> = all.iter().collect();
        let asked = RefCell::new(Vec::new());
        let device = |m: &Mount| {
            asked.borrow_mut().push(m.id);
            let name = m.source.strip_prefix("/dev/")?;
            (name != "lost").then(|| name.to_string())
        };
        let sources = with_fstab(fstab, |fstab| backup_sources(&all, &device, fstab, ostree));
        let no_alias = all
            .iter()
            .filter(|m| mounts::alias_of(m, &all).is_none())
            .map(|m| m.id);
        assert_eq!(asked.take(), no_alias.collect::<Vec<_>>());
        let none = || "-".to_string();
        sources
            .into_iter()
            .map(|s| {
                assert_eq!((s.mount, s.note), (None, None));
                let from = s.from.unwrap();
                let (device, subvol) =
                    (s.device.unwrap_or_else(none), s.subvol.unwrap_or_else(none));
                format!(
                    "{} < {from} {device} {subvol} {} {}",
                    s.path, s.fstype, s.source
                )
            })
            .collect()
    }

    /// Bazzite's mounts: the root is composefs's (left out by the caller), the
    /// real one at /sysroot, and /etc and the stateroot's var are directories
    /// of it.
    #[test]
    fn an_ostree_system_is_laid_out_as_its_fstab() {
        // autorewritten
        let mountinfo = "48 51 0:37 /root/ostree/deploy/default/deploy/c.1/etc /etc rw - btrfs /dev/vda3 rw,subvolid=258,subvol=/root
52 51 0:37 /root /sysroot ro - btrfs /dev/vda3 rw,subvolid=258,subvol=/root
53 52 0:37 /root/ostree/deploy/default/var /sysroot/ostree/deploy/default/var rw - btrfs /dev/vda3 rw,subvolid=258,subvol=/root
125 51 0:37 /var /var rw - btrfs /dev/vda3 rw,subvolid=256,subvol=/var
82 125 0:37 /home /var/home rw - btrfs /dev/vda3 rw,subvolid=257,subvol=/home
120 51 253:2 / /boot rw - ext4 /dev/vda2 rw
300 51 253:9 / /var/mnt/usb rw - ext4 /dev/sdb1 rw";
        let fstab = "vda3 UUID=b / btrfs subvol=root,compress=zstd:1,ro 0 0
            vda2 UUID=x /boot ext4 defaults 1 2
            vda3 UUID=b /home btrfs subvol=home,compress=zstd:1 0 0
            vda3 UUID=b /var btrfs subvol=var,compress=zstd:1 0 0";
        assert_eq!(
            laid_out(mountinfo, fstab, true),
            [
                "/ < /sysroot vda3 /root btrfs /dev/vda3",
                "/boot < /boot vda2 - ext4 /dev/vda2",
                "/home < /var/home vda3 /home btrfs /dev/vda3",
                "/var < /var vda3 /var btrfs /dev/vda3",
                "/var/mnt/usb < /var/mnt/usb sdb1 - ext4 /dev/sdb1",
            ]
        );
        assert_eq!(
            laid_out(mountinfo, fstab, false),
            [
                "/boot < /boot vda2 - ext4 /dev/vda2",
                "/sysroot < /sysroot vda3 /root btrfs /dev/vda3",
                "/var < /var vda3 /var btrfs /dev/vda3",
                "/var/home < /var/home vda3 /home btrfs /dev/vda3",
                "/var/mnt/usb < /var/mnt/usb sdb1 - ext4 /dev/sdb1",
            ]
        );
    }

    /// Which fstab entry an ostree system's mount at /at is: it takes the
    /// entry's mount point, and stays at /at when it is none's.
    #[test]
    fn a_mount_is_the_entry_of_its_device_and_subvolume() {
        // autorewritten
        let home = "/home /at rw - btrfs /dev/sda1 rw,subvolid=257,subvol=/home";
        let top = "/ /at rw - btrfs /dev/sda1 rw,subvolid=5,subvol=/";
        let odd = r"/my\040home,2 /at rw - btrfs /dev/sda1 rw,subvolid=9,subvol=/my\040home,2";
        let old_kernel = "/ /at rw - btrfs /dev/sda1 rw";
        let ext4 = "/ /at rw - ext4 /dev/sda1 rw";
        for (mount, fstab, path) in [
            (home, "sda1 U /f btrfs subvol=home", "/f"),
            (home, "sda1 U /f btrfs ro,subvol=/home/,x=1", "/f"),
            (home, "sda1 U /f btrfs subvol=root,subvol=home", "/f"),
            (home, "sda1 U /f btrfs subvol=home,subvol=root", "/at"),
            (home, "sda1 U /f btrfs subvol=hom", "/at"),
            (home, "sda1 U /f btrfs subvol=home/a", "/at"),
            (home, "sda1 U /f auto subvol=home", "/f"),
            (home, "sda2 U /f btrfs subvol=home", "/at"),
            (home, "? U /f btrfs subvol=home", "/at"),
            (
                odd,
                r#"sda1 U /f btrfs x="b,c",subvol="my\040home,2""#,
                "/f",
            ),
            (odd, r"sda1 U /f btrfs subvol=my\040home", "/at"),
            // The name goes before the ID.
            (home, "sda1 U /f btrfs subvolid=257", "/f"),
            (home, "sda1 U /f btrfs subvolid=25", "/at"),
            (home, "sda1 U /f btrfs subvolid=5,subvol=home", "/f"),
            (home, "sda1 U /f btrfs subvolid=257,subvol=root", "/at"),
            // Neither: the top level.
            (top, "sda1 U /f btrfs defaults", "/f"),
            (top, "sda1 U /f btrfs subvol=/", "/f"),
            (home, "sda1 U /f btrfs defaults", "/at"),
            (old_kernel, "sda1 U /f btrfs defaults", "/at"),
            (old_kernel, "sda1 U /f btrfs subvol=/", "/at"),
            // Another filesystem: the whole of it, whatever its options.
            (ext4, "sda1 U /f ext4 subvol=x", "/f"),
            ("/d /at rw - ext4 /dev/sda1 rw", "sda1 U /f ext4 rw", "/at"),
            ("/ /at rw - ext4 /dev/lost rw", "? U /f ext4 rw", "/at"),
            // No mount points, and the first of several.
            (ext4, "sda1 U none ext4 rw", "/at"),
            (ext4, "sda1 U /s swap sw\nsda1 U /f ext4 rw", "/f"),
            (ext4, "sda1 U /f ext4 rw\nsda1 U /g ext4 rw", "/f"),
            (ext4, "sda1 U / ext4 rw", "/"),
        ] {
            let mountinfo = format!("7 1 0:3 {mount}");
            let is_at = |ostree| {
                let sources = laid_out(&mountinfo, fstab, ostree);
                assert_eq!(sources.len(), 1, "{sources:?}");
                sources[0].split(' ').next().unwrap().to_string()
            };
            assert_eq!(is_at(true), path, "{mount}: {fstab}");
            assert_eq!(is_at(false), "/at", "{mount}: {fstab}");
        }
    }

    /// The upper of two mounts at one path is the one that is read there.
    /// Only a btrfs has a subvolume.  A share's name can have a `\040` in it.
    #[test]
    fn one_source_per_path_the_last_mounted() {
        // autorewritten
        let mountinfo = "3 1 8:3 / /srv rw - ext4 /dev/sda3 rw
4 1 8:4 / / rw - ext4 /dev/sda4 rw
5 1 8:5 / /srv rw - xfs /dev/lost rw,subvol=/x
6 1 8:6 / /srv/a// rw - ext4 /dev/sda6 rw
7 1 8:7 / /srv-b rw - zfs tank/b rw
8 1 0:8 / /srv/c rw - cifs //nas/a\\134040b rw";
        let want = [
            "/ < / sda4 - ext4 /dev/sda4",
            "/srv < /srv - - xfs /dev/lost",
            "/srv-b < /srv-b - - zfs tank/b",
            "/srv/a < /srv/a// sda6 - ext4 /dev/sda6",
            r"/srv/c < /srv/c - - cifs //nas/a\040b",
        ];
        assert_eq!(laid_out(mountinfo, "", false), want);
        assert_eq!(laid_out(mountinfo, "", true), want);
    }

    #[test]
    fn fstab_entries_without_a_source() {
        // autorewritten
        let mut sources = ["/", "/boot", "/srv/a"].map(|p| source(p, "sda1", "ext4", "/dev/sda1"));
        sources[0].from = Some("/sysroot".into());
        let fstab = "sda1 UUID=a / ext4 rw
            sda9 UUID=z /home btrfs compress=zstd,subvol=home
            sda1 UUID=a /srv/a/ ext4 rw
            sda2 UUID=s /swap swap sw
            sda2 UUID=s none ext4 rw
            ? proc /proc proc defaults
            ? tmpfs /tmp tmpfs size=1G
            sda3 LABEL=x /mnt/x ext4 ro,noauto
            ? /srv/a /mnt/b none bind
            ? /srv/a /mnt/c none rbind,ro
            ? LABEL=u /srv ext4 x-noauto,nofail
            sda4 /dev/sda4 /srv/a/b xfs defaults";
        assert_eq!(
            with_fstab(fstab, |fstab| unmatched_fstab(&sources, fstab)),
            [
                "/home (UUID=z -> sda9)",
                "/srv (LABEL=u -> unresolved)",
                "/srv/a/b (/dev/sda4 -> sda4)",
            ]
        );
        // One with slashes at its end, which `parse_fstab` would take off.
        let mut slash = mounts::parse_fstab("U /boot ext4 rw").remove(0);
        slash.file = "/boot//".into();
        let mut root = slash.clone();
        root.file = "/".into();
        let fstab = [(&slash, None), (&root, None)];
        assert_eq!(unmatched_fstab(&sources, &fstab), [""; 0]);
        assert_eq!(
            unmatched_fstab(&[], &fstab),
            ["/boot// (U -> unresolved)", "/ (U -> unresolved)"]
        );
    }

    /// zfs's word on datasets, each `NAME ROOT KEYFORMAT KEYLOCATION` (`?`:
    /// it doesn't say).
    fn zfs_tools(datasets: &[&str]) -> Value {
        // autorewritten
        let dataset = |line: &&str| {
            let keys = ["name", "encryptionroot", "keyformat", "keylocation"];
            keys.into_iter()
                .zip(line.split(' '))
                .filter(|(_, value)| *value != "?")
                .fold(Obj::new(), |o, (key, value)| o.set(key, value))
                .build()
        };
        let datasets: Vec<Value> = datasets.iter().map(dataset).collect();
        Obj::new().set("datasets", datasets).build()
    }

    /// Ubuntu's keystore isn't backed up, and with --only-disk nor is a disk
    /// that isn't in the dump.
    #[test]
    fn key_stores_and_other_disks_are_left_out() {
        // autorewritten
        let all = [
            source("/", "?", "zfs", "rpool/ROOT/ubuntu"),
            source("/run/dev", "dm-3", "ext4", "/dev/mapper/other"),
            source("/run/fstab", "sda4", "ext4", "/dev/sda4"),
            source("/run/keystore/rpool-old", "dm-1", "ext4", "/dev/dm-1"),
            source("/run/keystore/rpool//", "dm-0", "ext4", "/dev/mapper/ks"),
            source("/run/keystore/rpool/sub", "dm-2", "ext4", "/dev/dm-2"),
            source("/run/keystore/tank", "dm-4", "ext4", "/dev/dm-4"),
            source("/run/nfs", "?", "nfs4", "server:/dev/keys"),
            source("/run/stick", "sda5", "ext4", "/dev/sda5"),
            source("/run/stick/usb", "?", "vfat", "/dev/sdb1"),
            source("/run/zfs", "sda6", "zfs", "rpool/keys"),
            source("/srv", "?", "xfs", "/dev/sdc1"),
        ];
        let tools = zfs_tools(&[
            "rpool rpool raw file:///run/keystore/rpool/system.key",
            "tank tank raw file:///run/keystore/tank/system.key",
            "a a raw file:///run/fstab/k",
            "b b raw file:///run/nfs/k",
            "c c raw file:///run/stick/usb/k",
            "d d raw file:///run/zfs/k",
        ]);
        let left_out = |only_disk| -> Vec<&str> {
            let mut kept = all.to_vec();
            with_fstab("sda4 U /run/fstab ext4 rw", |fstab| {
                not_backed_up(&mut kept, only_disk, &tools, fstab);
            });
            // What is left is as it was, in its order.
            let out = all.iter().filter(|s| !kept.contains(s));
            let left = all.iter().filter(|s| kept.contains(s));
            assert_eq!(kept.iter().collect::<Vec<_>>(), left.collect::<Vec<_>>());
            out.map(|s| s.path.as_str()).collect()
        };
        let stores = ["/run/keystore/rpool//", "/run/keystore/tank"];
        assert_eq!(left_out(false), stores);
        // (/run/stick stays, though the stick on it is out: the key isn't there.)
        assert_eq!(
            left_out(true),
            [&stores[..], &["/run/stick/usb", "/srv"]].concat()
        );
    }

    #[test]
    fn the_store_of_a_key_file() {
        // autorewritten
        let paths = [
            "/",
            "/boot",
            "/run/",
            "/run/ks/a//",
            "/run/ks",
            "/run/tab",
            "/run/tab/in",
            "/running",
        ]
        .map(String::from);
        let fstab = ["/", "/run/tab//"].map(String::from);
        let stores = |tools: &Value| runtime_keystores(&paths, tools, &fstab);
        for (dataset, store) in [
            ("t t raw file:///run/ks/a/k", "/run/ks/a"),
            ("t t hex file:///run/ks/a/b/k", "/run/ks/a"),
            ("t t ? file:///run/ks/ab", "/run/ks"),
            ("t t raw file:///run/k", "/run"),
            ("t t raw file:///run/ks", "/run"),
            ("t t raw file:///run/ks/..k", "/run/ks"),
            // One that fstab mounts is backed up; a store mounted in it is
            // still one.
            ("t t raw file:///run/tab/k", ""),
            ("t t raw file:///run/tab/in/k", "/run/tab/in"),
            // Not under /run.
            ("t t raw file:///boot/k", ""),
            ("t t raw file:///running/k", ""),
            ("t t raw file:///k", ""),
            // No key that load makes, no encryption root, no file to go by.
            ("t t passphrase file:///run/ks/k", ""),
            ("t/a t raw file:///run/ks/k", ""),
            ("t ? raw file:///run/ks/k", ""),
            ("t t raw ?", ""),
            ("t t raw prompt", ""),
            ("t t raw /run/ks/k", ""),
            ("t t raw https:///run/ks/k", ""),
            ("t t raw file://run/ks/k", ""),
            ("t t raw file:///run/ks/../k", ""),
            ("t t raw file:///run/ks/\0", ""),
        ] {
            let want: Vec<&str> = Some(store).filter(|s| !s.is_empty()).into_iter().collect();
            assert_eq!(stores(&zfs_tools(&[dataset])), want, "{dataset:?}");
        }
        // One for each key, in the datasets' order.
        let three = zfs_tools(&[
            "b b raw file:///run/ks/a/1",
            "a a raw file:///run/ks/2",
            "c c raw file:///run/ks/a/3",
        ]);
        assert_eq!(stores(&three), ["/run/ks/a", "/run/ks", "/run/ks/a"]);
        // (zfs_tools' `?` leaves the format out.)
        let no_format = r#"{"datasets": [{"name": "t", "encryptionroot": "t",
            "keyformat": null, "keylocation": "file:///run/ks/k"}]}"#;
        assert_eq!(stores(&json::parse(no_format).unwrap()), ["/run/ks"]);
        for odd in [
            "null",
            r#"{"datasets": {"name": "t"}}"#,
            r#"{"datasets": ["t", {"keylocation": "file:///run/k"},
                {"name": "t", "encryptionroot": "t", "keylocation": 5}]}"#,
        ] {
            assert_eq!(stores(&json::parse(odd).unwrap()), [""; 0], "{odd}");
        }
    }

    const KYLIN_NODE: &str = "/dev/mapper/kylin--vg-backup";

    /// `kylin_backup` on the system `OS_ID`, whose device dm-3 holds a FSTYPE;
    /// it asks about no device but that, and once.
    fn kylin(
        os_id: Option<&str>,
        fstab: &str,
        have: &[BackupSource],
        fstype: Option<&str>,
    ) -> Option<BackupSource> {
        // autorewritten
        let asked = RefCell::new(Vec::new());
        let fs_of = |device: &str| {
            asked.borrow_mut().push(device.to_string());
            fstype.map(|fstype| (KYLIN_NODE.to_string(), fstype.to_string()))
        };
        let got = with_fstab(fstab, |fstab| kylin_backup(os_id, fstab, have, &fs_of));
        let asked = asked.take();
        assert!(asked.is_empty() || asked == ["dm-3"], "{asked:?}");
        assert!(got.is_none() || !asked.is_empty());
        got
    }

    #[test]
    fn openkylins_backup_volume() {
        // autorewritten
        let of = |fstype| {
            let fstab = "dm-3 UUID=f /backup ext4 noauto";
            kylin(Some("openkylin"), fstab, &[], Some(fstype)).unwrap()
        };
        assert_eq!(
            of("ext4").to_json().compact(),
            r#"{"path":"/backup","from":null,"device":"dm-3","fstype":"ext4","source":"/dev/mapper/kylin--vg-backup","subvol":null,"mount":{"device":"/dev/mapper/kylin--vg-backup","fstype":"ext4","options":"OPTIONS","command":["bko-holt","ro-mount","/dev/mapper/kylin--vg-backup","/backup"]},"note":"openKylin's /backup (kylin's backup tool's LV), which fstab mounts noauto: not mounted on the running system; a backup mounts it read-only here as `mount` says (its `command`, `bko-holt ro-mount`, for an ext4: the options alone read stale files if it wasn't cleanly unmounted), reads it, and unmounts it; load mounts it from fstab for the restore"}"#
                .replace("OPTIONS", crate::rolog::clean_options("ext4"))
        );
        // The type is the device's, not fstab's; the system's mount will do.
        let vfat = of("vfat");
        assert_eq!(vfat.fstype, "vfat");
        let hint = MountHint {
            device: KYLIN_NODE.into(),
            fstype: "vfat".into(),
            options: crate::rolog::clean_options("vfat").into(),
            command: None,
        };
        assert_eq!(vfat.mount, Some(hint));
    }

    #[test]
    fn only_openkylins_noauto_backup_is_a_source() {
        // autorewritten
        let noauto = "dm-3 UUID=f /backup ext4 noauto";
        // The first that is it is dm-3's.
        let several = "dm-1 A / ext4 noauto
            dm-2 B /backup ext4 rw
            ? C /backup ext4 noauto
            dm-3 D /backup ext4 noauto
            dm-4 E /backup ext4 noauto";
        let ours = Some("openkylin");
        for (os_id, fstab, have, fstype, is_source) in [
            (ours, noauto, "/", Some("ext4"), true),
            (ours, noauto, "/backup/a", Some("ext4"), true),
            (ours, noauto, "/backup", Some("ext4"), false),
            (ours, noauto, "/", None, false),
            (Some("debian"), noauto, "/", Some("ext4"), false),
            (None, noauto, "/", Some("ext4"), false),
            (
                ours,
                "dm-3 U /backup ext4 rw,noauto,x",
                "/",
                Some("ext4"),
                true,
            ),
            (
                ours,
                "dm-3 U /backup ext4 defaults",
                "/",
                Some("ext4"),
                false,
            ),
            (
                ours,
                "dm-3 U /backup ext4 x-noauto",
                "/",
                Some("ext4"),
                false,
            ),
            (ours, "dm-3 U /srv ext4 noauto", "/", Some("ext4"), false),
            (ours, "? U /backup ext4 noauto", "/", Some("ext4"), false),
            (ours, several, "/", Some("ext4"), true),
            // Nothing to mount on it: no other entry is tried.
            (ours, several, "/", None, false),
        ] {
            let have = [source(have, "sda1", "ext4", "/dev/sda1")];
            assert_eq!(
                kylin(os_id, fstab, &have, fstype).is_some(),
                is_source,
                "{os_id:?} {fstab} {have:?} {fstype:?}"
            );
        }
        let mut slash = mounts::parse_fstab("U /backup ext4 noauto").remove(0);
        slash.file = "/backup//".into();
        let fs_of = |_: &str| Some((KYLIN_NODE.to_string(), "ext4".to_string()));
        assert!(kylin_backup(ours, &[(&slash, Some("dm-3".into()))], &[], &fs_of).is_some());
    }

    /// `TrueNAS`'s cores, and what looks like it but is no second mount of a
    /// dataset.
    #[test]
    fn a_dataset_mounted_twice_is_backed_up_once() {
        // autorewritten
        let mut unmounted = source("/be", "?", "zfs", "tank/a");
        unmounted.from = None;
        let mut sources = vec![
            unmounted.clone(),
            source("/a", "?", "zfs", "tank/a"),
            source("/disk1", "sda1", "ext4", "/dev/sda1"),
            source("/disk2", "sda1", "ext4", "/dev/sda1"),
            source("/fuse", "?", "fuse", "tank/cores"),
            source("/lib/cores", "?", "zfs", "tank/cores"),
            source("/mnt/a", "?", "zfs", "tank/a"),
            source("/mnt/a/b", "?", "zfs", "tank/a/b"),
            source("/mnt/fuse", "?", "fuse", "tank/cores"),
            source("/srv/a", "?", "zfs", "tank/a"),
            source("/var/cores", "?", "zfs", "tank/cores"),
        ];
        // (An earlier note goes.)
        sources[1].note = Some("earlier".into());
        let mut want = sources.clone();
        want[1].note = Some(
            "ZFS dataset tank/a is also mounted at /mnt/a, /srv/a: backed up here only, once"
                .into(),
        );
        want[5].note = Some(
            "ZFS dataset tank/cores is also mounted at /var/cores: backed up here only, once"
                .into(),
        );
        want.retain(|s| !["/mnt/a", "/srv/a", "/var/cores"].contains(&s.path.as_str()));
        zfs_mounted_twice(&mut sources);
        assert_eq!(sources, want);
        // Again there is nothing to do.
        zfs_mounted_twice(&mut sources);
        assert_eq!(sources, want);
        // Not mounted, it isn't mounted twice.
        let once = [source("/a", "?", "zfs", "tank/a"), unmounted];
        let mut sources = once.to_vec();
        zfs_mounted_twice(&mut sources);
        assert_eq!(sources, once);
    }
}
