//! The live tree (docs/design/bko-backup.md, Run steps 4 and 8; build step
//! BB5): the file systems a backup reads, bound read-only at `T/PATH` (T =
//! `/run/bko-backup/tree`) in the tool's own mount namespace, from the
//! dump's `storage.backup_sources`, and the checks that nothing on the
//! machine's disks is left out of it.  A port of bs1-backup's tree
//! (bs1-common `internal_mounts`, `mount_hints`, `check_coverage`,
//! `make_tree`, `drop_tree`; bs1-backup `unhinted_check`), widened:
//!
//! - `plan`: which sources make the tree (`sources.rs`), every file system
//!   and ZFS dataset of the recorded disks covered (`coverage.rs`), the
//!   target on none of them.  Pure, from the dump and the config.
//! - `others.rs`: every file system the system mounts, or fstab mounts
//!   without `nofail`, on an internal disk that isn't recorded is left out
//!   by setup, or refused (a disk added after setup: setup again).  From
//!   facts gathered on the machine (`facts.rs`).
//! - `blank.rs`: whether a partition with nothing recognised on it holds
//!   anything.
//! - `restorable.rs`: what the dump warns of, and what `bko-holt load`
//!   would refuse in it.
//! - `prepare.rs`: before the dump, automounted ESPs walked into (before
//!   the namespace: a private namespace sees no mount an automount makes
//!   after it) and Solus's ESP mounted by `clr-boot-manager mount-boot`
//!   (in the namespace: the system never sees it).
//! - `build.rs`: the tree itself, and its release.
//!
//! Everything is read live in this step (`live` in the capture table): the
//! snapshots are BB8's.  Nothing here writes to the machine's disks.

pub mod blank;
pub mod coverage;
pub mod others;
pub mod restorable;
pub mod sources;
pub mod stored;

#[cfg(target_os = "linux")]
pub mod build;
#[cfg(target_os = "linux")]
pub mod facts;
#[cfg(target_os = "linux")]
pub mod prepare;

use crate::config::{Config, LeftOut, LeftOutId, Target};
use crate::exit::{Exit, Stop};
use bko_holt::json::Value;

/// Where the tree is built, in the tool's namespace.
pub const TREE_DIR: &str = "/run/bko-backup/tree";
/// Where hint mounts and datasets nothing mounts are mounted before they
/// are bound into the tree (`HINT_DIR/N`).
pub const HINT_DIR: &str = "/run/bko-backup/hint";

/// A dump's mount hint: `mount -t FSTYPE -o OPTIONS DEVICE DIR`, or
/// `COMMAND` with its last word DIR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hint {
    pub device: String,
    pub fstype: String,
    pub options: String,
    pub command: Option<Vec<String>>,
}

/// Where an entry's files come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Origin {
    /// The running system's mount at FROM, bound.
    Live { from: String },
    /// The dump's mount hint, for a file system the system doesn't mount.
    Hint(Hint),
    /// A ZFS dataset nothing mounts (`canmount=on`, its key loaded),
    /// mounted read-only for the run (coverage.rs) when it isn't read
    /// from its snapshot (`snap::apply` makes it a `View` then).
    Unmounted(Hint),
    /// A source read from a read-only mount the run made of its snapshot
    /// (or of a live subvolume): snap/'s, put in by `snap::apply` (for a
    /// `Live` entry, or an `Unmounted` dataset read from its snapshot).
    View(View),
    /// Not a source: a nested btrfs subvolume, which a snapshot of its
    /// parent shows as an empty directory, bound at its path from its own
    /// snapshot's view (or its live subvolume's).
    Nested(View),
}

/// A read-only mount in the run's namespace that an entry is bound from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    /// Its mount point (`/run/bko-backup/snap/N`).
    pub at: String,
    /// The mount's root as the mount table gives it: the snapshot's path
    /// from its file system's top (`/.bko-backup-snap/STAMP/ID`), or a
    /// live subvolume's.
    pub root: String,
    /// A snapshot's (else a live subvolume's).
    pub snapshot: bool,
    /// The entry is a dataset nothing mounts (`Origin::Unmounted`, read
    /// from its snapshot): the running system shows the file system above
    /// at its path, so the tree refuses to hide what that has there.
    pub unmounted: bool,
}

/// One file system in the tree, at PATH.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub fstype: String,
    /// A device path or a ZFS dataset.
    pub source: String,
    /// Its device's kernel name, where the dump has it.
    pub device: Option<String>,
    pub subvol: Option<String>,
    pub origin: Origin,
}

/// What setup recorded that the tree's checks follow.
#[derive(Debug, Clone, Copy)]
pub struct Setup<'a> {
    pub left_out: &'a [LeftOut],
    /// The local target's file system UUID.
    pub target_uuid: Option<&'a str>,
}

impl<'a> Setup<'a> {
    pub fn of(c: &'a Config) -> Self {
        Setup {
            left_out: &c.left_out,
            target_uuid: match &c.target {
                Target::Local { uuid } => Some(uuid),
                Target::Rest { .. } => None,
            },
        }
    }

    /// Whether what an entry leaves out passes TEST.
    fn any_id(&self, test: impl Fn(&LeftOutId) -> bool) -> bool {
        self.left_out.iter().any(|l| test(&l.id))
    }

    /// Whether setup left out the file system with UUID U.
    pub fn left_out_uuid(&self, u: &str) -> bool {
        self.any_id(|id| matches!(id, LeftOutId::Uuid(x) if x.eq_ignore_ascii_case(u)))
    }

    /// The entries that name device D: by its UUID, its partition's PARTUUID,
    /// or for a ZFS vdev its pool's GUID (not where something else is on a
    /// device of that pool now: `old_pool`).
    pub fn naming<'d>(&self, d: &'d coverage::Dev) -> impl Iterator<Item = &'a LeftOut> + 'd
    where
        'a: 'd,
    {
        // autorewritten
        let is = |own: Option<&String>, u: &str| own.is_some_and(|x| x.eq_ignore_ascii_case(u));
        self.left_out.iter().filter(move |l| match &l.id {
            LeftOutId::Uuid(u) => is(d.uuid.as_ref(), u),
            LeftOutId::Partuuid(u) | LeftOutId::Held { partuuid: u, .. } => {
                is(d.partuuid.as_ref(), u)
            }
            LeftOutId::Pool { guid, .. } => {
                let vdev = d.fstype.as_deref() == Some("zfs_member") && !d.old_pool;
                vdev && is(d.uuid.as_ref(), guid)
            }
            LeftOutId::Dataset(_) => false,
        })
    }

    /// Whether setup left out what device D holds: an entry names it, and it
    /// is still what setup saw (`coverage::unlike`); or it is a ZFS volume
    /// of a dataset, or of a pool, that is left out.
    pub fn left_out_device(&self, d: &coverage::Dev) -> bool {
        let volume = d.volume.as_deref();
        let pool = d.pool.as_deref();
        self.naming(d).any(|l| coverage::unlike(l, d).is_none())
            || volume.is_some_and(|v| self.left_out_dataset(v))
            || pool.is_some_and(|guid| self.left_out_pool(guid))
    }

    /// Whether setup left out the ZFS pool with GUID G.
    pub fn left_out_pool(&self, g: &str) -> bool {
        self.any_id(|id| matches!(id, LeftOutId::Pool { guid, .. } if guid == g))
    }

    /// Whether setup left out dataset DS, or a dataset it is under.  (Not
    /// whether it left out DS's pool by its GUID: DS doesn't tell that.)
    pub fn left_out_dataset(&self, ds: &str) -> bool {
        let of = |x: &str| {
            ds.strip_prefix(x)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        self.any_id(|id| matches!(id, LeftOutId::Dataset(x) if of(x)))
    }

    /// Whether an entry names what ID names: a partition whatever is on it,
    /// two pools by their GUIDs.  Where one of the two is a dataset, which has
    /// no GUID, the pool goes by its name.
    pub fn left_out_id(&self, id: &LeftOutId) -> bool {
        // autorewritten
        match id {
            LeftOutId::Uuid(u) => self.left_out_uuid(u),
            LeftOutId::Partuuid(u) | LeftOutId::Held { partuuid: u, .. } => self.any_id(|e| {
                matches!(e, LeftOutId::Partuuid(x) | LeftOutId::Held { partuuid: x, .. }
                    if x.eq_ignore_ascii_case(u))
            }),
            LeftOutId::Dataset(ds) => {
                let pool = sources::pool_of(ds);
                self.left_out_dataset(ds)
                    || self.any_id(|e| matches!(e, LeftOutId::Pool { name, .. } if name == pool))
            }
            LeftOutId::Pool { name, guid } => {
                self.left_out_pool(guid) || self.left_out_dataset(name)
            }
        }
    }

    /// One line per left-out entry, said in every result (Run step 4).
    pub fn left_out_lines(&self) -> Vec<String> {
        self.left_out
            .iter()
            .map(|l| format!("{} is left out: a restore doesn't bring it back", l.shown()))
            .collect()
    }
}

/// The reasons a run is refused (exit 3), each with its code, kept in the
/// order found so all are said at once.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Refusals {
    pub list: Vec<(&'static str, String)>,
    /// Those of them setup can leave out.
    pub items: Vec<Item>,
}

/// Something on a recorded disk that no backup would have, and that setup
/// can leave out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: LeftOutId,
    /// Where it is mounted, or fstab has it.
    pub path: Option<String>,
    /// What it is and why it isn't in the backup.
    pub why: String,
}

impl Item {
    /// Whether answer entry E names it (a UUID in any case).
    pub fn named(&self, e: &str) -> bool {
        match &self.id {
            LeftOutId::Uuid(u) | LeftOutId::Partuuid(u) | LeftOutId::Held { partuuid: u, .. } => {
                e.eq_ignore_ascii_case(u)
            }
            LeftOutId::Dataset(name) => e == name,
            LeftOutId::Pool { name, guid } => e == name || e == guid,
        }
    }
}

impl Refusals {
    /// TEXT, unless it is said already, under whatever code.
    pub fn add(&mut self, code: &'static str, text: String) {
        if self.list.iter().all(|(_, t)| *t != text) {
            self.list.push((code, text));
        }
    }

    /// Something no backup would have: WHY, what puts it in one (TODO,
    /// empty when nothing does), and what setup leaves it out by, or why it
    /// can't.
    pub fn uncovered(
        &mut self,
        code: &'static str,
        why: String,
        todo: &str,
        way_out: Result<LeftOut, String>,
    ) {
        // autorewritten
        let (or, setup) = match way_out.as_ref().map(|l| &l.id) {
            Ok(LeftOutId::Partuuid(p) | LeftOutId::Held { partuuid: p, .. }) => {
                (", or ", format!("leave it out with setup (PARTUUID {p})"))
            }
            // The other names are in WHY.
            Ok(LeftOutId::Uuid(_) | LeftOutId::Dataset(_) | LeftOutId::Pool { .. }) => {
                (", or ", "leave it out with setup".to_string())
            }
            Err(no) => ("; ", format!("setup can't leave it out: {no}")),
        };
        let or = if todo.is_empty() { "" } else { or };
        self.add(code, format!("{why}: {todo}{or}{setup}"));
        if let Ok(LeftOut { id, path }) = way_out {
            if self.items.iter().all(|i| i.id != id) {
                self.items.push(Item { id, path, why });
            }
        }
    }

    /// Ok when there is none; else one Stop (exit 3) with the first's code
    /// and every reason.
    ///
    /// # Errors
    ///
    /// There are reasons.
    pub fn result(self) -> Result<(), Stop> {
        let Some((code, _)) = self.list.first() else {
            return Ok(());
        };
        let texts: Vec<&str> = self.list.iter().map(|(_, t)| t.as_str()).collect();
        Err(Stop::new(Exit::Refused, code, texts.join("\n")))
    }
}

/// The tree a run makes, and what is said of what isn't in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// Parents first.
    pub entries: Vec<Entry>,
    /// Lines for the run's result: sources not on the recorded disks, file
    /// systems and datasets left out by setup, datasets mounted for the run,
    /// the dump's warnings, and why a restore would be refused.
    pub said: Vec<String>,
}

/// The tree for LAYOUT (the dump made with one `--only-disk` per recorded
/// disk) and SETUP: its entries, and each check of Run step 4 that reads
/// only the dump.
///
/// # Errors
///
/// Refused (exit 3), every reason said: a source the backup can't read
/// (no `/` on the recorded disks, a source nothing mounts and no hint
/// mounts, a raw one), a file system on a recorded disk nothing mounts, or
/// at a mount point that isn't UTF-8, a pool there that isn't imported, a
/// dataset whose key isn't loaded or that nothing mounts and load wouldn't
/// either, the target on a recorded disk.  Bad layout: exit 1.
pub fn plan(layout: &Value, setup: &Setup<'_>) -> Result<Plan, Stop> {
    let Judged { plan, refused, .. } = judge(layout, setup)?;
    refused.result()?;
    Ok(plan)
}

/// `plan` for setup, which stops too on what a restore would be refused
/// for: no backup of the machine could be restored (but what a restore only
/// asks about, `restorable::ASKED`, is said).  A run on one already
/// set up says it only (`plan`), as its files are worth saving all the same.
///
/// # Errors
///
/// `plan`'s, and a layout load would refuse (exit 3).
pub fn plan_restorable(layout: &Value, setup: &Setup<'_>) -> Result<Plan, Stop> {
    // autorewritten
    let Judged {
        plan,
        mut refused,
        unrestorable,
    } = judge(layout, setup)?;
    let unrestorable = unrestorable.list.into_iter();
    refused
        .list
        .extend(unrestorable.filter(|(code, _)| *code != restorable::ASKED));
    refused.result()?;
    Ok(plan)
}

/// What `plan_restorable` refuses that setup can leave out, in the order
/// found.
///
/// # Errors
///
/// Bad layout: exit 1.
pub fn uncovered(layout: &Value, setup: &Setup<'_>) -> Result<Vec<Item>, Stop> {
    let j = judge(layout, setup)?;
    let mut items = j.refused.items;
    for i in j.unrestorable.items {
        if items.iter().all(|x| x.id != i.id) {
            items.push(i);
        }
    }
    Ok(items)
}

/// A layout's plan, and all there is against it.
struct Judged {
    plan: Plan,
    /// Why neither a run nor setup takes the layout.
    refused: Refusals,
    /// Why a restore of it would be refused, and what one would only ask
    /// about (`restorable::ASKED`): a run says both, setup stops on the first.
    unrestorable: Refusals,
}

/// Every check of LAYOUT, in the order its refusals are said; the first one's
/// code is the run's.
fn judge(layout: &Value, setup: &Setup<'_>) -> Result<Judged, Stop> {
    // autorewritten
    let srcs = sources::parse(layout).map_err(|e| Stop::new(Exit::Failed, "layout", e))?;
    let pools = sources::layout_pools(layout);
    let mut r = Refusals::default();
    let (mut entries, mut said) = sources::select(&srcs, &pools, &mut r);
    if entries.iter().all(|e| e.path != "/") {
        r.add(
            "no_root",
            "the dump's backup sources have no / on the recorded disks: the root file system must be on one (a system whose tree has no /, as Tiny Hat's, isn't backed up by this bko-backup)".into(),
        );
    }

    let devs = coverage::devices(layout);
    let out = coverage::Out::of(layout, &devs, setup);
    let dropped = drop_left_out(&mut entries, &out, &mut said, &mut r);
    coverage::target(&devs, setup, &mut r);
    coverage::filesystems(&devs, &entries, setup, &mut said, &mut r);
    coverage::unrecognised(&devs, &entries, setup, &mut said, &mut r);
    coverage::subvolumes(layout, setup, &mut said, &mut r);
    coverage::pools(layout, &devs, setup, &mut said, &mut r);

    // (A pool in a left-out container has no line of its own; a dataset left
    // out by name has one.)
    let mut datasets = coverage::datasets(layout);
    datasets.retain(|d| !out.dataset(&d.name) || setup.left_out_dataset(&d.name));
    let mut shut = coverage::shut_volumes(layout, &devs);
    shut.retain(|v| !out.dataset(v));
    coverage::zfs(
        &datasets,
        &shut,
        &mut entries,
        setup,
        &dropped,
        &mut said,
        &mut r,
    );
    // After `zfs`, which adds entries.
    coverage::named(&entries, &devs, &mut r);
    // Last: it is quiet about a device that has a refusal already.
    coverage::changed(&devs, setup, &mut r);

    said.extend(restorable::warnings(&stored::stored(layout, setup)));
    let unrestorable = restorable::refused(layout, &devs, setup);
    said.extend(unrestorable.list.iter().map(|(_, t)| t.clone()));
    Ok(Judged {
        plan: Plan { entries, said },
        refused: r,
        unrestorable,
    })
}

/// The entries setup left out (by their file system's device, or their
/// dataset or one it is under) taken out of ENTRIES, each said: they
/// aren't backed up, as the result's left-out lines say.  `/` stays (it
/// can't be left out; setup records its disk).  One the system has come to
/// use is refused, in R.  Returns the datasets taken out, which
/// `coverage::zfs` doesn't say again.
fn drop_left_out(
    entries: &mut Vec<Entry>,
    out: &coverage::Out<'_>,
    said: &mut Vec<String>,
    r: &mut Refusals,
) -> std::collections::BTreeSet<String> {
    // autorewritten
    // (Each entry but a dataset's has its device: `sources::on_recorded`.)
    let left_out = |e: &Entry| {
        e.path != "/" && out.mount(Some(&e.fstype), Some(&e.source), e.device.as_deref())
    };
    let (dropped, kept): (Vec<Entry>, _) = std::mem::take(entries).into_iter().partition(left_out);
    *entries = kept;
    for e in &dropped {
        let what = format!("{} ({} {})", e.path, e.fstype, e.source);
        if out.in_use(&e.path) {
            r.add(
                "uncovered",
                format!(
                    "{what} is in what setup left out, but the system uses it now: run setup again, to back it up"
                ),
            );
        }
        said.push(format!(
            "{what}: left out by setup: not in the backup, and a restore doesn't bring it back"
        ));
    }
    let datasets = dropped.into_iter().filter(|e| e.fstype == "zfs");
    datasets.map(|e| e.source).collect()
}

/// Whether P is a plain absolute path: `/`, or `/` and components that
/// are neither empty, `.` nor `..`, with no NUL and no `/` at its end.
pub fn path_ok(p: &str) -> bool {
    let plain = |c: &str| !matches!(c, "" | "." | "..");
    p == "/"
        || p.strip_prefix('/')
            .is_some_and(|rest| !rest.contains('\0') && rest.split('/').all(plain))
}

/// Whether P, a path from the mount table, fstab or the dump, is the one on
/// disk: a byte that isn't UTF-8 is U+FFFD in them (`ns::read_lossy`), and
/// P then names nothing, or something else.
pub fn exact(p: &str) -> bool {
    !p.contains(char::REPLACEMENT_CHARACTER)
}

/// P's components (none for `/`).
pub fn components(p: &str) -> Vec<&str> {
    p.split('/').filter(|c| !c.is_empty()).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // ---- layouts

    const DISKS: &[&str] = &["storage", "disks"];
    const PARTS: &[&str] = &["storage", "disks", "0", "partitions"];
    const DMS: &[&str] = &["storage", "dm_devices"];
    const VGS: &[&str] = &["storage", "lvm", "volume_groups"];
    const LABELS: &[&str] = &["storage", "zfs", "pools_from_labels"];
    const DATASETS: &[&str] = &["storage", "zfs", "tools", "datasets"];
    const SOURCES: &[&str] = &["storage", "backup_sources"];
    const MOUNTS: &[&str] = &["storage", "mounts"];
    const FSTAB: &[&str] = &["storage", "fstab"];

    /// The type of a Linux data partition.
    const DATA: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    const MD_1: &str = r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "md-1"}"#;

    fn json(text: &str) -> Value {
        bko_holt::json::parse(text).unwrap()
    }

    pub(crate) fn corpus(name: &str) -> Value {
        let p = format!(
            "{}/../holt/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        json(&std::fs::read_to_string(&p).unwrap())
    }

    /// Layout L's list AT.
    fn list<'a>(l: &'a mut Value, at: &[&str]) -> &'a mut Vec<Value> {
        l.at_mut(at).and_then(Value::as_array_mut).unwrap()
    }

    /// ITEMS (as the dump writes them) added to layout L's list AT.
    pub(crate) fn add(l: &mut Value, at: &[&str], items: &str) {
        let items = json(items);
        list(l, at).extend(items.as_array().unwrap().iter().cloned());
    }

    /// What has VALUE as its KEY taken out of L's list AT.
    fn take_out(l: &mut Value, at: &[&str], key: &str, value: &str) {
        list(l, at).retain(|e| e.get_str(key) != Some(value));
    }

    /// The first disk's partition N of TYPE, holding CONTENT, open as
    /// HOLDERS; its PARTUUID ends in N.  It lies before the disk's own
    /// partitions.
    pub(crate) fn part(n: u32, ty: &str, content: &str, holders: &str) -> String {
        format!(
            r#"{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "type": "{ty}",
                "uuid": "{}", "links": [], "size_bytes": 32768,
                "start_lba": {}, "sectors": 8,
                "holders": [{holders}], "mounted_at": [], "content": {content}}}"#,
            partuuid(n),
            8 * n
        )
    }

    /// The PARTUUID `part` gives partition N.
    fn partuuid(n: u32) -> String {
        format!("bc000000-0000-4000-8000-0000000000{n:02}")
    }

    fn fs(ty: &str, uuid: &str) -> String {
        format!(r#"{{"type": "{ty}", "usage": "filesystem", "uuid": "{uuid}"}}"#)
    }

    /// Label record of pool NAME with GUID on partition DEV, in STATE.
    fn label(name: &str, guid: &str, state: u32, dev: &str) -> String {
        format!(
            r#"{{"name": "{name}", "pool_guid": "{guid}", "state": {state}, "member_devices": ["{dev}"]}}"#
        )
    }

    /// The corpus's layout NAME with PARTS on its first disk too.
    fn with_parts(name: &str, parts: &[String]) -> Value {
        let mut l = corpus(name);
        add(&mut l, PARTS, &format!("[{}]", parts.join(",")));
        l
    }

    /// L with its device DEV (`/dev/DEV`) mounted at AT.
    fn mounted(l: &mut Value, dev: &str, ty: &str, at: &str) {
        // autorewritten
        for devs in [PARTS, DMS] {
            let devs = l.at_mut(devs).and_then(Value::as_array_mut);
            for d in devs.into_iter().flatten() {
                if d.get_str("name") == Some(dev) {
                    d.put("mounted_at", vec![Value::from(at)]);
                }
            }
        }
        let source = format!(
            r#"[{{"path": "{at}", "from": "{at}", "source": "/dev/{dev}", "device": "{dev}", "fstype": "{ty}", "subvol": null}}]"#
        );
        add(l, SOURCES, &source);
        let mount = format!(
            r#"[{{"target": "{at}", "source": "/dev/{dev}", "fstype": "{ty}", "device": "{dev}", "root": "/", "options": "rw"}}]"#
        );
        add(l, MOUNTS, &mount);
    }

    /// `mounted`, by the system: fstab has it.
    fn system_mounts(l: &mut Value, dev: &str, ty: &str, at: &str) {
        mounted(l, dev, ty, at);
        let line = format!(
            r#"[{{"spec": "/dev/{dev}", "file": "{at}", "type": "{ty}", "options": "defaults", "resolves_to": "{dev}"}}]"#
        );
        add(l, FSTAB, &line);
    }

    /// Elementary's swap (the LV dm-1) no longer in use.
    fn swap_off(l: &mut Value) {
        take_out(l, FSTAB, "resolves_to", "dm-1");
        take_out(l, &["storage", "swaps"], "device", "dm-1");
    }

    /// Gentoo's layout with a volume group vg1 on a disk of its own, vdb: its
    /// one LV has SEGMENT, SECOND is its other PV (or empty), and it is OPEN
    /// (as dm-9) or not.
    fn with_vg1(segment: &str, second: &str, open: bool) -> Value {
        // autorewritten
        let mut l = corpus("gentoo");
        let (holders, active) = if open {
            (r#"["dm-9"]"#, r#""dm-9""#)
        } else {
            ("[]", "null")
        };
        let disk = format!(
            r#"[{{"name": "vdb", "path": "/dev/vdb", "kind": "disk", "size_bytes": 8589934592, "logical_sector_size": 512,
                 "links": [], "holders": {holders}, "slaves": [], "mounted_at": [], "partition_table": null, "partitions": [],
                 "content": {{"type": "LVM2_member", "usage": "raid", "uuid": "{PV_ID}"}}}}]"#
        );
        add(&mut l, DISKS, &disk);
        let vg = format!(
            r#"[{{"name": "vg1", "id": "aaaaaa-0000-0000-0000-0000-0000-00000a", "extent_size_bytes": 4194304, "status": ["RESIZEABLE", "READ", "WRITE"], "seqno": 4,
                 "physical_volumes": [{{"name": "pv0", "id": "{PV_ID}", "device_hint": "/dev/vdb", {PV}, "device": "vdb"}}{second}],
                 "logical_volumes": [{{"name": "old", "id": "aaaaaa-0000-0000-0000-0000-0000-000009", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": 4194304,
                   "segments": [{{"start_extent": 0, "extent_count": 1, {segment}}}], "active_device": {active}}}]}}]"#
        );
        add(&mut l, VGS, &vg);
        if open {
            let lv = format!(
                r#"[{{"name": "dm-9", "path": "/dev/dm-9", "links": ["/dev/vg1/old"], "size_bytes": 4194304, "slaves": ["vdb"], "holders": [],
                     "mounted_at": [], "dm": {{"dm_name": "vg1-old", "target": "lvm", "vg": "vg1", "lv": "old"}}, "content": {}}}]"#,
                fs("ext4", "e-9")
            );
            add(&mut l, DMS, &lv);
        }
        l
    }

    /// The physical volume vdb is.
    const PV_ID: &str = "aaaaaa-0000-0000-0000-0000-0000-000001";
    const PV: &str = r#""dev_size_bytes": 8589934592, "pe_start_bytes": 1048576, "pe_count": 2047, "status": ["ALLOCATABLE"]"#;
    /// `with_vg1`'s SEGMENT of an LV that load can make.
    const ON_PV0: &str = r#""type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]"#;

    /// `with_vg1`'s SECOND, on a disk that is missing.
    fn missing_pv() -> String {
        format!(
            r#", {{"name": "pv1", "id": "aaaaaa-0000-0000-0000-0000-0000-000002", "device_hint": "/dev/vdc", {PV}, "device": null}}"#
        )
    }

    // ---- what setup left out

    const NONE: Setup<'static> = Setup {
        left_out: &[],
        target_uuid: None,
    };

    fn leaving_out(left_out: &[LeftOut]) -> Setup<'_> {
        Setup {
            left_out,
            target_uuid: None,
        }
    }

    fn left(ids: impl IntoIterator<Item = LeftOutId>) -> Vec<LeftOut> {
        let one = |id| LeftOut { id, path: None };
        ids.into_iter().map(one).collect()
    }

    fn left_at(id: LeftOutId, path: &str) -> LeftOut {
        LeftOut {
            id,
            path: Some(path.into()),
        }
    }

    fn by_uuid(u: &str) -> LeftOutId {
        LeftOutId::Uuid(u.into())
    }

    fn by_partuuid(p: &str) -> LeftOutId {
        LeftOutId::Partuuid(p.into())
    }

    fn held(partuuid: &str, holds: &str) -> LeftOutId {
        LeftOutId::Held {
            partuuid: partuuid.into(),
            holds: holds.into(),
        }
    }

    fn dataset(name: &str) -> LeftOutId {
        LeftOutId::Dataset(name.into())
    }

    fn pool(name: &str, guid: &str) -> LeftOutId {
        LeftOutId::Pool {
            name: name.into(),
            guid: guid.into(),
        }
    }

    /// What setup would write for all of L that no backup has.
    pub(crate) fn leave_all_out(l: &Value) -> Vec<LeftOut> {
        let one = |i: Item| LeftOut {
            id: i.id,
            path: i.path,
        };
        uncovered(l, &NONE).unwrap().into_iter().map(one).collect()
    }

    // ---- what the checks give

    /// What setup asks about in L, by name.
    fn asked(l: &Value) -> Vec<LeftOutId> {
        let items = uncovered(l, &NONE).unwrap().into_iter();
        items.map(|i| i.id).collect()
    }

    /// The tree of the corpus's layout NAME.
    fn tree(name: &str) -> Vec<Entry> {
        plan(&corpus(name), &NONE).unwrap().entries
    }

    /// Why a run of L is refused, with CODE.
    #[track_caller]
    fn refusal(l: &Value, setup: &Setup<'_>, code: &str) -> String {
        let s = plan(l, setup).unwrap_err();
        assert_eq!((s.exit, s.code), (Exit::Refused, code), "{}", s.text);
        s.text
    }

    #[track_caller]
    fn assert_starts(t: &str, with: &str) {
        assert!(t.starts_with(with), "{t:?} doesn't start with {with:?}");
    }

    #[track_caller]
    fn assert_ends(t: &str, with: &str) {
        assert!(t.ends_with(with), "{t:?} doesn't end with {with:?}");
    }

    #[track_caller]
    fn assert_has(t: &str, what: &str) {
        assert!(t.contains(what), "{t:?} doesn't have {what:?}");
    }

    /// P's entries: path, source, and how each is read.
    fn shown(p: &Plan) -> Vec<String> {
        // autorewritten
        let one = |e: &Entry| {
            let how = match &e.origin {
                Origin::Live { from } if *from == e.path => "live",
                Origin::Live { .. } => "moved",
                Origin::Hint(_) => "hint",
                Origin::Unmounted(_) => "unmounted",
                Origin::View(_) => "view",
                Origin::Nested(_) => "nested",
            };
            format!("{} {} {how}", e.path, e.source)
        };
        p.entries.iter().map(one).collect()
    }

    /// L's device DEV, as layout L has it.
    fn device<'a>(l: &'a Value, dev: &str) -> &'a Value {
        let mut devs = coverage::each(l).into_iter().map(|(d, _)| d);
        devs.find(|d| d.get_str("name") == Some(dev)).unwrap()
    }

    /// L's device mounted at PATH.
    fn device_at(l: &Value, path: &str) -> coverage::Dev {
        let mut devs = coverage::devices(l).into_iter();
        devs.find(|d| d.mounted_at.iter().any(|at| at == path))
            .unwrap()
    }

    // ---- the types' own questions, and paths

    #[test]
    fn paths() {
        // autorewritten
        for p in [
            "/",
            "/a",
            "/a b/c",
            "/.bko-holt",
            "/...",
            "/a\nb",
            "/caf\u{fffd}",
        ] {
            assert!(path_ok(p), "{p:?}");
        }
        for p in [
            "", "a", "a/b", "//", "/a/", "//a", "/a//b", "/.", "/a/./b", "/a/..", "/../a", "/\0",
            "/a\0b",
        ] {
            assert!(!path_ok(p), "{p:?}");
        }
        assert!(exact("/") && exact("/café\0") && exact(""));
        assert!(!exact("/caf\u{fffd}") && !exact("\u{fffd}/a"));
        for p in ["", "/", "//"] {
            assert!(components(p).is_empty(), "{p:?}");
        }
        assert_eq!(components("/a/b"), ["a", "b"]);
        assert_eq!(components("a//./../b/"), ["a", ".", "..", "b"]);
    }

    #[test]
    fn setup_of_a_config() {
        let mut c = Config::parse(&crate::config::tests::minimal()).unwrap();
        c.left_out = left([by_uuid("U-1")]);
        c.target = Target::Local { uuid: "T-1".into() };
        assert_eq!(Setup::of(&c).left_out, c.left_out);
        assert_eq!(Setup::of(&c).target_uuid, Some("T-1"));
        c.target = Target::Rest { url: "T-1".into() };
        assert_eq!(Setup::of(&c).target_uuid, None);
    }

    #[test]
    fn setup_matches() {
        // autorewritten
        let mut lo = left([by_uuid("AB-CD"), dataset("tank/a"), pool("old", "7f")]);
        lo[0].path = Some("/srv".into());
        let s = leaving_out(&lo);
        assert!(s.left_out_uuid("ab-cd") && s.left_out_uuid("AB-CD"));
        assert!(!s.left_out_uuid("ab") && !s.left_out_uuid("7f"));
        for ds in ["tank/a", "tank/a/b", "tank/a/b@s"] {
            assert!(s.left_out_dataset(ds), "{ds}");
        }
        // (`old` is left out as a pool, which `left_out_id` asks about.)
        for ds in ["tank/ab", "tank", "tank/a@s", "TANK/A", "", "old", "old/x"] {
            assert!(!s.left_out_dataset(ds), "{ds}");
        }
        assert!(s.left_out_pool("7f"));
        assert!(!s.left_out_pool("7F") && !s.left_out_pool("old") && !s.left_out_pool(""));
        assert_eq!(
            s.left_out_lines(),
            [
                "the file system with UUID AB-CD (/srv) is left out: a restore doesn't bring it back",
                "ZFS dataset tank/a is left out: a restore doesn't bring it back",
                "ZFS pool old is left out: a restore doesn't bring it back",
            ]
        );
    }

    /// Which entries name a device, in setup's order, and whether one still
    /// covers it.
    #[test]
    fn the_entries_of_a_device() {
        // autorewritten
        let dev = |ty: &str, uuid: &str, partuuid: &str| coverage::Dev {
            fstype: Some(ty.into()),
            uuid: Some(uuid.into()),
            partuuid: Some(partuuid.into()),
            ..coverage::Dev::default()
        };
        let lo = left([
            held("p-1", "xfs x-1"),
            by_partuuid("P-1"),
            pool("tank", "7f"),
            by_uuid("7F"),
            dataset("tank"),
            by_uuid(""),
            by_partuuid(""),
            held("P-1", "ext4 7f"),
        ]);
        let named = |d: &coverage::Dev| -> Vec<usize> {
            let at = |l: &LeftOut| lo.iter().position(|x| std::ptr::eq(x, l)).unwrap();
            leaving_out(&lo).naming(d).map(at).collect()
        };
        assert_eq!(named(&dev("ext4", "7f", "p-1")), [0, 1, 3, 7]);
        // A pool is its vdevs', until something else is on one.
        let vdev = dev("zfs_member", "7F", "p-2");
        assert_eq!(named(&vdev), [2, 3]);
        let old_pool = coverage::Dev {
            old_pool: true,
            ..vdev
        };
        assert_eq!(named(&old_pool), [3]);
        // One without a UUID or PARTUUID has no name, whatever volume it is.
        let volume = |ds: &str, pool: &str| coverage::Dev {
            volume: Some(ds.into()),
            pool: Some(pool.into()),
            // (Which would take a named one back into the backup.)
            needed: Some("the system has it at /home".into()),
            ..coverage::Dev::default()
        };
        assert!(named(&volume("tank", "7f")).is_empty());

        let covers = |id: LeftOutId, d: &coverage::Dev| leaving_out(&left([id])).left_out_device(d);
        // The first entry is of what it held once, the last of what it holds.
        let ext4 = dev("ext4", "7f", "p-1");
        assert!(!covers(held("p-1", "xfs x-1"), &ext4) && !covers(by_partuuid("p-1"), &ext4));
        assert!(covers(held("p-1", "ext4 7f"), &ext4) && leaving_out(&lo).left_out_device(&ext4));
        // A volume goes with its dataset, or its pool.
        assert!(covers(dataset("tank"), &volume("tank/vm", "7f")));
        assert!(!covers(dataset("tank/v"), &volume("tank/vm", "7f")));
        assert!(covers(pool("other", "7f"), &volume("tank/vm", "7f")));
        assert!(!covers(pool("tank", "7F"), &volume("tank/vm", "7f")));
        assert!(!NONE.left_out_device(&volume("tank/vm", "7f")));
    }

    /// Whether an entry names what another ID does, each kind with each.
    #[test]
    fn the_entries_of_an_id() {
        // autorewritten
        let ids = [
            ("uuid", by_uuid("P-1")),
            ("partuuid", by_partuuid("P-1")),
            ("held", held("P-1", "ext4 e-1")),
            ("tank", dataset("tank")),
            ("tank/a", dataset("tank/a")),
            ("tank@s", dataset("tank@s")),
            ("tank2", dataset("tank2")),
            ("pool", pool("tank", "7f")),
            ("pool 7F", pool("tank", "7F")),
            ("pool no GUID", pool("tank", "")),
            ("pool renamed", pool("old", "7f")),
        ];
        for (entry, names) in [
            (by_uuid("p-1"), &["uuid"][..]),
            (by_uuid("p-2"), &[]),
            // A partition, whatever is on it.
            (by_partuuid("p-1"), &["partuuid", "held"]),
            (held("p-1", "xfs x-1"), &["partuuid", "held"]),
            // A dataset has no GUID: it is its pool's name that counts.
            (
                dataset("tank"),
                &["tank", "tank/a", "pool", "pool 7F", "pool no GUID"],
            ),
            (dataset("tank/a"), &["tank/a"]),
            (
                pool("tank", "7f"),
                &["tank", "tank/a", "tank@s", "pool", "pool renamed"],
            ),
            (
                pool("tank", ""),
                &["tank", "tank/a", "tank@s", "pool no GUID"],
            ),
            (pool("x", ""), &["pool no GUID"]),
        ] {
            let lo = left([entry]);
            let named = ids
                .iter()
                .filter(|(_, id)| leaving_out(&lo).left_out_id(id));
            let named: Vec<&str> = named.map(|(n, _)| *n).collect();
            assert_eq!(named, names, "{lo:?}");
        }
    }

    #[test]
    fn the_answers_that_name_an_item() {
        // autorewritten
        for (id, yes, no) in [
            (by_uuid("aB-1"), &["Ab-1", "aB-1"][..], &["aB", ""][..]),
            (by_partuuid("aB-1"), &["Ab-1"], &["aB-11"]),
            (held("aB-1", "ext4 e-1"), &["Ab-1"], &["ext4 e-1", "e-1"]),
            (dataset("tank/a"), &["tank/a"], &["TANK/A", "tank", "a"]),
            (pool("tank", "7f"), &["tank", "7f"], &["Tank", "7F", ""]),
        ] {
            let item = Item {
                id,
                path: Some("/srv".into()),
                why: "why".into(),
            };
            for (answers, named) in [(yes, true), (no, false)] {
                for a in answers {
                    assert_eq!(item.named(a), named, "{a:?} of {item:?}");
                }
            }
        }
    }

    #[test]
    fn refusals_all_said() {
        // autorewritten
        let mut r = Refusals::default();
        assert!(r.clone().result().is_ok());
        r.add("a", "one".into());
        r.add("b", "two".into());
        r.add("c", "one".into());
        assert_eq!(r.list, [("a", "one".into()), ("b", "two".into())]);
        let s = r.result().unwrap_err();
        assert_eq!(
            (s.exit, s.code, s.text.as_str()),
            (Exit::Refused, "a", "one\ntwo")
        );
    }

    /// What puts it in the backup, and what setup can do: each may be missing.
    #[test]
    fn what_an_uncovered_one_is_refused_with() {
        // autorewritten
        let out = |id| Ok(LeftOut { id, path: None });
        for (todo, way_out, text) in [
            (
                "mount it",
                out(by_uuid("u")),
                "why: mount it, or leave it out with setup",
            ),
            ("", out(by_uuid("u")), "why: leave it out with setup"),
            (
                "mount it",
                Err("no name".to_string()),
                "why: mount it; setup can't leave it out: no name",
            ),
            (
                "",
                Err("no name".to_string()),
                "why: setup can't leave it out: no name",
            ),
            // Only a PARTUUID isn't in what is said of it.
            (
                "",
                out(by_partuuid("p")),
                "why: leave it out with setup (PARTUUID p)",
            ),
            (
                "mount it",
                out(held("p", "ext4 e-1")),
                "why: mount it, or leave it out with setup (PARTUUID p)",
            ),
            ("", out(dataset("tank/a")), "why: leave it out with setup"),
            ("", out(pool("tank", "7")), "why: leave it out with setup"),
        ] {
            let mut r = Refusals::default();
            let id = way_out.as_ref().ok().map(|l| l.id.clone());
            r.uncovered("code", "why".into(), todo, way_out);
            assert_eq!(r.list, [("code", text.to_string())]);
            let items: Vec<_> = r.items.iter().map(|i| (&i.id, i.why.as_str())).collect();
            assert_eq!(items, id.iter().map(|id| (id, "why")).collect::<Vec<_>>());
        }
    }

    /// A text is said once and an item asked about once, each by itself.
    #[test]
    fn uncovered_ones_said_and_asked_once() {
        // autorewritten
        let mut r = Refusals::default();
        for (why, id, path) in [
            ("one", by_uuid("u"), "/first"),
            // The same text of another; another text of the same.
            ("one", by_uuid("U"), "/second"),
            ("two", by_uuid("u"), "/third"),
            ("three", held("p", "ext4 e-1"), "/a"),
            ("three", held("p", "ext4 e-2"), "/b"),
        ] {
            r.uncovered("code", why.into(), "", Ok(left_at(id, path)));
        }
        let texts: Vec<&str> = r.list.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(
            texts,
            [
                "one: leave it out with setup",
                "two: leave it out with setup",
                "three: leave it out with setup (PARTUUID p)"
            ]
        );
        let item = |id, path: &str, why: &str| Item {
            id,
            path: Some(path.into()),
            why: why.into(),
        };
        assert_eq!(
            r.items,
            [
                item(by_uuid("u"), "/first", "one"),
                item(by_uuid("U"), "/second", "one"),
                item(held("p", "ext4 e-1"), "/a", "three"),
                item(held("p", "ext4 e-2"), "/b", "three"),
            ]
        );
        // The texts refuse a run, not what there is to ask about.
        r.list.clear();
        assert_eq!(r.result(), Ok(()));
    }

    // ---- plans of whole layouts

    #[test]
    fn a_layout_without_sources() {
        let l = json(r#"{"storage": {"disks": []}}"#);
        let text = sources::parse(&l).unwrap_err();
        let bad = Stop::new(Exit::Failed, "layout", text);
        assert_eq!(plan(&l, &NONE), Err(bad.clone()));
        assert_eq!(plan_restorable(&l, &NONE), Err(bad.clone()));
        assert_eq!(uncovered(&l, &NONE), Err(bad));
    }

    #[test]
    fn corpus_trees() {
        // autorewritten
        let p = plan(&corpus("void-zbm-enc"), &NONE).unwrap();
        assert_eq!(
            shown(&p),
            [
                "/ zroot/ROOT/void live",
                "/boot/efi /dev/vda1 live",
                "/home zroot/home live",
                "/run/bko-be/void-6.18 zroot/ROOT/void-6.18 hint",
            ]
        );
        assert!(p.said.is_empty());
        assert_eq!(tree("solus49").len(), 2);
        assert_eq!(tree("bs1-ubuntu2610-zfsenc").len(), 18);
        // No / (Tiny Hat): refused, as Ubuntu Core is (special.rs first).
        let t = refusal(&corpus("tinyhat64"), &NONE, "no_root");
        assert_starts(
            &t,
            "the dump's backup sources have no / on the recorded disks: the root file system must be on one (a system whose tree has no /, as Tiny Hat's, isn't backed up by this bko-backup)",
        );
        // Proxmox's ESPs, which nothing mounts (special.rs refuses it first).
        let t = refusal(&corpus("proxmox9-mirror"), &NONE, "uncovered");
        assert_eq!(t.lines().count(), 2, "{t}");
    }

    /// Every Linux system of the corpus that isn't refused in v1 plans, and
    /// nothing is said of it but the dump's warnings: load takes each.
    #[test]
    fn corpus_linux_plans() {
        // autorewritten
        let dir = format!("{}/../holt/tests/corpus", env!("CARGO_MANIFEST_DIR"));
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            let p = format!("{dir}/{name}/src.json");
            let Ok(t) = std::fs::read_to_string(&p) else {
                continue;
            };
            let mut l = json(&t);
            if l.at(SOURCES).is_none() {
                continue;
            }
            // Setup's dump keeps no LUKS2 header, as this machine has none
            // of the file's.
            l.at_mut(&["storage"])
                .unwrap()
                .put("luks_headers", Value::Arr(Vec::new()));
            // Refused in v1 before the plan (special.rs), or not Linux.
            let refused = match name.as_str() {
                "gnomeos51" | "gnomeos51-tpm" | "qubes43" => Some("raw_source"),
                "oi2610" | "omnios60" | "omnios60-mirror" => Some("layout"),
                "proxmox9" | "proxmox9-mirror" | "truenas25" => Some("uncovered"),
                "tinyhat64" | "uc24" | "uc24-fde" => Some("no_root"),
                _ => None,
            };
            match (plan_restorable(&l, &NONE), refused) {
                (Ok(p), None) => assert_eq!(p.said, restorable::warnings(&l), "{name}"),
                (Err(s), Some(code)) => assert_eq!(s.code, code, "{name}: {}", s.text),
                (Ok(_), Some(code)) => panic!("{name}: planned, not refused ({code})"),
                (Err(s), None) => panic!("{name}: {} {}", s.code, s.text),
            }
        }
    }

    /// Refusals of seven kinds (no `/`, a left-out dataset in use, the target,
    /// a file system, a locked dataset, a mount point that isn't UTF-8, a
    /// left-out partition with something new on it): all are said, in the
    /// order of the checks, and the first gives the code.
    #[test]
    fn every_refusal_in_order() {
        // autorewritten
        let parts = [
            part(21, DATA, &fs("ext4", "e-1"), ""),
            part(22, DATA, &fs("ext4", "e-2"), ""),
        ];
        let mut l = with_parts("void-zbm-enc", &parts);
        let esp = device_at(&l, "/boot/efi").uuid.unwrap();
        system_mounts(&mut l, "vda22", "ext4", "/srv");
        add(
            &mut l,
            DATASETS,
            r#"[{"name": "zroot/locked", "type": "filesystem", "mountpoint": "/locked", "canmount": "on", "mounted": "no", "keystatus": "unavailable", "encryption": "aes-256-gcm", "encryptionroot": "zroot/locked"},
                {"name": "zroot/cafe", "type": "filesystem", "mountpoint": "/caf\ufffd", "canmount": "on", "mounted": "no", "keystatus": "available"}]"#,
        );
        // (Nothing was on vda22 when setup left it out.)
        let lo = left([dataset("zroot/home"), by_partuuid(&partuuid(22))]);
        let setup = Setup {
            left_out: &lo,
            target_uuid: Some(&esp),
        };
        let checks = [
            (
                "uncovered",
                "/home (zfs zroot/home) is in what setup left out, but the system uses it now: run setup again, to back it up",
            ),
            ("target_recorded", "the backup drive's file system (UUID "),
            ("uncovered", "vda21 (ext4, UUID e-1) is on a recorded disk"),
            ("zfs_key", "ZFS dataset zroot/locked (/locked) is encrypted"),
            (
                "uncovered",
                "zroot/cafe (zfs): its mount point /caf\u{fffd} isn't UTF-8",
            ),
            (
                "uncovered",
                "vda22 (ext4, UUID e-2) isn't what setup left out as PARTUUID",
            ),
        ];
        let in_order = |t: &str, begins: &[&str]| {
            assert_eq!(t.lines().count(), begins.len(), "{t}");
            t.lines()
                .zip(begins)
                .for_each(|(line, b)| assert_starts(line, b));
        };
        let texts = checks.map(|(_, begins)| begins);
        in_order(&refusal(&l, &setup, checks[0].0), &texts);
        // Without the first, the next one's code.
        let seen = [left_at(dataset("zroot/home"), "/home"), lo[1].clone()];
        let setup = Setup {
            left_out: &seen,
            ..setup
        };
        in_order(&refusal(&l, &setup, checks[1].0), &texts[1..]);
        // Before all of them, no `/`.
        take_out(&mut l, SOURCES, "path", "/");
        let t = refusal(&l, &setup, "no_root");
        assert_starts(&t, "the dump's backup sources have no / on the recorded");
        assert_starts(t.lines().nth(1).unwrap(), texts[1]);
    }

    // ---- what is left out

    /// QA 22: what is on a recorded disk and in no backup has a name that
    /// lasts to leave it out by: its UUID, or its partition's PARTUUID when
    /// another device has that UUID too.  With all of it left out the rest
    /// plans, and each is said.
    #[test]
    fn what_no_backup_has_can_be_left_out() {
        // autorewritten
        let root = device_at(&corpus("debian13-4kn"), "/").uuid.unwrap();
        let md_2 = MD_1.replace("md-1", "md-2");
        let l = with_parts(
            "debian13-4kn",
            &[
                part(21, DATA, &fs("ntfs", "01D8"), ""),
                // A copy of the root, and two of one another.
                part(22, DATA, &fs("ext4", &root), ""),
                part(23, DATA, &fs("ext4", "e-1"), ""),
                part(24, DATA, &fs("ext4", "e-1"), ""),
                part(
                    25,
                    DATA,
                    r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "l-1"}"#,
                    "",
                ),
                // Two members of an array that isn't open: one name for both.
                part(26, DATA, MD_1, ""),
                part(27, DATA, MD_1, ""),
                // A member an array that runs without it has no use for.
                part(28, DATA, &md_2, r#""md2""#),
                part(29, DATA, &md_2, ""),
            ],
        );
        let ids = asked(&l);
        assert_eq!(
            ids,
            [
                by_uuid("01D8"),
                held(&partuuid(22), &format!("ext4 {root}")),
                held(&partuuid(23), "ext4 e-1"),
                held(&partuuid(24), "ext4 e-1"),
                by_uuid("l-1"),
                by_uuid("md-1"),
                held(&partuuid(29), "linux_raid_member md-2")
            ]
        );
        assert_starts(
            &uncovered(&l, &NONE).unwrap()[0].why,
            "vda21 (ntfs, UUID 01D8) is on a recorded disk",
        );
        let t = refusal(&l, &NONE, "uncovered");
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines.len(), 8, "{t}");
        assert_ends(lines[0], ", or leave it out with setup");
        assert_ends(
            lines[1],
            ", or leave it out with setup (PARTUUID bc000000-0000-4000-8000-000000000022)",
        );
        let lo = left(ids);
        let view = leaving_out(&lo);
        let p = plan(&l, &view).unwrap();
        assert_eq!(p.entries, tree("debian13-4kn"));
        assert_eq!(p.said.len(), 8, "{:?}", p.said);
        assert_eq!(
            p.said[0],
            "vda21 (ntfs, UUID 01D8): left out by setup (UUID 01D8): a restore brings it back empty"
        );
        assert_eq!(uncovered(&l, &view).unwrap(), []);
        assert_eq!(
            view.left_out_lines()[1],
            "the partition with PARTUUID bc000000-0000-4000-8000-000000000022 is left out: a restore doesn't bring it back"
        );
    }

    /// What setup left out isn't in the tree, mounted or not, and is said
    /// once, between the sources elsewhere and the dump's warnings; `/` stays.
    #[test]
    fn left_out_not_in_the_tree() {
        // autorewritten
        let mut l = corpus("void-zbm-enc");
        l.put("warnings", vec![Value::from("a warning")]);
        add(
            &mut l,
            SOURCES,
            r#"[{"path": "/net", "from": "/net", "source": "nas:/x", "device": null, "fstype": "nfs", "subvol": null}]"#,
        );
        let esp = device_at(&l, "/boot/efi").uuid.unwrap();
        let lo = [
            left_at(dataset("zroot/home"), "/home"),
            left_at(by_uuid(&esp.to_lowercase()), "/boot/efi"),
            LeftOut {
                id: dataset("zroot/ROOT/void"),
                path: None,
            },
        ];
        let p = plan(&l, &leaving_out(&lo)).unwrap();
        assert_eq!(
            shown(&p),
            [
                "/ zroot/ROOT/void live",
                "/run/bko-be/void-6.18 zroot/ROOT/void-6.18 hint"
            ]
        );
        assert_eq!(
            p.said,
            [
                "/net (nfs nas:/x) isn't on the recorded disks: not in the backup",
                "/boot/efi (vfat /dev/vda1): left out by setup: not in the backup, and a restore doesn't bring it back",
                "/home (zfs zroot/home): left out by setup: not in the backup, and a restore doesn't bring it back",
                "a warning",
            ]
        );
    }

    /// A `/` named by hand by its UUID stays too, and the run says why.
    #[test]
    fn a_left_out_root() {
        // autorewritten
        let l = corpus("debian13-4kn");
        let root = device_at(&l, "/").uuid.unwrap();
        let lo = left([by_uuid(&root)]);
        let t = refusal(&l, &leaving_out(&lo), "uncovered");
        assert_eq!(t.lines().count(), 1, "{t}");
        assert_ends(
            &t,
            " was left out by setup, but the system has it at / now: run setup again, to back it up or to leave it out",
        );
    }

    /// What nothing mounts, read by its mount hint, is left out as well.
    #[test]
    fn a_left_out_hint() {
        // autorewritten
        let mut l = with_parts("debian13-4kn", &[part(21, DATA, &fs("ext4", "e-1"), "")]);
        add(
            &mut l,
            SOURCES,
            r#"[{"path": "/old", "from": null, "source": "LABEL=old", "device": "vda21", "fstype": "ext4", "subvol": null,
                 "mount": {"device": "/dev/vda21", "fstype": "ext4", "options": "ro"}}]"#,
        );
        let hint = "/old LABEL=old hint".to_string();
        assert!(shown(&plan(&l, &NONE).unwrap()).contains(&hint));
        let lo = left([by_uuid("e-1")]);
        let p = plan(&l, &leaving_out(&lo)).unwrap();
        assert_eq!(p.entries, tree("debian13-4kn"));
        assert_starts(&p.said[0], "/old (ext4 LABEL=old): left out by setup");
    }

    /// QA 22: a LUKS container left out closed stays left out while it is
    /// open, whether what is in it is mounted or not.
    #[test]
    fn a_left_out_container_opened_later() {
        // autorewritten
        let luks = r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "l-1"}"#;
        let lo = left([by_uuid("L-1")]);
        let view = leaving_out(&lo);
        for mounted in [false, true] {
            let mut l = with_parts("debian13-4kn", &[part(21, DATA, luks, r#""dm-7""#)]);
            let at = if mounted { r#""/private""# } else { "" };
            let inner = format!(
                r#"[{{"name": "dm-7", "path": "/dev/dm-7", "links": ["/dev/mapper/private"],
                    "slaves": ["vda21"], "holders": [], "mounted_at": [{at}], "content": {},
                    "dm": {{"dm_name": "private", "target": "crypt", "luks_uuid": "l-1"}}}}]"#,
                fs("btrfs", "b-7")
            );
            // A subvolume of it no mount reaches.
            add(
                &mut l,
                &["storage", "btrfs"],
                r#"[{"uuid": "b-7", "devices": ["dm-7"],
                     "subvolumes": [{"path": "<FS_TREE>/@old", "id": 257, "properties": null}]}]"#,
            );
            l.at_mut(&["storage"])
                .unwrap()
                .put("dm_devices", json(&inner));
            if mounted {
                add(
                    &mut l,
                    SOURCES,
                    r#"[{"path": "/private", "from": "/private", "source": "/dev/mapper/private", "device": "dm-7", "fstype": "btrfs", "subvol": null}]"#,
                );
            }
            // Not left out, it is refused; for its subvolume, mounted.
            let code = if mounted {
                "uncovered_subvol"
            } else {
                "uncovered"
            };
            refusal(&l, &NONE, code);
            let p = plan(&l, &view).unwrap();
            assert_eq!(p.entries, tree("debian13-4kn"));
            assert_eq!(p.said.len(), 1, "{:?}", p.said);
            assert_has(&p.said[0], "left out by setup");
            // The system has come to use what is in it.
            if mounted {
                let l = json(&l.pretty().replace("/private\"", "/home\""));
                assert_eq!(
                    refusal(&l, &view, "uncovered"),
                    "/home (btrfs /dev/mapper/home) is in what setup left out, but the system uses it now: run setup again, to back it up"
                );
            }
        }
    }

    /// QA 22, 10: on an MBR disk the kernel names a logical partition anew
    /// when one before it is deleted, and PARTUUIDs are such numbers: with
    /// the unformatted sda5 that setup left out deleted, /home's sda6 is
    /// sda5.  /home doesn't drop out of the backup: the run stops.
    #[test]
    fn a_partition_renumbered_onto_a_left_out_one() {
        // autorewritten
        let logical = |n: u32, content: &str| {
            format!(
                r#"{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "type": "0x83", "uuid": "bc000001-{n:02x}",
                     "links": [], "size_bytes": 1073741824, "start_lba": {}, "sectors": 2097152, "holders": [], "slaves": [],
                     "mounted_at": [], "content": {content}}}"#,
                40_000_000 + n * 2_100_000
            )
        };
        let home = |n: u32| logical(n, &fs("ext4", "home-1"));
        let with = |parts: &[String], dev: &str| {
            let mut l = with_parts("pclinuxos-bios", parts);
            system_mounts(&mut l, dev, "ext4", "/home");
            l
        };
        let before = with(&[logical(5, "null"), home(6)], "vda6");
        let lo = leave_all_out(&before);
        assert_eq!(lo[0].id, by_partuuid("bc000001-05"));
        let view = leaving_out(&lo);
        let in_tree = |l: &Value, setup: &Setup<'_>| {
            let entries = plan(l, setup).unwrap().entries;
            entries.iter().any(|e| e.path == "/home")
        };
        assert!(in_tree(&before, &view));
        let after = with(&[home(5)], "vda5");
        assert!(in_tree(&after, &NONE));
        assert_eq!(
            refusal(&after, &view, "uncovered"),
            "vda5 (ext4, UUID home-1) isn't what setup left out as PARTUUID bc000001-05, which held nothing bko-holt recognises: run setup again, to back it up or to leave it out"
        );
    }

    /// QA 22, 10: a left-out entry covers what setup saw, not what comes to
    /// be there: a partition that holds something else since, or that the
    /// system has come to use, stops the run.  Somebody's own mount of it (a
    /// file manager's) doesn't.
    #[test]
    fn a_left_out_partition_put_to_use() {
        // autorewritten
        let with = |content: &str| {
            // Another with the same UUID: only a PARTUUID tells them apart.
            let copy = part(22, DATA, &fs("ext4", "e-1"), "");
            with_parts("debian13-4kn", &[part(21, DATA, content, ""), copy])
        };
        let used = |content: &str, ty: &str, at: &str| {
            let mut l = with(content);
            system_mounts(&mut l, "vda21", ty, at);
            l
        };
        let (none, ext4, other) = ("null", fs("ext4", "e-1"), fs("xfs", "x-1"));
        for (then, now, refused) in [
            // Nothing bko-holt recognised on it when setup saw it.
            (with(none), with(none), None),
            (with(none), with(&other), Some("nothing mounts it")),
            (
                with(none),
                used(&other, "xfs", "/usr"),
                Some("which held nothing"),
            ),
            (
                with(none),
                used(&other, "xfs", "/srv"),
                Some("which held nothing"),
            ),
            (
                with(none),
                used(none, "reiserfs", "/srv"),
                Some("but fstab has it at /srv now"),
            ),
            (
                with(none),
                used(none, "reiserfs", "/var"),
                Some("but the system has it at /var now"),
            ),
            // Mounted and known to be: left out where setup saw it.
            (
                used(none, "reiserfs", "/srv"),
                used(none, "reiserfs", "/srv"),
                None,
            ),
            // A copy.
            (with(&ext4), with(&ext4), None),
            (with(&ext4), with(&other), Some("nothing mounts it")),
            (
                with(&ext4),
                used(&other, "xfs", "/srv"),
                Some("which held ext4 e-1"),
            ),
            (
                with(&ext4),
                used(&ext4, "ext4", "/srv"),
                Some("but fstab has it at /srv now"),
            ),
            // One with a UUID of its own.
            (with(&other), with(&other), None),
            (with(&other), used(&other, "xfs", "/srv"), None),
            (
                with(&other),
                used(&other, "xfs", "/home"),
                Some("but the system has it at /home now"),
            ),
        ] {
            let lo = leave_all_out(&then);
            match (plan(&now, &leaving_out(&lo)), refused) {
                (Ok(_), None) => {}
                (Err(s), Some(why)) => {
                    assert_has(&s.text, why);
                    assert_has(&s.text, "setup");
                }
                (got, _) => panic!("{refused:?}: {got:?}"),
            }
        }
    }

    /// QA 22: what the system needs isn't offered, though nothing mounts
    /// it: the refusal says why.
    #[test]
    fn what_the_system_needs_stays() {
        // autorewritten
        let refused = |l: &Value| {
            assert_eq!(asked(l), []);
            plan(l, &NONE).unwrap_err().text
        };
        // /boot, noauto in fstab.
        let mut l = with_parts("debian13-4kn", &[part(21, DATA, &fs("ext4", "e-1"), "")]);
        add(
            &mut l,
            FSTAB,
            r#"[{"spec": "UUID=e-1", "file": "/boot", "type": "ext4", "options": "noauto", "resolves_to": "vda21"}]"#,
        );
        assert_ends(
            &refused(&l),
            "mounts it too); setup can't leave it out: the system has it at /boot",
        );
        // The only ESP, once nothing mounts it.
        let mut l = corpus("debian13-4kn");
        let esp = list(&mut l, PARTS)
            .iter_mut()
            .find(|p| p.get_str("type") == Some(bko_holt::parttable::ESP));
        esp.unwrap().put("mounted_at", Value::Arr(Vec::new()));
        take_out(&mut l, SOURCES, "path", "/boot/efi");
        take_out(&mut l, FSTAB, "file", "/boot/efi");
        take_out(&mut l, MOUNTS, "target", "/boot/efi");
        assert_has(&refused(&l), "; setup can't leave it out: ");
        // A second ESP can go, unless the machine started from it.
        let second = part(21, bko_holt::parttable::ESP, &fs("vfat", "AAAA-1"), "");
        let mut l = with_parts("debian13-4kn", &[second]);
        assert_eq!(asked(&l)[0], by_uuid("AAAA-1"));
        let boot = r#"{"boot_current": "0003", "entries": [
            {"number": "0003", "device_path": ["HD(1,GPT,BC000000-0000-4000-8000-000000000021,0x800,0x1000)/File(x)"]}]}"#;
        l.at_mut(&["boot"]).unwrap().put("efi", json(boot));
        assert_ends(&refused(&l), "the machine started from it");
        // An extended boot partition only systemd-boot reads.
        let xbootldr = part(21, bko_holt::parttable::XBOOTLDR, &fs("ext4", "e-1"), "");
        for (loader, stays) in [("GRUB 2.14", false), ("systemd-boot 262.2", true)] {
            let mut l = with_parts("debian13-4kn", &[xbootldr.clone()]);
            let li = format!(r#"{{"loader_interface": {{"loader_info": "{loader}"}}}}"#);
            l.at_mut(&["boot"]).unwrap().put("efi", json(&li));
            if stays {
                assert_ends(&refused(&l), "the backup has no /boot");
            } else {
                assert_eq!(asked(&l).len(), 1);
            }
        }
    }

    // ---- what load would refuse

    /// QA 9: a run says what the dump warns of and what load would refuse
    /// in the layout, and saves the files all the same; setup stops on the
    /// latter.  A mounted file system bko-holt doesn't recognise can be left
    /// out, unless the system needs it.
    #[test]
    fn what_load_would_refuse() {
        // autorewritten
        let with = |content: &str, ty: &str, at: &str| {
            let mut l = with_parts("debian13-4kn", &[part(21, DATA, content, "")]);
            mounted(&mut l, "vda21", ty, at);
            l
        };
        let plain = tree("debian13-4kn");
        // A warning load doesn't refuse for.
        let warning = "btrfs b-1: `btrfs subvolume list /` failed";
        let warned = |l: &mut Value| l.put("warnings", vec![Value::from(warning)]);
        let mut l = corpus("debian13-4kn");
        warned(&mut l);
        assert_eq!(plan_restorable(&l, &NONE).unwrap().said, [warning]);
        // What it can't make: said by a run, refused by setup.
        let mut l = with(
            r#"{"type": "xfs", "usage": "filesystem", "uuid": "x-1", "realtime_blocks": 4096}"#,
            "xfs",
            "/data",
        );
        warned(&mut l);
        let said = plan(&l, &NONE).unwrap().said;
        assert_eq!(said.len(), 2, "{said:?}");
        assert_eq!(said[0], warning);
        assert_starts(
            &said[1],
            "a restore would be refused: vda21: its XFS has a realtime section (4096 blocks",
        );
        assert_ends(
            &said[1],
            ": move its files to a file system it can make, or leave it out with setup",
        );
        let stop = Stop::new(Exit::Refused, "load_refuses", said[1].as_str());
        assert_eq!(plan_restorable(&l, &NONE), Err(stop));
        let lo = leave_all_out(&l);
        let p = plan_restorable(&l, &leaving_out(&lo)).unwrap();
        assert_eq!(p.entries, plain);
        // After what a run is refused for, which has the code.
        let other = part(22, DATA, &fs("ext4", "e-1"), "");
        add(&mut l, PARTS, &format!("[{other}]"));
        let run = refusal(&l, &NONE, "uncovered");
        let both = Stop::new(Exit::Refused, "uncovered", format!("{run}\n{}", said[1]));
        assert_eq!(plan_restorable(&l, &NONE), Err(both));
        assert_eq!(asked(&l), [by_uuid("e-1"), by_uuid("x-1")]);
        // What it doesn't recognise.
        let l = with("null", "reiserfs", "/data");
        let text = "a restore would be refused: bko-holt doesn't recognise the file system on vda21 (reiserfs at /data), so it can't make it again: move its files to a file system it can make, or leave it out with setup (PARTUUID bc000000-0000-4000-8000-000000000021)";
        assert_eq!(plan_restorable(&l, &NONE).unwrap_err().text, text);
        assert_eq!(plan(&l, &NONE).unwrap().said, [text]);
        assert_eq!(asked(&l), [by_partuuid(&partuuid(21))]);
        let lo = left(asked(&l));
        let p = plan_restorable(&l, &leaving_out(&lo)).unwrap();
        assert_eq!(p.entries, plain);
        assert_eq!(p.said.len(), 1, "{:?}", p.said);
        assert_has(&p.said[0], "left out by setup");
        // At one of the system's own mount points it stays.
        let l = with("null", "reiserfs", "/var");
        assert_eq!(asked(&l), []);
        assert_ends(
            &plan_restorable(&l, &NONE).unwrap_err().text,
            "setup can't leave it out: the system has it at /var",
        );
    }

    /// QA 9, 22: what load can't make stops setup only until it is left out,
    /// whatever it is: the restore is then of a layout without it.
    #[test]
    fn what_load_can_not_make_can_be_left_out() {
        // autorewritten
        let on_a_disk = tree("debian13-4kn");
        let on_lvm = tree("elementary8");
        let mut wrong = Vec::new();
        for held in [
            r#""type": "geli", "usage": "crypto", "version": 7"#,
            r#""type": "bcache", "usage": "other", "uuid": "c-1", "role": "backing""#,
            r#""type": "DM_verity_hash", "usage": "crypto", "uuid": "v-1""#,
            r#""type": "ufs", "usage": "filesystem", "uuid": "u-1""#,
            r#""type": "xfs", "usage": "filesystem", "uuid": "x-1", "realtime_blocks": 4096"#,
            r#""type": "bcachefs", "usage": "filesystem", "uuid": "c-2", "encrypted": true"#,
            r#""type": "bcachefs", "usage": "filesystem", "uuid": "c-3", "nr_devices": 2"#,
            r#""type": "jfs", "usage": "filesystem", "uuid": "f-1", "external_log": true"#,
            r#""type": "ext4", "usage": "filesystem", "uuid": "e-1", "features": ["bigalloc"]"#,
            // Of a device that was bigger once.
            r#""type": "ext4", "usage": "filesystem", "uuid": "e-2", "size_bytes": 1099511627776"#,
            r#""type": "swap", "usage": "other", "uuid": "s-1", "version": "1", "size_bytes": 1099511627776"#,
        ] {
            let content = format!("{{{held}}}");
            let disk = with_parts("debian13-4kn", &[part(31, DATA, &content, "")]);
            // In the place of the group's swap.
            let mut lv = corpus("elementary8");
            swap_off(&mut lv);
            let dm_1 = lv.at_mut(&["storage", "dm_devices", "1"]).unwrap();
            dm_1.put("content", json(&content));
            for (l, dev, plain) in [(disk, "vda31", &on_a_disk), (lv, "dm-1", &on_lvm)] {
                // (A volume has no other name than what it holds.)
                if dev == "dm-1" && !held.contains("uuid") {
                    continue;
                }
                let lo = leave_all_out(&l);
                let view = leaving_out(&lo);
                let refused = |s: &Setup<'_>| plan_restorable(&l, s).err().map(|s| s.text);
                let (before, after) = (refused(&NONE), refused(&view));
                if (before.is_some(), lo.len(), &after) != (true, 1, &None) {
                    wrong.push(format!("{held} on {dev}: {before:?}, {lo:?}, {after:?}"));
                }
                assert_eq!(plan(&l, &view).unwrap().entries, *plain, "{held}");
                // (Nor has an older load anything to refuse.)
                let kept = stored::stored(&l, &view);
                let d = device(&kept, dev);
                assert_eq!(d.get("content"), Some(&Value::Null), "{held}");
                assert!(d.str_at(&["left_out", "type"]).is_some(), "{held}");
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
    }

    /// QA 9: an LV the dump couldn't activate stops neither setup nor a run:
    /// setup has no way to leave it out, and a restore takes the backup with
    /// `--accept-empty`.  Both say so.
    #[test]
    fn an_lv_the_dump_could_not_read() {
        // autorewritten
        let mut l = corpus("elementary8");
        swap_off(&mut l);
        take_out(&mut l, DMS, "name", "dm-1");
        let lv = &[VGS, &["0", "logical_volumes", "1"]].concat();
        l.at_mut(lv).unwrap().put("active_device", Value::Null);
        let run = plan(&l, &NONE).unwrap();
        let mut said = run.said.iter();
        assert!(
            said.any(|s| s.contains("wasn't active when the dump was made")
                && s.contains("--accept-empty")),
            "{:?}",
            run.said
        );
        assert_eq!(asked(&l), []);
        assert_eq!(plan_restorable(&l, &NONE).unwrap(), run);
    }

    // ---- LVM

    /// QA 44: an LVM physical volume of an open group that no LV is on
    /// (`vgextend` just added it, or it has only a thin pool's spare, which
    /// LVM never activates) holds nothing and can't be opened: it stops
    /// neither setup nor a run, and setup doesn't offer to leave it out,
    /// which would leave out an LV made on it later.  One with an LV on it
    /// that isn't active stops both, as does one of a group that isn't open.
    #[test]
    fn a_physical_volume_no_lv_is_on() {
        // autorewritten
        let pv = r#"[{"name": "pv1", "id": "aaaaaa-0000-0000-0000-0000-0000-000001", "device_hint": "/dev/vdb", "dev_size_bytes": 8589934592,
                      "pe_start_bytes": 1048576, "pe_count": 2047, "status": ["ALLOCATABLE"], "device": "vdb"}]"#;
        // Nothing is open on it (sysfs, checked with LVM 2.03.31).
        let with_vdb = || {
            let mut l = corpus("gentoo");
            add(
                &mut l,
                DISKS,
                r#"[{"name": "vdb", "path": "/dev/vdb", "kind": "disk", "size_bytes": 8589934592,
                     "logical_sector_size": 512, "links": [], "holders": [], "slaves": [], "mounted_at": [],
                     "partition_table": null, "partitions": [],
                     "content": {"type": "LVM2_member", "usage": "raid", "uuid": "aaaaaa-0000-0000-0000-0000-0000-000001"}}]"#,
            );
            l
        };
        let extended = |lvs: &str| {
            let mut l = with_vdb();
            add(&mut l, &[VGS, &["0", "physical_volumes"]].concat(), pv);
            add(&mut l, &[VGS, &["0", "logical_volumes"]].concat(), lvs);
            l
        };
        // An LV that isn't active.
        let lv = |name: &str, areas: &str| {
            format!(
                r#"[{{"name": "{name}", "id": "aaaaaa-0000-0000-0000-0000-0000-000009", "status": ["READ", "WRITE"], "flags": [], "size_bytes": 4194304,
                     "segments": [{{"start_extent": 0, "extent_count": 1, {areas}}}], "active_device": null}}]"#
            )
        };
        let linear = r#""type": "striped", "stripe_count": 1, "stripes": ["pv1", 0]"#;
        let without = plan_restorable(&corpus("gentoo"), &NONE).unwrap();
        for lvs in ["[]".to_string(), lv("lvol1_pmspare", linear)] {
            let l = extended(&lvs);
            assert_eq!(uncovered(&l, &NONE).unwrap(), [], "{lvs}");
            assert_eq!(plan_restorable(&l, &NONE).unwrap(), without, "{lvs}");
        }
        let mut closed = with_vdb();
        let vg = format!(
            r#"[{{"name": "vg1", "id": "aaaaaa-0000-0000-0000-0000-0000-00000a", "physical_volumes": {pv}, "logical_volumes": []}}]"#
        );
        add(&mut closed, VGS, &vg);
        let moving = r#""type": "mirror", "mirror_count": 2, "mirrors": ["pv0", 0, "pv1", 0]"#;
        for l in [
            extended(&lv("old", linear)),
            extended(&lv("pvmove0", moving)),
            closed,
        ] {
            let items = uncovered(&l, &NONE).unwrap();
            assert_eq!(items.len(), 1, "{items:?}");
            assert_eq!(items[0].id, by_uuid(PV_ID));
            assert_starts(&items[0].why, "LVM physical volume vdb");
        }
    }

    /// QA 22: a closed volume group with an LV that load can't make (RAID, a
    /// cache, a snapshot) or with a disk missing stops setup only until it is
    /// left out: the kept layout hasn't the group, opened at the run or not.
    #[test]
    fn a_closed_group_that_load_can_not_make() {
        // autorewritten
        let plain = tree("gentoo");
        let missing = missing_pv();
        let mut wrong = Vec::new();
        for (segment, second) in [
            (r#""type": "raid1", "device_count": 2"#, ""),
            (r#""type": "mirror", "mirror_count": 2"#, ""),
            (r#""type": "cache", "cache_pool": "c", "origin": "o""#, ""),
            (r#""type": "snapshot", "origin": "o", "cow_store": "s""#, ""),
            (
                r#""type": "thin", "thin_pool": "gone", "transaction_id": 1, "device_id": 1"#,
                "",
            ),
            (r#""type": "error""#, ""),
            (ON_PV0, missing.as_str()),
            (ON_PV0, ""),
        ] {
            let closed = with_vg1(segment, second, false);
            let lo = leave_all_out(&closed);
            let view = leaving_out(&lo);
            assert_eq!(lo.len(), 1, "{lo:?}");
            assert_eq!(lo[0].id, by_uuid(PV_ID));
            match plan_restorable(&closed, &view) {
                Ok(p) => assert_eq!(p.entries, plain, "{segment}"),
                Err(e) => wrong.push(format!("{segment}: {}", e.text)),
            }
            for l in [closed, with_vg1(segment, second, true)] {
                let kept = stored::stored(&l, &view);
                let mut groups = kept.arr_at(VGS).iter();
                assert!(!groups.any(|g| g.get_str("name") == Some("vg1")));
                let vdb = device(&kept, "vdb");
                assert_eq!(vdb.get("content"), Some(&Value::Null));
                assert_eq!(vdb.str_at(&["left_out", "type"]), Some("LVM2_member"));
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
    }

    /// Load makes a volume group that is open whatever of it is in the
    /// backup, and can't with a disk of it missing: a restore would stop at
    /// it with the disks wiped.  Setup stops, with that LV mounted or left
    /// out, and each run says it.
    #[test]
    fn an_open_group_with_a_disk_missing() {
        // autorewritten
        let missing = missing_pv();
        let lost = "volume group vg1: its PV pv1 is on no device of the dump";
        for (second, mounted) in [
            (missing.as_str(), true),
            (missing.as_str(), false),
            ("", true),
            ("", false),
        ] {
            let case = format!("{second}, mounted: {mounted}");
            let mut l = with_vg1(ON_PV0, second, true);
            if mounted {
                system_mounts(&mut l, "dm-9", "ext4", "/srv");
            }
            // As the dump warns of it.
            l.put("warnings", bko_holt::load::refusals_warned(&l));
            let lo = leave_all_out(&l);
            assert_eq!(lo.len(), usize::from(!mounted), "{case}: {lo:?}");
            let view = leaving_out(&lo);
            let stopped = plan_restorable(&l, &view).err().map(|s| s.text);
            let gone = !second.is_empty();
            assert_eq!(stopped.is_some(), gone, "{case}: {stopped:?}");
            assert!(stopped.is_none_or(|t| t.contains(lost)), "{case}");
            let said = plan(&l, &view).unwrap().said;
            let of = said.iter().filter(|t| t.contains(lost)).count();
            // (By the dump and by load, each in its own words.)
            assert_eq!(of, 2 * usize::from(gone), "{case}: {said:?}");
            let kept = stored::stored(&l, &view);
            let warned = restorable::warnings(&kept);
            assert_eq!(warned.len(), usize::from(gone), "{case}: {warned:?}");
        }
    }

    /// A group that LVM won't make again, as the dump warns of it: the run
    /// stops as for one with a disk missing, and the kept layout has the
    /// warning still, also where what setup left out was all there is on it,
    /// and with another way out.  The same group that fits: none of it.
    #[test]
    fn a_group_that_lvm_wont_make() {
        let fits = with_vg1(ON_PV0, "", true);
        let exported = json(&with_vg1(ON_PV0, "", false).compact().replace(
            r#"extent_size_bytes":4194304,"status":["#,
            r#"extent_size_bytes":4194304,"status":["EXPORTED","#,
        ));
        let past_the_end = json(
            &fits
                .compact()
                .replace(r#""pe_count":2047"#, r#""pe_count":4000"#),
        );
        assert!(exported != fits && past_the_end != fits);
        for (l, says, open) in [
            (exported, "volume group vg1 was exported (vgexport)", false),
            (
                past_the_end,
                "volume group vg1: its physical volume on vdb takes ",
                true,
            ),
            (fits, "", true),
        ] {
            let mut l = l;
            if open {
                // (By hand: fstab would still name it.)
                mounted(&mut l, "dm-9", "ext4", "/usr/local");
            }
            let warned = bko_holt::load::refusals_warned(&l);
            l.put("warnings", warned.clone());
            let refused = !says.is_empty();
            assert_eq!(warned.len(), usize::from(refused), "{warned:?}");
            let lo = if open { left([by_uuid("e-9")]) } else { vec![] };
            for lo in [vec![], lo] {
                let view = leaving_out(&lo);
                let stopped = plan_restorable(&l, &view).err().map(|s| s.text);
                assert_eq!(stopped.is_some(), refused, "{says}: {stopped:?}");
                assert!(stopped.is_none_or(|t| t.contains(says)), "{says}");
                let kept = stored::stored(&l, &view);
                assert_eq!(restorable::warnings(&kept), warned, "{says}");
                // (The ways out of it are others: the whole text isn't the same.)
                let now = bko_holt::load::refusals_warned(&kept);
                assert_eq!(now == warned, lo.is_empty() || !refused, "{now:?}");
            }
        }
    }

    // ---- devices with nothing recognised on them

    /// QA 10: a partition with nothing bko-holt recognises on it (Windows
    /// under `BitLocker`) is refused until setup leaves it out, by its
    /// PARTUUID.  One of a type that is empty by design, or with something
    /// open on it, isn't said.
    #[test]
    fn a_partition_of_unknown_content() {
        // autorewritten
        let with = |parts: &[String]| with_parts("debian13-4kn", parts);
        let plain = plan(&corpus("debian13-4kn"), &NONE).unwrap();
        // BIOS boot, Microsoft reserved, PReP, ZFS's own at the end of a
        // disk it was given whole, swap; an MBR's PReP, extended ones, swap.
        let mut quiet: Vec<String> = [
            "21686148-6449-6E6F-744E-656564454649",
            "e3c9e316-0b5c-4db8-817d-f92df00215ae",
            "9e1a2d38-c612-4316-aa26-8b49521e5a8b",
            "6a945a3b-1dd2-11b2-99a6-080020736631",
            "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f",
            "0x41",
            "0x05",
            "0x0f",
            "0x85",
            "0x82",
        ]
        .into_iter()
        .zip(21..)
        .map(|(ty, n)| part(n, ty, "null", ""))
        .collect();
        quiet.push(part(40, DATA, "null", r#""drbd0""#));
        // (Of these the backup has every byte.)
        let raw = r#""raw_partition": {"why": "usr"}"#;
        for (n, kept) in [(41, raw), (42, r#""esp_image": [{"offset": 0}]"#)] {
            let links = format!(r#"{kept}, "links""#);
            quiet.push(part(n, DATA, "null", "").replace(r#""links""#, &links));
        }
        // (load refuses an MBR's types on a GPT disk, and that is said.)
        let lines = plan(&with(&quiet), &NONE).unwrap().said;
        assert!(!lines.iter().any(|l| l.contains("recognises")), "{lines:?}");
        assert_eq!(plan(&with(&quiet[..5]), &NONE).unwrap(), plain);
        // Windows's C: under BitLocker, and one whose type has no name.
        let windows = part(21, bko_holt::parttable::MS_BASIC_DATA, "null", "").replace(
            r#""links""#,
            r#""type_name": "Microsoft basic data", "links""#,
        );
        let l = with(&[
            windows,
            part(22, "bfbfafe7-a34f-448a-9a5b-6213eb736c22", "null", ""),
        ]);
        assert_eq!(
            refusal(&l, &NONE, "uncovered"),
            "vda21 (Microsoft basic data, 32 KiB) holds nothing bko-holt recognises and nothing mounts it, so what may be on it wouldn't be in the backup and a restore would make it empty: leave it out with setup (PARTUUID bc000000-0000-4000-8000-000000000021)\n\
             vda22 (type bfbfafe7-a34f-448a-9a5b-6213eb736c22, 32 KiB) holds nothing bko-holt recognises and nothing mounts it, so what may be on it wouldn't be in the backup and a restore would make it empty: leave it out with setup (PARTUUID bc000000-0000-4000-8000-000000000022)"
        );
        let ids = asked(&l);
        assert_eq!(ids, [21, 22].map(|n| by_partuuid(&partuuid(n))));
        let lo = left(ids);
        let p = plan_restorable(&l, &leaving_out(&lo)).unwrap();
        assert_eq!(p.entries, plain.entries);
        assert_eq!(p.said.len(), 2, "{:?}", p.said);
        assert_eq!(
            p.said[0],
            "vda21 (Microsoft basic data, 32 KiB): left out by setup (PARTUUID bc000000-0000-4000-8000-000000000021): a restore brings it back empty"
        );
        // The system's own can't be.
        let mut l = with(&[part(21, DATA, "null", "")]);
        add(
            &mut l,
            FSTAB,
            r#"[{"spec": "/dev/vda21", "file": "/boot", "type": "reiserfs", "options": "noauto", "resolves_to": "vda21"}]"#,
        );
        assert_eq!(asked(&l), []);
        assert_ends(
            &refusal(&l, &NONE, "uncovered"),
            "would make it empty: setup can't leave it out: the system has it at /boot",
        );
        // Containers this system may have no way to open.
        for (ty, what) in [
            ("geli", "GELI container"),
            ("DM_verity_hash", "dm-verity hash tree"),
            ("bcache", "bcache device"),
        ] {
            let c = format!(r#"{{"type": "{ty}", "usage": "crypto", "uuid": null}}"#);
            let l = with(&[part(21, DATA, &c, "")]);
            assert_starts(
                &refusal(&l, &NONE, "uncovered"),
                &format!("{what} vda21 ({ty}) isn't open"),
            );
            assert_eq!(asked(&l).len(), 1, "{ty}");
        }
    }

    /// QA 10: a partition whose start is all zeros holds nothing: said, and
    /// refused by neither setup nor a run.
    #[test]
    fn a_partition_of_zeros() {
        // autorewritten
        let parts = [21, 22].map(|n| part(n, DATA, "null", ""));
        let l = with_parts("debian13-4kn", &parts);
        let mut read = Vec::new();
        let one = blank::marked(l.clone(), &mut |dev| {
            read.push(dev.to_string());
            dev == "/dev/vda21"
        });
        // Only those nothing is recognised on are read.
        assert_eq!(read, ["/dev/vda21", "/dev/vda22"]);
        let items = uncovered(&one, &NONE).unwrap();
        assert_eq!(items.len(), 1, "{items:?}");
        assert_starts(&items[0].why, "vda22 ");
        let none = blank::marked(l, &mut |_| true);
        assert_eq!(asked(&none), []);
        let p = plan_restorable(&none, &NONE).unwrap();
        assert_eq!(p.entries, tree("debian13-4kn"));
        let said = |dev: &str| {
            format!(
                "{dev} (type {DATA}, 32 KiB): its first 4 MiB are all zeros, so it holds nothing: not in the backup"
            )
        };
        assert_eq!(p.said, [said("vda21"), said("vda22")]);
    }

    /// L with the empty list that says that nothing is missing of it.
    fn none_left_out(l: &Value) -> Value {
        let mut l = l.clone();
        let storage = l.at_mut(&["storage"]).unwrap();
        storage.put("left_out", Value::Arr(Vec::new()));
        l
    }

    /// QA 10: a volume or a whole disk with nothing recognised on it has no
    /// name setup leaves it out by, so it is said.  QA 22: the restore asks
    /// before it erases such a volume (it leaves such a disk alone), unless
    /// it holds only zeros.  So with an MBR and no partition on a disk
    /// (`BitLocker`'s boot sector ends as one does), and with a table on a
    /// volume whose partitions nothing shows (a virtual machine's disk in a
    /// LUKS container): the kept layout has no table there, for load to write.
    #[test]
    #[allow(clippy::too_many_lines, reason = "the devices, one by one")]
    fn a_volume_of_unknown_content() {
        // autorewritten
        let volume = |name: &str, link: &str, more: &str| {
            let kind = match &name[..2] {
                "dm" => "dm",
                "md" => "md",
                _ => "disk",
            };
            format!(
                r#"[{{"name": "{name}", "path": "/dev/{name}", "kind": "{kind}", "links": ["{link}"],
                    "slaves": ["vda21"], "holders": [], "size_bytes": 1048576, "mounted_at": [],
                    "partition_table": null, "partitions": [], "content": null{more}}}]"#
            )
        };
        let table = |dev: &str, boot_code: &str| {
            let t = format!(
                r#""partition_table": {{"type": "dos", "problems": []}}, "boot_code": {{"kind": "unknown", "first_bytes": "{boot_code}"}}"#
            );
            dev.replace(r#""partition_table": null"#, &t)
        };
        let bitlocker = "eb58902d4656452d46532d0002080000";
        let grub = "eb639000000000000000000000000000";
        let luks = r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "0c0c0c0c-0000-4000-8000-000000000001"}"#;
        let luks = part(21, DATA, luks, r#""dm-7""#);
        let private = r#", "dm": {"dm_name": "private", "target": "crypt", "luks_uuid": "0c0c0c0c-0000-4000-8000-000000000001"}"#;
        let array = part(21, DATA, MD_1, r#""md7""#);
        let md7 = volume("md7", "/dev/md/data", "");
        let zvol = volume("zd0", "/dev/zvol/tank/vm", "");
        let disk = volume("vdz", "/dev/disk/by-id/z", "");
        let nothing =
            "nothing bko-holt recognises is on it and nothing mounts it: not in the backup";
        for (at, on, name, dev, shown) in [
            (
                "dm_devices",
                Some(&luks),
                "dm-7",
                volume("dm-7", "/dev/mapper/private", private),
                "dm-7 (/dev/mapper/private, 1 MiB)",
            ),
            ("md_arrays", Some(&array), "md7", md7.clone(), "md7 (1 MiB)"),
            (
                "disks",
                None,
                "zd0",
                zvol.clone(),
                "zd0 (/dev/zvol/tank/vm, 1 MiB)",
            ),
            ("disks", None, "vdz", disk.clone(), "vdz (1 MiB)"),
            ("disks", None, "vdz", table(&disk, bitlocker), "vdz (1 MiB)"),
            (
                "md_arrays",
                Some(&array),
                "md7",
                table(&md7, bitlocker),
                "md7 (1 MiB)",
            ),
            (
                "dm_devices",
                Some(&luks),
                "dm-7",
                table(&volume("dm-7", "/dev/mapper/vm", ""), grub),
                "dm-7 (/dev/mapper/vm, 1 MiB)",
            ),
            (
                "disks",
                None,
                "zd0",
                table(&zvol, grub),
                "zd0 (/dev/zvol/tank/vm, 1 MiB)",
            ),
            ("disks", None, "vdz", table(&disk, grub), "vdz (1 MiB)"),
        ] {
            let on: Vec<String> = on.into_iter().cloned().collect();
            let mut l = with_parts("debian13-4kn", &on);
            add(&mut l, &["storage", at], &dev);
            let restore = match name {
                "vdz" => "",
                _ => ", and a restore makes it empty",
            };
            assert_eq!(
                plan(&l, &NONE).unwrap().said,
                [format!("{shown}: {nothing}{restore}")],
                "{dev}"
            );
            let kept = stored::stored(&l, &NONE);
            // The one device marked as left out, though setup left out none.
            let marked = coverage::each(&kept).into_iter().map(|(d, _)| d);
            let marked = marked.filter(|d| d.get("left_out") == Some(&Value::Bool(true)));
            let marked: Vec<_> = marked.map(|d| d.get_str("name").unwrap()).collect();
            assert_eq!(marked, [name], "{dev}");
            let table = device(&kept, name).get("partition_table");
            assert_eq!(table, Some(&Value::Null), "{dev}");
            let zeros = blank::marked(l.clone(), &mut |_| true);
            assert_eq!(stored::stored(&zeros, &NONE), none_left_out(&l));
        }
        // A disk with no partitions yet, whose GPT load makes.
        let mut l = corpus("debian13-4kn");
        add(&mut l, DISKS, &table(&disk, grub).replace("dos", "gpt"));
        assert_eq!(plan(&l, &NONE).unwrap().said, Vec::<String>::new());
        assert_eq!(stored::stored(&l, &NONE), none_left_out(&l));
        // An LV (this one's swap taken off it), and what isn't one: a thin
        // pool with no thin LV yet.
        let mut l = corpus("elementary8");
        swap_off(&mut l);
        let mut lvs = list(&mut l, DMS).iter_mut();
        let swap = lvs.find(|d| d.get_str("name") == Some("dm-1")).unwrap();
        swap.put("content", Value::Null);
        assert_eq!(
            plan_restorable(&l, &NONE).unwrap().said,
            [format!(
                "dm-1 (/dev/mapper/data-swap, 4 GiB): {nothing}, and a restore makes it empty"
            )]
        );
        let layer = |name: &str, layer: &str| {
            let dm = format!(
                r#", "dm": {{"target": "lvm", "vg": "x", "lv": "p", "lv_layer": "{layer}"}}"#
            );
            volume(name, "/dev/mapper/x", &dm).replace(r#""holders": []"#, r#""holders": ["dm-9"]"#)
        };
        let thin_pool = volume(
            "dm-9",
            "/dev/mapper/x-p",
            r#", "dm": {"target": "lvm", "vg": "x", "lv": "p"}"#,
        )
        .replace(r#"["vda21"]"#, r#"["dm-7", "dm-8"]"#);
        let mut l = corpus("debian13-4kn");
        for dm in [layer("dm-7", "tmeta"), layer("dm-8", "tdata"), thin_pool] {
            add(&mut l, DMS, &dm);
        }
        assert_eq!(plan(&l, &NONE), plan(&corpus("debian13-4kn"), &NONE));
    }

    /// QA 10: what is on a partition of an md array is judged as on a
    /// disk's.
    #[test]
    fn a_partition_of_an_array() {
        // autorewritten
        let mut l = with_parts("debian13-4kn", &[part(21, DATA, MD_1, r#""md7""#)]);
        let parts = [
            part(31, DATA, &fs("ext4", "e-1"), ""),
            part(32, DATA, "null", ""),
        ]
        .join(",")
        .replace("vda", "md7p");
        add(
            &mut l,
            &["storage", "md_arrays"],
            &format!(
                r#"[{{"name": "md7", "path": "/dev/md7", "slaves": ["vda21"], "holders": [], "links": [],
                    "size_bytes": 1048576, "mounted_at": [], "content": null,
                    "partition_table": {{"type": "gpt"}}, "partitions": [{parts}]}}]"#
            ),
        );
        assert_eq!(asked(&l), [by_uuid("e-1"), by_partuuid(&partuuid(32))]);
    }

    // ---- ZFS pools

    /// QA 2: a pool on a recorded disk that isn't imported is refused, by
    /// its GUID, unless setup left it out, a destroyed one too, but not one
    /// with an imported pool's name.
    #[test]
    fn pools_not_imported() {
        // autorewritten
        let member = [part(21, DATA, &fs("zfs_member", "77"), "")];
        // Beside no pool that is imported, and beside one that is.
        for name in ["debian13-4kn", "chimera-zfs"] {
            let with = |label: &str| {
                let mut l = with_parts(name, &member);
                if l.at(LABELS).is_none() {
                    let none = json(r#"{"pools_from_labels": [], "tools": null}"#);
                    l.at_mut(&["storage"]).unwrap().put("zfs", none);
                }
                add(&mut l, LABELS, &format!("[{label}]"));
                l
            };
            let entries = tree(name);
            let mut l = with(&label("tank", "77", 0, "vda21"));
            assert_eq!(
                refusal(&l, &NONE, "uncovered"),
                "ZFS pool tank (on vda21) isn't imported, so nothing in it is in the backup and a restore wouldn't bring it back: import it (and mount what is in it) before the run, or leave it out with setup",
                "{name}"
            );
            assert_eq!(asked(&l), [pool("tank", "77")]);
            let lo = left(asked(&l));
            let view = leaving_out(&lo);
            let said =
                "ZFS pool tank (on vda21): left out by setup: a restore doesn't bring it back";
            let p = plan(&l, &view).unwrap();
            assert_eq!(p.entries, entries);
            assert_eq!(p.said, [said]);
            // The dump's warning of it goes with it, not another pool's.
            let warning = |guid: &str, on: &str| {
                format!(
                    "ZFS: the exported ZFS pool tank (GUID {guid}) on {on} isn't imported: nothing in it is in the backup, and bko-holt load refuses this dump: import it"
                )
            };
            let both = [warning("77", "vda21"), warning("88", "vdb1")];
            l.put("warnings", both.to_vec());
            let mark = |t: &String| bko_holt::json::Obj::new().set("text", t.as_str()).build();
            l.put("restore_refused", both.iter().map(mark).collect::<Vec<_>>());
            let texts = |setup: &Setup<'_>| -> Vec<String> {
                let kept = stored::stored(&l, setup);
                let marks = kept.arr_at(&["restore_refused"]).iter();
                let marks = marks.filter_map(|r| r.get_str("text"));
                let warned = kept.arr_at(&["warnings"]).iter().filter_map(Value::as_str);
                warned.chain(marks).map(str::to_string).collect()
            };
            assert_eq!(texts(&view), [both[1].as_str(); 2]);
            assert_eq!(texts(&NONE).len(), 4);
            assert_eq!(plan(&l, &view).unwrap().said, [said, both[1].as_str()]);
            // A destroyed one; a spare's label, of no pool.
            let l = with(&label("tank", "77", 2, "vda21"));
            refusal(&l, &NONE, "uncovered");
            assert_eq!(plan(&l, &view).unwrap().entries, entries);
            let spare =
                r#"{"name": null, "pool_guid": "", "state": 3, "member_devices": ["vda21"]}"#;
            assert_eq!(
                plan(&with(spare), &NONE).unwrap().said,
                Vec::<String>::new()
            );
            // The system's own, by its fstab.
            let mut l = with(&label("tank", "77", 0, "vda21"));
            add(
                &mut l,
                FSTAB,
                r#"[{"spec": "tank/boot", "file": "/boot/grub", "type": "zfs", "options": "defaults", "resolves_to": null}]"#,
            );
            assert_eq!(asked(&l), []);
            assert_ends(
                &refusal(&l, &NONE, "uncovered"),
                "setup can't leave it out: the system has it at /boot/grub",
            );
        }
        // An earlier install's, with the imported one's name (the dump
        // warns of it).
        for state in [0, 1, 2] {
            let mut l = with_parts("chimera-zfs", &member);
            let label = label("rpool", "77", state, "vda21");
            add(&mut l, LABELS, &format!("[{label}]"));
            let p = plan(&l, &NONE).unwrap();
            assert_eq!(p.entries, tree("chimera-zfs"));
            assert_eq!(p.said, Vec::<String>::new());
        }
    }

    /// QA 22, 2: a pool is left out by its GUID too: another one that is
    /// later given its name is in the backup, or refused, by itself.
    #[test]
    fn another_pool_of_a_left_out_pools_name() {
        // autorewritten
        let with = |guid: &str, imported: bool| {
            let member = part(21, DATA, &fs("zfs_member", guid), "");
            let mut l = with_parts("chimera-zfs", &[member]);
            let label = label("tank", guid, 1, "vda21");
            add(&mut l, LABELS, &format!("[{label}]"));
            if imported {
                add(
                    &mut l,
                    &["storage", "zfs", "tools", "imported_pools"],
                    &format!(r#"[{{"name": "tank", "properties": {{"guid": "{guid}"}}}}]"#),
                );
                add(
                    &mut l,
                    DATASETS,
                    r#"[{"name": "tank", "type": "filesystem", "mountpoint": "/srv", "canmount": "on", "mounted": "yes"}]"#,
                );
                add(
                    &mut l,
                    SOURCES,
                    r#"[{"path": "/srv", "from": "/srv", "source": "tank", "device": null, "fstype": "zfs", "subvol": null}]"#,
                );
            }
            l
        };
        let lo = leave_all_out(&with("77", false));
        let view = leaving_out(&lo);
        let srv = |p: &Plan| p.entries.iter().any(|e| e.path == "/srv");
        // The same one, imported during a run or not: its datasets have no
        // line of their own.
        let own = "ZFS pool tank (on vda21): left out by setup: a restore doesn't bring it back";
        let p = plan(&with("77", false), &view).unwrap();
        assert!(!srv(&p));
        assert_eq!(p.said, [own]);
        let mut l = with("77", true);
        add(
            &mut l,
            DATASETS,
            r#"[{"name": "tank/noauto", "type": "filesystem", "mountpoint": "/noauto", "canmount": "noauto", "mounted": "no"},
                {"name": "tank/vm", "type": "volume", "mountpoint": "-", "canmount": "-", "mounted": "-"}]"#,
        );
        let p = plan(&l, &view).unwrap();
        assert!(!srv(&p));
        let tree = "/srv (zfs tank): left out by setup: not in the backup, and a restore doesn't bring it back";
        assert_eq!(p.said, [tree, own]);
        // Left out by its name as a dataset, one that isn't in the tree has.
        let by_name = left([dataset("tank")]);
        let p = plan(&l, &leaving_out(&by_name)).unwrap();
        let noauto =
            "ZFS dataset tank/noauto (/noauto): left out by setup: a restore makes it empty";
        assert_eq!(p.said, [tree, noauto]);
        // Another.
        let p = plan(&with("88", true), &view).unwrap();
        assert!(srv(&p), "{:?}", p.said);
        let said = p.said.join("\n");
        assert!(!said.contains("left out"), "{said}");
        assert_starts(
            &refusal(&with("88", false), &view, "uncovered"),
            "ZFS pool tank (on vda21) isn't imported",
        );
    }

    /// mkswap and `mkfs.xfs -K` leave an old pool's labels, and the dump
    /// takes the device for the pool's: setup offers no leaving that pool
    /// out, which would give up what is there now, and an answer from before
    /// takes nothing out of the backup.  Used or not, and a mirror's bare
    /// other device too.
    #[test]
    fn an_old_pool_under_something_else() {
        // autorewritten
        let content = |other: &str| {
            format!(
                r#"{{"type": "zfs_member", "usage": "filesystem", "uuid": "77", "other_signatures": [{other}]}}"#
            )
        };
        let swaps = r#"[{"device": "vda21", "type": "partition", "size_bytes": 1048576}]"#;
        let in_use = "don't import that pool, which would destroy what vda21 holds now";
        let either = "make sure which of the two vda21 holds; if it is that pool, import it; if not, don't, which would destroy what vda21 holds";
        // What else is on it, where it is mounted, what is open on it.
        for (other, at, holder, swaps, now, asks) in [
            (
                r#""xfs""#,
                r#""/srv""#,
                "",
                None,
                "is in use (xfs mounted at /srv)",
                in_use,
            ),
            (
                r#""xfs""#,
                "",
                "",
                None,
                "has the signature of xfs too",
                either,
            ),
            (
                r#""swap""#,
                "",
                "",
                Some(swaps),
                "is in use (active swap)",
                in_use,
            ),
            (
                r#""swap""#,
                "",
                "",
                None,
                "has the signature of swap too",
                either,
            ),
            (
                "",
                "",
                r#""dm-9""#,
                None,
                "is in use (with dm-9 on it)",
                in_use,
            ),
        ] {
            let one = part(21, DATA, &content(other), holder)
                .replace(r#""mounted_at": []"#, &format!(r#""mounted_at": [{at}]"#));
            let two = part(22, DATA, &content(""), "");
            let mut l = with_parts("chimera-zfs", &[one, two]);
            let both = label("tank", "77", 0, r#"vda21", "vda22"#);
            add(&mut l, LABELS, &format!("[{both}]"));
            if let Some(swaps) = swaps {
                l.at_mut(&["storage"]).unwrap().put("swaps", json(swaps));
            }
            let says = format!(
                "ZFS pool tank has labels on disk but wasn't imported when the dump was made, so its properties and datasets weren't recorded; vda21, which has its labels, {now}, so a restore would be refused: {asks}: save what vda21 holds, clear those labels (`zpool labelclear -f /dev/vda21`) and make vda21 anew; setup can't leave it out: what vda21 holds now would go with it"
            );
            for lo in [vec![], left([pool("tank", "77"), dataset("tank")])] {
                let view = leaving_out(&lo);
                assert_eq!(uncovered(&l, &view).unwrap(), [], "{now}");
                assert_eq!(plan(&l, &view).unwrap_err().text, says);
                // Said once by setup too, not again in load's words.
                assert_eq!(plan_restorable(&l, &view).unwrap_err().text, says);
                let devs = coverage::devices(&l);
                let out = coverage::Out::of(&l, &devs, &view);
                assert!(out.devices.is_empty() && out.labels.is_empty(), "{now}");
            }
        }
    }

    /// So are labels that the imported pools account for: another pool's of
    /// an imported one's name, an imported one's on a device it no longer has,
    /// and a spare's.
    #[test]
    fn an_old_label_of_no_other_pool_under_something_else() {
        // autorewritten
        let xfs = r#"{"type": "zfs_member", "usage": "filesystem", "uuid": "77", "other_signatures": ["xfs"]}"#;
        let imported = corpus("chimera-zfs");
        let imported = imported.arr_at(&["storage", "zfs", "tools", "imported_pools"]);
        let name = imported[0].get_str("name").unwrap();
        let namesake = label(name, "77", 0, "vda21");
        let spare = r#"{"name": null, "pool_guid": "", "state": 3, "member_devices": ["vda21"]}"#;
        for (label, whose) in [
            (
                Some(namesake.as_str()),
                "that wasn't imported when the dump was made (the imported",
            ),
            // (The dump has one record of each pool.)
            (None, "which was imported without it when the dump was made"),
            (
                Some(spare),
                "spare or cache device, but is none of an imported pool",
            ),
        ] {
            let mut l = with_parts("chimera-zfs", &[part(21, DATA, xfs, "")]);
            if let Some(label) = label {
                add(&mut l, LABELS, &format!("[{label}]"));
            } else {
                let devices = [LABELS, &["0", "member_devices"]].concat();
                add(&mut l, &devices, r#"["vda21"]"#);
            }
            for lo in [vec![], left([pool(name, "77")])] {
                let view = leaving_out(&lo);
                for got in [plan(&l, &view), plan_restorable(&l, &view)] {
                    let t = got.unwrap_err().text;
                    assert_starts(&t, "vda21 has the label");
                    assert_has(&t, whose);
                    assert_has(
                        &t,
                        "has the signature of xfs too, so a restore would be refused: ",
                    );
                    assert_eq!(t.matches("a restore would be refused").count(), 1, "{t}");
                }
            }
            // Its partition left out by hand: the dump's warning goes with it.
            // (Not where its labels are those of the pool with / on it.)
            if label.is_none() {
                continue;
            }
            let mut taken = sources::labels_taken(&l).into_iter().flatten();
            let warning = format!("ZFS: {}, and so on", taken.next().unwrap().why);
            l.put("warnings", vec![Value::from(warning)]);
            let lo = left([held(&partuuid(21), "zfs_member 77")]);
            let view = leaving_out(&lo);
            let refused = plan_restorable(&l, &view).err().map(|e| e.text);
            assert_eq!(refused, None, "{whose}");
            let kept = stored::stored(&l, &view);
            assert!(kept.arr_at(&["warnings"]).is_empty(), "{whose}");
        }
    }

    /// An old member of an array that runs without it has the label of the
    /// pool on that array, too, where the superblock is at the end: setup
    /// leaves it out all the same, also when the pool has a volume.
    #[test]
    fn an_old_member_of_an_array_with_a_pool() {
        // autorewritten
        let mut l = with_parts("chimera-zfs", &[part(21, DATA, MD_1, "")]);
        let devices = [LABELS, &["0", "member_devices"]].concat();
        add(&mut l, &devices, r#"["vda21"]"#);
        let swap = r#"[{"name": "zd0", "path": "/dev/zd0", "kind": "disk", "links": ["/dev/zvol/rpool/swap"],
            "holders": [], "partitions": [], "content": {"type": "swap", "uuid": "s-1"}}]"#;
        add(&mut l, &["storage", "other_devices"], swap);
        let lo = leave_all_out(&l);
        assert_eq!(lo.len(), 1, "{lo:?}");
        let view = leaving_out(&lo);
        assert_eq!(uncovered(&l, &view).unwrap(), []);
        plan_restorable(&l, &view).unwrap();
    }

    /// A pool on an array that doesn't run is known by the array's members,
    /// and is left out with them.
    #[test]
    fn a_pool_on_an_array_that_does_not_run() {
        // autorewritten
        let parts = [21, 22].map(|n| part(n, DATA, MD_1, ""));
        let mut l = with_parts("chimera-zfs", &parts);
        let label = label("tank", "77", 0, r#"vda21", "vda22"#);
        add(&mut l, LABELS, &format!("[{label}]"));
        assert_has(
            &refusal(&l, &NONE, "uncovered"),
            "ZFS pool tank (on vda21, vda22) isn't",
        );
        let lo = left([by_uuid("md-1")]);
        assert_eq!(uncovered(&l, &leaving_out(&lo)).unwrap(), []);
    }

    /// QA 9, 19 and 22: a pool with a space in its name (`+` in udev's link
    /// to a volume of it) is planned, taken by load's own plan and left out
    /// by its name as any other.
    #[test]
    fn a_pool_with_a_space_in_its_name() {
        // autorewritten
        for (name, pool, ds) in [
            ("void-zbm-enc", "zroot", "zroot/home"),
            (
                "bs1-ubuntu2610-zfsenc",
                "rpool",
                "rpool/USERDATA/home_v5hcgt",
            ),
        ] {
            let plain = corpus(name);
            let spaced = plain
                .compact()
                .replace(&format!("/dev/zvol/{pool}/"), "/dev/zvol/@/")
                .replace(pool, &format!("my {pool}"))
                .replace("/dev/zvol/@/", &format!("/dev/zvol/my+{pool}/"));
            let spaced = json(&spaced);
            let paths = |l: &Value, view: &Setup<'_>| -> Vec<String> {
                let p = plan_restorable(l, view).unwrap();
                p.entries.into_iter().map(|e| e.path).collect()
            };
            let mut all = paths(&plain, &NONE);
            assert_eq!(paths(&spaced, &NONE), all, "{name}");
            let lo = [left_at(dataset(&format!("my {ds}")), "/home")];
            all.retain(|p| p != "/home");
            assert_eq!(paths(&spaced, &leaving_out(&lo)), all, "{name}");
        }
    }

    // ---- ZFS datasets

    /// F16: an encrypted dataset with its key unloaded, a canmount=noauto
    /// one nothing mounts, one canmount=on nothing mounts.
    #[test]
    fn corpus_datasets() {
        // autorewritten
        let mut l = corpus("void-zbm-enc");
        add(
            &mut l,
            DATASETS,
            r#"[{"name": "zroot/locked", "type": "filesystem", "mountpoint": "/locked", "canmount": "on", "mounted": "no", "keystatus": "unavailable", "encryption": "aes-256-gcm", "encryptionroot": "zroot/locked"},
                {"name": "zroot/noauto", "type": "filesystem", "mountpoint": "/srv/noauto", "canmount": "noauto", "mounted": "no", "keystatus": "available"},
                {"name": "zroot/data", "type": "filesystem", "mountpoint": "/data", "canmount": "on", "mounted": "no", "keystatus": "available"}]"#,
        );
        assert_eq!(
            asked(&l),
            [dataset("zroot/locked"), dataset("zroot/noauto")]
        );
        let t = refusal(&l, &NONE, "zfs_key");
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines.len(), 2, "{t}");
        assert_starts(
            lines[0],
            "ZFS dataset zroot/locked (/locked) is encrypted and its key isn't loaded",
        );
        assert_starts(
            lines[1],
            "ZFS dataset zroot/noauto (canmount=noauto, mountpoint /srv/noauto) isn't mounted",
        );
        let lo = [
            left_at(dataset("zroot/locked"), "/locked"),
            LeftOut {
                id: dataset("zroot/noauto"),
                path: None,
            },
        ];
        let p = plan(&l, &leaving_out(&lo)).unwrap();
        let entries = shown(&p);
        assert!(
            entries.contains(&"/data zroot/data unmounted".to_string()),
            "{entries:?}"
        );
        assert_eq!(p.said.len(), 3, "{:?}", p.said);
        // The target on a recorded disk: the ESP's UUID.
        let esp = device_at(&l, "/boot/efi").uuid.unwrap();
        let setup = Setup {
            left_out: &lo,
            target_uuid: Some(&esp),
        };
        refusal(&l, &setup, "target_recorded");
    }

    /// QA 22: what setup doesn't ask about of a pool, as it can't be mounted
    /// by itself, every run says, and the restore asks before it erases it: a
    /// dataset nothing mounts, with no mount point of its own (one with next
    /// to nothing in it is said only when it is `mountpoint=legacy`: 96 KiB
    /// may be one without files, or one whose files are in its snapshots), and
    /// a volume with no device.  Not one that the dump has a way to mount, or
    /// that is of a pool elsewhere.
    #[test]
    fn what_is_only_said_of_a_pool() {
        // autorewritten
        let mut l = corpus("void-zbm-enc");
        let set = |name: &str, mountpoint: &str, canmount: &str, kib: u64| {
            let ty = if mountpoint == "-" {
                "volume"
            } else {
                "filesystem"
            };
            format!(
                r#"{{"name": "zroot/{name}", "type": "{ty}", "mountpoint": "{mountpoint}", "canmount": "{canmount}",
                    "mounted": "no", "keystatus": "available", "referenced": {}}}"#,
                kib * 1024
            )
        };
        let sets = [
            set("a", "legacy", "noauto", 96),
            set("b", "legacy", "on", 5000),
            set("be", "legacy", "noauto", 5000),
            set("off", "/off", "off", 5000),
            set("off/empty", "/off/empty", "off", 200),
            set("parent", "none", "on", 200),
            set("received", "none", "on", 5000),
            set("shut", "-", "-", 60),
            set("some", "/some", "off", 300),
            set("swap", "-", "-", 60),
            set("vm", "-", "-", 60).replace("zroot/", "tank/"),
        ];
        add(&mut l, DATASETS, &format!("[{}]", sets.join(",")));
        let swap = r#"[{"name": "zd0", "path": "/dev/zd0", "kind": "disk", "links": ["/dev/zvol/zroot/swap"],
            "slaves": [], "holders": [], "size_bytes": 1048576, "mounted_at": [], "partition_table": null, "partitions": [],
            "content": {"type": "swap", "usage": "other", "uuid": "s-1"}}]"#;
        add(&mut l, DISKS, swap);
        let be = r#"[{"path": "/run/bko-be/be", "from": null, "device": null, "fstype": "zfs", "source": "zroot/be", "subvol": null,
            "mount": {"device": "zroot/be", "fstype": "zfs", "options": "ro"}}]"#;
        add(&mut l, SOURCES, be);
        let p = plan(&l, &NONE).unwrap();
        let of_be = |e: &&Entry| e.source == "zroot/be";
        assert_eq!(p.entries.iter().filter(of_be).count(), 1);
        assert_eq!(p.entries.len(), tree("void-zbm-enc").len() + 1);
        let empty = "so not in the backup: a restore makes";
        let asks = ", and asks first if the disk isn't blank";
        let shut = format!("ZFS volume zroot/shut has no device, {empty} it empty{asks}");
        assert_eq!(
            p.said,
            [
                format!(
                    "ZFS datasets zroot/off, zroot/some (canmount=off) aren't mounted, {empty} them empty{asks}"
                ),
                format!(
                    "ZFS datasets zroot/a, zroot/b (mountpoint=legacy) aren't mounted, {empty} them empty{asks}"
                ),
                format!(
                    "ZFS dataset zroot/received (mountpoint=none) isn't mounted, {empty} it empty{asks}"
                ),
                shut.clone(),
            ]
        );
        // Left out by hand, the volume isn't said.
        let lo = left([dataset("zroot/shut")]);
        let said = plan(&l, &leaving_out(&lo)).unwrap().said;
        assert_eq!(said, p.said[..3], "{said:?}");
        let kept = stored::stored(&l, &NONE);
        let list = kept.arr_at(&["storage", "left_out"]).iter();
        assert_eq!(
            list.filter_map(Value::as_str).collect::<Vec<_>>(),
            ["a", "b", "off", "received", "shut", "some"].map(|d| format!("ZFS dataset zroot/{d}"))
        );
        // An empty list says that nothing is missing (load/zfslost.rs).
        let none = stored::stored(&corpus("void-zbm-enc"), &NONE);
        let none = none.at(&["storage", "left_out"]);
        assert_eq!(none, Some(&Value::Arr(Vec::new())));
        // (Where udev says of no device which volume it is.)
        let links = l.at_mut(&["storage", "disks", "1"]).unwrap();
        links.put("links", Value::Arr(Vec::new()));
        let said = plan(&l, &NONE).unwrap().said;
        assert!(!said.iter().any(|t| t.contains("ZFS volume")), "{said:?}");
    }

    // ---- mounts

    /// The dump's own warning of the mounts on disks that aren't recorded
    /// isn't said: `others::check` says each, with its disk.
    #[test]
    fn mounts_on_other_disks_are_said_once() {
        let mut l = corpus("debian13-4kn");
        let of = ["/data, /srv are on disks left out: not in the backup", "x"];
        l.put("warnings", of.map(Value::from).to_vec());
        assert_eq!(restorable::warnings(&l), ["x"]);
        assert_eq!(plan(&l, &NONE).unwrap().said, ["x"]);
    }

    /// A file system mounted at a path that isn't UTF-8 (U+FFFD in the
    /// dump) is refused, unless setup left it out.
    #[test]
    fn a_mount_point_the_dump_cant_name() {
        // autorewritten
        let l = |source: &str| {
            let text = r#"{"storage": {"disks": [{"name": "vda", "partitions": [
                {"name": "vda1", "mounted_at": ["/"],
                 "content": {"type": "ext4", "usage": "filesystem", "uuid": "U-1"}},
                {"name": "vda2", "mounted_at": ["/mnt/caf\ufffd"],
                 "content": {"type": "ext4", "usage": "filesystem", "uuid": "U-2"}}]}],
                "backup_sources": [
                {"path": "/", "from": "/", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1"},
                {"path": "/mnt/caf\ufffd", "from": "/mnt/caf\ufffd", SOURCE}]}}"#;
            json(&text.replace("SOURCE", source))
        };
        let lo = left([by_uuid("U-2")]);
        let own = l(r#""device": "vda2", "fstype": "ext4", "source": "/dev/vda2""#);
        // Two mounts whose paths differ only in that byte: the dump's
        // sources have one, here a USB stick's.
        let usb = l(r#""device": null, "fstype": "vfat", "source": "/dev/sdb1""#);
        for (l, says) in [
            (
                own,
                "/dev/vda2 (ext4): its mount point /mnt/caf\u{fffd} isn't UTF-8",
            ),
            (usb, "vda2 (ext4, UUID U-2)"),
        ] {
            assert_starts(&refusal(&l, &NONE, "uncovered"), says);
            let p = plan(&l, &leaving_out(&lo)).unwrap();
            assert_eq!(shown(&p), ["/ /dev/vda1 live"]);
        }
    }

    /// QA 22 and 42: setup can leave a file system at such a path out, as
    /// anything else no backup would have, unless it is in the tree at a
    /// path that can be named too: that would go with it.
    #[test]
    fn a_mount_point_the_dump_cant_name_left_out() {
        // autorewritten
        // (As JSON has it.)
        const BAD: &str = r"/mnt/caf\ufffd";
        let l = |ty: &str, sources: &[(&str, &str)]| {
            let at: Vec<String> = sources.iter().map(|(p, _)| format!(r#""{p}""#)).collect();
            let p = part(21, DATA, &fs(ty, "e-1"), "").replace(
                r#""mounted_at": []"#,
                &format!(r#""mounted_at": [{}]"#, at.join(", ")),
            );
            let mut l = with_parts("debian13-4kn", &[p]);
            for (p, sub) in sources {
                let s = format!(
                    r#"[{{"path": "{p}", "from": "{p}", "source": "/dev/vda21", "device": "vda21",
                        "fstype": "{ty}", "subvol": {sub}}}]"#
                );
                add(&mut l, SOURCES, &s);
            }
            l
        };
        let ext4 = l("ext4", &[(BAD, "null")]);
        let item = &uncovered(&ext4, &NONE).unwrap()[0];
        assert_eq!(item.id, by_uuid("e-1"));
        assert_eq!(
            plan_restorable(&ext4, &NONE).unwrap_err().text,
            format!(
                "{}: mount it at another path, or leave it out with setup",
                item.why
            )
        );
        let lo = left([item.id.clone()]);
        let view = leaving_out(&lo);
        assert_eq!(uncovered(&ext4, &view).unwrap(), []);
        let p = plan_restorable(&ext4, &view).unwrap();
        assert_eq!(p.entries, tree("debian13-4kn"));
        // Another subvolume of it at /srv.
        let btrfs = l("btrfs", &[(BAD, r#""/a""#), ("/srv", r#""/b""#)]);
        assert_eq!(asked(&btrfs), []);
        assert_ends(
            &plan(&btrfs, &NONE).unwrap_err().text,
            "setup can't leave it out: it is in the backup at /srv too",
        );
    }

    /// A file system hidden by a mount over a directory above its mount point:
    /// the dump has it as no source (holt's covered.rs), so it is refused as
    /// one hidden at its own path is.  Not where its files are read at another
    /// place.
    #[test]
    fn a_mount_hidden_by_one_above_it() {
        // autorewritten
        let l = |seen: &str, more: &str| {
            let text = r#"{"storage": {"disks": [{"name": "vda", "partitions": [
                {"name": "vda1", "mounted_at": ["/"],
                 "content": {"type": "ext4", "usage": "filesystem", "uuid": "U-1"}},
                {"name": "vda2", "mounted_at": ["/data/x"],
                 "content": {"type": "ext4", "usage": "filesystem", "uuid": "U-2"}},
                {"name": "vda3", "mounted_at": ["/data"],
                 "content": {"type": "ext4", "usage": "filesystem", "uuid": "U-3"}}]}],
                "covered_by_recorded": true,
                "mounts": [
                {"target": "/data/x", "device": "vda2", "source": "/dev/vda2", "fstype": "ext4",
                 "covered_by": {"target": "/data", "source": "/dev/vda3", "fstype": "ext4", "device": "vda3"SEEN}}],
                "backup_sources": [
                {"path": "/", "from": "/", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1"},
                {"path": "/data", "from": "/data", "device": "vda3", "fstype": "ext4", "source": "/dev/vda3"}MORE]}}"#;
            json(&text.replace("SEEN", seen).replace("MORE", more))
        };
        assert_starts(
            &refusal(&l("", ""), &NONE, "uncovered"),
            "vda2 (ext4, UUID U-2) is mounted at /data/x, under another file system",
        );
        let bind = r#", {"path": "/x", "from": "/x", "device": "vda2", "fstype": "ext4", "source": "/dev/vda2"}"#;
        plan(&l(r#", "seen": "all""#, bind), &NONE).unwrap();
    }
}
