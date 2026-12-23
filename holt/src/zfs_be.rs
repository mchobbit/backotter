//! ZFS boot environments (BEs): a pool's other roots, which the running
//! system doesn't mount, and how a whole-system backup reaches them
//! (docs/design/truenas.md, decision 2; docs/design/zfsbootmenu.md).
//!
//! Linux has two rules for them, from the dump's `storage.zfs.tools` (what
//! `zfs list` said, so the same list is worked out again at load):
//!
//! - `ZFSBootMenu`'s: any filesystem whose mountpoint is `/` (not
//!   necessarily `POOL/ROOT/NAME`), unless its user property
//!   `org.zfsbootmenu:active` is `off`; and one with mountpoint `legacy`
//!   whose `org.zfsbootmenu:active` is `on`.  A container (canmount=off)
//!   isn't one.
//! - `TrueNAS`'s: every direct child of `boot-pool/ROOT` (each a legacy,
//!   read-only root with `truenas:kernel_version` and `zectl:keep`).
//!
//! A BE's descendant filesystems come with it.  The booted BE (mounted; on
//! `TrueNAS` also the pool's bootfs) is never an inactive one: it is backed
//! up where it is mounted.  Each inactive BE is listed in
//! `storage.backup_sources` at `/run/bko-be/NAME` (NAME its last component;
//! `/run/bko-be/POOL/NAME` when two pools have a BE of that name; every BE
//! at `/run/bko-be/DATASET` where any two BEs' such places would nest, the
//! booted, locked and busy ones' too), each
//! descendant at that path plus its own mountpoint, with no `from` and the
//! read-only mount a backup makes there (`ABRoot`'s mechanism,
//! `crate::abroot`).  `/run` is a tmpfs on the running system, so a backup's
//! mount points are never written to the source's datasets; load mounts
//! the restored datasets at the same paths under its target, restores, and
//! unmounts them (`crate::load::commands`).
//!
//! illumos has a third rule, beadm's (docs/design/openindiana.md, FO3;
//! `list_for`): `POOL/ROOT/NAME` with a libbe uuid.  Booted is the one
//! mnttab has at `/`, never the `mounted` column: `beadm mount` and a
//! backup's own mounts say mounted too.  The directory is
//! `/var/run/bko-be` (a tmpfs there; illumos has no /run), and the mount is
//! `bko-holt zfs-mount -r` (`crate::load::zfsmount`) where the dataset's
//! mountpoint isn't legacy.  One mounted anywhere else at dump time is
//! busy: a backup can't mount it, so it has no source.  Elsewhere
//! (FreeBSD's bectl) there is no rule: the inactive BEs come back empty.
//!
//! A BE whose datasets' key isn't loaded at dump time can't be read: dump
//! says so, and load makes it empty, as before.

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
    /// Mounted; on illumos: booted (mnttab's `/`), whatever else is mounted.
    pub mounted: bool,
    pub rule: Rule,
    /// Its own or a descendant's encryption key wasn't loaded at dump time
    /// (keystatus unavailable): nothing of it can be read.
    pub locked: bool,
    /// illumos: not booted, and mounted by someone outside the BE directory
    /// (here: a dataset of it and where), so a backup can't mount it.
    pub busy: Option<(String, String)>,
    /// Where a backup mounts its root.
    pub path: String,
    /// Its descendant filesystems, parents first.
    pub children: Vec<BeDataset>,
}

impl BootEnv {
    /// Not the booted one: not mounted, and on `TrueNAS` not the bootfs.
    pub(crate) fn inactive(&self) -> bool {
        let booted = self.mounted || (self.rule == Rule::TrueNas && self.bootfs);
        !booted
    }

    pub(crate) fn legacy(&self) -> bool {
        self.mountpoint == "legacy"
    }

    /// Whether DS is the BE's root or one of its descendants.
    pub(crate) fn holds(&self, ds: &str) -> bool {
        ds == self.dataset || ds.starts_with(&format!("{}/", self.dataset))
    }
}

/// The options of a backup's read-only mount of a BE's dataset: mount.zfs
/// wants `zfsutil` for a dataset whose mountpoint isn't `legacy` (the
/// children's `/usr`, `ZFSBootMenu`'s `/`), and refuses it for a legacy one
/// (`TrueNAS`'s roots).
pub(crate) fn ro_options(legacy: bool) -> String {
    if legacy {
        "ro,nodev,nosuid,noexec".to_string()
    } else {
        "ro,zfsutil,nodev,nosuid,noexec".to_string()
    }
}

/// The note each inactive BE's backup sources carry.
pub(crate) fn note(name: &str) -> String {
    format!("ZFS boot environment {name} (not booted): a backup mounts it read-only here")
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// A dataset's local or received user property K, or else its nearest
/// ancestor's (inheritance, which the dump's `zfs get -s local,received`
/// doesn't list on the child).
fn prop(by_name: &[(String, &Value)], ds: &str, k: &str) -> Option<String> {
    let mut name = ds;
    loop {
        if let Some((_, d)) = by_name.iter().find(|(n, _)| n == name) {
            if let Some(v) = d.at(&["properties", k, "value"]).and_then(Value::as_str) {
                return Some(v.to_string());
            }
        }
        name = name.rsplit_once('/')?.0;
    }
}

/// The filesystems (no volumes) of `tools`, by name.
fn filesystems(tools: &Value) -> Vec<(String, &Value)> {
    tools
        .get("datasets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|d| s(d, "type").as_deref() != Some("volume"))
        .filter_map(|d| s(d, "name").map(|n| (n, d)))
        .collect()
}

/// The bootfs of each imported pool of `tools` that has one.
fn bootfs_list(tools: &Value) -> Vec<String> {
    tools
        .get("imported_pools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            p.at(&["properties", "bootfs"])
                .and_then(Value::as_str)
                .filter(|b| *b != "-" && !b.is_empty())
                .map(str::to_string)
        })
        .collect()
}

/// Every BE of the dump's `storage.zfs.tools` (`tools`) of a Linux system,
/// the booted ones too, by pool then dataset name.  `.inactive()` tells the
/// ones a backup mounts itself.
pub(crate) fn list(tools: &Value) -> Vec<BootEnv> {
    let by_name = filesystems(tools);
    let mut roots: Vec<(String, Rule)> = Vec::new();
    for (name, d) in &by_name {
        let mp = s(d, "mountpoint").unwrap_or_default();
        let canmount = s(d, "canmount").unwrap_or_else(|| "on".into());
        let parts: Vec<&str> = name.split('/').collect();
        let rule = if parts.len() == 3 && parts[0] == TRUENAS_POOL && parts[1] == "ROOT" {
            Some(Rule::TrueNas)
        } else if parts[0] == TRUENAS_POOL && parts.get(1) == Some(&"ROOT") {
            // A BE's own descendant on TrueNAS: never a BE itself.
            None
        } else {
            let active = prop(&by_name, name, ZBM_ACTIVE);
            match mp.as_str() {
                "/" if canmount != "off" && active.as_deref() != Some("off") => {
                    Some(Rule::ZfsBootMenu)
                }
                "legacy" if active.as_deref() == Some("on") => Some(Rule::ZfsBootMenu),
                _ => None,
            }
        };
        if let Some(r) = rule {
            roots.push((name.clone(), r));
        }
    }
    // A candidate inside another (a child with mountpoint=/) is the other's.
    let all: Vec<String> = roots.iter().map(|(n, _)| n.clone()).collect();
    roots.retain(|(n, _)| {
        !all.iter()
            .any(|o| o != n && n.starts_with(&format!("{o}/")))
    });
    build(&by_name, &bootfs_list(tools), roots, BE_DIR, &|_, d| {
        s(d, "mounted").as_deref() == Some("yes")
    })
}

/// The BEs at ROOTS (dataset, rule), by dataset name, with their hinted
/// paths under DIR; BOOTED says of a root what its `mounted` is.
fn build(
    by_name: &[(String, &Value)],
    bootfs: &[String],
    mut roots: Vec<(String, Rule)>,
    dir: &str,
    booted: &dyn Fn(&str, &Value) -> bool,
) -> Vec<BootEnv> {
    roots.sort_by(|a, b| a.0.cmp(&b.0));
    // Hinted paths: DIR/NAME, or DIR/POOL/NAME where two pools share a
    // NAME, or the whole dataset name where even that clashes; all whole
    // where two would nest.
    let last = |n: &str| n.rsplit('/').next().unwrap_or(n).to_string();
    let pool_of = |n: &str| n.split('/').next().unwrap_or(n).to_string();
    let count =
        |f: &dyn Fn(&str) -> String, x: &str| roots.iter().filter(|(n, _)| f(n) == f(x)).count();
    let pooled = |n: &str| format!("{}/{}", pool_of(n), last(n));
    let short = |n: &str| {
        if count(&last, n) == 1 {
            format!("{dir}/{}", last(n))
        } else if count(&pooled, n) == 1 {
            format!("{dir}/{}", pooled(n))
        } else {
            format!("{dir}/{n}")
        }
    };
    // Where two of those nest (a BE named as a pool is, around that pool's
    // BE; mounted both, one's files would hide under, or be backed up as,
    // the other's), every BE at its whole name: those never nest, since a
    // BE inside another isn't one.  Decided over every root, the booted,
    // locked and busy ones too, so a BE's place doesn't hang on whether
    // another is booted or its key loaded.
    let shorts: Vec<String> = roots.iter().map(|(n, _)| short(n)).collect();
    let whole = shorts.iter().enumerate().any(|(i, a)| {
        shorts
            .iter()
            .enumerate()
            .any(|(j, b)| i != j && (at_or_under(a, b) || at_or_under(b, a)))
    });
    let mut out = Vec::new();
    for (name, rule) in &roots {
        let Some(d) = by_name.iter().find(|(n, _)| n == name).map(|(_, d)| *d) else {
            continue;
        };
        let pool = pool_of(name);
        let be = last(name);
        let path = if whole {
            format!("{dir}/{name}")
        } else {
            short(name)
        };
        let mountpoint = s(d, "mountpoint").unwrap_or_default();
        let mut locked = s(d, "keystatus").as_deref() == Some("unavailable");
        let mut children = Vec::new();
        let mut kids: Vec<&(String, &Value)> = by_name
            .iter()
            .filter(|(n, _)| n.starts_with(&format!("{name}/")))
            .collect();
        kids.sort_by(|a, b| a.0.cmp(&b.0));
        for (kn, kd) in kids {
            locked |= s(kd, "keystatus").as_deref() == Some("unavailable");
            let mp = s(kd, "mountpoint").unwrap_or_default();
            let canmount = s(kd, "canmount").unwrap_or_else(|| "on".into());
            let rel = &kn[name.len() + 1..];
            let at = if canmount == "off" || matches!(mp.as_str(), "none" | "-" | "") {
                None
            } else if let Some(p) = child_rel(*rule, &mountpoint, &mp) {
                Some(format!("{path}{p}"))
            } else {
                Some(format!("{path}/{rel}"))
            };
            children.push(BeDataset {
                dataset: kn.clone(),
                mountpoint: mp,
                origin: s(kd, "origin"),
                path: at,
            });
        }
        out.push(BootEnv {
            pool,
            name: be,
            dataset: name.clone(),
            mountpoint,
            origin: s(d, "origin"),
            bootfs: bootfs.contains(name),
            mounted: booted(name, d),
            rule: *rule,
            locked,
            busy: None,
            path,
            children,
        });
    }
    out
}

/// Where in its BE a child with mountpoint MP is (`/var`); None where the
/// mountpoint doesn't say (`legacy`, `/`).  A beadm BE's own mountpoint
/// (`ROOT_MP`) can be a `beadm mount`'s, left behind: its children's inherited
/// ones are under it.
fn child_rel<'a>(rule: Rule, root_mp: &str, mp: &'a str) -> Option<&'a str> {
    let rel = if rule == Rule::Beadm && root_mp.starts_with('/') {
        mp.strip_prefix(root_mp.trim_end_matches('/'))
            .filter(|r| r.starts_with('/'))
            .unwrap_or(mp)
    } else {
        mp
    };
    (rel.starts_with('/') && rel != "/").then(|| rel.trim_end_matches('/'))
}

/// The BEs of a dump's `storage` made on FAM's system (None: Linux): dump
/// and load both call it, so they agree.
pub(crate) fn list_for(fam: Option<Family>, storage: &Value) -> Vec<BootEnv> {
    let (Some(dir), Some(tools)) = (be_dir(fam), storage.at(&["zfs", "tools"])) else {
        return Vec::new();
    };
    if fam.is_none() {
        list(tools)
    } else {
        list_beadm(tools, storage, dir)
    }
}

/// The zfs mounts of a dump's `storage`: (dataset, mount point); no
/// snapshot's.
fn zfs_mounts(storage: &Value) -> Vec<(String, String)> {
    storage
        .get("mounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| s(m, "fstype").as_deref() == Some("zfs"))
        .filter_map(|m| Some((s(m, "source")?, s(m, "target")?)))
        .filter(|(ds, _)| !ds.contains('@'))
        .collect()
}

/// The dataset an illumos `storage`'s system is booted from: mnttab's `/`.
pub(crate) fn illumos_root(storage: &Value) -> Option<String> {
    mounted_root(storage)
}

/// The ZFS dataset `storage`'s mount table has at `/` (the booted root),
/// whatever the `mounted` column says of the others: a BE mounted
/// elsewhere (`bectl mount`, `mount -t zfs -o zfsutil`) says yes too.
pub(crate) fn mounted_root(storage: &Value) -> Option<String> {
    zfs_mounts(storage)
        .into_iter()
        .rev()
        .find(|(_, at)| at == "/")
        .map(|(ds, _)| ds)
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
    let pool = root.split('/').next().unwrap_or(root);
    if pool == TRUENAS_POOL {
        return None;
    }
    let root_mp = tools
        .get("datasets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|d| s(d, "name").as_deref() == Some(root))
        .and_then(|d| s(d, "mountpoint"));
    if root_mp.as_deref() != Some("/") {
        return None;
    }
    let bootfs = tools
        .get("imported_pools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|p| s(p, "name").as_deref() == Some(pool))?
        .at(&["properties", "bootfs"])
        .and_then(Value::as_str)
        .filter(|b| !matches!(*b, "-" | ""))?
        .to_string();
    if bootfs == root || root.starts_with(&format!("{bootfs}/")) || restored(&bootfs) {
        return None;
    }
    Some((pool.to_string(), bootfs))
}

/// The dump's warning for `bootfs_unbacked`, SRC the backup sources
/// (Linux): load restores a BE through its own only, one a backup mounts
/// under `BE_DIR` (no `from`: `load::zfs_be`'s `find_be_mounts`), not
/// through a mount the running system has.
pub(crate) fn bootfs_warning(tools: &Value, root: &str, src: &[BackupSource]) -> Option<String> {
    let restored = |b: &str| {
        src.iter()
            .any(|x| x.source == b && x.from.is_none() && x.path.starts_with(&format!("{BE_DIR}/")))
    };
    let (pool, bootfs) = bootfs_unbacked(tools, root, &restored)?;
    Some(format!(
        "ZFS pool {pool}: its bootfs is {bootfs}, but the booted root is {root}, and a backup has no source for {bootfs}: bko-holt load makes {root} the bootfs and {bootfs} comes back empty; boot {bootfs} (or load its key) and dump again to keep it the bootfs"
    ))
}

/// Whether PATH is illumos' BE directory or under it.
pub(crate) fn in_illumos_be_dir(path: &str) -> bool {
    path.strip_prefix(ILLUMOS_BE_DIR)
        .is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// illumos' BEs, the booted one too, at paths under DIR; none when mnttab
/// has no zfs at `/` (a rescue system's dump).
fn list_beadm(tools: &Value, storage: &Value, dir: &str) -> Vec<BootEnv> {
    let Some(root) = illumos_root(storage) else {
        return Vec::new();
    };
    let by_name = filesystems(tools);
    let bootfs = bootfs_list(tools);
    let roots = by_name
        .iter()
        .filter(|(n, d)| is_beadm(&by_name, &bootfs, n, d))
        .map(|(n, _)| (n.clone(), Rule::Beadm))
        .collect();
    let mut out = build(&by_name, &bootfs, roots, dir, &|n, _| n == root);
    let mounts = zfs_mounts(storage);
    for be in out.iter_mut().filter(|b| b.inactive()) {
        be.busy = mounts
            .iter()
            .find(|(ds, at)| be.holds(ds) && !in_illumos_be_dir(at))
            .cloned();
    }
    out
}

/// beadm's rule for the filesystem NAME (its dataset D): POOL/ROOT/NAME in a
/// pool whose bootfs is under POOL/ROOT, with a libbe uuid of its own and a
/// mountpoint (`/`, legacy, or a `beadm mount`'s); no container, and no
/// zone's.
fn is_beadm(by_name: &[(String, &Value)], bootfs: &[String], name: &str, d: &Value) -> bool {
    let [pool, "ROOT", _] = name.split('/').collect::<Vec<_>>()[..] else {
        return false;
    };
    let mp = s(d, "mountpoint").unwrap_or_default();
    bootfs
        .iter()
        .any(|b| b.starts_with(&format!("{pool}/ROOT/")))
        && own_prop(d, LIBBE_UUID).is_some()
        && s(d, "canmount").as_deref() != Some("off")
        && (mp == "legacy" || mp.starts_with('/'))
        && prop(by_name, name, LIBBE_PARENT).is_none()
        && prop(by_name, name, "zoned").as_deref() != Some("on")
}

/// The dataset D's own (local or received) property K.
fn own_prop(d: &Value, k: &str) -> Option<String> {
    d.at(&["properties", k, "value"])
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// An illumos activation awaiting its reboot (`pkg update` leaves one): the
/// bootfs BE isn't the booted one.  (the bootfs's dataset, the booted one's)
pub(crate) fn pending(bes: &[BootEnv]) -> Option<(String, String)> {
    let b = bes
        .iter()
        .find(|b| b.rule == Rule::Beadm && b.bootfs && !b.mounted)?;
    let m = bes.iter().find(|m| m.pool == b.pool && m.mounted)?;
    Some((b.dataset.clone(), m.dataset.clone()))
}

/// The zones' BEs of an illumos `tools` that aren't mounted (the dataset,
/// the name of the global BE it goes with): no backup source reaches them.
pub(crate) fn zone_bes(tools: &Value, bes: &[BootEnv]) -> Vec<(String, Option<String>)> {
    let by_name = filesystems(tools);
    let uuid_of = |ds: &str| {
        by_name
            .iter()
            .find(|(n, _)| n == ds)
            .and_then(|(_, d)| own_prop(d, LIBBE_UUID))
    };
    by_name
        .iter()
        .filter(|(_, d)| s(d, "mounted").as_deref() != Some("yes"))
        .filter_map(|(n, d)| {
            let parent = own_prop(d, LIBBE_PARENT)?;
            let be = bes
                .iter()
                .find(|b| uuid_of(&b.dataset).as_deref() == Some(parent.as_str()));
            Some((n.clone(), be.map(|b| b.name.clone())))
        })
        .collect()
}

/// The inactive BEs of `tools` (list, less the booted ones).
#[cfg(test)]
pub(crate) fn inactive(tools: &Value) -> Vec<BootEnv> {
    list(tools).into_iter().filter(BootEnv::inactive).collect()
}

/// Each `TrueNAS` pool whose bootfs BE isn't the one mounted (booted): (the
/// bootfs's dataset, the mounted one's).  Its bootfs gets no backup source
/// (it isn't inactive), and load would mount it as `/` with the running
/// system's files: the dump warns and load refuses it.
pub(crate) fn bootfs_not_booted(bes: &[BootEnv]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for b in bes
        .iter()
        .filter(|b| b.rule == Rule::TrueNas && b.bootfs && !b.mounted)
    {
        if let Some(m) = bes
            .iter()
            .find(|m| m.rule == Rule::TrueNas && m.pool == b.pool && m.mounted)
        {
            out.push((b.dataset.clone(), m.dataset.clone()));
        }
    }
    out
}

/// `backup_sources`' warnings that say load refuses the dump: one for each
/// of `bootfs_not_booted`.
pub(crate) fn bootfs_refusals(bes: &[BootEnv]) -> Vec<String> {
    bootfs_not_booted(bes)
        .into_iter()
        .map(|(bootfs, booted)| {
            let pool = bootfs.split('/').next().unwrap_or("");
            format!(
                "ZFS pool {pool}: its bootfs is {bootfs}, but the booted boot environment is {booted}: a backup has no source for {bootfs}, and bko-holt load refuses this dump; boot {bootfs} (or `zpool set bootfs={booted} {pool}`) and dump again"
            )
        })
        .collect()
}

/// The dump's side, on the system FAM (None: Linux): every BE, the backup
/// sources of the inactive ones and the warnings.  Nothing elsewhere:
/// FreeBSD's bectl BEs come back empty, and illumos' have a function of
/// their own (`dump_sources_illumos`), which needs the mounts too.
pub(crate) fn dump_sources(
    fam: Option<Family>,
    tools: &Value,
) -> (Vec<BootEnv>, Vec<BackupSource>, Vec<String>) {
    if fam.is_some() {
        return (Vec::new(), Vec::new(), Vec::new());
    }
    let bes = list(tools);
    let (src, warnings) = backup_sources(&bes);
    (bes, src, warnings)
}

/// `dump_sources` on illumos, from the dump's `storage` (its mounts and zfs
/// section).  No BE sources when /var/run isn't a tmpfs: a backup would
/// write its mount points into, and read them from, the dataset /var/run is
/// on.
pub(crate) fn dump_sources_illumos(
    storage: &Value,
) -> (Vec<BootEnv>, Vec<BackupSource>, Vec<String>) {
    let bes = list_for(Some(Family::Illumos), storage);
    let (mut src, mut warnings) = backup_sources(&bes);
    if !src.is_empty() && !var_run_is_tmpfs(storage) {
        src.clear();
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
        for (ds, be) in zone_bes(tools, &bes) {
            let of = be.map_or_else(String::new, |n| format!(" of boot environment {n}"));
            warnings.push(format!(
                "zone boot environment {ds}{of} isn't mounted: a backup has no source for it, and load makes it empty"
            ));
        }
    }
    (bes, src, warnings)
}

fn var_run_is_tmpfs(storage: &Value) -> bool {
    storage
        .get("mounts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .any(|m| {
            s(m, "target").as_deref() == Some("/var/run")
                && s(m, "fstype").as_deref() == Some("tmpfs")
        })
}

/// What becomes of a pending activation, by whether SRC has its BE.
fn pending_warning(bes: &[BootEnv], src: &[BackupSource]) -> Option<String> {
    let (bootfs, booted) = pending(bes)?;
    let pool = bootfs.split('/').next().unwrap_or("");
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

/// The mount a backup makes of BE's dataset DS at PATH.
fn hint(be: &BootEnv, ds: &str, legacy: bool, path: &str) -> MountHint {
    let beadm = be.rule == Rule::Beadm;
    MountHint {
        device: ds.to_string(),
        fstype: "zfs".into(),
        options: if beadm {
            RO_OPTIONS.to_string()
        } else {
            ro_options(legacy)
        },
        // (illumos' mount won't take a dataset that isn't legacy.)
        command: (beadm && !legacy).then(|| {
            ["bko-holt", "zfs-mount", "-r", ds, path]
                .map(str::to_string)
                .to_vec()
        }),
    }
}

/// Whether path A is path B or lies below it.
fn at_or_under(a: &str, b: &str) -> bool {
    a == b || a.strip_prefix(b).is_some_and(|r| r.starts_with('/'))
}

/// BE's descendants that another of them hides: two at one path (a legacy
/// one at its name, `var`, and one whose mountpoint is `/var`, or two with
/// one mountpoint), mounted by path as load and the stick's backup mount
/// them (stable, by dataset name), the later on top.  Each hidden one's
/// dataset with the one on top of it.  A backup holds only the top one's
/// files, and a restore puts them back there.
pub(crate) fn shadowed(be: &BootEnv) -> Vec<(String, String)> {
    let mut kids: Vec<(&str, &str)> = be
        .children
        .iter()
        .filter_map(|c| c.path.as_deref().map(|p| (c.dataset.as_str(), p)))
        .collect();
    kids.sort_by(|a, b| a.1.cmp(b.1));
    kids.iter()
        .enumerate()
        .filter_map(|(i, (ds, p))| {
            kids[i + 1..]
                .iter()
                .rev()
                .find(|(_, q)| q == p)
                .map(|(top, _)| ((*ds).to_string(), (*top).to_string()))
        })
        .collect()
}

/// `storage.backup_sources`' entries for BES's inactive BEs that can be read,
/// parents first, and a warning for each that can't (its key wasn't
/// loaded, or on illumos it's mounted elsewhere), and for a `TrueNAS`
/// bootfs that isn't the booted BE.  No two places nest (`build`).
pub(crate) fn backup_sources(bes: &[BootEnv]) -> (Vec<BackupSource>, Vec<String>) {
    let mut out = Vec::new();
    let mut warnings = bootfs_refusals(bes);
    for be in bes.iter().filter(|b| b.inactive()) {
        if be.locked {
            warnings.push(format!(
                "ZFS boot environment {} ({}) is encrypted and its key isn't loaded, so a backup can't read it; load makes its datasets empty (`zfs load-key -r {}` and dump again to back it up)",
                be.name, be.dataset, be.dataset
            ));
            continue;
        }
        if let Some((ds, at)) = &be.busy {
            warnings.push(format!(
                "ZFS boot environment {} is mounted ({ds} at {at}), so a backup can't mount it under {ILLUMOS_BE_DIR}: it has no source, and load makes its datasets empty (unmount it, `beadm unmount {}`, and dump again to back it up)",
                be.name, be.name
            ));
            continue;
        }
        let hinted = |path: &str, ds: &str, legacy: bool| BackupSource {
            path: path.to_string(),
            from: None,
            device: None,
            fstype: "zfs".into(),
            source: ds.to_string(),
            subvol: None,
            mount: Some(hint(be, ds, legacy, path)),
            note: Some(note(&be.name)),
        };
        out.push(hinted(&be.path, &be.dataset, be.legacy()));
        for c in &be.children {
            if let Some(p) = &c.path {
                out.push(hinted(p, &c.dataset, c.legacy()));
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    (out, warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Obj;

    /// A dataset as the dump's tools.datasets lists it.
    fn ds(name: &str, mp: &str, canmount: &str, mounted: &str, props: &[(&str, &str)]) -> Value {
        let mut p = Obj::new();
        for (k, v) in props {
            p.put(k, Obj::new().set("value", *v).set("source", "local"));
        }
        Obj::new()
            .set("name", name)
            .set("type", "filesystem")
            .set("mountpoint", mp)
            .set("canmount", canmount)
            .set("mounted", mounted)
            .set("keystatus", Value::Null)
            .set("origin", Value::Null)
            .set("properties", p)
            .build()
    }

    fn tools(pools: &[(&str, &str)], datasets: Vec<Value>) -> Value {
        let pools: Vec<Value> = pools
            .iter()
            .map(|(n, b)| {
                Obj::new()
                    .set("name", *n)
                    .set("properties", Obj::new().set("bootfs", *b))
                    .build()
            })
            .collect();
        Obj::new()
            .set("imported_pools", pools)
            .set("datasets", datasets)
            .build()
    }

    /// The dump's warning where the bootfs isn't the booted root and has no
    /// source of its own under /run/bko-be (audit zfs-1); none where it has
    /// one, where it is the root or the root's ancestor, where the root's
    /// mountpoint isn't `/`, and on `TrueNAS`'s pool (warned of already).
    #[test]
    fn a_bootfs_without_a_source_is_warned_of() {
        let t = |bootfs: &str, root_mp: &str| {
            tools(
                &[("zroot", bootfs)],
                vec![
                    ds("zroot", "none", "off", "no", &[]),
                    ds("zroot/ROOT", "none", "off", "no", &[]),
                    ds("zroot/ROOT/void", root_mp, "noauto", "yes", &[]),
                    ds("zroot/ROOT/void-old", "/", "noauto", "no", &[]),
                ],
            )
        };
        let src = |path: &str| BackupSource {
            path: path.into(),
            from: None,
            device: None,
            fstype: "zfs".into(),
            source: "zroot/ROOT/void-old".into(),
            subvol: None,
            mount: None,
            note: None,
        };
        let w = bootfs_warning(&t("zroot/ROOT/void-old", "/"), "zroot/ROOT/void", &[]).unwrap();
        assert!(
            w.starts_with("ZFS pool zroot: its bootfs is zroot/ROOT/void-old, but the booted root is zroot/ROOT/void, and a backup has no source for zroot/ROOT/void-old: bko-holt load makes zroot/ROOT/void the bootfs"),
            "{w}"
        );
        // A source elsewhere than /run/bko-be, or one of a mount the
        // running system has (a `from`), isn't one load restores it by.
        let mut mounted = src("/run/bko-be/void-old");
        mounted.from = Some("/run/bko-be/void-old".into());
        assert!(
            bootfs_warning(
                &t("zroot/ROOT/void-old", "/"),
                "zroot/ROOT/void",
                &[mounted]
            )
            .is_some()
        );
        assert!(
            bootfs_warning(
                &t("zroot/ROOT/void-old", "/"),
                "zroot/ROOT/void",
                &[src("/mnt/old")]
            )
            .is_some()
        );
        for (tl, root, s) in [
            (
                t("zroot/ROOT/void-old", "/"),
                "zroot/ROOT/void",
                vec![src("/run/bko-be/void-old")],
            ),
            (t("zroot/ROOT/void", "/"), "zroot/ROOT/void", vec![]),
            (t("zroot/ROOT", "/"), "zroot/ROOT/void", vec![]),
            (
                t("zroot/ROOT/void-old", "legacy"),
                "zroot/ROOT/void",
                vec![],
            ),
            (t("-", "/"), "zroot/ROOT/void", vec![]),
        ] {
            assert_eq!(bootfs_warning(&tl, root, &s), None, "{tl:?}");
        }
        let truenas = tools(
            &[(TRUENAS_POOL, "boot-pool/ROOT/25.10.0")],
            vec![
                ds("boot-pool/ROOT/25.10.0", "/", "noauto", "no", &[]),
                ds("boot-pool/ROOT/25.10.1", "/", "noauto", "yes", &[]),
            ],
        );
        assert_eq!(
            bootfs_warning(&truenas, "boot-pool/ROOT/25.10.1", &[]),
            None
        );
    }

    /// `ZFSBootMenu`'s rule: mountpoint=/ and not mounted, wherever it is;
    /// active=off left out (inherited too); a legacy one with active=on
    /// in; the booted one and containers never; a name two pools share by
    /// POOL/NAME.
    #[test]
    fn zfsbootmenu_rule() {
        let t = tools(
            &[("zroot", "zroot/ROOT/void"), ("tank", "-")],
            vec![
                ds("zroot", "none", "off", "no", &[]),
                ds("zroot/ROOT", "none", "off", "no", &[]),
                ds("zroot/ROOT/void", "/", "noauto", "yes", &[]),
                ds("zroot/ROOT/void-old", "/", "noauto", "no", &[]),
                ds("zroot/ROOT/void-old/var", "/var", "noauto", "no", &[]),
                ds(
                    "zroot/ROOT/void-old/var/log",
                    "/var/log",
                    "noauto",
                    "no",
                    &[],
                ),
                ds("zroot/ROOT/void-old/opt", "legacy", "on", "no", &[]),
                ds("zroot/ROOT/void-old/box", "none", "on", "no", &[]),
                ds(
                    "zroot/ROOT/hidden",
                    "/",
                    "noauto",
                    "no",
                    &[(ZBM_ACTIVE, "off")],
                ),
                ds("zroot/other", "none", "off", "no", &[(ZBM_ACTIVE, "off")]),
                ds("zroot/other/inherits-off", "/", "noauto", "no", &[]),
                ds(
                    "zroot/legacy-be",
                    "legacy",
                    "noauto",
                    "no",
                    &[(ZBM_ACTIVE, "on")],
                ),
                ds("zroot/legacy-not", "legacy", "noauto", "no", &[]),
                ds("zroot/home", "/home", "on", "yes", &[]),
                ds("tank", "/tank", "on", "yes", &[]),
                ds("tank/void-old", "/", "noauto", "no", &[]),
                ds("tank/container", "/", "off", "no", &[]),
            ],
        );
        let all = list(&t);
        let names: Vec<(&str, &str, bool)> = all
            .iter()
            .map(|b| (b.dataset.as_str(), b.path.as_str(), b.inactive()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("tank/void-old", "/run/bko-be/tank/void-old", true),
                ("zroot/ROOT/void", "/run/bko-be/void", false),
                ("zroot/ROOT/void-old", "/run/bko-be/zroot/void-old", true),
                ("zroot/legacy-be", "/run/bko-be/legacy-be", true),
            ]
        );
        assert!(all.iter().all(|b| b.rule == Rule::ZfsBootMenu));
        let old = &all[2];
        let kids: Vec<(&str, Option<&str>)> = old
            .children
            .iter()
            .map(|c| (c.dataset.as_str(), c.path.as_deref()))
            .collect();
        assert_eq!(
            kids,
            vec![
                ("zroot/ROOT/void-old/box", None),
                (
                    "zroot/ROOT/void-old/opt",
                    Some("/run/bko-be/zroot/void-old/opt")
                ),
                (
                    "zroot/ROOT/void-old/var",
                    Some("/run/bko-be/zroot/void-old/var")
                ),
                (
                    "zroot/ROOT/void-old/var/log",
                    Some("/run/bko-be/zroot/void-old/var/log")
                ),
            ]
        );
        assert!(old.holds("zroot/ROOT/void-old/var") && !old.holds("zroot/ROOT/void-older"));
        let (src, warns) = backup_sources(&all);
        assert!(warns.is_empty());
        let got: Vec<(&str, &str, &str)> = src
            .iter()
            .map(|b| {
                (
                    b.path.as_str(),
                    b.source.as_str(),
                    b.mount.as_ref().unwrap().options.as_str(),
                )
            })
            .collect();
        assert_eq!(
            got,
            vec![
                (
                    "/run/bko-be/legacy-be",
                    "zroot/legacy-be",
                    "ro,nodev,nosuid,noexec"
                ),
                (
                    "/run/bko-be/tank/void-old",
                    "tank/void-old",
                    "ro,zfsutil,nodev,nosuid,noexec"
                ),
                (
                    "/run/bko-be/zroot/void-old",
                    "zroot/ROOT/void-old",
                    "ro,zfsutil,nodev,nosuid,noexec"
                ),
                (
                    "/run/bko-be/zroot/void-old/opt",
                    "zroot/ROOT/void-old/opt",
                    "ro,nodev,nosuid,noexec"
                ),
                (
                    "/run/bko-be/zroot/void-old/var",
                    "zroot/ROOT/void-old/var",
                    "ro,zfsutil,nodev,nosuid,noexec"
                ),
                (
                    "/run/bko-be/zroot/void-old/var/log",
                    "zroot/ROOT/void-old/var/log",
                    "ro,zfsutil,nodev,nosuid,noexec"
                ),
            ]
        );
        assert!(src.iter().all(|b| b.from.is_none()
            && b.fstype == "zfs"
            && b.mount.as_ref().unwrap().fstype == "zfs"));
        assert_eq!(
            src[2].note.as_deref(),
            Some("ZFS boot environment void-old (not booted): a backup mounts it read-only here")
        );
        // The pool's bootfs not booted (another BE picked in ZFSBootMenu's
        // menu): still inactive.
        let t2 = tools(
            &[("zroot", "zroot/ROOT/void-old")],
            vec![
                ds("zroot/ROOT/void", "/", "noauto", "yes", &[]),
                ds("zroot/ROOT/void-old", "/", "noauto", "no", &[]),
            ],
        );
        assert_eq!(
            inactive(&t2)
                .iter()
                .map(|b| b.dataset.as_str())
                .collect::<Vec<_>>(),
            vec!["zroot/ROOT/void-old"]
        );
    }

    /// Whether two of BES's places, roots or descendants of different BEs,
    /// nest: one's path is another's, or lies below it.
    fn any_nest(bes: &[BootEnv]) -> bool {
        let places: Vec<(&str, &str)> = bes
            .iter()
            .flat_map(|b| {
                std::iter::once((b.dataset.as_str(), b.path.as_str())).chain(
                    b.children
                        .iter()
                        .filter_map(move |c| c.path.as_deref().map(|p| (b.dataset.as_str(), p))),
                )
            })
            .collect();
        places.iter().any(|(a, p)| {
            places
                .iter()
                .any(|(b, q)| a != b && (at_or_under(p, q) || at_or_under(q, p)))
        })
    }

    /// F6's review, BE paths nesting: the short places would be zroot's BE
    /// named `tank` at /run/bko-be/tank, and pool tank's `void-old` (zroot
    /// has one too) at /run/bko-be/tank/void-old, inside it, where a child
    /// of zroot's tank at /void-old is too.  So every BE is at its whole
    /// name, and nothing nests; with no such pair (`a`, `ab`), the short
    /// places stay.
    #[test]
    fn nested_be_paths() {
        let t = tools(
            &[("zroot", "zroot/ROOT/void"), ("tank", "-")],
            vec![
                ds("zroot", "none", "off", "no", &[]),
                ds("zroot/ROOT", "none", "off", "no", &[]),
                ds("zroot/ROOT/void", "/", "noauto", "yes", &[]),
                ds("zroot/ROOT/void-old", "/", "noauto", "no", &[]),
                ds("zroot/ROOT/tank", "/", "noauto", "no", &[]),
                ds("zroot/ROOT/tank/void-old", "/void-old", "noauto", "no", &[]),
                ds("zroot/ROOT/tank2", "/", "noauto", "no", &[]),
                ds("tank", "/tank", "on", "yes", &[]),
                ds("tank/void-old", "/", "noauto", "no", &[]),
            ],
        );
        let all = list(&t);
        let paths: Vec<(&str, &str)> = all
            .iter()
            .filter(|b| b.inactive())
            .map(|b| (b.dataset.as_str(), b.path.as_str()))
            .collect();
        // The short places would nest, so each BE is at its whole name.
        assert_eq!(
            paths,
            vec![
                ("tank/void-old", "/run/bko-be/tank/void-old"),
                ("zroot/ROOT/tank", "/run/bko-be/zroot/ROOT/tank"),
                ("zroot/ROOT/tank2", "/run/bko-be/zroot/ROOT/tank2"),
                ("zroot/ROOT/void-old", "/run/bko-be/zroot/ROOT/void-old"),
            ]
        );
        assert_eq!(
            all[1].children[0].path.as_deref(),
            Some("/run/bko-be/zroot/ROOT/tank/void-old")
        );
        assert!(!any_nest(&all));
        let (src, warns) = backup_sources(&all);
        assert!(warns.is_empty(), "{warns:?}");
        assert!(src.iter().any(|b| b.source == "tank/void-old"));
        // The plain case: the short places.
        let plain = list(&tools(
            &[("zroot", "-")],
            vec![
                ds("zroot/ROOT/a", "/", "noauto", "no", &[]),
                ds("zroot/ROOT/ab", "/", "noauto", "no", &[]),
            ],
        ));
        assert_eq!(
            plain.iter().map(|b| b.path.as_str()).collect::<Vec<_>>(),
            ["/run/bko-be/a", "/run/bko-be/ab"]
        );
        assert!(!any_nest(&plain));
    }

    /// A BE's descendants at one path: a legacy one at its name (`var`) and
    /// one whose mountpoint is /var; by path, then dataset name, the later
    /// is mounted on top and the earlier is `shadowed`.  /var/log under it
    /// isn't.
    #[test]
    fn shadowed_children() {
        let t = tools(
            &[("zroot", "-")],
            vec![
                ds("zroot/ROOT/old", "/", "noauto", "no", &[]),
                ds("zroot/ROOT/old/var", "legacy", "on", "no", &[]),
                ds("zroot/ROOT/old/vlog", "/var/log", "noauto", "no", &[]),
                ds("zroot/ROOT/old/x", "/var", "noauto", "no", &[]),
            ],
        );
        let all = list(&t);
        assert_eq!(
            shadowed(&all[0]),
            vec![(
                "zroot/ROOT/old/var".to_string(),
                "zroot/ROOT/old/x".to_string()
            )]
        );
    }

    /// `TrueNAS`'s rule: boot-pool/ROOT's children, legacy roots; the bootfs
    /// is the booted one; descendants at the BE's path plus their own
    /// mountpoint; a locked BE warned of and left out.
    #[test]
    fn truenas_rule_and_locked() {
        let mut v = vec![
            ds("boot-pool", "none", "off", "no", &[]),
            ds("boot-pool/ROOT", "none", "off", "no", &[]),
            ds("boot-pool/grub", "legacy", "off", "yes", &[]),
            ds(
                "boot-pool/ROOT/25.10.7",
                "legacy",
                "noauto",
                "no",
                &[("truenas:kernel_version", "6.6.44-production+truenas")],
            ),
            ds("boot-pool/ROOT/25.10.7/usr", "/usr", "noauto", "no", &[]),
            ds(
                "boot-pool/ROOT/25.10.7/var/ca-certificates",
                "/var/local/ca-certificates",
                "noauto",
                "no",
                &[],
            ),
            ds("boot-pool/ROOT/25.10.8", "legacy", "noauto", "yes", &[]),
            ds("boot-pool/ROOT/25.10.8/usr", "/usr", "noauto", "yes", &[]),
        ];
        let t = tools(&[("boot-pool", "boot-pool/ROOT/25.10.8")], v.clone());
        let all = list(&t);
        assert_eq!(all.len(), 2);
        assert!(all.iter().all(|b| b.rule == Rule::TrueNas && b.legacy()));
        assert!(all[1].bootfs && !all[1].inactive() && all[0].inactive());
        let paths: Vec<Option<&str>> = all[0].children.iter().map(|c| c.path.as_deref()).collect();
        assert_eq!(
            paths,
            vec![
                Some("/run/bko-be/25.10.7/usr"),
                Some("/run/bko-be/25.10.7/var/local/ca-certificates")
            ]
        );
        let (src, _) = backup_sources(&all);
        assert_eq!(src.len(), 3);
        assert_eq!(
            src[0].mount.as_ref().unwrap().options,
            "ro,nodev,nosuid,noexec"
        );
        assert_eq!(
            src[1].mount.as_ref().unwrap().options,
            "ro,zfsutil,nodev,nosuid,noexec"
        );
        // Its key not loaded: no source, a warning.
        if let Value::Obj(o) = &mut v[4] {
            for (k, x) in o.iter_mut() {
                if k == "keystatus" {
                    *x = Value::from("unavailable");
                }
            }
        }
        let all = list(&tools(&[("boot-pool", "boot-pool/ROOT/25.10.8")], v));
        assert!(all[0].locked);
        let (src, warns) = backup_sources(&all);
        assert!(src.is_empty());
        assert_eq!(warns.len(), 1);
        assert!(
            warns[0]
                .starts_with("ZFS boot environment 25.10.7 (boot-pool/ROOT/25.10.7) is encrypted"),
            "{warns:?}"
        );
    }

    const UUID: (&str, &str) = (LIBBE_UUID, "bc000000-0000-4000-8000-000000000005");

    /// A dump's `storage` on illumos: TOOLS, and MOUNTS (source, target,
    /// fstype) beside /var/run's tmpfs.
    fn illumos(tools: Value, mounts: &[(&str, &str, &str)]) -> Value {
        let mounts: Vec<Value> = [("swap", "/var/run", "tmpfs")]
            .iter()
            .chain(mounts)
            .map(|(source, target, fstype)| {
                Obj::new()
                    .set("target", *target)
                    .set("source", *source)
                    .set("fstype", *fstype)
                    .build()
            })
            .collect();
        Obj::new()
            .set("mounts", mounts)
            .set("zfs", Obj::new().set("tools", tools))
            .build()
    }

    fn beadm(storage: &Value) -> Vec<BootEnv> {
        list_for(Some(Family::Illumos), storage)
    }

    /// Each source's path and dataset, and its hint's options and command.
    fn hints(src: &[BackupSource]) -> Vec<(&str, &str, &str, Option<String>)> {
        src.iter()
            .map(|b| {
                let m = b.mount.as_ref().unwrap();
                assert!(b.from.is_none() && b.device.is_none() && m.device == b.source);
                (
                    b.path.as_str(),
                    b.source.as_str(),
                    m.options.as_str(),
                    m.command.as_ref().map(|c| c.join(" ")),
                )
            })
            .collect()
    }

    #[test]
    fn be_dirs() {
        assert_eq!(be_dir(None), Some("/run/bko-be"));
        assert_eq!(be_dir(Some(Family::Illumos)), Some("/var/run/bko-be"));
        assert_eq!(be_dir(Some(Family::FreeBsd)), None);
        for (p, want) in [
            ("/var/run/bko-be", true),
            ("/var/run/bko-be/x/var", true),
            ("/var/run/bko-bex", false),
            ("/var/run", false),
        ] {
            assert_eq!(in_illumos_be_dir(p), want, "{p}");
        }
    }

    /// beadm's rule: POOL/ROOT/NAME with a libbe uuid, `/` or legacy, in a
    /// pool with a bootfs; booted is mnttab's `/`, whatever `mounted` says.
    #[test]
    fn beadm_rule() {
        let zone = [UUID, (LIBBE_PARENT, "x")];
        let zoned = [UUID, ("zoned", "on")];
        let t = tools(
            &[("rpool", "rpool/ROOT/oi-1"), ("tank", "-")],
            vec![
                ds("rpool", "/rpool", "on", "yes", &[UUID]),
                ds("rpool/ROOT", "legacy", "off", "no", &[UUID]),
                // A colon in the name; the clone's origin is the booted one.
                ds("rpool/ROOT/oi-2026:11:14", "/", "noauto", "yes", &[UUID]),
                ds("rpool/ROOT/oi-2026:11:14/var", "/var", "noauto", "yes", &[]),
                ds("rpool/ROOT/oi-1", "/", "noauto", "yes", &[UUID]),
                ds("rpool/ROOT/oi-1/var", "/var", "noauto", "yes", &[]),
                ds("rpool/ROOT/omnios", "legacy", "noauto", "no", &[UUID]),
                ds("rpool/ROOT/omnios/var", "legacy", "noauto", "no", &[]),
                ds("rpool/ROOT/omnios/box", "none", "noauto", "no", &[]),
                ds("rpool/ROOT/container", "/", "off", "no", &[UUID]),
                ds("rpool/ROOT/none", "none", "noauto", "no", &[UUID]),
                ds("rpool/ROOT/data", "legacy", "noauto", "no", &[]),
                ds("rpool/ROOT/zbe", "legacy", "noauto", "yes", &zone),
                ds("rpool/ROOT/zoned", "legacy", "noauto", "no", &zoned),
                ds("rpool/ROOT/oi-1/deep", "/", "noauto", "no", &[UUID]),
                ds("rpool/be", "/", "noauto", "no", &[UUID]),
                ds("tank/ROOT/old", "/", "noauto", "no", &[UUID]),
            ],
        );
        let root = ("rpool/ROOT/oi-1", "/", "zfs");
        let st = illumos(t.clone(), &[root]);
        let bes = beadm(&st);
        assert_eq!(
            bes.iter()
                .map(|b| (b.dataset.as_str(), b.inactive(), b.bootfs))
                .collect::<Vec<_>>(),
            vec![
                ("rpool/ROOT/oi-1", false, true),
                ("rpool/ROOT/oi-2026:11:14", true, false),
                ("rpool/ROOT/omnios", true, false),
            ]
        );
        assert!(
            bes.iter()
                .all(|b| b.rule == Rule::Beadm && b.busy.is_none())
        );
        assert_eq!(pending(&bes), None);
        let (_, src, warns) = dump_sources_illumos(&st);
        assert!(warns.is_empty(), "{warns:?}");
        let ro = "ro,nodevices,nosetuid,noexec";
        let cmd = |ds: &str, at: &str| Some(format!("bko-holt zfs-mount -r {ds} {at}"));
        assert_eq!(
            hints(&src),
            vec![
                (
                    "/var/run/bko-be/oi-2026:11:14",
                    "rpool/ROOT/oi-2026:11:14",
                    ro,
                    cmd("rpool/ROOT/oi-2026:11:14", "/var/run/bko-be/oi-2026:11:14")
                ),
                (
                    "/var/run/bko-be/oi-2026:11:14/var",
                    "rpool/ROOT/oi-2026:11:14/var",
                    ro,
                    cmd(
                        "rpool/ROOT/oi-2026:11:14/var",
                        "/var/run/bko-be/oi-2026:11:14/var"
                    )
                ),
                // Legacy ones: the system's mount, so no command.
                ("/var/run/bko-be/omnios", "rpool/ROOT/omnios", ro, None),
                (
                    "/var/run/bko-be/omnios/var",
                    "rpool/ROOT/omnios/var",
                    ro,
                    None
                ),
            ]
        );
        let j = src[0].to_json();
        assert_eq!(
            j.at(&["mount", "command", "0"]).and_then(Value::as_str),
            Some("bko-holt")
        );
        assert_eq!(
            src[2].to_json().get("mount").unwrap().compact(),
            r#"{"device":"rpool/ROOT/omnios","fstype":"zfs","options":"ro,nodevices,nosetuid,noexec"}"#
        );
        // No zfs at `/` (a rescue system, or a UFS root): none.
        assert!(beadm(&illumos(t.clone(), &[])).is_empty());
        assert!(beadm(&illumos(t.clone(), &[("rpool/ROOT/oi-1", "/a", "zfs")])).is_empty());
        // The same storage on another system: Linux's rules, or none.
        assert_eq!(list_for(None, &st), list(&t));
        assert!(list_for(Some(Family::FreeBsd), &st).is_empty());
    }

    /// Two pools with a BE of one name: POOL/NAME; only the booted pool has
    /// a pending activation.
    #[test]
    fn beadm_two_root_pools() {
        let st = illumos(
            tools(
                &[("rpool", "rpool/ROOT/oi"), ("old", "old/ROOT/oi")],
                vec![
                    ds("rpool/ROOT/oi", "/", "noauto", "yes", &[UUID]),
                    ds("old/ROOT/oi", "/", "noauto", "no", &[UUID]),
                ],
            ),
            &[("rpool/ROOT/oi", "/", "zfs")],
        );
        let bes = beadm(&st);
        assert_eq!(
            bes.iter()
                .map(|b| (b.path.as_str(), b.inactive()))
                .collect::<Vec<_>>(),
            vec![
                ("/var/run/bko-be/old/oi", true),
                ("/var/run/bko-be/rpool/oi", false)
            ]
        );
        assert_eq!(pending(&bes), None);
    }

    /// The one mnttab rule: mounted under the BE directory is a backup's
    /// mount; anywhere else, root or child, the whole BE is busy, with a
    /// warning and no source.
    #[test]
    fn beadm_busy() {
        let t = || {
            tools(
                &[("rpool", "rpool/ROOT/new")],
                vec![
                    ds("rpool/ROOT/new", "/", "noauto", "yes", &[UUID]),
                    ds("rpool/ROOT/new/var", "/var", "noauto", "yes", &[]),
                    ds("rpool/ROOT/old", "/mnt/x", "noauto", "yes", &[UUID]),
                    ds("rpool/ROOT/old/var", "/mnt/x/var", "noauto", "yes", &[]),
                ],
            )
        };
        let live = [
            ("rpool/ROOT/new", "/", "zfs"),
            ("rpool/ROOT/new/var", "/var", "zfs"),
        ];
        let with = |more: &[(&str, &str, &str)]| illumos(t(), &[&live[..], more].concat());
        // A backup's own mounts.  The mountpoint a `beadm mount` left behind
        // is the BE's, so its /var is under its path.
        let (bes, src, warns) = dump_sources_illumos(&with(&[
            ("rpool/ROOT/old", "/var/run/bko-be/old", "zfs"),
            ("rpool/ROOT/old/var", "/var/run/bko-be/old/var", "zfs"),
            // (A snapshot's is no mount of the dataset.)
            ("rpool/ROOT/old/var@x", "/mnt/snap", "zfs"),
        ]));
        assert!(bes.iter().all(|b| b.busy.is_none()));
        assert!(warns.is_empty(), "{warns:?}");
        assert_eq!(
            src.iter().map(|b| b.path.as_str()).collect::<Vec<_>>(),
            vec!["/var/run/bko-be/old", "/var/run/bko-be/old/var"]
        );
        for (ds, at) in [
            ("rpool/ROOT/old", "/mnt/x"),
            ("rpool/ROOT/old/var", "/mnt/x/var"),
            ("rpool/ROOT/old", "/var/run/bko-bee"),
        ] {
            let (bes, src, warns) = dump_sources_illumos(&with(&[(ds, at, "zfs")]));
            assert!(bes[0].busy.is_none());
            assert_eq!(bes[1].busy, Some((ds.to_string(), at.to_string())));
            assert!(bes[1].inactive() && src.is_empty());
            assert_eq!(
                warns,
                vec![format!(
                    "ZFS boot environment old is mounted ({ds} at {at}), so a backup can't mount it under /var/run/bko-be: it has no source, and load makes its datasets empty (unmount it, `beadm unmount old`, and dump again to back it up)"
                )]
            );
        }
    }

    /// A pending activation is said, with what becomes of it: whether its
    /// BE has a source.
    #[test]
    fn beadm_pending() {
        let t = |locked: bool| {
            let mut new = ds("rpool/ROOT/new", "/", "noauto", "no", &[UUID]);
            if locked {
                new.put("keystatus", "unavailable");
            }
            tools(
                &[("rpool", "rpool/ROOT/new")],
                vec![ds("rpool/ROOT/old", "/", "noauto", "yes", &[UUID]), new],
            )
        };
        let root = [("rpool/ROOT/old", "/", "zfs")];
        let head = "ZFS pool rpool: its bootfs is rpool/ROOT/new, but the booted boot environment is rpool/ROOT/old (activated, not rebooted yet): ";
        let (bes, src, warns) = dump_sources_illumos(&illumos(t(false), &root));
        assert_eq!(
            pending(&bes),
            Some(("rpool/ROOT/new".into(), "rpool/ROOT/old".into()))
        );
        assert_eq!(src.len(), 1);
        assert_eq!(
            warns,
            vec![format!(
                "{head}a backup reads rpool/ROOT/new from its own source, and bko-holt load makes it the bootfs again once it's restored (else rpool/ROOT/old)"
            )]
        );
        let (_, src, warns) = dump_sources_illumos(&illumos(t(true), &root));
        assert!(src.is_empty());
        assert_eq!(warns.len(), 2, "{warns:?}");
        assert!(warns[0].starts_with("ZFS boot environment new (rpool/ROOT/new) is encrypted"));
        assert_eq!(
            warns[1],
            format!(
                "{head}a backup has no source for rpool/ROOT/new, and bko-holt load makes rpool/ROOT/old the bootfs"
            )
        );
    }

    /// No BE sources without a tmpfs at /var/run, said once; nothing to say
    /// when there's no BE to mount.
    #[test]
    fn beadm_var_run_not_a_tmpfs() {
        let mut bes = vec![
            ds("rpool/ROOT/new", "/", "noauto", "yes", &[UUID]),
            ds("rpool/ROOT/old", "/", "noauto", "no", &[UUID]),
            ds("rpool/ROOT/older", "/", "noauto", "no", &[UUID]),
        ];
        let dump = |bes: &[Value]| {
            let t = tools(&[("rpool", "rpool/ROOT/new")], bes.to_vec());
            let mut st = illumos(t, &[("rpool/ROOT/new", "/", "zfs")]);
            st.at_mut(&["mounts", "0"])
                .unwrap()
                .put("target", "/var/run2");
            let (_, src, warns) = dump_sources_illumos(&st);
            assert!(src.is_empty());
            warns
        };
        assert_eq!(
            dump(&bes),
            vec![
                "/var/run isn't a tmpfs, so a backup has no place to mount the boot environments that aren't booted (old, older): it has no source for them, and load makes them empty"
            ]
        );
        bes.truncate(1);
        assert!(dump(&bes).is_empty());
    }

    /// Zones' BEs that aren't mounted are said; a running zone's isn't.
    #[test]
    fn beadm_zones() {
        let zbe = |ds_name: &str, mounted: &str, parent: &str| {
            ds(
                ds_name,
                "legacy",
                "noauto",
                mounted,
                &[(LIBBE_PARENT, parent), (LIBBE_UUID, "z")],
            )
        };
        let t = tools(
            &[("rpool", "rpool/ROOT/new")],
            vec![
                ds("rpool/ROOT/new", "/", "noauto", "yes", &[UUID]),
                ds("rpool/ROOT/old", "/", "noauto", "no", &[(LIBBE_UUID, "o")]),
                ds("rpool/zones/z1/ROOT", "legacy", "off", "no", &[]),
                zbe("rpool/zones/z1/ROOT/zbe", "yes", UUID.1),
                zbe("rpool/zones/z1/ROOT/zbe-1", "no", "o"),
                zbe("rpool/zones/z1/ROOT/zbe-2", "no", "gone"),
            ],
        );
        let (bes, src, warns) =
            dump_sources_illumos(&illumos(t, &[("rpool/ROOT/new", "/", "zfs")]));
        assert_eq!((bes.len(), src.len()), (2, 1));
        assert_eq!(
            warns,
            vec![
                "zone boot environment rpool/zones/z1/ROOT/zbe-1 of boot environment old isn't mounted: a backup has no source for it, and load makes it empty",
                "zone boot environment rpool/zones/z1/ROOT/zbe-2 isn't mounted: a backup has no source for it, and load makes it empty",
            ]
        );
    }
}
