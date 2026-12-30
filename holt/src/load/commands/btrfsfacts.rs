//! What the dump says of a btrfs: its device, its compression, what wasn't
//! read of it, and whether its files fit.

use super::Builder;
use super::names::s;
use crate::json::Value;
use crate::load::layout::may_mount_btrfs;

impl Builder<'_> {
    /// The target device of the btrfs UUID (FS its storage.btrfs entry):
    /// the first of its `devices` this load maps, else a leaf whose content
    /// is that btrfs (a dump without the btrfs tools lists no devices), else
    /// a layout problem and None, never an empty device argument.  For
    /// `shared_snapshots`, `boot_tail` and `transactional_boot`, which mount
    /// a btrfs `format` made from its own devices.
    pub(crate) fn btrfs_dev(&mut self, uuid: &str, fs: Option<&Value>) -> Option<String> {
        if let Some(dev) = fs
            .and_then(|f| f.get("devices"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_str().and_then(|n| self.names.dev(n)))
            .next()
        {
            return Some(dev);
        }
        if let Some(dev) = self
            .leaves()
            .into_iter()
            .find(|(_, c)| {
                s(c, "type").as_deref() == Some("btrfs")
                    && s(c, "uuid").is_some_and(|u| u.eq_ignore_ascii_case(uuid))
            })
            .and_then(|(src, _)| self.names.dev(&src))
        {
            return Some(dev);
        }
        self.problem_once(format!("btrfs {uuid}: no target device in this layout"));
        None
    }

    /// The dump's `storage.btrfs` entry of the filesystem on source device
    /// DEV.
    pub(crate) fn btrfs_fs_on(&self, dev: &str) -> Option<Value> {
        self.layout
            .arr(&["storage", "btrfs"])
            .iter()
            .find(|fs| {
                fs.get("devices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|d| d.as_str() == Some(dev))
            })
            .cloned()
    }

    /// Whether some fstab line mounting the btrfs FS gives a `compress`
    /// option (compress=, compress-force=).
    pub(crate) fn btrfs_fstab_compresses(&self, fs: &Value) -> bool {
        let devs: Vec<&str> = fs
            .get("devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        self.layout.arr(&["storage", "fstab"]).iter().any(|e| {
            may_mount_btrfs(e)
                && s(e, "resolves_to").is_some_and(|d| devs.contains(&d.as_str()))
                && s(e, "options").is_some_and(|o| {
                    o.split(',').any(|x| {
                        x == "compress"
                            || x.starts_with("compress=")
                            || x.starts_with("compress-force")
                    })
                })
        })
    }

    /// Whether the btrfs FS, or a subvolume of it, has a compression
    /// property (`btrfs property get -t i`'s, its root directory's).
    pub(crate) fn btrfs_has_compression_property(fs: &Value) -> bool {
        let has = |v: Option<&Value>| {
            v.and_then(|p| p.get("compression"))
                .and_then(Value::as_str)
                .is_some_and(|c| !c.is_empty() && c != "none")
        };
        has(fs.at(&["top_level", "properties"]))
            || fs
                .get("subvolumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|v| has(v.get("properties")))
    }

    /// The superblock content (probe's) of the btrfs FS: its first device's.
    pub(crate) fn btrfs_super(&self, fs: &Value) -> Option<Value> {
        let uuid = s(fs, "uuid")?;
        self.leaves().into_iter().map(|(_, c)| c).find(|c| {
            s(c, "type").as_deref() == Some("btrfs")
                && s(c, "uuid").is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
        })
    }

    /// Whether the restore writes the btrfs FS through `compress-force=zstd`
    /// (docs/design/steamos.md, "The read-only top level and compression"):
    /// its superblock has `compress_zstd`, and neither a compression
    /// property nor an fstab `compress` option says how it got there, so
    /// something mounted it compressed that the restore can't see.  Without
    /// it the files would come back uncompressed and may not fit.  `SteamOS`'s
    /// two rootfs always are (`steamos_mounts`), whose top level has a
    /// property (`compression=zstd`).  A filesystem whose
    /// fstab says compress (every corpus dump with `compress_zstd`) keeps
    /// fstab's options as they are.
    pub(crate) fn btrfs_forces_zstd(&self, fs: &Value) -> bool {
        let feature = |c: Option<&Value>| {
            c.and_then(|c| c.get("features"))
                .and_then(Value::as_array)
                .is_some_and(|f| f.iter().any(|x| x.as_str() == Some("compress_zstd")))
        };
        if crate::load::steamos::is_rootfs(&self.layout.v, fs) {
            return true;
        }
        (feature(self.btrfs_super(fs).as_ref()) || feature(Some(fs)))
            && !Self::btrfs_has_compression_property(fs)
            && !self.btrfs_fstab_compresses(fs)
    }

    /// Two btrfs of one fsid (a cloned partition or disk: storage.btrfs
    /// lists each for itself): load finds a btrfs by its fsid, so it can't
    /// make both.  `SteamOS`'s two rootfs have a problem of their own.  One
    /// on raw devices alone isn't made (its bytes come back as they were),
    /// so it is no twin of the other: `Layout::from_json` leaves such a
    /// one out beside a btrfs load makes (audit b1 rerun, U1), and two of
    /// them are made by neither.
    pub(super) fn btrfs_twin_problems(&mut self) {
        let fss = self.layout.arr(&["storage", "btrfs"]).to_vec();
        let raw = crate::load::layout::raw_device_names(&self.layout.v);
        let made = |f: &Value| !crate::load::layout::btrfs_all_raw(f, &raw);
        let on = |f: &Value| {
            f.get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let rootfs = |f: &Value| crate::load::steamos::is_rootfs(&self.layout.v, f);
        let mut found = Vec::new();
        for (i, a) in fss.iter().enumerate() {
            let Some(uuid) = s(a, "uuid") else { continue };
            for b in &fss[i + 1..] {
                if s(b, "uuid").is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
                    && !(rootfs(a) && rootfs(b))
                    && made(a)
                    && made(b)
                {
                    found.push(format!("btrfs {uuid}: two separate filesystems have this fsid ({} and {}), and a restore finds a btrfs by its fsid; dump the source again with --exclude-disk naming a clone's disk, or give one a new fsid on the source (btrfstune -u) and dump again", on(a), on(b)));
                }
            }
        }
        for p in found {
            self.problem_once(p);
        }
    }

    /// What the dump couldn't read of each btrfs, for a tool that failed:
    /// a note for what the restore goes on without (the user, 2026-12-22),
    /// and for a default subvolume taken from the source's mounts; a problem
    /// for one that isn't known where fstab mounts it, and for a name that load
    /// can't make a subvolume by.
    pub(super) fn btrfs_unread(&mut self) {
        use crate::load::layout::{ASSUMED, default_unread, mounts_of_the_default, name_problems};
        use crate::report::{COMPRESSION_UNREAD, some_of};
        for p in name_problems(&self.layout.v) {
            self.problem_once(p);
        }
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let uuid = s(&fs, "uuid").unwrap_or_default();
            let top = fs.get("top_level");
            let named = |f: &dyn Fn(&Value) -> bool, top_too: bool| -> Vec<String> {
                fs.get("subvolumes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|v| f(v) && self.not_made_kind(&fs, v).is_none()) // not made
                    .filter_map(|v| {
                        s(v, "path").map(|p| p.trim_start_matches("<FS_TREE>/").to_string())
                    })
                    .chain(
                        top.filter(|t| top_too && f(t))
                            .map(|_| "the top level".to_string()),
                    )
                    .collect()
            };
            // SteamOS's rootfs has a problem of its own.
            let ro = named(
                &|v| v.get("readonly") == Some(&Value::Null),
                !crate::load::steamos::is_rootfs(&self.layout.v, &fs),
            );
            let compression = named(
                &|v| v.get(COMPRESSION_UNREAD) == Some(&Value::Bool(true)),
                true,
            );
            let slots = named(&|v| v.get(ASSUMED).is_some(), false);
            // DECISION(unread-btrfs-properties): btrfs properties that the dump couldn't read are
            // only noted, unless fstab mounts a default subvolume that isn't known. Alternative:
            // refuse. User, 2026-12-22.
            if !ro.is_empty() {
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read whether {} was read-only: restored writable (`btrfs property set -ts PATH ro true` makes one read-only)", some_of(&ro)));
            }
            if !slots.is_empty() {
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read whether {} was read-only: restored read-only, as transactional-update keeps every slot", some_of(&slots)));
            }
            if !compression.is_empty() {
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read the compression property of {}: restored without one (`btrfs property set PATH compression TYPE` sets it)", some_of(&compression)));
            }
            if fs.at(&["qgroups", "error"]).is_some() {
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read its quota groups and limits: quotas are on, without them (`btrfs qgroup limit` sets one)"));
            }
            let default = fs.get("default_subvolume");
            if default.is_some_and(|d| d.get(ASSUMED).is_some()) {
                let path = default.and_then(|d| s(d, "path")).unwrap_or_default();
                let what = if path.is_empty() {
                    "the top level".to_string()
                } else {
                    path
                };
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read its default subvolume: taken is {what}, which the source had mounted"));
            } else if default_unread(&fs) {
                match mounts_of_the_default(&self.layout.v, &fs).first() {
                    Some(at) => self.problem_once(format!("btrfs {uuid}: the dump couldn't read its default subvolume, which fstab mounts at {at}, and the subvolume mounted there isn't in the dump's list: dump again")),
                    None => self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read its default subvolume: it's left the top level")),
                }
            }
        }
        if self.layout.v.at(&["boot", "initramfs", ASSUMED]).is_some() {
            self.notes.push("WARNING: the backup's package list is empty: the initramfs is made again with dracut, this system's own tool; if the source had no dracut, the boot stage fails".into());
        }
    }

    /// The plan problem for a btrfs whose top level's files can't fit the
    /// filesystem as the restore writes them: uncompressed (the dump's
    /// `top_level.uncompressed_bytes`) where nothing compresses them, else
    /// at the source's ratio (its superblock's `bytes_used`), against the
    /// smaller of its device's `total_bytes` and the partition holding it.
    /// Before anything is partitioned: it's a plan problem.  Of a dump that
    /// measured the live system, load/space.rs says it instead; and with
    /// --no-space-check it is a warning.
    pub(super) fn btrfs_fit_problems(&mut self) {
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let live = fs.at(&["space", "live_bytes"]);
            if live.and_then(Value::as_u64).is_some() {
                continue;
            }
            let Some(unc) = fs
                .at(&["top_level", "uncompressed_bytes"])
                .and_then(Value::as_u64)
            else {
                continue;
            };
            let Some(sb) = self.btrfs_super(&fs) else {
                continue;
            };
            let devs: Vec<String> = fs
                .get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let first = devs.first().cloned().unwrap_or_default();
            // bytes_used is the whole filesystem's: against all its devices
            // (the superblock's own total_bytes, and every partition), not
            // the first one's alone.
            let parts: Vec<u64> = devs
                .iter()
                .filter_map(|n| {
                    self.layout
                        .disks
                        .iter()
                        .flat_map(|d| d.parts.iter().map(move |p| (p, d.sector_size.max(512))))
                        .find(|(p, _)| &p.name == n)
                        .map(|(p, ss)| p.sectors * ss)
                })
                .collect();
            let part =
                (parts.len() == devs.len() && !parts.is_empty()).then(|| parts.iter().sum::<u64>());
            let fs_total = if devs.len() > 1 {
                sb.get("total_bytes").and_then(Value::as_u64)
            } else {
                sb.at(&["device", "total_bytes"]).and_then(Value::as_u64)
            };
            let size = [fs_total, part]
                .into_iter()
                .flatten()
                .filter(|&n| n > 0)
                .min();
            let Some(size) = size else { continue };
            let compressed = self.btrfs_forces_zstd(&fs)
                || Self::btrfs_has_compression_property(&fs)
                || self.btrfs_fstab_compresses(&fs);
            let need = if compressed {
                sb.get("bytes_used").and_then(Value::as_u64).unwrap_or(0)
            } else {
                unc
            };
            if need > size {
                let uuid = s(&fs, "uuid").unwrap_or_default();
                let text = format!(
                    "btrfs {uuid}: its top level's files take {} {}, more than its {} ({}): the restore can't fit them",
                    crate::report::human(need),
                    if compressed {
                        "at the source's compression ratio"
                    } else {
                        "uncompressed, and nothing would compress them"
                    },
                    crate::report::human(size),
                    first
                );
                if self.opts.no_space_check {
                    self.notes.push(format!(
                        "WARNING: {text}; it goes on, as --no-space-check was given"
                    ));
                } else {
                    self.problem_once(text);
                }
            }
        }
    }
}
