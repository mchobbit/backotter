//! What the dump says of a btrfs: its device, its compression, what wasn't
//! read of it, and whether its files fit.

use super::Builder;
use super::names::s;
use crate::json::Value;
use crate::load::layout::{ASSUMED, default_unread, may_mount_btrfs, mounts_of_the_default};
use crate::report::{COMPRESSION_UNREAD, some_of};

/// The source devices of the btrfs FS, an entry of `storage.btrfs`.
fn devices(fs: &Value) -> impl Iterator<Item = &str> {
    fs.arr_at(&["devices"]).iter().filter_map(Value::as_str)
}

/// Whether V's `features` has FEATURE.
fn has_feature(v: &Value, feature: &str) -> bool {
    let mut features = v.arr_at(&["features"]).iter();
    features.any(|x| x.as_str() == Some(feature))
}

/// Whether the btrfs A and B have one fsid.
fn is_twin(a: &Value, b: &Value) -> bool {
    let uuid = |f| s(f, "uuid");
    uuid(a).is_some_and(|a| uuid(b).is_some_and(|b| b.eq_ignore_ascii_case(&a)))
}

impl Builder<'_> {
    /// The target device of the btrfs UUID (FS its storage.btrfs entry):
    /// the first of its `devices` this load maps, else a leaf whose content
    /// is that btrfs (a dump without the btrfs tools lists no devices), else
    /// a layout problem and None, never an empty device argument.  For
    /// `shared_snapshots`, `boot_tail` and `transactional_boot`, which mount
    /// a btrfs `format` made from its own devices.
    pub(crate) fn btrfs_dev(&mut self, uuid: &str, fs: Option<&Value>) -> Option<String> {
        let dev = self.known_btrfs_dev(uuid, fs);
        if dev.is_none() {
            self.problem_once(format!("btrfs {uuid}: no target device in this layout"));
        }
        dev
    }

    /// The same, where a problem has been made of it if there is none.
    pub(super) fn known_btrfs_dev(&self, uuid: &str, fs: Option<&Value>) -> Option<String> {
        let listed = fs.and_then(|fs| devices(fs).find_map(|d| self.names.dev(d)));
        listed.or_else(|| self.names.dev(&self.btrfs_leaf(uuid)?.0))
    }

    /// The first leaf that holds the btrfs UUID, with its content.
    fn btrfs_leaf(&self, uuid: &str) -> Option<(String, Value)> {
        self.leaves().into_iter().find(|(_, c)| {
            let its = c.get_str("uuid");
            c.get_str("type") == Some("btrfs") && its.is_some_and(|u| u.eq_ignore_ascii_case(uuid))
        })
    }

    /// The dump's `storage.btrfs` entry of the filesystem on source device
    /// DEV.
    pub(crate) fn btrfs_fs_on(&self, dev: &str) -> Option<Value> {
        let mut all = self.layout.arr(&["storage", "btrfs"]).iter();
        all.find(|fs| devices(fs).any(|d| d == dev)).cloned()
    }

    /// Whether some fstab line mounting the btrfs FS gives a `compress`
    /// option (compress=, compress-force=).
    pub(crate) fn btrfs_fstab_compresses(&self, fs: &Value) -> bool {
        // autorewritten
        let is_on_it = |line: &Value| {
            line.get_str("resolves_to")
                .is_some_and(|on| devices(fs).any(|d| d == on))
        };
        let is_compress = |o: &str| {
            o == "compress" || o.starts_with("compress=") || o.starts_with("compress-force")
        };
        self.layout.arr(&["storage", "fstab"]).iter().any(|line| {
            let options = line.get_str("options").unwrap_or_default();
            may_mount_btrfs(line) && is_on_it(line) && options.split(',').any(is_compress)
        })
    }

    /// Whether the btrfs FS, or a subvolume of it, has a compression
    /// property (`btrfs property get -t i`'s, its root directory's).
    pub(crate) fn btrfs_has_compression_property(fs: &Value) -> bool {
        let has = |v: &Value| {
            v.str_at(&["properties", "compression"])
                .is_some_and(|c| !c.is_empty() && c != "none")
        };
        fs.get("top_level").is_some_and(has) || fs.arr_at(&["subvolumes"]).iter().any(has)
    }

    /// The superblock content (probe's) of the btrfs FS: its first device's.
    pub(crate) fn btrfs_super(&self, fs: &Value) -> Option<Value> {
        Some(self.btrfs_leaf(fs.get_str("uuid")?)?.1)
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
        if crate::load::steamos::is_rootfs(&self.layout.v, fs) {
            return true;
        }
        let is_zstd = |v: &Value| has_feature(v, "compress_zstd");
        (self.btrfs_super(fs).is_some_and(|sb| is_zstd(&sb)) || is_zstd(fs))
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
        // autorewritten
        let fss = self.layout.arr(&["storage", "btrfs"]);
        let raw = crate::load::layout::raw_device_names(&self.layout.v);
        let is_made = |f: &Value| !crate::load::layout::btrfs_all_raw(f, &raw);
        let is_rootfs = |f: &Value| crate::load::steamos::is_rootfs(&self.layout.v, f);
        let on = |f| devices(f).collect::<Vec<_>>().join(", ");
        let mut found = Vec::new();
        for (i, a) in fss.iter().enumerate() {
            for b in fss[i + 1..].iter().filter(|b| is_twin(a, b)) {
                if is_made(a) && is_made(b) && !(is_rootfs(a) && is_rootfs(b)) {
                    let uuid = a.get_str("uuid").unwrap_or_default();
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
        // autorewritten
        for p in crate::load::layout::name_problems(&self.layout.v) {
            self.problem_once(p);
        }
        for fs in self.layout.arr(&["storage", "btrfs"]) {
            self.btrfs_unread_properties(fs);
            self.btrfs_unread_default(fs);
        }
        if self.layout.v.at(&["boot", "initramfs", ASSUMED]).is_some() {
            self.notes.push("WARNING: the backup's package list is empty: the initramfs is made again with dracut, this system's own tool; if the source had no dracut, the boot stage fails".into());
        }
    }

    /// The properties and quota groups of the btrfs FS that weren't read.
    fn btrfs_unread_properties(&mut self, fs: &Value) {
        // autorewritten
        let warn = |text: String| {
            let uuid = fs.get_str("uuid").unwrap_or_default();
            format!("btrfs {uuid}: WARNING: the dump couldn't read {text}")
        };
        let ro_unread = |v: &Value| v.get("readonly") == Some(&Value::Null);
        let is_rootfs = crate::load::steamos::is_rootfs(&self.layout.v, fs);
        // (SteamOS's rootfs has a problem of its own.)
        let ro = self.btrfs_named(fs, !is_rootfs, ro_unread);
        let slots = self.btrfs_named(fs, false, |v| v.get(ASSUMED).is_some());
        let compression =
            self.btrfs_named(fs, true, |v| v.get_bool(COMPRESSION_UNREAD) == Some(true));
        // DECISION(unread-btrfs-properties): btrfs properties that the dump couldn't read are
        // only noted, unless fstab mounts a default subvolume that isn't known. Alternative:
        // refuse. User, 2026-12-22.
        if !ro.is_empty() {
            self.notes.push(warn(format!("whether {} was read-only: restored writable (`btrfs property set -ts PATH ro true` makes one read-only)", some_of(&ro))));
        }
        if !slots.is_empty() {
            self.notes.push(warn(format!("whether {} was read-only: restored read-only, as transactional-update keeps every slot", some_of(&slots))));
        }
        if !compression.is_empty() {
            self.notes.push(warn(format!("the compression property of {}: restored without one (`btrfs property set PATH compression TYPE` sets it)", some_of(&compression))));
        }
        if fs.at(&["qgroups", "error"]).is_some() {
            self.notes.push(warn("its quota groups and limits: quotas are on, without them (`btrfs qgroup limit` sets one)".into()));
        }
    }

    /// The subvolumes of the btrfs FS that load makes and IS holds for, by
    /// path; `AND_TOP`: the top level too.
    fn btrfs_named(&self, fs: &Value, and_top: bool, is: impl Fn(&Value) -> bool) -> Vec<String> {
        // autorewritten
        let subs = fs.arr_at(&["subvolumes"]).iter();
        let made = subs.filter(|v| is(v) && self.not_made_kind(fs, v).is_none());
        let mut names: Vec<String> = made
            .filter_map(|v| v.get_str("path"))
            .map(|p| p.trim_start_matches("<FS_TREE>/").to_string())
            .collect();
        if and_top && fs.get("top_level").is_some_and(is) {
            names.push("the top level".into());
        }
        names
    }

    /// The default subvolume of the btrfs FS, where it wasn't read.
    fn btrfs_unread_default(&mut self, fs: &Value) {
        // autorewritten
        let uuid = fs.get_str("uuid").unwrap_or_default();
        let default = fs.get("default_subvolume");
        if let Some(d) = default.filter(|d| d.get(ASSUMED).is_some()) {
            let path = d.get_str("path").filter(|p| !p.is_empty());
            self.notes.push(format!(
                "btrfs {uuid}: WARNING: the dump couldn't read its default subvolume: taken is {}, which the source had mounted",
                path.unwrap_or("the top level")
            ));
        } else if default_unread(fs) {
            match mounts_of_the_default(&self.layout.v, fs).first() {
                Some(at) => self.problem_once(format!("btrfs {uuid}: the dump couldn't read its default subvolume, which fstab mounts at {at}, and the subvolume mounted there isn't in the dump's list: dump again")),
                None => self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read its default subvolume: it's left the top level")),
            }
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
        // autorewritten
        for fs in self.layout.arr(&["storage", "btrfs"]) {
            let Some(text) = self.btrfs_misfit(fs) else {
                continue;
            };
            if self.opts.no_space_check {
                self.notes.push(format!(
                    "WARNING: {text}; it goes on, as --no-space-check was given"
                ));
            } else {
                self.problem_once(text);
            }
        }
    }

    /// Why the files of the btrfs FS's top level can't fit it, if they can't.
    fn btrfs_misfit(&self, fs: &Value) -> Option<String> {
        // autorewritten
        if fs.u64_at(&["space", "live_bytes"]).is_some() {
            return None;
        }
        let uncompressed = fs.u64_at(&["top_level", "uncompressed_bytes"])?;
        let sb = self.btrfs_super(fs)?;
        let size = self.btrfs_size(fs, &sb)?;
        let is_compressed = self.btrfs_forces_zstd(fs)
            || Self::btrfs_has_compression_property(fs)
            || self.btrfs_fstab_compresses(fs);
        let (need, how) = if is_compressed {
            (
                sb.get_u64("bytes_used").unwrap_or(0),
                "at the source's compression ratio",
            )
        } else {
            (
                uncompressed,
                "uncompressed, and nothing would compress them",
            )
        };
        (need > size).then(|| {
            format!(
                "btrfs {}: its top level's files take {} {how}, more than its {} ({}): the restore can't fit them",
                fs.get_str("uuid").unwrap_or_default(),
                crate::report::human(need),
                crate::report::human(size),
                devices(fs).next().unwrap_or_default()
            )
        })
    }

    /// The size of the btrfs FS, whose superblock is SB: the smaller of its own
    /// and its partitions'.  `bytes_used` is the whole filesystem's: so against
    /// all its devices (the superblock's own `total_bytes`, and every
    /// partition), not the first one's alone.
    fn btrfs_size(&self, fs: &Value, sb: &Value) -> Option<u64> {
        // autorewritten
        let own = if devices(fs).count() > 1 {
            sb.get_u64("total_bytes")
        } else {
            sb.u64_at(&["device", "total_bytes"])
        };
        let partition_bytes = |name: &str| {
            self.layout.disks.iter().find_map(|d| {
                let part = d.parts.iter().find(|p| p.name == name)?;
                Some(part.sectors * d.sector_size.max(512))
            })
        };
        // (Only where all are partitions.)
        let parts: Option<Vec<u64>> = devices(fs).map(partition_bytes).collect();
        let parts = parts.map(|all| all.iter().sum());
        [own, parts].into_iter().flatten().filter(|&n| n > 0).min()
    }
}
