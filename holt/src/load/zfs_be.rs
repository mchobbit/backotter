//! `load`'s side of the ZFS boot environments a backup reaches through
//! their own backup sources (`crate::zfs_be`; docs/design/truenas.md,
//! decisions 2-4).  Every BE's datasets are made in format as any dataset
//! is.  The mount stage mounts each inactive one the dump lists a source
//! for at the source's path under the target (`TARGET/run/bko-be/NAME`, its
//! descendants below), so the archiver restores it from that source; the
//! boot stage unmounts them first (deepest first) and removes the mount
//! points it made (rmdir), so the restored root's /run is as it was.  A BE
//! the dump has no source for (its key wasn't loaded, or an older dump)
//! comes back empty, as before.  Encrypted datasets are made with their key
//! loaded (keylocation=file://, `Builder::ds_props`), so they mount here as
//! any other.
//!
//! On illumos (docs/design/openindiana.md, FO3) the directory is
//! /var/run/bko-be, and what its mount won't take `bko-holt zfs-mount`
//! mounts.  The mount stage's own loop leaves every dataset of a boot
//! environment that isn't booted alone, restored or not.  The restore stage
//! mounts again what the boot stage has unmounted, so that neither stage run
//! twice leaves a boot environment's files in the booted one, and leaves out
//! of the archiver's run whatever the backup has of one that isn't mounted
//! (the layout given may be another backup's than the snapshot's).  An
//! activation
//! awaiting its reboot (the bootfs isn't the booted BE) is restored as it
//! was: format makes the booted one the bootfs, and the boot stage the
//! activated one, once it has seen its files there.
//!
//! Also here: legacy-mountpoint datasets the source had mounted at a path
//! that is a backup source (`TrueNAS`'s boot-pool/grub at /boot/grub, its
//! .system at /var/db/system), mounted there with the system's mount; the
//! note for datasets that were clones (they come back as full copies, and
//! no snapshot is remade); and `readonly=on`, held back when datasets are
//! made (nothing could be restored into one) and set again at the end of
//! the boot stage.

use super::commands::{Builder, Cmd, num, safe_target_subpath};
use super::{RUN_DIR, shell_quote};
use crate::json::Value;
use crate::other::Family;
use crate::report::human;
use crate::sys::{safe_dataset_name, safe_pool_name};
use crate::zfs_be::{self, BootEnv};

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// One dataset of an inactive BE that the dump lists as a backup source.
#[derive(Debug, Clone, PartialEq)]
pub struct BeMount {
    /// The source's path (`/run/bko-be/25.10.6/usr`).
    pub path: String,
    pub dataset: String,
    pub legacy: bool,
}

/// Full copies that take less than this more than the source's clones go
/// without a note.
const COPIES_NOTE: u64 = 64 << 20;

/// What an inactive illumos BE's root has when it can boot.
const BOOTABLE: [&str; 2] = ["etc", "platform/i86pc"];

/// A shell test that the directory D (quoted) has more in it than the MADE
/// mount points the mount stage made there, which doesn't read it (its atime
/// stays): ZFS counts a directory's entries, `.` and `..` too, as its size.
fn not_empty(d: &str, made: usize) -> String {
    format!("[ \"$(/usr/gnu/bin/stat -c %s {d})\" -gt {} ]", 2 + made)
}

/// A shell test that the dataset DS (quoted) is mounted.
fn is_mounted(ds: &str) -> String {
    format!("[ \"$(zfs get -H -o value mounted {ds})\" = yes ]")
}

/// What load runs itself as.
pub(super) fn self_exe() -> String {
    std::env::current_exe().map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned())
}

/// What restoring a pool's boot environments in full takes.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Copies {
    /// More than they (and their snapshots) took on the source.
    more: u64,
    /// What the pool's restored datasets and its volumes take, and what it
    /// has for them.
    need: u64,
    have: u64,
}

/// `Copies` for the pool POOL of `tools`, whose boot environments BES (the
/// booted one too) are restored; None where the dump has no figures.
///
/// A clone's files come back in full, and no snapshot does: so it is each
/// filesystem's `referenced`, against what the source's snapshots and clones
/// together `used`.  What the pool has for them is the source's, whose slices
/// the target's are: its root dataset's used and available, so net of
/// raidz parity and the pool's own reserve.  (Integers: no wrap.)
fn copies(tools: &Value, pool: &str, bes: &[&BootEnv]) -> Option<Copies> {
    let in_pool = format!("{pool}/");
    let datasets: Vec<(String, &Value)> = tools
        .get("datasets")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|d| Some((s(d, "name")?, d)))
        .filter(|(n, _)| n == pool || n.starts_with(&in_pool))
        .collect();
    let fig = |d: &Value, k: &str| d.get_u64_lenient(k);
    let of = |name: &str| datasets.iter().find(|(n, _)| n == name).map(|(_, d)| *d);
    let top = of(pool)?;
    let (mut copied, mut need) = (0u64, 0u64);
    for (n, d) in &datasets {
        if s(d, "type").as_deref() == Some("volume") {
            // Made empty: what it reserves.
            let kept = d
                .at(&["properties", "refreservation", "value"])
                .and_then(Value::as_str)
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
            need = need.saturating_add(kept.min(fig(d, "used")?));
            continue;
        }
        let in_be = bes.iter().any(|b| b.holds(n));
        if in_be || s(d, "mounted").as_deref() == Some("yes") {
            let r = fig(d, "referenced")?;
            need = need.saturating_add(r);
            if in_be {
                copied = copied.saturating_add(r);
            }
        }
    }
    Some(Copies {
        more: copied.saturating_sub(fig(of(&format!("{pool}/ROOT"))?, "used")?),
        need,
        have: fig(top, "used")?.saturating_add(fig(top, "available")?),
    })
}

/// Sets the dataset HERE's PROP, `quota` or `refquota`, to N once its files
/// are there.  zfs refuses one that they are over already: said, not a
/// failure, as all of the files are there.
pub(crate) fn quota_cmd(prop: &str, n: &str, here: &str) -> Cmd {
    let size = n.parse().map_or_else(|_| n.to_string(), human);
    Cmd::script(QUOTA, &[format!("{prop}={n}").as_str(), here, prop, &size])
        .warns()
        .why(format!("the source's {prop}, once the files are there: they can take more room here than there"))
}

const DEFAULTS: &str = r#"d=$1; shift; zfs set "$@" "$d" || printf '%s\n' "warning: $d didn't get the source's default quotas, which a ZFS before 2.4 doesn't know: $*" >&2"#;

const QUOTA: &str = r#"zfs set "$1" "$2" || printf '%s\n' "warning: $2 has no $3 now: the source's, $4, is less than its files take here, as they were written anew with its settings of today. To set one, choose a bigger size: zfs set $3=SIZE '$2'" >&2"#;

/// What dump and load say of an imported pool P of the dump V whose file
/// systems, those that a backup has, take more room than it has: their files
/// share it (`cp` on ZFS 2.2 and newer, `zfs clone`), and a restore writes
/// each in full.  None where dedup, which stays on, may make them share
/// again.  Not counted: what another mount hid, and a start environment
/// mounted elsewhere (`bectl mount`).  Only that it may not fit: compression
/// set since the files were written makes them smaller.  (Of a raidz, the size
/// has the parity's room too.)
pub(crate) fn wont_fit(p: &Value, v: &Value) -> Option<String> {
    let datasets = v.arr_at(&["storage", "zfs", "tools", "datasets"]);
    let mounts = v.arr_at(&["storage", "mounts"]);
    let hidden = crate::other::freebsd::hidden_mounts(mounts);
    let hidden = |n: &str| hidden.iter().any(|(m, _)| m.get_str("source") == Some(n));
    let elsewhere = |d: &Value, n: &str| {
        let own = d.get_str("mountpoint").filter(|m| m.starts_with('/'));
        let at = |m: &Value| m.get_str("source") == Some(n) && m.get_str("target") == own;
        d.get_str("canmount") == Some("noauto") && own.is_some() && !mounts.iter().any(at)
    };
    let name = p.get_str("name")?;
    let size = p.get_u64("size")?;
    // (ZFS keeps a 32nd for itself.)
    let room = size - size / 32;
    let of_it = |d: &&Value| {
        let n = d.get_str("name").unwrap_or_default();
        n.strip_prefix(name).is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    let all: Vec<&Value> = datasets.iter().filter(of_it).collect();
    let dedup = |d: &&Value| d.at(&["properties", "dedup", "value"]).is_some_and(|v| v.as_str() != Some("off"));
    if all.iter().any(dedup) {
        return None;
    }
    let there = |d: &&&Value| {
        let n = d.get_str("name").unwrap_or_default();
        d.get_str("type") == Some("filesystem") && d.get_str("mounted") == Some("yes") && !hidden(n) && !elsewhere(d, n)
    };
    let need = all.iter().filter(there).filter_map(|d| d.get_u64("referenced")).fold(0, u64::saturating_add);
    (need > room).then(|| {
        format!(
            "ZFS pool {name}: its files may share room (copies made by `cp` on ZFS 2.2 or newer, or `zfs clone`), and a restore writes each in full: they may need about {}, and the pool has {}. On disks of the same size the restore may run out of room, after the disks are erased. Restore to bigger disks, or delete copies, then dump and back up again",
            human(need),
            human(room)
        )
    })
}

/// The commands that give the dataset HERE what the dump has of DS's quotas
/// for users, groups and projects and of its `zfs allow` permissions
/// (report/zfs_rules.rs).  By number: the system this runs on has other names.
pub(crate) fn rule_cmds(ds: &Value, here: &str) -> Vec<Cmd> {
    let list = |k: &str| ds.arr_at(&[k]).to_vec();
    let mut sets = Vec::new();
    for q in list("quotas") {
        let Some(kind) = s(&q, "type").filter(|k| matches!(k.as_str(), "user" | "group" | "project")) else {
            continue;
        };
        let Some(who) = num(&q, "id").map(|n| n.to_string()).or_else(|| s(&q, "sid")) else {
            continue;
        };
        for (of, prop) in [("bytes", "quota"), ("objects", "objquota")] {
            if let Some(n) = num(&q, of).filter(|n| *n > 0) {
                sets.push(format!("{kind}{prop}@{who}={n}"));
            }
        }
    }
    let mut out: Vec<Cmd> = Vec::new();
    // (A few at a time: a server's home directories can have thousands.)
    for some in sets.chunks(100) {
        let mut a = vec!["zfs", "set"];
        a.extend(some.iter().map(String::as_str));
        a.push(here);
        out.push(Cmd::new(&a));
    }
    if let Some(c) = out.first_mut() {
        c.why = Some("the source's quotas for users, groups and projects, by number; now, so that the restore's own writes didn't count".into());
    }
    // (By themselves: a ZFS before 2.4 refuses them, and all that is set with
    // them.)
    let defaults = list("default_quotas");
    let defaults: Vec<String> = defaults
        .iter()
        .filter_map(|q| s(q, "property").filter(|p| p.starts_with("default")).zip(num(q, "value")))
        .map(|(p, n)| format!("{p}={n}"))
        .collect();
    if !defaults.is_empty() {
        let mut a = vec![here];
        a.extend(defaults.iter().map(String::as_str));
        out.push(Cmd::script(DEFAULTS, &a).warns().why("the source's default quotas (ZFS 2.4)"));
    }
    let mut allows: Vec<(bool, Cmd)> = Vec::new();
    for r in list("allow") {
        let (Some(scope), Some(perms)) = (s(&r, "scope"), s(&r, "permissions")) else {
            continue;
        };
        let mut a: Vec<String> = vec!["zfs".into(), "allow".into()];
        match scope.as_str() {
            "create" => a.push("-c".into()),
            "set" => {
                let Some(name) = s(&r, "name") else {
                    continue;
                };
                a.extend(["-s".into(), name]);
            }
            _ => {
                match scope.as_str() {
                    "local" => a.push("-l".into()),
                    "descendent" => a.push("-d".into()),
                    _ => {}
                }
                match (s(&r, "type").as_deref(), num(&r, "id")) {
                    (Some("everyone"), _) => a.push("-e".into()),
                    (Some("user"), Some(id)) => a.extend(["-u".into(), id.to_string()]),
                    (Some("group"), Some(id)) => a.extend(["-g".into(), id.to_string()]),
                    // (No number: the dump said so.)
                    _ => continue,
                }
            }
        }
        a.extend([perms, here.to_string()]);
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        allows.push((scope != "set", Cmd::new(&a)));
    }
    // A set of permissions before those that name it.
    allows.sort_by_key(|(later, _)| *later);
    if let Some((_, c)) = allows.first_mut() {
        c.why = Some("what the source's `zfs allow` let others do, by number".into());
    }
    out.extend(allows.into_iter().map(|(_, c)| c));
    out
}

/// What the source had mounted of ZFS (`Builder::mounted`).
pub(crate) struct Mounted {
    /// (Source, path) of each mount that a later one hid.
    hidden: std::collections::HashSet<(String, String)>,
    /// `Builder::legacy_sources`, and its paths by dataset.
    sources: Vec<(String, String)>,
    at: std::collections::HashMap<String, Vec<String>>,
}

impl Builder<'_> {
    fn illumos(&self) -> bool {
        self.fam == Some(Family::Illumos)
    }

    /// The source's boot environments, the booted ones too.
    fn source_bes(&self) -> Vec<BootEnv> {
        self.layout
            .v
            .get("storage")
            .map_or_else(Vec::new, |st| zfs_be::list_for(self.fam, st))
    }

    /// The dataset an illumos source was booted from (None elsewhere).
    pub(crate) fn illumos_root(&self) -> Option<String> {
        self.illumos()
            .then(|| self.layout.v.get("storage").and_then(zfs_be::illumos_root))
            .flatten()
    }

    /// An illumos source's BEs that aren't booted (none elsewhere).
    pub(crate) fn illumos_other_bes(&self) -> Vec<BootEnv> {
        if !self.illumos() {
            return Vec::new();
        }
        let mut bes = self.source_bes();
        bes.retain(BootEnv::inactive);
        bes
    }

    fn zfs_tools(&self) -> Value {
        self.layout
            .v
            .at(&["storage", "zfs", "tools"])
            .cloned()
            .unwrap_or(Value::Null)
    }

    fn dataset_mountpoint(&self, ds: &str) -> Option<String> {
        self.layout
            .arr(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .find(|d| s(d, "name").as_deref() == Some(ds))
            .and_then(|d| s(d, "mountpoint"))
    }

    /// The inactive BEs' datasets the dump has backup sources for: entries
    /// with no `from`, a zfs mount hint and a path under the family's
    /// directory (`zfs_be::be_dir`), by path.  Where it has none, and under
    /// --no-inactive-bes, the inactive BEs come back empty, as before.
    /// Worked out once, in `commands::build` (`Builder::be_mounts`).
    pub(crate) fn find_be_mounts(&self) -> Vec<BeMount> {
        let Some(dir) = zfs_be::be_dir(self.fam).filter(|_| !self.opts.no_inactive_bes) else {
            return Vec::new();
        };
        let mut out: Vec<BeMount> = self
            .layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .filter(|b| b.get("from").is_none_or(Value::is_null))
            .filter(|b| b.at(&["mount", "fstype"]).and_then(Value::as_str) == Some("zfs"))
            .filter_map(|b| {
                let path = s(b, "path")?;
                let ds = b
                    .at(&["mount", "device"])
                    .and_then(Value::as_str)?
                    .to_string();
                path.starts_with(&format!("{dir}/")).then(|| {
                    let legacy = self.dataset_mountpoint(&ds).as_deref() == Some("legacy");
                    BeMount {
                        path,
                        dataset: ds,
                        legacy,
                    }
                })
            })
            .collect();
        out.sort_by(|a, b| a.path.cmp(&b.path));
        if self.illumos() {
            // Only what the plan makes and keeps off the booted BE's mount
            // points: --pools can have left a BE's pool out.
            let mut bes = self.illumos_other_bes();
            bes.retain(|b| b.busy.is_none() && out.iter().any(|m| m.dataset == b.dataset));
            out.retain(|m| bes.iter().any(|b| b.holds(&m.dataset)));
        }
        out
    }

    /// The BEs restored through their sources (their root has one), once
    /// `find_be_mounts` has run (`Builder::restored_bes`).
    pub(crate) fn find_restored_bes(&self) -> Vec<BootEnv> {
        if self.be_mounts.is_empty() {
            return Vec::new();
        }
        self.source_bes()
            .into_iter()
            .filter(|b| b.inactive() && self.be_mounts.iter().any(|m| m.dataset == b.dataset))
            .collect()
    }

    /// The BEs restored through their sources (`Builder::be_restored`).
    pub(crate) fn restored_bes(&self) -> Vec<BootEnv> {
        self.be_restored.clone()
    }

    /// Whether DS is a dataset of a BE restored through its sources: the
    /// mount stage's ZFS loop leaves it to `be_mount_cmds`.
    pub(crate) fn in_restored_be(&self, ds: &str) -> bool {
        self.be_restored.iter().any(|b| b.holds(ds))
    }

    /// A `TrueNAS` pool whose bootfs isn't the BE the dump was made on: that
    /// BE has no backup source, and the mount stage would mount it as `/`
    /// with the booted one's files (`crate::zfs_be::bootfs_not_booted`).
    pub(crate) fn be_problems(&mut self) {
        if self.fam.is_some() {
            return;
        }
        for (bootfs, booted) in zfs_be::bootfs_not_booted(&zfs_be::list(&self.zfs_tools())) {
            self.problems.push(format!(
                "ZFS: the pool's bootfs is {bootfs}, but the dump was made on boot environment {booted}: the backup has no source for {bootfs}, and the restore would put {booted}'s files under {bootfs}'s name; boot {bootfs} (or make {booted} the bootfs) and dump again"
            ));
        }
    }

    /// The layout's ZFS names and paths, checked as LVM's, md's and LUKS'
    /// names are, before anything is wiped: a pool or dataset must have a
    /// name ZFS itself gives (never an option of zpool or zfs), and a
    /// dataset's mount point, a backup source's path or a volume's node no
    /// `..` part, which would lead out of the target, or from /dev/zvol to a
    /// disk of this system.  Mount points `none` and `legacy` are no paths.
    pub(crate) fn zfs_name_problems(&mut self) {
        let layout = self.layout;
        let unsafe_path = |p: &str| p.starts_with('/') && !safe_target_subpath(p);
        let bad_dataset = |n: &str| {
            format!(
                "ZFS dataset {n:?}: not a name ZFS gives a dataset (its pool's, then parts of A-Z a-z 0-9, blanks and - _ . : %, none empty, . or ..)"
            )
        };
        let mut out: Vec<String> = Vec::new();
        for p in layout.arr(&["storage", "zfs", "tools", "imported_pools"]) {
            let n = s(p, "name").unwrap_or_default();
            if !safe_pool_name(&n) {
                out.push(format!(
                    "ZFS pool {n:?}: not a name ZFS gives a pool (a letter first, then only A-Z a-z 0-9, blanks and - _ . :)"
                ));
            }
            let bootfs = p.at(&["properties", "bootfs"]).and_then(Value::as_str);
            if let Some(b) = bootfs
                .filter(|b| !matches!(*b, "" | "-"))
                .map(|b| self.bootfs_made(&n, b))
                .filter(|b| !safe_dataset_name(b))
            {
                out.push(bad_dataset(&b));
            }
        }
        for d in layout.arr(&["storage", "zfs", "tools", "datasets"]) {
            let n = s(d, "name").unwrap_or_default();
            if !safe_dataset_name(&n) {
                out.push(bad_dataset(&n));
            }
            // What zfs shows, and each `-o mountpoint=` word that the new
            // dataset gets (`ds_props`).
            let words = d
                .get("properties")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
                .map(|(k, v)| format!("{k}={}", v.get_str("value").unwrap_or_default()));
            let set = words.filter_map(|w| w.strip_prefix("mountpoint=").map(str::to_string));
            if let Some(mp) = s(d, "mountpoint")
                .into_iter()
                .chain(set)
                .find(|mp| unsafe_path(mp))
            {
                out.push(format!(
                    "ZFS dataset {n}: its mount point {mp:?} isn't a safe path under the target (it has a .. part): give it one without on the source (`zfs set mountpoint=`), then dump and back up again"
                ));
            }
        }
        for m in layout.arr(&["storage", "mounts"]) {
            let source = m.get_str("source").unwrap_or_default();
            let zfs = m.get_str("fstype") == Some("zfs") || source.starts_with("/dev/zvol/");
            if let Some(at) = m.get_str("target").filter(|at| zfs && unsafe_path(at)) {
                out.push(format!("{source:?} was mounted at {at:?}, which isn't a safe path under the target (it has a .. part)"));
            }
        }
        for b in layout.arr(&["storage", "backup_sources"]) {
            let mounted = b.at(&["mount", "fstype"]).and_then(Value::as_str);
            if b.get_str("fstype") != Some("zfs") && mounted != Some("zfs") {
                continue;
            }
            if let Some(p) = b.get_str("path").filter(|p| unsafe_path(p)) {
                out.push(format!(
                    "the backup source {p:?} (ZFS) isn't a safe mount path under the target"
                ));
            }
        }
        for m in self
            .be_mounts
            .iter()
            .filter(|m| !safe_dataset_name(&m.dataset))
        {
            out.push(bad_dataset(&m.dataset));
        }
        for l in layout
            .arr(&["storage", "disks"])
            .iter()
            .filter_map(|d| d.get_arr("links"))
            .flatten()
            .filter_map(Value::as_str)
            .filter(|l| l.starts_with("/dev/zvol/") && unsafe_path(l))
        {
            out.push(format!(
                "ZFS volume {l:?}: not a device under /dev/zvol (it has a .. part)"
            ));
        }
        for p in out {
            self.problem_once(p);
        }
    }

    /// The mount stage's mounts of the restored BEs: (path in the restored
    /// tree, command).  mount.zfs wants zfsutil for a dataset whose
    /// mountpoint isn't legacy, and refuses it for a legacy one; illumos'
    /// mount takes legacy ones only (zfsmount.rs does the rest).
    pub(crate) fn be_mount_cmds(&self) -> Vec<(String, Cmd)> {
        let t = self.opts.target.clone();
        let exe = self_exe();
        self.be_mounts
            .iter()
            .map(|m| {
                let dir = format!("{t}{}", m.path);
                let ds = self.zname(&m.dataset);
                let cmd = match (self.illumos(), m.legacy) {
                    (true, true) => Cmd::new(&["mount", "-F", "zfs", &ds, &dir]),
                    (true, false) => Cmd::new(&[exe.as_str(), "zfs-mount", &ds, &dir]),
                    (false, true) => Cmd::new(&["mount", "-t", "zfs", &ds, &dir]),
                    (false, false) => Cmd::new(&["mount", "-t", "zfs", "-o", "zfsutil", &ds, &dir]),
                };
                (
                    m.path.clone(),
                    cmd.why(format!(
                        "{}: an inactive boot environment's, restored from its backup source here",
                        m.dataset
                    )),
                )
            })
            .collect()
    }

    /// The restore stage's first steps on illumos: each restored BE's dataset
    /// mounted (zfs-mount: nothing to do where it is already, an error where
    /// it's mounted elsewhere), since the boot stage unmounts them, and a
    /// restore run again after it would put their files in the booted one.
    pub(crate) fn be_remount_cmds(&self) -> Vec<Cmd> {
        if !self.illumos() {
            return Vec::new();
        }
        let exe = self_exe();
        let mut out = Vec::new();
        for m in &self.be_mounts {
            let dir = format!("{}{}", self.opts.target, m.path);
            out.push(Cmd::new(&["mkdir", "-p", &dir]));
            out.push(Cmd::new(&[
                exe.as_str(),
                "zfs-mount",
                &self.zname(&m.dataset),
                &dir,
            ]));
        }
        if let Some(c) = out.first_mut() {
            c.why = Some("the inactive boot environments, mounted as the mount stage did: nothing to do unless the boot stage has unmounted them since".into());
        }
        out
    }

    /// The boot stage's first steps: the restored BEs unmounted, deepest
    /// first, then the mount points the mount stage made removed (rmdir:
    /// each is empty once its dataset is gone), up to the BE directory.  Both
    /// guarded, so a second run of the stage passes them.
    pub(crate) fn be_unmount_cmds(&self) -> Vec<Cmd> {
        let mounts = &self.be_mounts;
        let Some(be_dir) = zfs_be::be_dir(self.fam).filter(|_| !mounts.is_empty()) else {
            return Vec::new();
        };
        let t = self.opts.target.clone();
        let mut out = Vec::new();
        for m in mounts.iter().rev() {
            let script = if self.illumos() {
                self.illumos_be_unmount(m)
            } else {
                let d = shell_quote(&format!("{t}{}", m.path));
                format!("! mountpoint -q {d} || umount {d}")
            };
            // (stat: only illumos_be_unmount's warning.)
            out.push(Cmd::new(&["sh", "-c", &script]).may_lack(&["/usr/gnu/bin/stat"]));
        }
        // The BEs' roots' mount points and the directories above them.
        let mut dirs: Vec<String> = Vec::new();
        for m in mounts {
            let mut p = m.path.as_str();
            while p.len() > be_dir.len() {
                if !mounts
                    .iter()
                    .any(|o| o.path != p && p.starts_with(&format!("{}/", o.path)))
                    && !dirs.iter().any(|x| x == p)
                {
                    dirs.push(p.to_string());
                }
                p = p.rsplit_once('/').map_or("", |(a, _)| a);
            }
        }
        dirs.push(be_dir.to_string());
        dirs.sort_by(|a, b| {
            b.matches('/')
                .count()
                .cmp(&a.matches('/').count())
                .then(b.cmp(a))
        });
        if self.illumos() {
            for p in dirs {
                out.push(Cmd::new(&["sh", "-c", &self.illumos_be_rmdir(&p, be_dir)]));
            }
            out = out.into_iter().map(Cmd::warns).collect();
        } else {
            out.push(Cmd::new(&["sh", "-c", &linux_be_rmdirs(&t, be_dir, &dirs)]));
        }
        if let Some(c) = out.first_mut() {
            let above = be_dir.rsplit_once('/').map_or("", |(a, _)| a);
            c.why = Some(format!(
                "the inactive boot environments, restored: unmounted, and {t}{be_dir} removed, {t}{above}'s times kept"
            ));
        }
        out
    }

    /// The rmdir of an illumos BE's mount point P, or of `BE_DIR` above them.
    /// One that something is left in (a restore by hand with a boot
    /// environment not mounted) is a warning: the boot stage's own work
    /// doesn't depend on it, and a rerun would find the same.  /var/run is a
    /// directory of the restored tree (its tmpfs is the running system's):
    /// its times kept.
    fn illumos_be_rmdir(&self, p: &str, be_dir: &str) -> String {
        let t = &self.opts.target;
        let d = shell_quote(&format!("{t}{p}"));
        let warning = shell_quote(&format!(
            "warning: {t}{p} isn't empty, so it stays: files of a boot environment that wasn't mounted there are in the booted one's own /var/run"
        ));
        if p != be_dir {
            return format!("[ ! -d {d} ] || rmdir {d} || echo {warning} >&2");
        }
        let above = shell_quote(&format!(
            "{t}{}",
            be_dir.rsplit_once('/').map_or("", |(a, _)| a)
        ));
        let r = format!("{RUN_DIR}/runref");
        format!(
            "[ ! -d {d} ] || {{ touch -r {above} {r} && {{ rmdir {d} || echo {warning} >&2; }} && touch -r {r} {above} && rm -f {r}; }}"
        )
    }

    /// The directories right under M's mount point that the mount stage made
    /// for other datasets' mounts (BE/var's, for BE/var/log's).
    fn mount_points_made_in(&self, m: &BeMount) -> usize {
        let mut made: Vec<&str> = self
            .be_mounts
            .iter()
            .filter_map(|o| o.path.strip_prefix(&m.path)?.strip_prefix('/'))
            .map(|rest| rest.split('/').next().unwrap_or(rest))
            .collect();
        made.sort_unstable();
        made.dedup();
        made.len()
    }

    /// The unmount of an illumos BE's dataset M (there is no mountpoint(1)
    /// there), with a warning when it came back empty: a backup made without
    /// the mounts the dump's sources ask for has nothing for it, and mustn't
    /// pass as one.  Only while it's mounted, so that a second run of the
    /// stage doesn't say so of what it has unmounted.
    fn illumos_be_unmount(&self, m: &BeMount) -> String {
        let d = shell_quote(&format!("{}{}", self.opts.target, m.path));
        let ds = shell_quote(&self.zname(&m.dataset));
        let be = self.be_restored.iter().find(|b| b.holds(&m.dataset));
        let (filled, what) = match be {
            Some(b) if b.dataset != m.dataset => (
                not_empty(&d, self.mount_points_made_in(m)),
                format!(
                    "boot environment {}'s {}",
                    b.name,
                    &m.dataset[b.dataset.len() + 1..]
                ),
            ),
            _ => (
                format!("[ -e {d}/etc ]"),
                format!("boot environment {}", be.map_or("", |b| b.name.as_str())),
            ),
        };
        let warning = shell_quote(&format!(
            "warning: {what} came back empty: the backup holds nothing at {}",
            m.path
        ));
        format!(
            "! {} || {{ {filled} || echo {warning} >&2; umount {d}; }}",
            is_mounted(&ds)
        )
    }

    /// The bootfs format gives POOL, whose own was BOOTFS: on illumos, the
    /// booted BE where that is another of the pool (an activation awaiting
    /// its reboot), until the boot stage has seen the other's files.
    /// Elsewhere the booted root where the bootfs is another dataset the
    /// backup has no files for (`unbacked_bootfs`).
    pub(crate) fn bootfs_made(&self, pool: &str, bootfs: &str) -> String {
        if let Some((p, _, root)) = self.unbacked_bootfs() {
            if p == pool {
                return root;
            }
        }
        self.illumos_root()
            .filter(|r| r.split('/').next() == Some(pool))
            .unwrap_or_else(|| bootfs.to_string())
    }

    /// The ZFS dataset a Linux or FreeBSD source had mounted at `/` (from
    /// the mount table: the `mounted` column says yes of a BE mounted
    /// elsewhere too), if its mountpoint is `/`; None on illumos, which
    /// has its own (`illumos_root`).
    pub(crate) fn booted_zfs_root(&self) -> Option<String> {
        if self.illumos() {
            return None;
        }
        let root = self
            .layout
            .v
            .get("storage")
            .and_then(zfs_be::mounted_root)?;
        (self.dataset_mountpoint(&root).as_deref() == Some("/")).then_some(root)
    }

    /// Linux, FreeBSD: the booted root's pool whose bootfs is another
    /// dataset, one the backup has no files for (not restored through a
    /// backup source of its own): (pool, its bootfs, the booted root).
    /// Made so, the pool's bootfs would be an empty dataset and the
    /// machine wouldn't boot (audit zfs-1): the booted root is made it.
    pub(crate) fn unbacked_bootfs(&self) -> Option<(String, String, String)> {
        let root = self.booted_zfs_root()?;
        let (pool, bootfs) =
            zfs_be::bootfs_unbacked(&self.zfs_tools(), &root, &|b| self.in_restored_be(b))?;
        Some((pool, bootfs, root))
    }

    /// What `unbacked_bootfs` changes, said.
    pub(crate) fn unbacked_bootfs_note(&mut self) {
        let Some((pool, bootfs, root)) = self.unbacked_bootfs() else {
            return;
        };
        self.notes.push(format!(
            "ZFS pool {pool}: its bootfs {bootfs} isn't the booted root ({root}), and the backup has no files for it: the bootfs is set to the booted {root}, and {bootfs} comes back empty"
        ));
    }

    /// An illumos source's activation awaiting its reboot: (pool, its
    /// bootfs, the dataset it was booted from).
    fn pending(&self) -> Option<(String, String, String)> {
        let booted = self.illumos_root()?;
        let pool = booted.split('/').next().unwrap_or_default().to_string();
        let bootfs = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"])
            .iter()
            .find(|p| s(p, "name").as_deref() == Some(pool.as_str()))?
            .at(&["properties", "bootfs"])
            .and_then(Value::as_str)
            .filter(|b| !matches!(*b, "-" | "") && *b != booted)?
            .to_string();
        Some((pool, bootfs, booted))
    }

    /// The BE a pending activation's bootfs is, when it's restored.
    fn pending_restored(&self, bootfs: &str) -> Option<&BootEnv> {
        self.be_restored.iter().find(|b| b.dataset == bootfs)
    }

    /// The boot stage's first step where an activation was pending and its
    /// BE is restored: it's the pool's bootfs again, if its root and each
    /// of its other datasets have files (a backup made without the sources'
    /// mounts has none, and the machine wouldn't boot).  Before they're
    /// unmounted, so only while they're mounted, and once: a second run
    /// neither warns nor changes it.
    pub(crate) fn be_activate_cmds(&self) -> Vec<Cmd> {
        let Some((pool, bootfs, booted)) = self.pending() else {
            return Vec::new();
        };
        let Some(be) = self.pending_restored(&bootfs) else {
            return Vec::new();
        };
        let (qpool, qds) = (
            shell_quote(&self.zname(&pool)),
            shell_quote(&self.zname(&bootfs)),
        );
        let mut tests: Vec<String> = Vec::new();
        for m in self.be_mounts.iter().filter(|m| be.holds(&m.dataset)) {
            let d = shell_quote(&format!("{}{}", self.opts.target, m.path));
            if m.dataset == bootfs {
                tests.extend(BOOTABLE.iter().map(|f| format!("[ -e {d}/{f} ]")));
            } else {
                tests.push(is_mounted(&shell_quote(&self.zname(&m.dataset))));
                tests.push(not_empty(&d, self.mount_points_made_in(m)));
            }
        }
        let warning = shell_quote(&format!(
            "warning: boot environment {} ({bootfs}), activated on the source, didn't come back whole: the bootfs of pool {pool} stays {booted}",
            be.name
        ));
        let script = format!(
            "{} || exit 0; [ \"$(zpool get -H -o value bootfs {qpool})\" != {qds} ] || exit 0; if {}; then zpool set bootfs={qds} {qpool}; else echo {warning} >&2; fi",
            is_mounted(&qds),
            tests.join(" && ")
        );
        vec![Cmd::new(&["sh", "-c", &script]).warns().why(format!(
            "{bootfs} was activated on the source and not rebooted into: the bootfs again, if its files are there"
        ))]
    }

    /// Legacy-mountpoint datasets the source had mounted at a path that is
    /// a backup source (`TrueNAS`'s boot-pool/grub at /boot/grub), which `zfs
    /// mount` won't mount: with the system's mount, at that path.  HAVE are
    /// the paths something mounts already.
    ///
    /// The path is the mount's, not the dataset's name (`TrueNAS`'s
    /// .system/netdata-UUID at /var/db/system/netdata).  A dataset the
    /// source mounted at several paths (.system/cores, also at
    /// /var/lib/systemd/coredump) is mounted at the first only, with a
    /// note: its files are restored once, and the restored system mounts it
    /// again where it wants it.
    pub(crate) fn legacy_mounts(&mut self, have: &[String]) -> Vec<(String, Cmd)> {
        let t = self.opts.target.clone();
        let fs_flag = if self.illumos() { "-F" } else { "-t" };
        let mut out: Vec<(String, Cmd)> = Vec::new();
        let mut done: Vec<(String, String)> = Vec::new();
        for (path, ds) in self.legacy_sources().to_vec() {
            if path == "/" || !path.starts_with('/') {
                continue;
            }
            if self.dataset_mountpoint(&ds).as_deref() != Some("legacy")
                || have.contains(&path)
                || out.iter().any(|(p, _)| *p == path)
            {
                continue;
            }
            if done.iter().any(|(d, _)| *d == ds) {
                continue; // (an older dump lists it at each path: the second below)
            }
            let dir = format!("{t}{path}");
            out.push((
                path.clone(),
                Cmd::new(&["mount", fs_flag, "zfs", &self.zname(&ds), &dir]).why(format!(
                    "{ds}: mountpoint=legacy, mounted at {path} on the source"
                )),
            ));
            done.push((ds, path));
        }
        // Its other mounts on the source, as storage.mounts has them.
        for (ds, path) in &done {
            let mut also: Vec<String> = Vec::new();
            for m in self.layout.arr(&["storage", "mounts"]) {
                if s(m, "fstype").as_deref() == Some("zfs")
                    && s(m, "source").as_deref() == Some(ds.as_str())
                {
                    if let Some(tg) = s(m, "target").filter(|tg| tg != path && !also.contains(tg)) {
                        also.push(tg);
                    }
                }
            }
            if !also.is_empty() {
                self.notes.push(format!("ZFS dataset {ds} was also mounted at {} on the source: mounted at {path} only here (its files are restored once; the restored system mounts it again)", also.join(", ")));
            }
        }
        out
    }

    /// The ZFS volume whose UFS SPEC, /dev/zvol/VOLUME, is, where the dump has
    /// what it takes to make it again (`ufs`).
    pub(crate) fn zvol_ufs(&self, spec: &str) -> Option<String> {
        let all = self.layout.arr(&["storage", "zfs", "tools", "datasets"]);
        let own = spec.strip_prefix("/dev/zvol/");
        let is = |d: &&Value| {
            let named = |u: &Value| u.arr_at(&["names"]).iter().any(|n| n.as_str() == Some(spec));
            let ufs = d.get("ufs").filter(|u| !u.is_null());
            ufs.is_some_and(|u| own.is_some_and(|n| d.get_str("name") == Some(n)) || named(u))
        };
        all.iter().find(is).and_then(|d| s(d, "name"))
    }

    /// What becomes of the ZFS volume NAME (DS), which has a UFS.
    pub(crate) fn zvol_ufs_said(&self, ds: &Value, name: &str) -> String {
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let its = |i: &usize| {
            let spec = s(&mounts[*i], "source").unwrap_or_default();
            self.zvol_ufs(&spec).as_deref() == s(ds, "name").as_deref()
        };
        let its: Vec<usize> = (0..mounts.len()).filter(its).collect();
        // (As load/zfslost.rs has it, which refuses to erase one that is hidden.)
        if its.iter().any(|i| !crate::other::freebsd::is_covered(mounts, *i)) {
            format!("ZFS volume {name}: its UFS is made again on it, and gets its files back")
        } else if let Some(i) = its.last() {
            let (at, spec) = (s(&mounts[*i], "target").unwrap_or_default(), s(&mounts[*i], "source").unwrap_or_default());
            // (`zvol_mounts` mounts it then.)
            let instead = if self.was_hidden(&spec, &at) {
                String::new()
            } else {
                format!(", and what the backup has at {at}, the other mount's files, goes into it instead")
            };
            format!("ZFS volume {name}: its UFS is made again on it, but without its files: another mount hid it when the dump was made, so the backup has none of them{instead} (to have them, unmount what hides it, then dump and back up again)")
        } else {
            format!("ZFS volume {name}: its UFS is made again on it, but comes back empty: it wasn't mounted when the dump was made, so the backup has none of its files (to have them, mount it, then dump and back up again)")
        }
    }

    /// The UFSes on ZFS volumes the source had mounted, where it had them.
    pub(crate) fn zvol_mounts(&self) -> Vec<(String, Cmd)> {
        let t = &self.opts.target;
        let one = |m: &Value| {
            let (at, spec) = (s(m, "target")?, s(m, "source")?);
            let name = self.zvol_ufs(&spec).filter(|_| safe_target_subpath(&at) && !self.was_hidden(&spec, &at))?;
            let dev = format!("/dev/zvol/{}", self.zname(&name));
            Some((at.clone(), Cmd::new(&["mount", "-t", "ufs", &dev, &format!("{t}{at}")])))
        };
        self.layout.arr(&["storage", "mounts"]).iter().filter_map(one).collect()
    }

    /// Whether a later mount hid what the `FreeBSD` source had of SOURCE, a
    /// device or a dataset, at AT (`freebsd::hidden_mounts`): what the backup
    /// has there is the other's, so it isn't mounted there for the restore.
    pub(crate) fn was_hidden(&self, source: &str, at: &str) -> bool {
        self.mounted().hidden.contains(&(source.to_string(), at.to_string()))
    }

    /// Whether the source's OpenZFS meant attributes in directories by
    /// `xattr=on` of DS: 2.2 and older do; 2.3 and newer mean `sa` (2.3 even
    /// says "on" of a dataset set to `sa`, 2.4 says "sa").  The dump has no
    /// version, but the features that the source's ZFS knew, set or not:
    /// `longname` came with that change, both first in 2.3.0-rc1.  (Not
    /// `fast_dedup` or `raidz_expansion`: TrueNAS 24.10's 2.2.99 has them, and
    /// means directories.)  No features (none listed): not known, so false,
    /// and "on" stays "on".
    pub(crate) fn xattr_on_was_dir(&self, ds: &str) -> bool {
        let pool = ds.split('/').next().unwrap_or_default();
        let pools = self.layout.arr(&["storage", "zfs", "tools", "imported_pools"]);
        let features = pools
            .iter()
            .find(|p| p.get_str("name") == Some(pool))
            .and_then(|p| p.get("features")?.as_object());
        features.is_some_and(|f| !f.is_empty() && !f.iter().any(|(k, _)| k == "longname"))
    }

    /// The source's mounts but those of a disk left out: they cover nothing
    /// here, as the restore puts their files where they would be seen.
    pub(crate) fn mounts_here(&self) -> Vec<Value> {
        self.layout.arr(&["storage", "mounts"]).iter().filter(|m| self.is_here(m)).cloned().collect()
    }

    /// Whether M, one of the source's mounts, isn't of a disk left out.
    pub(crate) fn is_here(&self, m: &Value) -> bool {
        s(m, "device").is_none_or(|d| self.names.src_of_path(&d).is_some())
    }

    /// `Mounted`, worked out once: each dataset asks, and a server has
    /// thousands.
    fn mounted(&self) -> &Mounted {
        self.zfs_mounted.get_or_init(|| {
            let mut hidden = std::collections::HashSet::new();
            if self.fam == Some(crate::other::Family::FreeBsd) {
                for (m, _) in crate::other::freebsd::hidden_mounts(&self.mounts_here()) {
                    hidden.extend(s(m, "source").zip(s(m, "target")));
                }
            }
            let sources = self.zfs_sources(&hidden);
            let mut at: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
            for (p, ds) in &sources {
                at.entry(ds.clone()).or_default().push(p.clone());
            }
            Mounted { hidden, sources, at }
        })
    }

    /// (Path, dataset) of the ZFS file systems the backup has at the path
    /// the source had them mounted at: the dump's backup sources, or on
    /// `FreeBSD`, whose dump lists none, its mounts (fstab's `zroot/data
    /// /data zfs`, a jail's, one mounted by hand).  Not a mounted snapshot
    /// (`zroot/data@old`), which is no dataset to restore into.
    pub(crate) fn legacy_sources(&self) -> &[(String, String)] {
        &self.mounted().sources
    }

    fn zfs_sources(&self, hidden: &std::collections::HashSet<(String, String)>) -> Vec<(String, String)> {
        let of = |v: &Value, path: &str| Some((s(v, path)?, s(v, "source")?));
        let zfs = |v: &&Value| s(v, "fstype").as_deref() == Some("zfs");
        if self.fam == Some(crate::other::Family::FreeBsd) {
            let mounts = self.layout.arr(&["storage", "mounts"]);
            let seen = |(p, ds): &(String, String)| {
                safe_target_subpath(p) && !ds.contains('@') && !hidden.contains(&(ds.clone(), p.clone()))
            };
            return mounts.iter().filter(zfs).filter_map(|m| of(m, "target")).filter(seen).collect();
        }
        let sources = self.layout.arr(&["storage", "backup_sources"]);
        let from = |b: &&Value| b.get("from").is_some_and(|f| !f.is_null());
        sources.iter().filter(zfs).filter(from).filter_map(|b| of(b, "path")).collect()
    }

    /// Whether this layout's BEs come back filled (it has BE sources, or
    /// is `TrueNAS`'s): then the clones among their datasets are noted.
    fn be_restore(&self) -> bool {
        !self.be_mounts.is_empty()
            || self
                .layout
                .v
                .at(&["boot", "truenas"])
                .is_some_and(|v| !v.is_null())
    }

    /// A note for each BE some of whose datasets were clones: they come
    /// back as plain datasets, full copies, and no snapshot is remade.
    pub(crate) fn clone_notes(&mut self) {
        if !self.be_restore() {
            return;
        }
        let bes = self.source_bes();
        for be in &bes {
            // (illumos: one that comes back empty is no copy.)
            if self.illumos() && be.inactive() && !self.be_restored.contains(be) {
                continue;
            }
            let mut what: Vec<String> = Vec::new();
            let mut from: Vec<String> = Vec::new();
            let mut add = |rel: String, origin: &str| {
                what.push(rel);
                let ds = origin.split('@').next().unwrap_or(origin);
                let who = bes
                    .iter()
                    .find(|o| o.holds(ds))
                    .map_or_else(|| origin.to_string(), |o| format!("{}'s snapshots", o.name));
                if !from.contains(&who) {
                    from.push(who);
                }
            };
            if let Some(o) = &be.origin {
                add("its root".to_string(), o);
            }
            for c in &be.children {
                if let Some(o) = &c.origin {
                    add(c.dataset[be.dataset.len() + 1..].to_string(), o);
                }
            }
            if what == ["its root"] {
                // A BE that is a clone itself (ZFSBootMenu's void-6.12).
                self.notes.push(format!("ZFS: {} ({}) was a clone of {}; it comes back as a full copy (no snapshot is remade)", be.name, be.dataset, from.join(", ")));
            } else if !what.is_empty() {
                self.notes.push(format!("ZFS: {}'s datasets {} were clones of {}; they come back as full copies (no snapshot is remade)", be.name, what.join(", "), from.join(", ")));
            }
        }
    }

    /// What becomes of an illumos source's boot environments, beside the
    /// mount stage's note on each that comes back empty.
    pub(crate) fn illumos_be_notes(&mut self) {
        if !self.illumos() {
            return;
        }
        self.pending_note();
        self.copies_notes();
        for (ds, be) in zfs_be::zone_bes(&self.zfs_tools(), &self.source_bes()) {
            let of = be.map_or_else(String::new, |n| format!(" of boot environment {n}"));
            self.notes.push(format!(
                "zone boot environment {ds}{of} isn't in the backup: it comes back empty"
            ));
        }
    }

    fn pending_note(&mut self) {
        let Some((pool, bootfs, booted)) = self.pending() else {
            return;
        };
        let note = if self.pending_restored(&bootfs).is_some() {
            let bios = if self.layout.uefi() {
                ""
            } else {
                ", and installboot's boot blocks are the booted one's"
            };
            format!(
                "ZFS pool {pool}: its bootfs was {bootfs}, activated on the source and not rebooted into ({booted} was booted): the boot stage makes it the bootfs again once its files are seen to be there, so the restored machine boots it next, as the source would have{bios}; else the bootfs stays {booted}"
            )
        } else if self.opts.no_inactive_bes {
            format!(
                "ZFS pool {pool}: its bootfs {bootfs} isn't restored (--no-inactive-bes): the bootfs is set to the booted {booted}"
            )
        } else {
            format!(
                "ZFS pool {pool}: its bootfs {bootfs} isn't in the backup: the bootfs is set to the booted {booted}"
            )
        };
        self.notes.push(note);
    }

    /// The room the restored BEs take as full copies: a note when it's more
    /// than on the source, and a problem where they clearly don't fit (one
    /// archiver run writes them and `/`, so the booted BE's files would run
    /// out of room too).
    fn copies_notes(&mut self) {
        let bes = self.source_bes();
        let tools = self.zfs_tools();
        let mut pools: Vec<&str> = self.be_restored.iter().map(|b| b.pool.as_str()).collect();
        pools.dedup();
        let mut notes = Vec::new();
        for pool in pools {
            let restored: Vec<&BootEnv> = bes
                .iter()
                .filter(|b| b.pool == pool)
                .filter(|b| !b.inactive() || self.be_restored.contains(b))
                .collect();
            let Some(c) = copies(&tools, pool, &restored) else {
                continue;
            };
            if c.more > 0 && c.need > c.have {
                self.problems.push(format!(
                    "ZFS pool {pool}: the boot environments that aren't booted come back as full copies, and with them the pool needs about {}, of the {} it has; give --no-inactive-bes to restore without them (they come back empty), or destroy those not needed (beadm destroy), dump and back up again",
                    human(c.need),
                    human(c.have)
                ));
            } else if c.more > COPIES_NOTE {
                notes.push(format!(
                    "ZFS pool {pool}: the inactive boot environments come back as full copies: about {} more than on the source",
                    human(c.more)
                ));
            }
        }
        self.notes.extend(notes);
    }

    /// The restored illumos BEs' own zpool.cache names the source's pools:
    /// the root pool is imported by its label, but not another.
    pub(crate) fn illumos_data_pools_note(&mut self) {
        let root = self.illumos_root().unwrap_or_default();
        let root = root.split('/').next().unwrap_or_default();
        let others: Vec<String> = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"])
            .iter()
            .filter_map(|p| s(p, "name"))
            .filter(|n| n != root)
            .collect();
        if !self.be_restored.is_empty() && !others.is_empty() {
            self.notes.push(format!(
                "the restored boot environments keep the source's zpool.cache: after booting one, data pools ({}) may need `zpool import`",
                others.join(", ")
            ));
        }
    }

    /// illumos' restore globs, the first of all: what the backup has under
    /// the BE directory is restored only into the BEs mounted there.  A
    /// snapshot can have others (--no-inactive-bes, a pool --pools leaves
    /// out, an older dump's layout or one from before a `pkg update`, as a
    /// stick's copy may be), and their files would land in the booted one's
    /// /var/run.  A glob without `!` lets a path through again, and then
    /// every path must be let through by one: hence the `**`.
    pub(crate) fn be_globs(&self) -> Vec<String> {
        let Some(dir) = zfs_be::be_dir(self.fam).filter(|_| self.illumos()) else {
            return Vec::new();
        };
        let roots = self.be_mount_roots();
        if roots.is_empty() {
            return vec![format!("!{dir}/**"), format!("!{dir}")];
        }
        let mut out = vec!["**".to_string(), format!("!{dir}/**")];
        for r in roots {
            let r = super::shared::glob_literal(r);
            out.extend([r.clone(), format!("{r}/**")]);
        }
        out
    }

    /// The paths of `be_mounts` that aren't below another's.
    fn be_mount_roots(&self) -> Vec<&str> {
        let below = |p: &str, o: &str| p.strip_prefix(o).is_some_and(|r| r.starts_with('/'));
        self.be_mounts
            .iter()
            .map(|m| m.path.as_str())
            .filter(|p| !self.be_mounts.iter().any(|o| below(p, &o.path)))
            .collect()
    }

    /// The same for a restore by hand.
    pub(crate) fn be_by_hand_note(&self) -> Option<Cmd> {
        let dir = zfs_be::be_dir(self.fam).filter(|_| self.illumos())?;
        let roots = self.be_mount_roots();
        Some(Cmd::note(if roots.is_empty() {
            format!(
                "no --repo: leave out {dir} too (boot environments that aren't booted: none is mounted for the restore)"
            )
        } else {
            format!(
                "no --repo: of {dir}, restore only {} (mounted by the mount stage, unmounted by the boot stage), and only while mounted",
                roots.join(" and ")
            )
        }))
    }

    /// Where the source had the dataset DS mounted, when that isn't at its
    /// mountpoint MP: a jail's (its mountpoint is a path in the jail), a boot
    /// environment's by `bectl mount`, one mounted by hand.  Also a jailed
    /// one's at MP: `zfs mount` refuses those outside a jail.
    pub(crate) fn mounted_elsewhere(&self, ds: &Value, mp: &str) -> Option<String> {
        let name = s(ds, "name")?;
        let jailed = ds.at(&["properties", "jailed", "value"]).or_else(|| ds.at(&["properties", "zoned", "value"]));
        let jailed = jailed.and_then(Value::as_str) == Some("on");
        let at = self.mounted().at.get(&name)?;
        let first = at.iter().find(|p| *p == mp).or_else(|| at.first())?;
        (first.starts_with('/') && first != "/" && (jailed || first != mp)).then(|| first.clone())
    }

    /// The datasets whose readonly=on was held back, made read-only again:
    /// the last of the boot stage, before close exports the pools.
    pub(crate) fn readonly_sets(&self) -> Vec<Cmd> {
        let mut out: Vec<Cmd> = self
            .readonly_later
            .iter()
            .map(|ds| Cmd::new(&["zfs", "set", "readonly=on", ds]))
            .collect();
        if let Some(c) = out.first_mut() {
            c.why = Some("readonly=on as on the source, held back until now so that the restore and this stage could write".into());
        }
        out
    }

    /// Restore globs leaving out `.zfs` of each ZFS dataset the source had
    /// mounted with snapdir=visible (its own, or its nearest parent's): the
    /// directory is listed there like any other, so a backup of the running
    /// system has it, with a copy of the files for each snapshot, and a
    /// restore stopped at it, after the wipe: the target's is ZFS's own, and
    /// takes no directory.  Nothing else on ZFS can have that name there.
    pub(crate) fn snapdir_globs(&self) -> Vec<String> {
        let datasets = self.layout.arr(&["storage", "zfs", "tools", "datasets"]);
        let own = |n: &str| {
            let d = datasets.iter().find(|d| s(d, "name").as_deref() == Some(n))?;
            d.at(&["properties", "snapdir", "value"]).and_then(Value::as_str)
        };
        let visible = |ds: &str| {
            let up = std::iter::successors(Some(ds), |d| d.rsplit_once('/').map(|(up, _)| up));
            up.filter_map(own).next() == Some("visible")
        };
        let mut at: Vec<String> = Vec::new();
        for m in self.layout.arr(&["storage", "mounts"]) {
            if s(m, "fstype").as_deref() != Some("zfs") {
                continue;
            }
            if let (Some(p), Some(ds)) = (s(m, "target"), s(m, "source")) {
                if p.starts_with('/') && !at.contains(&p) && visible(&ds) {
                    at.push(p);
                }
            }
        }
        at.iter()
            .map(|p| super::shared::glob_literal(p.trim_end_matches('/')))
            .flat_map(|p| [format!("!{p}/.zfs/**"), format!("!{p}/.zfs")])
            .collect()
    }

    /// Restore globs leaving out the backup sources --pools left untouched
    /// (layout.rs `only_pools)`: the pools' datasets and everything else on
    /// their disks, which aren't made, so their files would land in the
    /// restored tree's own.
    pub(crate) fn left_out_pool_globs(&self) -> Vec<String> {
        self.layout
            .arr(&["storage", "zfs", "left_out_paths"])
            .iter()
            .filter_map(|p| {
                p.as_str().map(|p| {
                    format!(
                        "!{}/**",
                        super::shared::glob_literal(p.trim_end_matches('/'))
                    )
                })
            })
            .collect()
    }
}

/// The rmdirs of DIRS (load's own mount points for the inactive BEs, under
/// T, deepest first, `BE_DIR` last) on Linux, in one script that keeps the
/// restored T/run's times: removing `BE_DIR` changes /run's mtime, which
/// the restore set to the source's (stick-stacks.md N3; espdir.rs does the
/// same for `TREE_ESP_DIR`).  The first rmdir that fails stops it, with its
/// status, the times put back all the same.
fn linux_be_rmdirs(t: &str, be_dir: &str, dirs: &[String]) -> String {
    let parent = be_dir.rsplit_once('/').map_or("", |(a, _)| a);
    let run = shell_quote(&format!("{t}{parent}"));
    let rm: Vec<String> = dirs
        .iter()
        .map(|p| {
            let d = shell_quote(&format!("{t}{p}"));
            format!("{{ [ ! -d {d} ] || rmdir {d}; }}")
        })
        .collect();
    format!(
        "r=; if [ -d {run} ] && [ ! -L {run} ]; then r=$(mktemp) && touch -r {run} \"$r\" || {{ rm -f \"$r\"; exit 1; }}; fi; {}; s=$?; [ -z \"$r\" ] || {{ touch -c -r \"$r\" {run}; rm -f \"$r\"; }}; exit $s",
        rm.join(" && ")
    )
}
