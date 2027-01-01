//! ZFS boot environments (BEs): a pool's other roots, which the running
//! system doesn't mount, and how a whole-system backup reaches them
//! (docs/design/truenas.md, decision 2; docs/design/zfsbootmenu.md).
//!
//! The list comes from the dump's `storage.zfs.tools` (what `zfs list`
//! said), so that dump and load each work out the same one.  Three rules
//! find BEs:
//!
//! - `ZFSBootMenu`'s: any filesystem whose mountpoint is `/` (not
//!   necessarily `POOL/ROOT/NAME`), unless its user property
//!   `org.zfsbootmenu:active` is `off`; and one with mountpoint `legacy`
//!   whose `org.zfsbootmenu:active` is `on`.  A container (canmount=off)
//!   isn't one.
//! - `TrueNAS`'s: every direct child of `boot-pool/ROOT` (each a legacy,
//!   read-only root with `truenas:kernel_version` and `zectl:keep`).
//! - illumos' (beadm's; docs/design/openindiana.md, FO3): `POOL/ROOT/NAME`
//!   with a libbe uuid.
//!
//! Elsewhere (FreeBSD's bectl) there is no rule: the inactive BEs come back
//! empty.
//!
//! A BE's descendant filesystems come with it.  The booted BE is never an
//! inactive one: it is backed up where it is mounted.  Nor on Linux is one
//! mounted anywhere else (or `TrueNAS`'s bootfs).  On illumos the booted one is
//! the one mnttab has at `/`, never the `mounted` column: `beadm mount` and a
//! backup's own mounts say mounted too.
//!
//! Each inactive BE is listed in `storage.backup_sources` at
//! `/run/bko-be/NAME` (NAME its last component; `places` has the longer
//! names for BEs that would clash or nest), each descendant at that path
//! plus its own mountpoint, with no `from` and the read-only mount a backup
//! makes there (`ABRoot`'s mechanism, `crate::abroot`).  `/run` is a tmpfs
//! on the running system, so a backup's mount points are never written to
//! the source's datasets; load mounts the restored datasets at the same
//! paths under its target, restores, and unmounts them
//! (`crate::load::commands`).  On illumos the directory is
//! `/var/run/bko-be` (a tmpfs there; illumos has no /run), and the mount is
//! `bko-holt zfs-mount -r` (`crate::load::zfsmount`) where the dataset's
//! mountpoint isn't legacy.
//!
//! Two kinds of inactive BE have no source: dump says so, and load makes
//! them empty.  A locked one, whose datasets' key isn't loaded at dump
//! time, can't be read; a busy one, which someone has mounted anywhere else
//! at dump time, can't be mounted by a backup.  (On Linux one of which only a
//! descendant is mounted keeps its sources, with a warning.)

use crate::json::Value;
use crate::load::zfsmount::RO_OPTIONS;
use crate::other::Family;
use crate::report::{BackupSource, MountHint};

/// Where a backup mounts the inactive BEs, and load the restored ones
/// (under its target).
pub(crate) const BE_DIR: &str = "/run/bko-be";
/// The same on illumos, which has no /run: /var/run is its tmpfs.
pub(crate) const ILLUMOS_BE_DIR: &str = "/var/run/bko-be";
/// `TrueNAS`'s boot pool: its name is fixed (its GRUB script names it).
pub(crate) const TRUENAS_POOL: &str = "boot-pool";
/// `ZFSBootMenu`'s user property: `off` hides a BE from its menu, `on`
/// shows a legacy-mountpoint one.
pub(crate) const ZBM_ACTIVE: &str = "org.zfsbootmenu:active";
/// libbe's user properties (illumos): every BE's root has a uuid; a zone's
/// BE names the global one it goes with by that uuid.
const LIBBE_UUID: &str = "org.opensolaris.libbe:uuid";
const LIBBE_PARENT: &str = "org.opensolaris.libbe:parentbe";

/// The directory backups and load mount inactive BEs under on FAM's systems
/// (None: Linux); None where they have no sources.
pub(crate) fn be_dir(fam: Option<Family>) -> Option<&'static str> {
    match fam {
        None => Some(BE_DIR),
        Some(Family::Illumos) => Some(ILLUMOS_BE_DIR),
        Some(_) => None,
    }
}

/// Whether PATH is illumos' BE directory or under it.
pub(crate) fn in_illumos_be_dir(path: &str) -> bool {
    at_or_under(path, ILLUMOS_BE_DIR)
}

/// Which rule found a BE.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    ZfsBootMenu,
    TrueNas,
    /// illumos' (beadm, libbe).
    Beadm,
}

/// A descendant filesystem of a BE.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BeDataset {
    pub dataset: String,
    /// Its mountpoint property as the dump has it (`/usr`, `legacy`).
    pub mountpoint: String,
    pub origin: Option<String>,
    /// Where a backup mounts it (None: it holds no files of its own, a
    /// canmount=off container or mountpoint=none, so it's made empty).
    pub path: Option<String>,
}

impl BeDataset {
    pub(crate) fn legacy(&self) -> bool {
        self.mountpoint == "legacy"
    }
}

/// One boot environment.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BootEnv {
    pub pool: String,
    /// The dataset's last component (`25.10.6`, `void-2026`).
    pub name: String,
    pub dataset: String,
    pub mountpoint: String,
    pub origin: Option<String>,
    /// The pool's bootfs.
    pub bootfs: bool,
    /// On Linux: its root is mounted, anywhere (`zfs list`'s column), so this
    /// doesn't say that it's booted; on illumos: booted (mnttab's `/`),
    /// whatever else is mounted.
    pub mounted: bool,
    /// The one the mount table has at `/`; `mounted` where there is no table
    /// (`list`) or it has no ZFS there.  (`busy` tells the latter's.)
    pub booted: bool,
    pub rule: Rule,
    /// Its own or a descendant's encryption key wasn't loaded at dump time
    /// (keystatus unavailable): nothing of it can be read.
    pub locked: bool,
    /// Not booted, by the mount table, and mounted by someone outside the BE
    /// directory (here: a dataset of it and where), so a backup can't mount
    /// it.  On Linux also in that directory, if its root is `mounted`: it has
    /// no source then either.  Where `/` isn't ZFS, every BE can be.
    pub busy: Option<(String, String)>,
    /// Where a backup mounts its root.
    pub path: String,
    /// Its descendant filesystems, parents first.
    pub children: Vec<BeDataset>,
}

impl BootEnv {
    /// One that a backup mounts itself: not booted, its root not mounted (on
    /// Linux not anywhere: a second, read-only mount of it can fail), and on
    /// `TrueNAS` not the bootfs.  So on Linux one that isn't booted needn't be
    /// inactive: mounted by hand it has no source, and is `busy`.
    pub(crate) fn inactive(&self) -> bool {
        !(self.booted || self.mounted || (self.rule == Rule::TrueNas && self.bootfs))
    }

    pub(crate) fn legacy(&self) -> bool {
        self.mountpoint == "legacy"
    }

    /// Whether DS is the BE's root or one of its descendants.
    pub(crate) fn holds(&self, ds: &str) -> bool {
        at_or_under(ds, &self.dataset)
    }
}

/// The pool a dataset is in.
fn pool_of(ds: &str) -> &str {
    ds.split_once('/').map_or(ds, |(pool, _)| pool)
}

/// V's text at the key K, to keep.
fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// A dataset's local or received user property K, or else its nearest
/// ancestor's (inheritance, which the dump's `zfs get -s local,received`
/// doesn't list on the child).
fn prop(by_name: &[(String, &Value)], ds: &str, k: &str) -> Option<String> {
    let mut upwards = std::iter::successors(Some(ds), |name| Some(name.rsplit_once('/')?.0));
    upwards.find_map(|name| {
        let (_, d) = by_name.iter().find(|(n, _)| n == name)?;
        own_prop(d, k)
    })
}

/// The dataset D's own (local or received) property K.
fn own_prop(d: &Value, k: &str) -> Option<String> {
    d.str_at(&["properties", k, "value"]).map(str::to_string)
}

/// The filesystems (no volumes) of `tools`, by name.
fn filesystems(tools: &Value) -> Vec<(String, &Value)> {
    tools
        .arr_at(&["datasets"])
        .iter()
        .filter(|d| d.get_str("type") != Some("volume"))
        .filter_map(|d| Some((s(d, "name")?, d)))
        .collect()
}

/// The bootfs of each imported pool of `tools` that has one.
fn bootfs_list(tools: &Value) -> Vec<String> {
    tools
        .arr_at(&["imported_pools"])
        .iter()
        .filter_map(|pool| pool.str_at(&["properties", "bootfs"]))
        .filter(|bootfs| !matches!(*bootfs, "-" | ""))
        .map(str::to_string)
        .collect()
}

/// The zfs mounts of a dump's `storage`: (dataset, mount point); no
/// snapshot's.
fn zfs_mounts(storage: &Value) -> Vec<(String, String)> {
    storage
        .arr_at(&["mounts"])
        .iter()
        .filter(|m| m.get_str("fstype") == Some("zfs"))
        .filter_map(|m| Some((s(m, "source")?, s(m, "target")?)))
        .filter(|(ds, _)| !ds.contains('@'))
        .collect()
}

/// The dataset an illumos `storage`'s system is booted from: mnttab's `/`.
pub(crate) fn illumos_root(storage: &Value) -> Option<String> {
    mounted_root(storage)
}

/// The ZFS dataset `storage`'s mount table has at `/` (the booted root; the
/// last one there, which is on top), whatever the `mounted` column says of
/// the others: a BE mounted elsewhere (`bectl mount`, `mount -t zfs -o
/// zfsutil`) says yes too.
pub(crate) fn mounted_root(storage: &Value) -> Option<String> {
    zfs_mounts(storage)
        .into_iter()
        .rfind(|(_, at)| at == "/")
        .map(|(ds, _)| ds)
}

fn var_run_is_tmpfs(storage: &Value) -> bool {
    storage
        .arr_at(&["mounts"])
        .iter()
        .any(|m| m.get_str("target") == Some("/var/run") && m.get_str("fstype") == Some("tmpfs"))
}

/// Every BE of the dump's `storage.zfs.tools` (`tools`) of a Linux system,
/// the booted ones too, by pool then dataset name.  `.inactive()` tells the
/// ones a backup mounts itself.
pub(crate) fn list(tools: &Value) -> Vec<BootEnv> {
    // autorewritten
    let by_name = filesystems(tools);
    let found: Vec<(&str, Rule)> = by_name
        .iter()
        .filter_map(|(name, d)| Some((name.as_str(), linux_rule(&by_name, name, d)?)))
        .collect();
    // One inside another (a child with mountpoint=/) is the other's.
    let inside_another = |name: &str| {
        found
            .iter()
            .any(|(other, _)| *other != name && at_or_under(name, other))
    };
    let roots = found
        .iter()
        .filter(|(name, _)| !inside_another(name))
        .copied()
        .collect();
    build(&by_name, &bootfs_list(tools), roots, BE_DIR)
}

/// `list` with what the mount table of STORAGE says: the one it has at `/`
/// (`mounted_root`) alone is `booted`, and the others can be `busy`.  Where
/// `/` is another file system (ext4), `booted` stays as `list` has it, which
/// `bootfs_not_booted` goes by, but any BE can be `busy`.  Where `/` is an
/// overlay (a live system: it can be one of a BE) or isn't in the table, as
/// `list` has them.
fn list_booted(tools: &Value, storage: &Value) -> Vec<BootEnv> {
    let mut bes = list(tools);
    let root = mounted_root(storage);
    let at_root = |m: &&Value| m.get_str("target") == Some("/");
    let fs = storage.arr_at(&["mounts"]).iter().rfind(at_root);
    let fs = fs.and_then(|m| m.get_str("fstype"));
    if root.is_none() && matches!(fs, None | Some("zfs" | "overlay")) {
        return bes;
    }
    let mounts = zfs_mounts(storage);
    for be in &mut bes {
        if let Some(root) = &root {
            be.booted = be.dataset == *root;
        }
        // (One that the root is a descendant of isn't mounted by hand.)
        if !root.as_ref().is_some_and(|root| be.holds(root)) {
            be.busy = mounts
                .iter()
                .find(|(ds, at)| be.holds(ds) && (be.mounted || !at_or_under(at, BE_DIR)))
                .cloned();
        }
    }
    bes
}

/// The rule by which the filesystem NAME (its dataset D) is a BE's root on
/// Linux, if one says so.
fn linux_rule(by_name: &[(String, &Value)], name: &str, d: &Value) -> Option<Rule> {
    // autorewritten
    match name.split('/').collect::<Vec<_>>()[..] {
        [TRUENAS_POOL, "ROOT", _] => return Some(Rule::TrueNas),
        // The BEs' container, or a BE's own descendant: never a BE itself.
        [TRUENAS_POOL, "ROOT", ..] => return None,
        _ => {}
    }
    let active = || prop(by_name, name, ZBM_ACTIVE);
    let shown = match d.get_str("mountpoint")? {
        "/" => d.get_str("canmount") != Some("off") && active().as_deref() != Some("off"),
        "legacy" => active().as_deref() == Some("on"),
        _ => false,
    };
    shown.then_some(Rule::ZfsBootMenu)
}

/// The inactive BEs of `tools` (list, less the booted ones).
#[cfg(test)]
pub(crate) fn inactive(tools: &Value) -> Vec<BootEnv> {
    list(tools).into_iter().filter(BootEnv::inactive).collect()
}

/// The BEs of a dump's `storage` made on FAM's system (None: Linux): dump
/// and load both call it, so they agree.
pub(crate) fn list_for(fam: Option<Family>, storage: &Value) -> Vec<BootEnv> {
    match (fam, storage.at(&["zfs", "tools"])) {
        (None, Some(tools)) => list_booted(tools, storage),
        (Some(Family::Illumos), Some(tools)) => list_beadm(tools, storage),
        _ => Vec::new(),
    }
}

/// illumos' BEs, the booted one too; none when mnttab has no zfs at `/` (a
/// rescue system's dump).
fn list_beadm(tools: &Value, storage: &Value) -> Vec<BootEnv> {
    // autorewritten
    let Some(booted) = illumos_root(storage) else {
        return Vec::new();
    };
    let by_name = filesystems(tools);
    let bootfs = bootfs_list(tools);
    let roots = by_name
        .iter()
        .filter(|(name, d)| is_beadm(&by_name, &bootfs, name, d))
        .map(|(name, _)| (name.as_str(), Rule::Beadm))
        .collect();
    let mounts = zfs_mounts(storage);
    let mut bes = build(&by_name, &bootfs, roots, ILLUMOS_BE_DIR);
    for be in &mut bes {
        be.booted = be.dataset == booted;
        be.mounted = be.booted;
        if be.inactive() {
            be.busy = mounts
                .iter()
                .find(|(ds, at)| be.holds(ds) && !in_illumos_be_dir(at))
                .cloned();
        }
    }
    bes
}

/// beadm's rule for the filesystem NAME (its dataset D): POOL/ROOT/NAME in a
/// pool whose bootfs is under POOL/ROOT, with a libbe uuid of its own and a
/// mountpoint (`/`, legacy, or a `beadm mount`'s); no container, and no
/// zone's.
fn is_beadm(by_name: &[(String, &Value)], bootfs: &[String], name: &str, d: &Value) -> bool {
    // autorewritten
    let [pool, "ROOT", _] = name.split('/').collect::<Vec<_>>()[..] else {
        return false;
    };
    let container = format!("{pool}/ROOT/");
    let mountpoint = d.get_str("mountpoint").unwrap_or_default();
    bootfs.iter().any(|b| b.starts_with(&container))
        && own_prop(d, LIBBE_UUID).is_some()
        && d.get_str("canmount") != Some("off")
        && (mountpoint == "legacy" || mountpoint.starts_with('/'))
        && prop(by_name, name, LIBBE_PARENT).is_none()
        && prop(by_name, name, "zoned").as_deref() != Some("on")
}

/// The BEs at ROOTS (dataset, rule), by dataset name, at their `places`
/// under DIR.  `mounted` and `booted` are what the dump's column says.
fn build(
    by_name: &[(String, &Value)],
    bootfs: &[String],
    mut roots: Vec<(&str, Rule)>,
    dir: &str,
) -> Vec<BootEnv> {
    // autorewritten
    roots.sort_by_key(|(name, _)| *name);
    let names: Vec<&str> = roots.iter().map(|(name, _)| *name).collect();
    let mut bes = Vec::new();
    for ((dataset, rule), path) in roots.into_iter().zip(places(&names, dir)) {
        let Some((_, d)) = by_name.iter().find(|(n, _)| n == dataset) else {
            continue;
        };
        let mountpoint = s(d, "mountpoint").unwrap_or_default();
        // Each descendant by its name below the BE's (`var/log`).
        let mut below: Vec<(&str, &Value)> = by_name
            .iter()
            .filter_map(|(n, d)| Some((n.strip_prefix(dataset)?.strip_prefix('/')?, *d)))
            .collect();
        below.sort_by_key(|(rel, _)| *rel);
        let mounted = d.get_str("mounted") == Some("yes");
        let key_missing = |d: &Value| d.get_str("keystatus") == Some("unavailable");
        let locked = key_missing(d) || below.iter().any(|(_, d)| key_missing(d));
        let children = below
            .into_iter()
            .map(|(rel, d)| {
                let own_mp = s(d, "mountpoint").unwrap_or_default();
                let no_files = d.get_str("canmount") == Some("off")
                    || matches!(own_mp.as_str(), "none" | "-" | "");
                BeDataset {
                    dataset: format!("{dataset}/{rel}"),
                    origin: s(d, "origin"),
                    path: (!no_files).then(|| match child_rel(rule, &mountpoint, &own_mp) {
                        Some(at) => format!("{path}{at}"),
                        None => format!("{path}/{rel}"),
                    }),
                    mountpoint: own_mp,
                }
            })
            .collect();
        bes.push(BootEnv {
            pool: pool_of(dataset).to_string(),
            name: name_of(dataset).to_string(),
            dataset: dataset.to_string(),
            mountpoint,
            origin: s(d, "origin"),
            bootfs: bootfs.iter().any(|b| b == dataset),
            mounted,
            booted: mounted,
            rule,
            locked,
            busy: None,
            path,
            children,
        });
    }
    bes
}

/// A BE's name: its dataset's last component.
fn name_of(ds: &str) -> &str {
    ds.rsplit_once('/').map_or(ds, |(_, name)| name)
}

/// Where the BEs of the datasets ROOTS are mounted, in their order: each at
/// DIR/NAME, or DIR/POOL/NAME where two pools share a NAME, or DIR/DATASET
/// where even that clashes.
///
/// Where two of those nest (a BE named as a pool is, around that pool's BE;
/// mounted both, one's files would hide under, or be backed up as, the
/// other's), every BE is at DIR/DATASET: those never nest, since a BE
/// inside another isn't one.  ROOTS are all the BEs, the booted, locked and
/// busy ones too, so a BE's place doesn't hang on whether another is booted
/// or its key loaded.
fn places(roots: &[&str], dir: &str) -> Vec<String> {
    // autorewritten
    let whole = |ds: &str| format!("{dir}/{ds}");
    let short = |ds: &str| {
        let (pool, name) = (pool_of(ds), name_of(ds));
        let namesakes = || roots.iter().filter(|r| **r != ds && name_of(r) == name);
        if namesakes().count() == 0 {
            format!("{dir}/{name}")
        } else if namesakes().all(|r| pool_of(r) != pool) {
            format!("{dir}/{pool}/{name}")
        } else {
            whole(ds)
        }
    };
    let shorts: Vec<String> = roots.iter().map(|ds| short(ds)).collect();
    // (Each is at or under itself; a second one is a clash.)
    let nests = |place: &String| shorts.iter().filter(|p| at_or_under(p, place)).count() > 1;
    if shorts.iter().any(nests) {
        roots.iter().map(|ds| whole(ds)).collect()
    } else {
        shorts
    }
}

/// Where in its BE a child with mountpoint MP is (`/var`); None where the
/// mountpoint doesn't say (`legacy`, `/`).  A beadm BE's own mountpoint
/// (`ROOT_MP`) can be a `beadm mount`'s, left behind: its children's inherited
/// ones are under it.
fn child_rel<'a>(rule: Rule, root_mp: &str, mp: &'a str) -> Option<&'a str> {
    let inherited = if rule == Rule::Beadm && root_mp.starts_with('/') {
        mp.strip_prefix(root_mp.trim_end_matches('/'))
            .filter(|rest| rest.starts_with('/'))
    } else {
        None
    };
    let at = inherited.unwrap_or(mp);
    (at.starts_with('/') && at != "/").then(|| at.trim_end_matches('/'))
}

/// Whether path A is path B or lies below it.
fn at_or_under(a: &str, b: &str) -> bool {
    a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('/'))
}

/// ROOT's pool (ROOT the dataset mounted at `/`, with mountpoint `/`), if
/// its bootfs is another dataset, not ROOT's ancestor, that RESTORED says
/// has no files of its own in the backup (no backup source): it would come
/// back empty, so load makes ROOT the bootfs (audit zfs-1).  Not
/// `TrueNAS`'s pool, which has its own warning and refusal
/// (`bootfs_not_booted`).  (pool, bootfs)
pub(crate) fn bootfs_unbacked(
    tools: &Value,
    root: &str,
    restored: &dyn Fn(&str) -> bool,
) -> Option<(String, String)> {
    // autorewritten
    let named = |list: &str, name: &str| {
        tools
            .arr_at(&[list])
            .iter()
            .find(|v| v.get_str("name") == Some(name))
    };
    let pool = pool_of(root);
    if pool == TRUENAS_POOL || named("datasets", root)?.get_str("mountpoint") != Some("/") {
        return None;
    }
    let bootfs = named("imported_pools", pool)?.str_at(&["properties", "bootfs"])?;
    let none_set = matches!(bootfs, "-" | "");
    if none_set || at_or_under(root, bootfs) || restored(bootfs) {
        return None;
    }
    Some((pool.to_string(), bootfs.to_string()))
}

/// The dump's warning for `bootfs_unbacked`, SRC the backup sources
/// (Linux): load restores a BE through its own only, one a backup mounts
/// under `BE_DIR` (no `from`: `load::zfs_be`'s `find_be_mounts`), not
/// through a mount the running system has.
pub(crate) fn bootfs_warning(tools: &Value, root: &str, src: &[BackupSource]) -> Option<String> {
    // autorewritten
    let under_be_dir = format!("{BE_DIR}/");
    let restored = |ds: &str| {
        src.iter()
            .any(|b| b.source == ds && b.from.is_none() && b.path.starts_with(&under_be_dir))
    };
    let (pool, bootfs) = bootfs_unbacked(tools, root, &restored)?;
    Some(format!(
        "ZFS pool {pool}: its bootfs is {bootfs}, but the booted root is {root}, and a backup has no source for {bootfs}: bko-holt load makes {root} the bootfs and {bootfs} comes back empty; boot {bootfs} (or load its key, or unmount it if it's mounted by hand) and dump again to keep it the bootfs"
    ))
}

/// Each `TrueNAS` pool whose bootfs BE isn't the booted one, mounted elsewhere
/// or not: (the bootfs's dataset, the booted one's).  Its bootfs gets no backup source
/// (it isn't inactive), and load would mount it as `/` with the running
/// system's files: the dump warns and load refuses it.
pub(crate) fn bootfs_not_booted(bes: &[BootEnv]) -> Vec<(String, String)> {
    let truenas = || bes.iter().filter(|b| b.rule == Rule::TrueNas);
    truenas()
        .filter(|b| b.bootfs && !b.booted)
        .filter_map(|b| {
            let booted = truenas().find(|m| m.pool == b.pool && m.booted)?;
            Some((b.dataset.clone(), booted.dataset.clone()))
        })
        .collect()
}

/// `backup_sources`' warnings that say load refuses the dump: one for each
/// of `bootfs_not_booted`.
pub(crate) fn bootfs_refusals(bes: &[BootEnv]) -> Vec<String> {
    // autorewritten
    bootfs_not_booted(bes)
        .into_iter()
        .map(|(bootfs, booted)| {
            let pool = pool_of(&bootfs);
            format!(
                "ZFS pool {pool}: its bootfs is {bootfs}, but the booted boot environment is {booted}: a backup has no source for {bootfs}, and bko-holt load refuses this dump; boot {bootfs} (or `zpool set bootfs={booted} {pool}`) and dump again"
            )
        })
        .collect()
}

/// An illumos activation awaiting its reboot (`pkg update` leaves one): the
/// bootfs BE isn't the booted one.  (the bootfs's dataset, the booted one's)
/// Only the first bootfs that isn't booted is looked at.
pub(crate) fn pending(bes: &[BootEnv]) -> Option<(String, String)> {
    let next = bes
        .iter()
        .find(|b| b.rule == Rule::Beadm && b.bootfs && !b.mounted)?;
    let booted = bes.iter().find(|b| b.pool == next.pool && b.mounted)?;
    Some((next.dataset.clone(), booted.dataset.clone()))
}

/// What becomes of a pending activation, by whether SRC has its BE.
fn pending_warning(bes: &[BootEnv], src: &[BackupSource]) -> Option<String> {
    // autorewritten
    let (bootfs, booted) = pending(bes)?;
    let pool = pool_of(&bootfs);
    let then = if src.iter().any(|b| b.source == bootfs) {
        format!(
            "a backup reads {bootfs} from its own source, and bko-holt load makes it the bootfs again once it's restored (else {booted})"
        )
    } else {
        format!("a backup has no source for {bootfs}, and bko-holt load makes {booted} the bootfs")
    };
    Some(format!(
        "ZFS pool {pool}: its bootfs is {bootfs}, but the booted boot environment is {booted} (activated, not rebooted yet): {then}"
    ))
}

/// The zones' BEs of an illumos `tools` that aren't mounted (the dataset,
/// the name of the global BE it goes with): no backup source reaches them.
pub(crate) fn zone_bes(tools: &Value, bes: &[BootEnv]) -> Vec<(String, Option<String>)> {
    // autorewritten
    let by_name = filesystems(tools);
    let uuids: Vec<(String, &BootEnv)> = bes
        .iter()
        .filter_map(|be| {
            let (_, d) = by_name.iter().find(|(n, _)| *n == be.dataset)?;
            Some((own_prop(d, LIBBE_UUID)?, be))
        })
        .collect();
    by_name
        .iter()
        .filter(|(_, d)| d.get_str("mounted") != Some("yes"))
        .filter_map(|(ds, d)| {
            let parent = own_prop(d, LIBBE_PARENT)?;
            let global = uuids.iter().find(|(uuid, _)| *uuid == parent);
            Some((ds.clone(), global.map(|(_, be)| be.name.clone())))
        })
        .collect()
}

/// The dump's side, on the system FAM (None: Linux): every BE, the backup
/// sources of the inactive ones and the warnings.  Nothing elsewhere:
/// FreeBSD's bectl BEs come back empty, and illumos' have a function of
/// their own (`dump_sources_illumos`).  STORAGE is the dump's, of which this
/// needs the `mounts` alone.
pub(crate) fn dump_sources(
    fam: Option<Family>,
    tools: &Value,
    storage: &Value,
) -> (Vec<BootEnv>, Vec<BackupSource>, Vec<String>) {
    // autorewritten
    if fam.is_some() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let bes = list_booted(tools, storage);
    let (src, mut warnings) = backup_sources(&bes);
    // A bootfs without a source has a warning of its own: `bootfs_refusals`'
    // or `bootfs_warning`.
    let has_source = |ds: &str| src.iter().any(|b| b.source == ds);
    let refused = bootfs_not_booted(&bes);
    let unbacked =
        mounted_root(storage).and_then(|root| bootfs_unbacked(tools, &root, &has_source));
    let bootfs_said = |be: &BootEnv| {
        refused.iter().any(|(bootfs, _)| *bootfs == be.dataset)
            || unbacked.as_ref().is_some_and(|(_, b)| *b == be.dataset)
    };
    warnings.extend(
        bes.iter()
            .filter(|be| !bootfs_said(be))
            .filter_map(busy_warning),
    );
    (bes, src, warnings)
}

/// `dump_sources` on illumos, from the dump's `storage` (its mounts and zfs
/// section).  No BE sources when /var/run isn't a tmpfs: a backup would
/// write its mount points into, and read them from, the dataset /var/run is
/// on.
pub(crate) fn dump_sources_illumos(
    storage: &Value,
) -> (Vec<BootEnv>, Vec<BackupSource>, Vec<String>) {
    // autorewritten
    let bes = list_for(Some(Family::Illumos), storage);
    let (mut src, mut warnings) = backup_sources(&bes);
    if !src.is_empty() && !var_run_is_tmpfs(storage) {
        src.clear();
        // (The locked and busy ones have their own warnings.)
        let names: Vec<&str> = bes
            .iter()
            .filter(|b| b.inactive() && !b.locked && b.busy.is_none())
            .map(|b| b.name.as_str())
            .collect();
        warnings.push(format!(
            "/var/run isn't a tmpfs, so a backup has no place to mount the boot environments that aren't booted ({}): it has no source for them, and load makes them empty",
            names.join(", ")
        ));
    }
    warnings.extend(pending_warning(&bes, &src));
    if let Some(tools) = storage.at(&["zfs", "tools"]) {
        for (ds, global) in zone_bes(tools, &bes) {
            let of = global.map_or_else(String::new, |n| format!(" of boot environment {n}"));
            warnings.push(format!(
                "zone boot environment {ds}{of} isn't mounted: a backup has no source for it, and load makes it empty"
            ));
        }
    }
    (bes, src, warnings)
}

/// The options of a backup's read-only mount of a BE's dataset: mount.zfs
/// wants `zfsutil` for a dataset whose mountpoint isn't `legacy` (the
/// children's `/usr`, `ZFSBootMenu`'s `/`), and refuses it for a legacy one
/// (`TrueNAS`'s roots).
pub(crate) fn ro_options(legacy: bool) -> String {
    let options = if legacy {
        "ro,nodev,nosuid,noexec"
    } else {
        "ro,zfsutil,nodev,nosuid,noexec"
    };
    options.to_string()
}

/// The note each inactive BE's backup sources carry.
pub(crate) fn note(name: &str) -> String {
    format!("ZFS boot environment {name} (not booted): a backup mounts it read-only here")
}

/// The mount a backup makes of a dataset DS, found by RULE, at PATH.
fn hint(rule: Rule, ds: &str, legacy: bool, path: &str) -> MountHint {
    // autorewritten
    let beadm = rule == Rule::Beadm;
    let zfs_mount = || ["bko-holt", "zfs-mount", "-r", ds, path].map(str::to_string);
    MountHint {
        device: ds.to_string(),
        fstype: "zfs".into(),
        options: if beadm {
            RO_OPTIONS.to_string()
        } else {
            ro_options(legacy)
        },
        // (illumos' mount won't take a dataset that isn't legacy.)
        command: (beadm && !legacy).then(|| zfs_mount().to_vec()),
    }
}

/// BE's descendants that another of them hides: two at one path (a legacy
/// one at its name, `var`, and one whose mountpoint is `/var`, or two with
/// one mountpoint), mounted by path as load and the stick's backup mount
/// them (stable, by dataset name), the later on top.  Each hidden one's
/// dataset with the one on top of it.  A backup holds only the top one's
/// files, and a restore puts them back there.
pub(crate) fn shadowed(be: &BootEnv) -> Vec<(String, String)> {
    // autorewritten
    let mut mounts: Vec<(&str, &str)> = be
        .children
        .iter()
        .filter_map(|c| Some((c.path.as_deref()?, c.dataset.as_str())))
        .collect();
    mounts.sort_by_key(|(path, _)| *path);
    mounts
        .chunk_by(|(a, _), (b, _)| a == b)
        .filter_map(<[_]>::split_last)
        .flat_map(|((_, top), hidden)| {
            hidden
                .iter()
                .map(|(_, ds)| ((*ds).to_string(), (*top).to_string()))
        })
        .collect()
}

/// The dump's warning of the `busy` BE.
fn busy_warning(be: &BootEnv) -> Option<String> {
    let (ds, at) = be.busy.as_ref()?;
    let name = &be.name;
    let (dir, unmount) = match be.rule {
        Rule::Beadm => (ILLUMOS_BE_DIR, format!("beadm unmount {name}")),
        // (Under `/`, hidden by the booted root: not all that is mounted.)
        _ if at == "/" => (BE_DIR, "umount /".to_string()),
        // With what is mounted below it, such as the BE's other datasets.
        _ => (
            BE_DIR,
            format!("umount -R {}", crate::load::shell_quote(at)),
        ),
    };
    if be.rule != Rule::Beadm && be.inactive() {
        // Only a descendant is mounted, so it has sources, but where it's locked
        // (which has its own warning).
        return (!be.locked).then(|| format!(
            "ZFS boot environment {name} isn't booted, but {ds} of it is mounted at {at}: a backup mounts it read-only under {dir}, which can fail while it's mounted there too; unmount it (`{unmount}`) before the backup"
        ));
    }
    Some(format!(
        "ZFS boot environment {name} is mounted ({ds} at {at}), so a backup can't mount it under {dir}: it has no source of its own, and load doesn't restore it as a boot environment: its datasets come back empty or only in part (unmount it, `{unmount}`, and dump again to back it up)"
    ))
}

/// `storage.backup_sources`' entries for BES's inactive BEs that can be read,
/// parents first, and a warning for each that can't (its key wasn't
/// loaded, or on illumos it's mounted elsewhere; `dump_sources` has Linux's
/// of that), and for a `TrueNAS` bootfs that isn't the booted BE.  No two
/// places nest (`build`).
pub(crate) fn backup_sources(bes: &[BootEnv]) -> (Vec<BackupSource>, Vec<String>) {
    // autorewritten
    let mut src = Vec::new();
    let mut warnings = bootfs_refusals(bes);
    for be in bes.iter().filter(|b| b.inactive()) {
        let (name, dataset) = (&be.name, &be.dataset);
        if be.locked {
            warnings.push(format!(
                "ZFS boot environment {name} ({dataset}) is encrypted and its key isn't loaded, so a backup can't read it; load makes its datasets empty (`zfs load-key -r {dataset}` and dump again to back it up)"
            ));
            continue;
        }
        if be.rule == Rule::Beadm && be.busy.is_some() {
            warnings.extend(busy_warning(be));
            continue;
        }
        let mut add = |path: &str, ds: &str, legacy: bool| {
            src.push(BackupSource {
                path: path.to_string(),
                from: None,
                device: None,
                fstype: "zfs".into(),
                source: ds.to_string(),
                subvol: None,
                mount: Some(hint(be.rule, ds, legacy, path)),
                note: Some(note(name)),
            });
        };
        add(&be.path, dataset, be.legacy());
        for child in &be.children {
            if let Some(path) = &child.path {
                add(path, &child.dataset, child.legacy());
            }
        }
    }
    src.sort_by(|a, b| a.path.cmp(&b.path));
    (src, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Obj;

    /// The dump's `storage.zfs.tools`.  POOLS: `NAME=BOOTFS` each.  DATASETS
    /// as `zfs list` prints them, a line each: name, mountpoint, canmount
    /// (`?`: not in the dump) and mounted, then what else there is to say:
    /// a column of the dump's (`keystatus=unavailable`) or a property
    /// (`active=`, `uuid=` and `parentbe=` for short, or `zoned=`).
    fn tools(pools: &str, datasets: &str) -> Value {
        // autorewritten
        let pool = |line: &str| {
            let (name, bootfs) = line.split_once('=').unwrap();
            Obj::new()
                .set("name", name)
                .set("properties", Obj::new().set("bootfs", bootfs))
                .build()
        };
        let dataset = |line: &str| {
            let mut words = line.split_whitespace();
            let mut d = Obj::new().set("type", "filesystem");
            for column in ["name", "mountpoint", "canmount", "mounted"] {
                d.put_some(column, words.next().filter(|w| *w != "?"));
            }
            let mut d = d.set("keystatus", Value::Null).set("origin", Value::Null);
            let mut props = Obj::new();
            for word in words {
                let (k, v) = word.split_once('=').unwrap();
                let prop = match k {
                    "active" => ZBM_ACTIVE,
                    "uuid" => LIBBE_UUID,
                    "parentbe" => LIBBE_PARENT,
                    "zoned" => k,
                    column => {
                        d.put(column, v);
                        continue;
                    }
                };
                props.put(prop, Obj::new().set("value", v).set("source", "local"));
            }
            d.set("properties", props).build()
        };
        let lines = datasets.lines().filter(|l| !l.trim().is_empty());
        Obj::new()
            .set(
                "imported_pools",
                pools.split_whitespace().map(pool).collect::<Vec<_>>(),
            )
            .set("datasets", lines.map(dataset).collect::<Vec<_>>())
            .build()
    }

    /// A dump's `storage`: TOOLS, and MOUNTS as /etc/mnttab has them, a line
    /// each: source, target, fstype.
    fn storage(tools: &Value, mounts: &str) -> Value {
        // autorewritten
        let mount = |line: &str| {
            let words: Vec<&str> = line.split_whitespace().collect();
            Obj::new()
                .set("source", words[0])
                .set("target", words[1])
                .set("fstype", words[2])
                .build()
        };
        let lines = mounts.lines().filter(|l| !l.trim().is_empty());
        Obj::new()
            .set("mounts", lines.map(mount).collect::<Vec<_>>())
            .set("zfs", Obj::new().set("tools", tools.clone()))
            .build()
    }

    /// `storage` on illumos, where /var/run is a tmpfs.
    fn illumos(tools: &Value, mounts: &str) -> Value {
        storage(tools, &format!("swap /var/run tmpfs\n{mounts}"))
    }

    fn beadm(storage: &Value) -> Vec<BootEnv> {
        list_for(Some(Family::Illumos), storage)
    }

    /// Each BE's dataset and place, and whether it's the booted one.
    fn places_of(bes: &[BootEnv]) -> Vec<String> {
        bes.iter()
            .map(|b| {
                let booted = if b.inactive() { "" } else { " booted" };
                format!("{} {}{booted}", b.dataset, b.path)
            })
            .collect()
    }

    /// Each child's name below its BE, and its place below the BE's.
    fn children_of(be: &BootEnv) -> Vec<String> {
        // autorewritten
        be.children
            .iter()
            .map(|c| {
                let place = c.path.as_deref().map(|p| p.strip_prefix(&be.path).unwrap());
                format!(
                    "{} {}",
                    &c.dataset[be.dataset.len() + 1..],
                    place.unwrap_or("nowhere")
                )
            })
            .collect()
    }

    /// Each source's dataset and path, and how a backup mounts it: with the
    /// options, or by the command, which is to have the same path.
    fn sources(src: &[BackupSource]) -> Vec<String> {
        // autorewritten
        src.iter()
            .map(|b| {
                let m = b.mount.as_ref().unwrap();
                assert_eq!((&b.from, &b.device, &b.subvol), (&None, &None, &None));
                assert_eq!((b.fstype.as_str(), m.fstype.as_str()), ("zfs", "zfs"));
                assert_eq!(m.device, b.source);
                let how = m.command.as_ref().map_or_else(String::new, |c| {
                    assert_eq!(c[3..], [b.source.as_str(), b.path.as_str()]);
                    format!(" {}", c[..3].join(" "))
                });
                format!("{} {} {}{how}", b.source, b.path, m.options)
            })
            .collect()
    }

    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_string(), b.to_string())
    }

    #[test]
    fn be_dirs() {
        // autorewritten
        assert_eq!(be_dir(None), Some("/run/bko-be"));
        assert_eq!(be_dir(Some(Family::Illumos)), Some("/var/run/bko-be"));
        assert_eq!(be_dir(Some(Family::FreeBsd)), None);
        for (path, inside) in [
            ("/var/run/bko-be", true),
            ("/var/run/bko-be/x/var", true),
            ("/var/run/bko-bex", false),
            ("/var/run", false),
        ] {
            assert_eq!(in_illumos_be_dir(path), inside, "{path}");
        }
    }

    /// `ZFSBootMenu`'s rule: mountpoint `/`, wherever it is, unless hidden
    /// (active=off, inherited too) or a container; and a legacy one with
    /// active=on, whatever its canmount.
    #[test]
    fn zfsbootmenu_rule() {
        // autorewritten
        let t = tools(
            "tank=tank/anywhere/below zroot=zroot/ROOT/void",
            "zroot                  none    off    no
             zroot/ROOT             none    off    no
             zroot/ROOT/void        /       noauto yes
             zroot/ROOT/old         /       noauto no  origin=zroot/ROOT/void@1
             zroot/ROOT/no-canmount /       ?      ?
             zroot/ROOT/container   /       off    no
             zroot/ROOT/hidden      /       noauto no  active=off
             zroot/ROOT/volume      /       noauto no  type=volume
             zroot/off              none    off    no  active=off
             zroot/off/inherits     /       noauto no
             zroot/off/x/inherits   /       noauto no
             zroot/off/shown        /       noauto no  active=on
             zroot/legacy           legacy  noauto no  active=on
             zroot/legacy-off       legacy  off    no  active=on
             zroot/legacy-not       legacy  noauto no
             zroot/home             /home   on     yes active=on
             tank                   /tank   on     yes
             tank/anywhere          /       noauto no",
        );
        let bes = list(&t);
        assert_eq!(
            places_of(&bes),
            [
                "tank/anywhere /run/bko-be/anywhere",
                "zroot/ROOT/no-canmount /run/bko-be/no-canmount",
                "zroot/ROOT/old /run/bko-be/old",
                "zroot/ROOT/void /run/bko-be/void booted",
                "zroot/legacy /run/bko-be/legacy",
                "zroot/legacy-off /run/bko-be/legacy-off",
                "zroot/off/shown /run/bko-be/shown",
            ]
        );
        assert!(bes.iter().all(|b| b.rule == Rule::ZfsBootMenu));
        let old = &bes[2];
        assert_eq!((old.pool.as_str(), old.name.as_str()), ("zroot", "old"));
        assert_eq!(old.origin.as_deref(), Some("zroot/ROOT/void@1"));
        assert!(old.holds("zroot/ROOT/old") && old.holds("zroot/ROOT/old/var"));
        assert!(!old.holds("zroot/ROOT/older") && !old.holds("zroot/ROOT"));
        let bootfs: Vec<&str> = bes
            .iter()
            .filter(|b| b.bootfs)
            .map(|b| b.dataset.as_str())
            .collect();
        assert_eq!(bootfs, ["zroot/ROOT/void"]);
        // The pool's bootfs not booted (another BE picked in ZFSBootMenu's
        // menu): still inactive.
        let picked = tools(
            "zroot=zroot/ROOT/old",
            "zroot/ROOT/void / noauto yes
             zroot/ROOT/old  / noauto no",
        );
        assert_eq!(
            places_of(&inactive(&picked)),
            ["zroot/ROOT/old /run/bko-be/old"]
        );
        assert_eq!(pending(&list(&picked)), None);
    }

    /// `TrueNAS`'s rule: boot-pool/ROOT's children, whatever they say, and
    /// nothing below them; both the mounted one and the bootfs count as
    /// booted.
    #[test]
    fn truenas_rule() {
        // autorewritten
        let t = tools(
            "boot-pool=boot-pool/ROOT/25.10.8",
            "boot-pool                 none   off    no
             boot-pool/ROOT            legacy off    no  active=on
             boot-pool/grub            legacy off    yes
             boot-pool/other           /      noauto no
             boot-pool/ROOT/25.10.7    legacy noauto no  origin=boot-pool/ROOT/25.10.6@1
             boot-pool/ROOT/25.10.7/usr /usr  noauto no  origin=boot-pool/ROOT/25.10.6/usr@1
             boot-pool/ROOT/25.10.7/var/ca-certificates /var/local/ca-certificates noauto no
             boot-pool/ROOT/25.10.7/root /    noauto no
             boot-pool/ROOT/25.10.8    legacy noauto yes
             boot-pool/ROOT/25.10.8/usr /usr  noauto yes
             boot-pool/ROOT/off        /mnt   off    no  active=off
             boot-pool/ROOT/off/v      /mnt/v noauto no",
        );
        let bes = list(&t);
        assert_eq!(
            places_of(&bes),
            [
                "boot-pool/ROOT/25.10.7 /run/bko-be/25.10.7",
                "boot-pool/ROOT/25.10.8 /run/bko-be/25.10.8 booted",
                "boot-pool/ROOT/off /run/bko-be/off",
                "boot-pool/other /run/bko-be/other",
            ]
        );
        assert!(bes[..3].iter().all(|b| b.rule == Rule::TrueNas));
        assert_eq!(bes[3].rule, Rule::ZfsBootMenu);
        assert!(bes[0].legacy() && !bes[3].legacy());
        assert_eq!(
            children_of(&bes[0]),
            [
                "root /root",
                "usr /usr",
                "var/ca-certificates /var/local/ca-certificates"
            ]
        );
        assert_eq!(children_of(&bes[2]), ["v /mnt/v"]);
        assert_eq!(bootfs_not_booted(&bes), []);
        let origins = [&bes[0].origin, &bes[0].children[1].origin];
        assert_eq!(
            origins.map(Option::as_deref),
            [
                Some("boot-pool/ROOT/25.10.6@1"),
                Some("boot-pool/ROOT/25.10.6/usr@1")
            ]
        );
    }

    /// A `TrueNAS` pool whose bootfs isn't the booted BE: neither has a
    /// source, and the dump says load refuses it, before all else.
    #[test]
    fn truenas_bootfs_not_booted() {
        // autorewritten
        let bes = list(&tools(
            "boot-pool=boot-pool/ROOT/b",
            "boot-pool/ROOT/a legacy noauto yes
             boot-pool/ROOT/b legacy noauto no
             boot-pool/ROOT/c legacy noauto no keystatus=unavailable",
        ));
        let refusal = "ZFS pool boot-pool: its bootfs is boot-pool/ROOT/b, but the booted boot environment is boot-pool/ROOT/a: a backup has no source for boot-pool/ROOT/b, and bko-holt load refuses this dump; boot boot-pool/ROOT/b (or `zpool set bootfs=boot-pool/ROOT/a boot-pool`) and dump again";
        assert_eq!(bootfs_refusals(&bes), [refusal]);
        let (src, warnings) = backup_sources(&bes);
        assert_eq!(src, []);
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0], refusal);
        // The booted one is looked for in the bootfs's own pool.
        let mut other = bes[0].clone();
        other.pool = "other".into();
        assert_eq!(bootfs_not_booted(&[other.clone(), bes[1].clone()]), []);
        assert_eq!(
            bootfs_not_booted(&[other, bes[1].clone(), bes[0].clone()]),
            [pair("boot-pool/ROOT/b", "boot-pool/ROOT/a")]
        );
    }

    /// The booted BE is the one that the mount table has at `/`: a bootfs
    /// mounted by hand is refused all the same, by dump and by load.  What
    /// `mounted` says stays, and no BE mounted by hand gets a source.  Each
    /// has one warning: the refusal or its own (`on_hand`).
    #[test]
    fn a_be_mounted_by_hand_isnt_the_booted_one() {
        let t = tools(
            "boot-pool=boot-pool/ROOT/b",
            "boot-pool/ROOT/a legacy noauto yes
             boot-pool/ROOT/b legacy noauto yes
             boot-pool/ROOT/c legacy noauto yes",
        );
        let (b, c) = ("boot-pool/ROOT/b /mnt zfs", "boot-pool/ROOT/c /c zfs");
        let not_booted = [pair("boot-pool/ROOT/b", "boot-pool/ROOT/a")];
        for (mounts, booted, refused, on_hand) in [
            (
                format!("boot-pool/ROOT/a / zfs\n{b}\n{c}"),
                "a",
                &not_booted[..],
                "c",
            ),
            (
                format!("{b}\n{c}\nboot-pool/ROOT/a / zfs"),
                "a",
                &not_booted[..],
                "c",
            ),
            (
                "boot-pool/ROOT/b / zfs\nboot-pool/ROOT/a /mnt zfs".into(),
                "b",
                &[],
                "a",
            ),
            // No ZFS at `/` in the table: the column, as before.
            (format!("overlay / overlay\n{b}"), "a b c", &[], ""),
            (b.into(), "a b c", &[], ""),
            // Another file system there: no BE is booted, and each that the
            // table has is mounted by hand.
            (format!("/dev/vda2 / ext4\n{b}"), "a b c", &[], "b"),
        ] {
            let st = storage(&t, &mounts);
            let bes = list_for(None, &st);
            let names: Vec<&str> = bes
                .iter()
                .filter(|b| b.booted)
                .map(|b| b.name.as_str())
                .collect();
            assert_eq!(names.join(" "), booted, "{mounts}");
            assert_eq!(bootfs_not_booted(&bes), refused, "{mounts}");
            assert!(bes.iter().all(|b| b.mounted && !b.inactive()));
            let (of_dump, src, warnings) = dump_sources(None, &t, &st);
            assert_eq!((of_dump, src), (bes, vec![]), "{mounts}");
            let own: Vec<&str> = warnings[refused.len()..]
                .iter()
                .filter_map(|w| w.strip_prefix("ZFS boot environment ")?.split(' ').next())
                .collect();
            assert_eq!(own.join(" "), on_hand, "{mounts}: {warnings:?}");
        }
    }

    /// On Linux, a BE that isn't booted and has a dataset mounted: the warning
    /// says which and where.  With its root mounted it has no source.  With
    /// only a descendant mounted it keeps its sources, and /run/bko-be is the
    /// backup's own place.
    #[test]
    fn busy_on_linux() {
        let of = |root: &str, old: &str, key: &str, mounts: &str| {
            let t = tools(
                "zroot=-",
                &format!(
                    "zroot/ROOT/void    /    noauto yes
                     zroot/ROOT/old     /    noauto {old} keystatus={key}
                     zroot/ROOT/old/var /var noauto no"
                ),
            );
            let st = storage(&t, &format!("{root} / zfs\n{mounts}"));
            let (bes, src, warnings) = dump_sources(None, &t, &st);
            // (Load works out the same.)
            assert_eq!(bes, list_for(None, &st));
            assert!(bes.iter().all(|b| !(b.booted && b.inactive())));
            (src.len(), warnings)
        };
        let (void, old, var) = ("zroot/ROOT/void", "zroot/ROOT/old", "zroot/ROOT/old/var");
        let whole = |ds: &str, at: &str, word: &str| {
            format!(
                "ZFS boot environment old is mounted ({ds} at {at}), so a backup can't mount it under /run/bko-be: it has no source of its own, and load doesn't restore it as a boot environment: its datasets come back empty or only in part (unmount it, `umount {word}`, and dump again to back it up)"
            )
        };
        let part = format!(
            "ZFS boot environment old isn't booted, but {var} of it is mounted at /x: a backup mounts it read-only under /run/bko-be, which can fail while it's mounted there too; unmount it (`umount -R /x`) before the backup"
        );
        for (mounted, mounts, sources, warned) in [
            ("no", String::new(), 2, None),
            (
                "yes",
                format!("{old} /mnt zfs\n{var} /mnt/var zfs"),
                0,
                Some(whole(old, "/mnt", "-R /mnt")),
            ),
            (
                "yes",
                format!("{old} /m'1 zfs"),
                0,
                Some(whole(old, "/m'1", r"-R '/m'\''1'")),
            ),
            // Left there by a backup: no source either.
            (
                "yes",
                format!("{old} /run/bko-be/old zfs"),
                0,
                Some(whole(old, "/run/bko-be/old", "-R /run/bko-be/old")),
            ),
            // Under the booted root: -R would take all the system's mounts.
            (
                "yes",
                format!("{old} / zfs\n{void} / zfs"),
                0,
                Some(whole(old, "/", "/")),
            ),
            ("no", format!("{var} /x zfs"), 2, Some(part)),
            ("no", format!("{var} /run/bko-be/old/var zfs"), 2, None),
            // Another's, and a snapshot of it.
            (
                "no",
                format!("zroot/ROOT/older /x zfs\n{old}@1 /y zfs"),
                2,
                None,
            ),
        ] {
            let (n, warnings) = of(void, mounted, "available", &mounts);
            assert_eq!(
                (n, warnings),
                (sources, warned.into_iter().collect()),
                "{mounts}"
            );
        }
        // Locked: that warning alone.
        let (n, warnings) = of(void, "no", "unavailable", &format!("{var} /x zfs"));
        assert_eq!((n, warnings.len()), (0, 1));
        assert!(warnings[0].contains("its key isn't loaded"), "{warnings:?}");
        // The root is a descendant of it: not mounted by hand.
        let (_, warnings) = of(var, "no", "available", "");
        assert!(
            !warnings.iter().any(|w| w.contains("boot environment old ")),
            "{warnings:?}"
        );
    }

    /// Where the busy BE is the pool's bootfs, `bootfs_warning` is the one
    /// that speaks of it; where that doesn't (the root is a legacy one), the
    /// BE's own warning does.
    #[test]
    fn a_busy_bootfs_has_one_warning() {
        for (root_mp, by_bootfs) in [("/", true), ("legacy", false)] {
            let t = tools(
                "zroot=zroot/old",
                &format!("zroot/void {root_mp} noauto yes active=on\nzroot/old / noauto yes"),
            );
            let st = storage(&t, "zroot/void / zfs\nzroot/old /mnt zfs");
            let (_, src, warnings) = dump_sources(None, &t, &st);
            let of_bootfs = bootfs_warning(&t, "zroot/void", &src);
            assert_eq!(
                (of_bootfs.is_some(), warnings.is_empty()),
                (by_bootfs, by_bootfs),
                "{warnings:?}"
            );
        }
    }

    /// A candidate inside another isn't a BE but the other's child, by
    /// whichever rules; one whose name only starts the same is a BE.
    #[test]
    fn a_be_inside_another() {
        // autorewritten
        let bes = list(&tools(
            "",
            "zroot/a     /      noauto no
             zroot/a/b   /      noauto no
             zroot/a/b/c legacy noauto no active=on
             zroot/a-b   /      noauto no
             boot-pool   /      noauto no
             boot-pool/ROOT/x legacy noauto no",
        ));
        assert_eq!(
            places_of(&bes),
            [
                "boot-pool /run/bko-be/boot-pool",
                "zroot/a /run/bko-be/a",
                "zroot/a-b /run/bko-be/a-b",
            ]
        );
        assert_eq!(children_of(&bes[0]), ["ROOT/x /ROOT/x"]);
        assert_eq!(children_of(&bes[1]), ["b /b", "b/c /b/c"]);
    }

    /// Two pools' BEs of one name are at POOL/NAME, one pool's at their
    /// whole names; the others stay at theirs.
    #[test]
    fn bes_of_one_name() {
        // autorewritten
        let bes = list(&tools(
            "",
            "zroot/ROOT/void / noauto yes
             tank/void       / noauto no
             zroot/x/twin    / noauto no
             zroot/y/twin    / noauto no
             zroot/ROOT/one  / noauto no",
        ));
        assert_eq!(
            places_of(&bes),
            [
                "tank/void /run/bko-be/tank/void",
                "zroot/ROOT/one /run/bko-be/one",
                "zroot/ROOT/void /run/bko-be/zroot/void booted",
                "zroot/x/twin /run/bko-be/zroot/x/twin",
                "zroot/y/twin /run/bko-be/zroot/y/twin",
            ]
        );
    }

    /// Whether two of BES's places, roots or descendants of different BEs,
    /// nest: one's path is another's, or lies below it.
    fn any_nest(bes: &[BootEnv]) -> bool {
        // autorewritten
        let places = |be: &BootEnv| {
            let children = be.children.iter().filter_map(|c| c.path.clone());
            children.chain([be.path.clone()]).collect::<Vec<_>>()
        };
        bes.iter().any(|a| {
            bes.iter().filter(|b| b.dataset != a.dataset).any(|b| {
                places(a)
                    .iter()
                    .any(|p| places(b).iter().any(|q| at_or_under(p, q)))
            })
        })
    }

    /// F6's review, BE paths nesting: the short places would be zroot's BE
    /// named `tank` at /run/bko-be/tank, and pool tank's `void` (zroot has
    /// one too) at /run/bko-be/tank/void, inside it, where a child of
    /// zroot's tank at /void is too.  So every BE is at its whole name, and
    /// nothing nests.
    #[test]
    fn nested_be_paths() {
        // autorewritten
        let dump = |mounted: &str, key: &str| {
            list(&tools(
                "zroot=zroot/ROOT/new tank=-",
                &format!(
                    "zroot/ROOT/new       /     noauto no
                     zroot/ROOT/tank      /     noauto {mounted} keystatus={key}
                     zroot/ROOT/tank/void /void noauto no
                     zroot/ROOT/void      /     noauto no
                     tank                 /tank on     yes
                     tank/void            /     noauto no"
                ),
            ))
        };
        let bes = dump("no", "available");
        assert_eq!(
            places_of(&bes),
            [
                "tank/void /run/bko-be/tank/void",
                "zroot/ROOT/new /run/bko-be/zroot/ROOT/new",
                "zroot/ROOT/tank /run/bko-be/zroot/ROOT/tank",
                "zroot/ROOT/void /run/bko-be/zroot/ROOT/void",
            ]
        );
        assert_eq!(children_of(&bes[2]), ["void /void"]);
        assert!(!any_nest(&bes));
        let (src, warnings) = backup_sources(&bes);
        assert_eq!((src.len(), warnings.len()), (5, 0));
        // The places don't hang on which one is booted or locked.
        for other in [dump("yes", "available"), dump("no", "unavailable")] {
            let paths = |bes: &[BootEnv]| bes.iter().map(|b| b.path.clone()).collect::<Vec<_>>();
            assert_eq!(paths(&other), paths(&bes));
        }
        // A name that only starts the same doesn't nest.
        let plain = list(&tools(
            "",
            "zroot/ROOT/a  / noauto no\nzroot/ROOT/ab / noauto no",
        ));
        assert_eq!(
            places_of(&plain),
            ["zroot/ROOT/a /run/bko-be/a", "zroot/ROOT/ab /run/bko-be/ab"]
        );
        assert!(!any_nest(&plain));
    }

    /// A child is at its mountpoint in the BE; at its name where that
    /// doesn't say; nowhere if it holds no files.
    #[test]
    fn places_of_children() {
        // autorewritten
        let bes = list(&tools(
            "",
            "zroot/old           /        noauto no
             zroot/old/var       /var     noauto no
             zroot/old/var/log   /var/log noauto no
             zroot/old/slash     /srv//   on     no
             zroot/old/opt       legacy   on     no
             zroot/old/a/b       /        noauto no
             zroot/old/container /c       off    no
             zroot/old/none      none     on     no
             zroot/old/dash      -        on     no
             zroot/old/nothing   ?        on     no
             zroot/old/volume    /v       on     no type=volume
             zroot/older/var     /var     noauto no",
        ));
        assert_eq!(
            children_of(&bes[0]),
            [
                "a/b /a/b",
                "container nowhere",
                "dash nowhere",
                "none nowhere",
                "nothing nowhere",
                "opt /opt",
                "slash /srv",
                "var /var",
                "var/log /var/log",
            ]
        );
        assert_eq!(bes[0].children[6].mountpoint, "/srv//");
    }

    /// The sources of a BE and its children: by path, each with the options
    /// its own mountpoint wants, and a note.
    #[test]
    fn sources_on_linux() {
        // autorewritten
        let t = tools(
            "zroot=zroot/ROOT/void",
            "zroot/ROOT/void     /      noauto yes
             zroot/ROOT/void/var /var   noauto yes
             zroot/ROOT/old      /      noauto no
             zroot/ROOT/old/a    /var   noauto no
             zroot/ROOT/old/opt  legacy on     no
             zroot/ROOT/old/box  none   on     no
             zroot/legacy        legacy noauto no active=on",
        );
        let (bes, src, warnings) = dump_sources(None, &t, &Value::Null);
        assert_eq!(bes, list(&t));
        assert_eq!(warnings, [""; 0]);
        assert_eq!(
            sources(&src),
            [
                "zroot/legacy /run/bko-be/legacy ro,nodev,nosuid,noexec",
                "zroot/ROOT/old /run/bko-be/old ro,zfsutil,nodev,nosuid,noexec",
                "zroot/ROOT/old/opt /run/bko-be/old/opt ro,nodev,nosuid,noexec",
                "zroot/ROOT/old/a /run/bko-be/old/var ro,zfsutil,nodev,nosuid,noexec",
            ]
        );
        for b in &src[1..] {
            assert_eq!(
                b.note.as_deref(),
                Some("ZFS boot environment old (not booted): a backup mounts it read-only here")
            );
        }
        for fam in [Family::FreeBsd, Family::Illumos] {
            assert_eq!(
                dump_sources(Some(fam), &t, &Value::Null),
                (vec![], vec![], vec![])
            );
        }
    }

    /// A BE with a dataset whose key isn't loaded, its root or a child, has
    /// no source but a warning.
    #[test]
    fn locked() {
        // autorewritten
        for (root_key, child_key) in [("unavailable", "available"), ("available", "unavailable")] {
            let bes = list(&tools(
                "",
                &format!(
                    "zroot/ROOT/open       / noauto no keystatus=available
                     zroot/ROOT/shut       / noauto no keystatus={root_key}
                     zroot/ROOT/shut/child / off    no keystatus={child_key}"
                ),
            ));
            assert!(!bes[0].locked && bes[1].locked);
            let (src, warnings) = backup_sources(&bes);
            assert_eq!(src.len(), 1);
            assert_eq!(src[0].source, "zroot/ROOT/open");
            assert_eq!(
                warnings,
                [
                    "ZFS boot environment shut (zroot/ROOT/shut) is encrypted and its key isn't loaded, so a backup can't read it; load makes its datasets empty (`zfs load-key -r zroot/ROOT/shut` and dump again to back it up)"
                ]
            );
        }
    }

    /// Descendants at one path are mounted in the order of their names, so
    /// the last is on top and hides each other one.  /var/log, below them,
    /// isn't hidden.
    #[test]
    fn shadowed_children() {
        // autorewritten
        let bes = list(&tools(
            "",
            "zroot/old      /        noauto no
             zroot/old/z    /var     noauto no
             zroot/old/var  legacy   on     no
             zroot/old/vlog /var/log noauto no
             zroot/old/x    /var     noauto no
             zroot/old/none none     noauto no
             zroot/old/nono none     noauto no",
        ));
        assert_eq!(
            shadowed(&bes[0]),
            [
                pair("zroot/old/var", "zroot/old/z"),
                pair("zroot/old/x", "zroot/old/z")
            ]
        );
    }

    /// The dump's warning where the bootfs isn't the booted root and has no
    /// source load can restore it by (audit zfs-1).
    #[test]
    fn a_bootfs_without_a_source_is_warned_of() {
        // autorewritten
        let dump = |bootfs: &str, root_mp: &str| {
            tools(
                &format!("tank=tank/x zroot={bootfs}"),
                &format!("zroot/ROOT/void {root_mp} noauto yes"),
            )
        };
        let root = "zroot/ROOT/void";
        let warned = |bootfs: &str| {
            Some(format!(
                "ZFS pool zroot: its bootfs is {bootfs}, but the booted root is {root}, and a backup has no source for {bootfs}: bko-holt load makes {root} the bootfs and {bootfs} comes back empty; boot {bootfs} (or load its key, or unmount it if it's mounted by hand) and dump again to keep it the bootfs"
            ))
        };
        // (zroot/ROOT/vo: the root's name only starts with it.)
        for bootfs in ["zroot/ROOT/old", "zroot/ROOT/vo"] {
            assert_eq!(
                bootfs_warning(&dump(bootfs, "/"), root, &[]),
                warned(bootfs)
            );
        }
        // None set, the root itself, and an ancestor of it.
        for bootfs in ["-", "", root, "zroot/ROOT", "zroot"] {
            assert_eq!(
                bootfs_warning(&dump(bootfs, "/"), root, &[]),
                None,
                "{bootfs}"
            );
        }
        let old = "zroot/ROOT/old";
        assert_eq!(bootfs_warning(&dump(old, "legacy"), root, &[]), None);
        // A pool the dump doesn't have.
        assert_eq!(bootfs_warning(&dump(old, "/"), "rpool/x", &[]), None);
        // `TrueNAS`'s pool has a warning of its own.
        let truenas = tools(
            "boot-pool=boot-pool/ROOT/a",
            "boot-pool/ROOT/a / noauto no\nboot-pool/ROOT/b / noauto yes",
        );
        assert_eq!(bootfs_warning(&truenas, "boot-pool/ROOT/b", &[]), None);
        // Load restores a BE only by a source of its own under /run/bko-be,
        // not by one the running system has mounted (a `from`).
        for (source, path, from, enough) in [
            (old, "/run/bko-be/old", None, true),
            (old, "/run/bko-be/old", Some("/run/bko-be/old"), false),
            (old, "/run/bko-bee/old", None, false),
            (old, "/mnt/old", None, false),
            ("zroot/ROOT/older", "/run/bko-be/older", None, false),
        ] {
            let src = BackupSource {
                path: path.into(),
                from: from.map(str::to_string),
                device: None,
                fstype: "zfs".into(),
                source: source.into(),
                subvol: None,
                mount: None,
                note: None,
            };
            assert_eq!(
                bootfs_warning(&dump(old, "/"), root, &[src]),
                if enough { None } else { warned(old) },
                "{source} {path} {from:?}"
            );
        }
        // Whoever asks is told the pool and the bootfs.
        assert_eq!(
            bootfs_unbacked(&dump(old, "/"), root, &|ds| ds != old),
            Some(pair("zroot", old))
        );
    }

    /// beadm's rule: POOL/ROOT/NAME with a libbe uuid, `/` or legacy, in a
    /// pool with a bootfs there; booted is mnttab's `/`, whatever `mounted`
    /// says.
    #[test]
    fn beadm_rule() {
        // autorewritten
        let t = tools(
            "rpool=rpool/ROOT/oi-1 tank=- data=data/ROOT",
            "rpool                /rpool on     yes uuid=u
             rpool/ROOT           legacy off    no  uuid=u
             rpool/ROOT/oi-2:14   /      noauto yes uuid=u origin=rpool/ROOT/oi-1@2
             rpool/ROOT/oi-1      /      noauto yes uuid=u
             rpool/ROOT/oi-1/deep /      noauto no  uuid=u
             rpool/ROOT/omnios    legacy ?      no  uuid=u
             rpool/ROOT/container /      off    no  uuid=u
             rpool/ROOT/none      none   noauto no  uuid=u
             rpool/ROOT/no-uuid   legacy noauto no
             rpool/ROOT/zbe       legacy noauto yes uuid=u parentbe=x
             rpool/ROOT/zoned     legacy noauto no  uuid=u zoned=on
             rpool/ROOT/unzoned   legacy noauto no  uuid=u zoned=off
             rpool/be             /      noauto no  uuid=u
             rpool/BOOT/x         /      noauto no  uuid=u
             tank/ROOT/no-bootfs  /      noauto no  uuid=u
             data/ROOT/not-under  /      noauto no  uuid=u",
        );
        // Two at `/`: the later is on top.  A tmpfs or a snapshot there isn't
        // the root.
        let st = illumos(
            &t,
            "rpool/ROOT/omnios / zfs
             rpool/ROOT/oi-1 / zfs
             rpool/ROOT/oi-2:14@x / zfs
             swap / tmpfs",
        );
        assert_eq!(illumos_root(&st).as_deref(), Some("rpool/ROOT/oi-1"));
        assert_eq!(mounted_root(&st), illumos_root(&st));
        let st = illumos(&t, "rpool/ROOT/oi-1 / zfs");
        let bes = beadm(&st);
        assert_eq!(
            places_of(&bes),
            [
                "rpool/ROOT/oi-1 /var/run/bko-be/oi-1 booted",
                "rpool/ROOT/oi-2:14 /var/run/bko-be/oi-2:14",
                "rpool/ROOT/omnios /var/run/bko-be/omnios",
                "rpool/ROOT/unzoned /var/run/bko-be/unzoned",
            ]
        );
        assert!(
            bes.iter()
                .all(|b| b.rule == Rule::Beadm && b.busy.is_none())
        );
        assert!(bes[0].bootfs && !bes[1].bootfs);
        assert_eq!(bes[1].origin.as_deref(), Some("rpool/ROOT/oi-1@2"));
        assert_eq!(pending(&bes), None);
        // What makes one a zone's is inherited.
        for zone in ["zoned=on", "parentbe=x"] {
            let t = tools(
                "rpool=rpool/ROOT/a",
                &format!("rpool / on no {zone}\nrpool/ROOT/a / noauto yes uuid=u"),
            );
            assert_eq!(beadm(&illumos(&t, "rpool/ROOT/a / zfs")), [], "{zone}");
        }
        // No zfs at `/` (a rescue system, or a UFS root): none.
        for mounts in ["", "rpool/ROOT/oi-1 /a zfs", "/dev/dsk/c1 / ufs"] {
            assert_eq!(beadm(&illumos(&t, mounts)), [], "{mounts}");
        }
        // The same storage on another system: Linux's rules, or none.
        assert_eq!(list_for(None, &st), list_booted(&t, &st));
        assert_eq!(list_for(Some(Family::FreeBsd), &st), []);
    }

    /// illumos' sources: a legacy one by the system's mount, any other by
    /// bko-holt's.
    #[test]
    fn beadm_sources() {
        // autorewritten
        let t = tools(
            "rpool=rpool/ROOT/oi",
            "rpool/ROOT/oi         /      noauto yes uuid=u
             rpool/ROOT/old        /      noauto yes uuid=u
             rpool/ROOT/old/var    /var   noauto yes
             rpool/ROOT/omnios     legacy noauto no  uuid=u
             rpool/ROOT/omnios/var legacy noauto no",
        );
        let (bes, src, warnings) = dump_sources_illumos(&illumos(&t, "rpool/ROOT/oi / zfs"));
        assert_eq!((bes.len(), warnings.len()), (3, 0));
        assert_eq!(
            sources(&src),
            [
                "rpool/ROOT/old /var/run/bko-be/old ro,nodevices,nosetuid,noexec bko-holt zfs-mount -r",
                "rpool/ROOT/old/var /var/run/bko-be/old/var ro,nodevices,nosetuid,noexec bko-holt zfs-mount -r",
                "rpool/ROOT/omnios /var/run/bko-be/omnios ro,nodevices,nosetuid,noexec",
                "rpool/ROOT/omnios/var /var/run/bko-be/omnios/var ro,nodevices,nosetuid,noexec",
            ]
        );
        let mount = |i: usize| src[i].to_json().get("mount").unwrap().compact();
        assert_eq!(
            mount(0),
            r#"{"device":"rpool/ROOT/old","fstype":"zfs","options":"ro,nodevices,nosetuid,noexec","command":["bko-holt","zfs-mount","-r","rpool/ROOT/old","/var/run/bko-be/old"]}"#
        );
        assert_eq!(
            mount(2),
            r#"{"device":"rpool/ROOT/omnios","fstype":"zfs","options":"ro,nodevices,nosetuid,noexec"}"#
        );
    }

    /// Two pools with a BE of one name: POOL/NAME; only the booted pool has
    /// a pending activation.
    #[test]
    fn beadm_two_root_pools() {
        // autorewritten
        let t = tools(
            "rpool=rpool/ROOT/oi old=old/ROOT/oi",
            "rpool/ROOT/oi / noauto yes uuid=u
             old/ROOT/oi   / noauto no  uuid=u",
        );
        let bes = beadm(&illumos(&t, "rpool/ROOT/oi / zfs"));
        assert_eq!(
            places_of(&bes),
            [
                "old/ROOT/oi /var/run/bko-be/old/oi",
                "rpool/ROOT/oi /var/run/bko-be/rpool/oi booted",
            ]
        );
        assert_eq!(pending(&bes), None);
    }

    /// A `beadm mount`'s directory, left behind as the BE's mountpoint, is
    /// cut from its children's inherited ones, by whole components.
    #[test]
    fn beadm_mountpoint_left_behind() {
        // autorewritten
        for left_behind in ["/mnt/x", "/mnt/x/"] {
            let t = tools(
                "rpool=rpool/ROOT/new",
                &format!(
                    "rpool/ROOT/new       /          noauto yes uuid=u
                     rpool/ROOT/old       {left_behind} noauto no uuid=u
                     rpool/ROOT/old/root  /mnt/x/    noauto no
                     rpool/ROOT/old/same  /mnt/x     noauto no
                     rpool/ROOT/old/other /mnt/xy    noauto no
                     rpool/ROOT/old/v     /mnt/x/var noauto no
                     rpool/ROOT/old/w     /opt       noauto no"
                ),
            );
            let bes = beadm(&illumos(&t, "rpool/ROOT/new / zfs"));
            assert_eq!(
                children_of(&bes[1]),
                [
                    "other /mnt/xy",
                    "root /root",
                    "same /mnt/x",
                    "v /var",
                    "w /opt",
                ]
            );
        }
    }

    /// The one mnttab rule: mounted under the BE directory is a backup's
    /// mount; anywhere else, root or child, the whole BE is busy, with a
    /// warning and no source.
    #[test]
    fn beadm_busy() {
        // autorewritten
        let dump = |key: &str, mounts: &str| {
            let t = tools(
                "rpool=rpool/ROOT/new",
                &format!(
                    "rpool/ROOT/new     /          noauto yes uuid=u
                     rpool/ROOT/new/var /var       noauto yes
                     rpool/ROOT/old     /mnt/x     noauto yes uuid=u keystatus={key}
                     rpool/ROOT/old/var /mnt/x/var noauto yes"
                ),
            );
            let live = "rpool/ROOT/new / zfs\nrpool/ROOT/new/var /var zfs";
            dump_sources_illumos(&illumos(&t, &format!("{live}\n{mounts}")))
        };
        // A backup's own mounts; a snapshot's is no mount of the dataset,
        // and another BE's (`older`) or filesystem's none of this one's.
        let (bes, src, warnings) = dump(
            "available",
            "rpool/ROOT/old /var/run/bko-be/old zfs
             rpool/ROOT/old/var /var/run/bko-be/old/var zfs
             rpool/ROOT/old/var@x /mnt/snap zfs
             rpool/ROOT/older /mnt/older zfs
             rpool/ROOT/old /mnt/lofs lofs",
        );
        assert!(bes.iter().all(|b| b.busy.is_none()));
        assert_eq!(warnings, [""; 0]);
        let paths: Vec<&str> = src.iter().map(|b| b.path.as_str()).collect();
        assert_eq!(paths, ["/var/run/bko-be/old", "/var/run/bko-be/old/var"]);
        // The first mount elsewhere is the one named.
        for (ds, at) in [
            ("rpool/ROOT/old", "/mnt/x"),
            ("rpool/ROOT/old/var", "/mnt/x/var"),
            ("rpool/ROOT/old", "/var/run/bko-bee"),
        ] {
            let mounts = format!(
                "rpool/ROOT/old /var/run/bko-be/old zfs\n{ds} {at} zfs\nrpool/ROOT/old /z zfs"
            );
            let (bes, src, warnings) = dump("available", &mounts);
            assert_eq!(bes[0].busy, None);
            assert_eq!(bes[1].busy, Some(pair(ds, at)));
            assert!(bes[1].inactive() && src.is_empty());
            assert_eq!(
                warnings,
                [format!(
                    "ZFS boot environment old is mounted ({ds} at {at}), so a backup can't mount it under /var/run/bko-be: it has no source of its own, and load doesn't restore it as a boot environment: its datasets come back empty or only in part (unmount it, `beadm unmount old`, and dump again to back it up)"
                )]
            );
        }
        // Locked too: the key is what's said, alone.
        let (bes, src, warnings) = dump("unavailable", "rpool/ROOT/old /mnt/x zfs");
        assert!(bes[1].busy.is_some() && src.is_empty());
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("is encrypted"), "{warnings:?}");
    }

    /// A pending activation is said, with what becomes of it: whether its
    /// BE has a source.
    #[test]
    fn beadm_pending() {
        // autorewritten
        let dump = |key: &str, var_run: &str| {
            let t = tools(
                "rpool=rpool/ROOT/new",
                &format!(
                    "rpool/ROOT/old   / noauto yes uuid=u
                     rpool/ROOT/other / noauto no  uuid=u
                     rpool/ROOT/new   / noauto no  uuid=u keystatus={key}"
                ),
            );
            let mounts = format!("swap /var/run {var_run}\nrpool/ROOT/old / zfs");
            dump_sources_illumos(&storage(&t, &mounts))
        };
        let head = "ZFS pool rpool: its bootfs is rpool/ROOT/new, but the booted boot environment is rpool/ROOT/old (activated, not rebooted yet): ";
        let without = format!(
            "{head}a backup has no source for rpool/ROOT/new, and bko-holt load makes rpool/ROOT/old the bootfs"
        );
        let (bes, src, warnings) = dump("available", "tmpfs");
        assert_eq!(
            pending(&bes),
            Some(pair("rpool/ROOT/new", "rpool/ROOT/old"))
        );
        assert_eq!(src.len(), 2);
        assert_eq!(
            warnings,
            [format!(
                "{head}a backup reads rpool/ROOT/new from its own source, and bko-holt load makes it the bootfs again once it's restored (else rpool/ROOT/old)"
            )]
        );
        // No source for it, as it's locked or /var/run is no place for one.
        for (key, var_run, why) in [
            ("unavailable", "tmpfs", "ZFS boot environment new "),
            ("available", "zfs", "/var/run isn't a tmpfs"),
        ] {
            let (_, src, warnings) = dump(key, var_run);
            assert!(src.iter().all(|b| b.source == "rpool/ROOT/other"));
            assert_eq!(warnings.len(), 2, "{warnings:?}");
            assert!(warnings[0].starts_with(why), "{warnings:?}");
            assert_eq!(warnings[1], without);
        }
    }

    /// No BE sources without a tmpfs at /var/run, said once, of the BEs that
    /// would have had one; nothing to say when there's none.
    #[test]
    fn beadm_var_run_not_a_tmpfs() {
        // autorewritten
        let dump = |bes: &str, var_run: &str| {
            let t = tools(
                "rpool=rpool/ROOT/new",
                &format!("rpool/ROOT/new / noauto yes uuid=u\n{bes}"),
            );
            let mounts = format!("{var_run}\nrpool/ROOT/new / zfs\nrpool/ROOT/busy /mnt zfs");
            let (_, src, warnings) = dump_sources_illumos(&storage(&t, &mounts));
            assert_eq!(src, []);
            warnings
        };
        let bes = "rpool/ROOT/busy   / noauto no uuid=u
                   rpool/ROOT/locked / noauto no uuid=u keystatus=unavailable
                   rpool/ROOT/old    / noauto no uuid=u
                   rpool/ROOT/older  / noauto no uuid=u";
        for var_run in ["", "rpool/run /var/run zfs", "swap /var/run2 tmpfs"] {
            let warnings = dump(bes, var_run);
            assert_eq!(warnings.len(), 3, "{warnings:?}");
            assert!(warnings[0].starts_with("ZFS boot environment busy is mounted"));
            assert!(warnings[1].starts_with("ZFS boot environment locked "));
            assert_eq!(
                warnings[2],
                "/var/run isn't a tmpfs, so a backup has no place to mount the boot environments that aren't booted (old, older): it has no source for them, and load makes them empty"
            );
        }
        assert_eq!(dump("", ""), [""; 0]);
    }

    /// Zones' BEs that aren't mounted are said; a running zone's isn't.
    #[test]
    fn beadm_zones() {
        // autorewritten
        let t = tools(
            "rpool=rpool/ROOT/new",
            "rpool/ROOT/new           /      noauto yes uuid=n
             rpool/ROOT/old           /      noauto no  uuid=o
             rpool/zones/z1/ROOT      legacy off    no
             rpool/zones/z1/ROOT/run  legacy noauto yes uuid=z parentbe=n
             rpool/zones/z1/ROOT/b    legacy noauto no  uuid=z parentbe=o
             rpool/zones/z1/ROOT/b/x  legacy noauto no
             rpool/zones/z1/ROOT/a    legacy noauto no  uuid=z parentbe=gone",
        );
        let (bes, src, warnings) = dump_sources_illumos(&illumos(&t, "rpool/ROOT/new / zfs"));
        assert_eq!((bes.len(), src.len()), (2, 1));
        assert_eq!(
            zone_bes(&t, &bes),
            [
                ("rpool/zones/z1/ROOT/b".to_string(), Some("old".to_string())),
                ("rpool/zones/z1/ROOT/a".to_string(), None),
            ]
        );
        assert_eq!(
            warnings,
            [
                "zone boot environment rpool/zones/z1/ROOT/b of boot environment old isn't mounted: a backup has no source for it, and load makes it empty",
                "zone boot environment rpool/zones/z1/ROOT/a isn't mounted: a backup has no source for it, and load makes it empty",
            ]
        );
    }
}
