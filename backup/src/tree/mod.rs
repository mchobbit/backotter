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

#[cfg(test)]
mod left_out_model;
#[cfg(test)]
mod left_out_table;

#[cfg(target_os = "linux")]
pub mod build;
#[cfg(target_os = "linux")]
pub mod facts;
#[cfg(target_os = "linux")]
pub mod prepare;

use crate::config::{Config, LeftOut, LeftOutId, Target};
use crate::exit::{Exit, Stop};
use bko_holt::json::Value;
use bko_holt::report::system_mount;

/// Where the tree is built, in the tool's namespace.
pub const TREE_DIR: &str = "/run/bko-backup/tree";
/// Where hint mounts and datasets nothing mounts are mounted before they
/// are bound into the tree (`HINT_DIR/N`).
pub const HINT_DIR: &str = "/run/bko-backup/hint";
/// The bundle's bko-holt, which runs a hint's command (decision 4).
pub const BUNDLE_HOLT: &str = "/usr/local/lib/backotter/bko-holt";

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
        Self::with(c, &c.left_out)
    }

    /// Config C's, with `LEFT_OUT` for what it leaves out.
    pub fn with(c: &'a Config, left_out: &'a [LeftOut]) -> Self {
        Setup {
            left_out,
            target_uuid: match &c.target {
                Target::Local { uuid } => Some(uuid.as_str()),
                Target::Rest { .. } => None,
            },
        }
    }

    /// Whether setup left out the file system with UUID U.
    pub fn left_out_uuid(&self, u: &str) -> bool {
        self.left_out
            .iter()
            .any(|l| matches!(&l.id, LeftOutId::Uuid(x) if x.eq_ignore_ascii_case(u)))
    }

    /// The entries that name device D: by its UUID, its partition's PARTUUID,
    /// or for a ZFS vdev its pool's GUID.  An earlier setup's (`left_out_by`)
    /// names nothing that setup didn't know of.
    pub fn naming<'d>(&self, d: &'d coverage::Dev) -> impl Iterator<Item = &'a LeftOut> + 'd
    where
        'a: 'd,
    {
        let same = |a: Option<&String>, b: &str| a.is_some_and(|a| a.eq_ignore_ascii_case(b));
        let earlier = |l: &LeftOut| l.path.as_deref() == Some("/");
        self.left_out.iter().filter(move |l| match &l.id {
            LeftOutId::Uuid(u) => same(d.uuid.as_ref(), u) && !(d.unasked && earlier(l)),
            LeftOutId::Partuuid(p) | LeftOutId::Held { partuuid: p, .. } => {
                same(d.partuuid.as_ref(), p)
            }
            LeftOutId::Pool { guid, .. } => {
                d.fstype.as_deref() == Some("zfs_member") && same(d.uuid.as_ref(), guid)
            }
            LeftOutId::Dataset(_) => false,
        })
    }

    /// Whether setup left out what device D holds: an entry names it, and it
    /// is still what setup saw (`coverage::unlike`); or it is a ZFS volume
    /// of a dataset, or of a pool, that is left out.
    pub fn left_out_device(&self, d: &coverage::Dev) -> bool {
        self.naming(d).any(|l| coverage::unlike(l, d).is_none())
            || d.volume
                .as_deref()
                .is_some_and(|v| self.left_out_dataset(v))
            || d.pool.as_deref().is_some_and(|g| self.left_out_pool(g))
    }

    /// Whether setup left out the ZFS pool with GUID G.
    pub fn left_out_pool(&self, g: &str) -> bool {
        self.left_out
            .iter()
            .any(|l| matches!(&l.id, LeftOutId::Pool { guid, .. } if guid == g))
    }

    /// Whether setup left out dataset DS, or a dataset it is under.
    pub fn left_out_dataset(&self, ds: &str) -> bool {
        self.left_out.iter().any(|l| match &l.id {
            LeftOutId::Dataset(x) => {
                ds == x
                    || ds
                        .strip_prefix(x.as_str())
                        .is_some_and(|r| r.starts_with('/'))
            }
            LeftOutId::Uuid(_)
            | LeftOutId::Partuuid(_)
            | LeftOutId::Held { .. }
            | LeftOutId::Pool { .. } => false,
        })
    }

    /// Whether an entry names what ID names: a partition whatever is on it,
    /// a pool by its GUID, or by its name where one of the two has no GUID.
    pub fn left_out_id(&self, id: &LeftOutId) -> bool {
        let mut entries = self.left_out.iter().map(|l| &l.id);
        match id {
            LeftOutId::Uuid(u) => self.left_out_uuid(u),
            LeftOutId::Partuuid(u) | LeftOutId::Held { partuuid: u, .. } => entries.any(|e| {
                matches!(e, LeftOutId::Partuuid(x) | LeftOutId::Held { partuuid: x, .. }
                    if x.eq_ignore_ascii_case(u))
            }),
            LeftOutId::Dataset(d) => {
                let pool = sources::pool_of(d);
                self.left_out_dataset(d)
                    || entries.any(|e| matches!(e, LeftOutId::Pool { name, .. } if name == pool))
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
    /// The texts of those no run was refused for before `Config::asked_all`.
    pub unasked: Vec<String>,
    /// The devices, by kernel name, that these are about.
    pub unasked_on: std::collections::BTreeSet<String>,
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
            LeftOutId::Uuid(x) | LeftOutId::Partuuid(x) | LeftOutId::Held { partuuid: x, .. } => {
                e.eq_ignore_ascii_case(x)
            }
            LeftOutId::Dataset(x) => e == x,
            LeftOutId::Pool { name, guid } => e == name || e == guid,
        }
    }
}

impl Refusals {
    pub fn add(&mut self, code: &'static str, text: String) {
        if !self.list.iter().any(|(_, t)| *t == text) {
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
        let first = |then: &str| match todo {
            "" => String::new(),
            t => format!("{t}{then}"),
        };
        match way_out {
            Ok(LeftOut { id, path }) => {
                // The other names are in WHY.
                let by = match &id {
                    LeftOutId::Partuuid(u) | LeftOutId::Held { partuuid: u, .. } => {
                        format!(" (PARTUUID {u})")
                    }
                    LeftOutId::Uuid(_) | LeftOutId::Dataset(_) | LeftOutId::Pool { .. } => {
                        String::new()
                    }
                };
                self.add(
                    code,
                    format!("{why}: {}leave it out with setup{by}", first(", or ")),
                );
                if !self.items.iter().any(|i| i.id == id) {
                    self.items.push(Item { id, path, why });
                }
            }
            Err(no) => self.add(
                code,
                format!("{why}: {}setup can't leave it out: {no}", first("; ")),
            ),
        }
    }

    /// `uncovered`, of what is on devices ON, which a setup from before
    /// `Config::asked_all` never asked about: its runs only say it
    /// (`plan_run`).
    pub fn uncovered_unasked(
        &mut self,
        on: &[String],
        why: String,
        todo: &str,
        way_out: Result<LeftOut, String>,
    ) {
        self.since(on, |r| r.uncovered("uncovered", why, todo, way_out));
    }

    /// `add`, of the same.
    pub fn add_unasked(&mut self, on: &[String], code: &'static str, text: String) {
        self.since(on, |r| r.add(code, text));
    }

    /// REFUSE, what it adds put in `unasked` too.
    fn since(&mut self, on: &[String], refuse: impl FnOnce(&mut Self)) {
        self.unasked_on.extend(on.iter().cloned());
        let n = self.list.len();
        refuse(self);
        let new = self.list[n..].iter().map(|(_, t)| t.clone());
        self.unasked.extend(new);
    }

    /// Ok when there is none; else one Stop (exit 3) with the first's code
    /// and every reason.
    ///
    /// # Errors
    ///
    /// There are reasons.
    pub fn result(self) -> Result<(), Stop> {
        match self.list.first() {
            None => Ok(()),
            Some((code, _)) => {
                let texts: Vec<String> = self.list.iter().map(|(_, t)| t.clone()).collect();
                Err(Stop::new(Exit::Refused, code, texts.join("\n")))
            }
        }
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
    let (plan, r) = judge(layout, setup)?;
    r.result()?;
    Ok(plan)
}

/// `plan` for a run on a machine whose setup wrote CONFIG.  With one from
/// before `Config::asked_all`, a run goes on where it did then, and each
/// thing it would be refused for now is returned as a line, with what to do.
/// A run that was refused then is, for all of it.
///
/// # Errors
///
/// `plan`'s.
pub fn plan_run(layout: &Value, config: &Config) -> Result<(Plan, Vec<String>), Stop> {
    let left_out = left_out_by(config);
    let (plan, r) = judge(layout, &Setup::with(config, &left_out))?;
    if config.asked_all || r.list.iter().any(|(_, t)| !r.unasked.contains(t)) {
        r.result()?;
        return Ok((plan, Vec::new()));
    }
    let again = r.unasked.into_iter().map(|l| {
        if l.contains("run setup again") {
            l
        } else {
            format!("run `bko-backup setup` again, which hasn't asked about this yet: {l}")
        }
    });
    Ok((plan, again.collect()))
}

/// What a run leaves out by CONFIG.  Before `Config::asked_all` a file system
/// left out by its UUID was, wherever the system had come to mount it.  With
/// such a config it still is, and the run says so (`Out::in_use`): its entry
/// is as of one at `/`, where setup leaves out nothing, so that
/// `coverage::unlike` finds no other use of it.
pub fn left_out_by(config: &Config) -> Vec<LeftOut> {
    let mut left_out = config.left_out.clone();
    let seen = |l: &LeftOut| l.path.as_deref().is_some_and(system_mount);
    for l in &mut left_out {
        if !config.asked_all && matches!(l.id, LeftOutId::Uuid(_)) && !seen(l) {
            l.path = Some("/".into());
        }
    }
    left_out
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
    let (plan, mut r) = judge(layout, setup)?;
    let refused = unrestorable(layout, setup).list.into_iter();
    r.list
        .extend(refused.filter(|(code, _)| *code != restorable::ASKED));
    r.result()?;
    Ok(plan)
}

/// What `plan_restorable` refuses that setup can leave out, in the order
/// found.
///
/// # Errors
///
/// Bad layout: exit 1.
pub fn uncovered(layout: &Value, setup: &Setup<'_>) -> Result<Vec<Item>, Stop> {
    let mut items = judge(layout, setup)?.1.items;
    for i in unrestorable(layout, setup).items {
        if !items.iter().any(|x| x.id == i.id) {
            items.push(i);
        }
    }
    Ok(items)
}

/// Why a restore of LAYOUT would be refused.
fn unrestorable(layout: &Value, setup: &Setup<'_>) -> Refusals {
    restorable::refused(layout, &coverage::devices(layout), setup)
}

/// `plan`, with the refusals it gives.
fn judge(layout: &Value, setup: &Setup<'_>) -> Result<(Plan, Refusals), Stop> {
    let srcs = sources::parse(layout).map_err(|e| Stop::new(Exit::Failed, "layout", e))?;
    let pools = sources::layout_pools(layout);
    let mut r = Refusals::default();
    let (mut entries, mut said) = sources::select(&srcs, &pools, &mut r);
    if !entries.iter().any(|e| e.path == "/") {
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
    // (A pool in a left-out container has no line of its own.)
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
    coverage::named(&entries, &devs, &mut r);
    coverage::changed(&devs, setup, &mut r);
    said.extend(restorable::warnings(&stored::stored(layout, setup)));
    let refused = unrestorable(layout, setup).list;
    said.extend(refused.into_iter().map(|(_, t)| t));
    Ok((Plan { entries, said }, r))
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
    let mut dropped = std::collections::BTreeSet::new();
    entries.retain(|e| {
        if e.path == "/" {
            return true;
        }
        let dev = e.device.as_deref().or(match &e.origin {
            Origin::Hint(h) | Origin::Unmounted(h) => Some(h.device.as_str()),
            Origin::Live { .. } | Origin::View(_) | Origin::Nested(_) => None,
        });
        if !out.mount(Some(&e.fstype), Some(&e.source), dev) {
            return true;
        }
        let what = format!("{} ({} {})", e.path, e.fstype, e.source);
        if out.in_use(&e.path) {
            // (Its device is left out.)
            r.add_unasked(
                &[],
                "uncovered",
                format!(
                    "{what} is in what setup left out, but the system uses it now: run setup again, to back it up"
                ),
            );
        }
        said.push(format!(
            "{what}: left out by setup: not in the backup, and a restore doesn't bring it back"
        ));
        if e.fstype == "zfs" {
            dropped.insert(e.source.clone());
        }
        false
    });
    dropped
}

/// Whether P is a plain absolute path: `/`, or `/` and components that
/// are neither empty, `.` nor `..`, with no NUL and no `/` at its end.
pub fn path_ok(p: &str) -> bool {
    p == "/"
        || (p.starts_with('/')
            && !p.contains('\0')
            && p[1..]
                .split('/')
                .all(|c| !c.is_empty() && c != "." && c != ".."))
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
    use crate::config::LeftOut;

    #[test]
    fn paths() {
        for p in ["/", "/a", "/a b/c", "/.bko-holt"] {
            assert!(path_ok(p), "{p}");
        }
        for p in ["", "a", "/a/", "//a", "/a//b", "/a/./b", "/a/..", "/a\0b"] {
            assert!(!path_ok(p), "{p:?}");
        }
        assert!(components("/").is_empty());
        assert_eq!(components("/a/b"), ["a", "b"]);
    }

    #[test]
    fn setup_matches() {
        let lo = [
            LeftOut {
                id: LeftOutId::Uuid("AB-CD".into()),
                path: Some("/srv".into()),
            },
            LeftOut {
                id: LeftOutId::Dataset("tank/a".into()),
                path: None,
            },
        ];
        let s = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        assert!(s.left_out_uuid("ab-cd") && !s.left_out_uuid("ab"));
        assert!(s.left_out_dataset("tank/a") && s.left_out_dataset("tank/a/b"));
        assert!(!s.left_out_dataset("tank/ab") && !s.left_out_dataset("tank"));
        let l = s.left_out_lines();
        assert_eq!(
            l[0],
            "the file system with UUID AB-CD (/srv) is left out: a restore doesn't bring it back"
        );
        assert_eq!(
            l[1],
            "ZFS dataset tank/a is left out: a restore doesn't bring it back"
        );
    }

    pub(crate) fn corpus(name: &str) -> Value {
        let p = format!(
            "{}/../holt/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        bko_holt::json::parse(&std::fs::read_to_string(&p).unwrap()).unwrap()
    }

    /// ITEMS (as the dump writes them) added to layout L's list AT.
    pub(crate) fn add(l: &mut Value, at: &[&str], items: &str) {
        let items = bko_holt::json::parse(items).unwrap();
        l.at_mut(at)
            .and_then(Value::as_array_mut)
            .unwrap()
            .extend(items.as_array().unwrap().iter().cloned());
    }

    /// The first disk's partition N of TYPE, holding CONTENT, open as
    /// HOLDERS; its PARTUUID ends in N.  It lies before the disk's own
    /// partitions.
    pub(crate) fn part(n: u32, ty: &str, content: &str, holders: &str) -> String {
        format!(
            r#"{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "type": "{ty}",
                "uuid": "bc000000-0000-4000-8000-0000000000{n:02}", "links": [], "size_bytes": 32768,
                "start_lba": {}, "sectors": 8,
                "holders": [{holders}], "mounted_at": [], "content": {content}}}"#,
            8 * n
        )
    }

    const PARTS: &[&str] = &["storage", "disks", "0", "partitions"];
    const DATA: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";

    fn fs(ty: &str, uuid: &str) -> String {
        format!(r#"{{"type": "{ty}", "usage": "filesystem", "uuid": "{uuid}"}}"#)
    }

    fn left(ids: impl IntoIterator<Item = LeftOutId>) -> Vec<LeftOut> {
        ids.into_iter()
            .map(|id| LeftOut { id, path: None })
            .collect()
    }

    /// QA 22: what is on a recorded disk and in no backup has a name that
    /// lasts to leave it out by: its UUID, or its partition's PARTUUID when
    /// another device has that UUID too.  With all of it left out the rest
    /// plans, and each is said.
    #[test]
    fn what_no_backup_has_can_be_left_out() {
        let mut l = corpus("debian13-4kn");
        let root = l
            .arr_at(PARTS)
            .iter()
            .find(|p| {
                p.arr_at(&["mounted_at"])
                    .iter()
                    .any(|m| m.as_str() == Some("/"))
            })
            .and_then(|p| p.str_at(&["content", "uuid"]))
            .unwrap()
            .to_string();
        let md = r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "md-1"}"#;
        let parts = [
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
            part(26, DATA, md, ""),
            part(27, DATA, md, ""),
            // A member an array that runs without it has no use for.
            part(28, DATA, &md.replace("md-1", "md-2"), r#""md2""#),
            part(29, DATA, &md.replace("md-1", "md-2"), ""),
        ];
        add(&mut l, PARTS, &format!("[{}]", parts.join(",")));
        let uuid = |u: &str| LeftOutId::Uuid(u.into());
        let held = |n: u32, holds: &str| LeftOutId::Held {
            partuuid: format!("bc000000-0000-4000-8000-0000000000{n}"),
            holds: holds.into(),
        };
        let items = uncovered(&l, &NONE).unwrap();
        let ids: Vec<LeftOutId> = items.iter().map(|i| i.id.clone()).collect();
        assert_eq!(
            ids,
            [
                uuid("01D8"),
                held(22, &format!("ext4 {root}")),
                held(23, "ext4 e-1"),
                held(24, "ext4 e-1"),
                uuid("l-1"),
                uuid("md-1"),
                held(29, "linux_raid_member md-2")
            ]
        );
        assert!(
            items[0]
                .why
                .starts_with("vda21 (ntfs, UUID 01D8) is on a recorded disk")
        );
        let s = plan(&l, &NONE).unwrap_err();
        assert_eq!((s.exit, s.code), (Exit::Refused, "uncovered"));
        let lines: Vec<&str> = s.text.lines().collect();
        assert_eq!(lines.len(), 8, "{}", s.text);
        assert!(
            lines[0].ends_with(", or leave it out with setup"),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].ends_with(
                ", or leave it out with setup (PARTUUID bc000000-0000-4000-8000-000000000022)"
            ),
            "{}",
            lines[1]
        );
        let lo = left(ids);
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let p = plan(&l, &view).unwrap();
        assert_eq!(
            p.entries,
            plan(&corpus("debian13-4kn"), &NONE).unwrap().entries
        );
        assert_eq!(p.said.len(), 8, "{:?}", p.said);
        assert_eq!(
            p.said[0],
            "vda21 (ntfs, UUID 01D8): left out by setup (UUID 01D8): a restore brings it back empty"
        );
        assert!(uncovered(&l, &view).unwrap().is_empty());
        assert_eq!(
            view.left_out_lines()[1],
            "the partition with PARTUUID bc000000-0000-4000-8000-000000000022 is left out: a restore doesn't bring it back"
        );
    }

    /// QA 22: a LUKS container left out closed stays left out while it is
    /// open, whether what is in it is mounted or not.
    #[test]
    fn a_left_out_container_opened_later() {
        let luks = r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "l-1"}"#;
        let lo = left([LeftOutId::Uuid("L-1".into())]);
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        for mounted in [false, true] {
            let mut l = corpus("debian13-4kn");
            add(
                &mut l,
                PARTS,
                &format!("[{}]", part(21, DATA, luks, r#""dm-7""#)),
            );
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
                .put("dm_devices", Value::Arr(Vec::new()));
            add(&mut l, &["storage", "dm_devices"], &inner);
            if mounted {
                add(
                    &mut l,
                    &["storage", "backup_sources"],
                    r#"[{"path": "/private", "from": "/private", "source": "/dev/mapper/private", "device": "dm-7", "fstype": "btrfs", "subvol": null}]"#,
                );
            }
            // Not left out, it is refused; for its subvolume, mounted.
            let s = plan(&l, &NONE).unwrap_err();
            let code = if mounted {
                "uncovered_subvol"
            } else {
                "uncovered"
            };
            assert_eq!(s.code, code, "{}", s.text);
            let p = plan(&l, &view).unwrap();
            assert_eq!(
                p.entries,
                plan(&corpus("debian13-4kn"), &NONE).unwrap().entries
            );
            assert_eq!(p.said.len(), 1, "{:?}", p.said);
            assert!(p.said[0].contains("left out by setup"), "{:?}", p.said);
            // The system has come to use what is in it.
            if mounted {
                let l = l.pretty().replace("/private\"", "/home\"");
                let l = bko_holt::json::parse(&l).unwrap();
                let s = plan(&l, &view).unwrap_err();
                assert_eq!((s.exit, s.code), (Exit::Refused, "uncovered"));
                assert_eq!(
                    s.text,
                    "/home (btrfs /dev/mapper/home) is in what setup left out, but the system uses it now: run setup again, to back it up"
                );
            }
        }
    }

    /// QA 44: an LVM physical volume of an open group that no LV is on
    /// (`vgextend` just added it, or it has only a thin pool's spare, which
    /// LVM never activates) holds nothing and can't be opened: it stops
    /// neither setup nor a run, and setup doesn't offer to leave it out,
    /// which would leave out an LV made on it later.  One with an LV on it
    /// that isn't active stops both, as does one of a group that isn't open.
    #[test]
    fn a_physical_volume_no_lv_is_on() {
        const VGS: &[&str] = &["storage", "lvm", "volume_groups"];
        let pv = r#"[{"name": "pv1", "id": "pv-1", "device_hint": "/dev/vdb", "dev_size_bytes": 8589934592,
                      "pe_start_bytes": 1048576, "pe_count": 2047, "status": ["ALLOCATABLE"], "device": "vdb"}]"#;
        // Nothing is open on it (sysfs, checked with LVM 2.03.31).
        let with_vdb = || {
            let mut l = corpus("gentoo");
            add(
                &mut l,
                &["storage", "disks"],
                r#"[{"name": "vdb", "path": "/dev/vdb", "kind": "disk", "size_bytes": 8589934592,
                     "logical_sector_size": 512, "links": [], "holders": [], "slaves": [], "mounted_at": [],
                     "partition_table": null, "partitions": [],
                     "content": {"type": "LVM2_member", "usage": "raid", "uuid": "pv-1"}}]"#,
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
                r#"[{{"name": "{name}", "id": "lv-9", "status": ["READ", "WRITE"], "flags": [], "size_bytes": 4194304,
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
            r#"[{{"name": "vg1", "id": "vg-1", "physical_volumes": {pv}, "logical_volumes": []}}]"#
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
            assert_eq!(items[0].id, LeftOutId::Uuid("pv-1".into()));
            assert!(
                items[0].why.starts_with("LVM physical volume vdb"),
                "{items:?}"
            );
        }
    }

    /// QA 22, 2: a pool is left out by its GUID too: another one that is
    /// later given its name is in the backup, or refused, by itself.
    #[test]
    fn another_pool_of_a_left_out_pools_name() {
        let with = |guid: &str, imported: bool| {
            let mut l = corpus("chimera-zfs");
            let member =
                format!(r#"{{"type": "zfs_member", "usage": "filesystem", "uuid": "{guid}"}}"#);
            add(&mut l, PARTS, &format!("[{}]", part(21, DATA, &member, "")));
            let zfs = |k: &'static [&'static str]| [&["storage", "zfs"], k].concat();
            let labels = zfs(&["pools_from_labels"]);
            add(
                &mut l,
                &labels,
                &format!("[{}]", label("tank", guid, 1, "vda21")),
            );
            if imported {
                add(
                    &mut l,
                    &zfs(&["tools", "imported_pools"]),
                    &format!(r#"[{{"name": "tank", "properties": {{"guid": "{guid}"}}}}]"#),
                );
                add(
                    &mut l,
                    &zfs(&["tools", "datasets"]),
                    r#"[{"name": "tank", "type": "filesystem", "mountpoint": "/srv", "canmount": "on", "mounted": "yes"}]"#,
                );
                add(
                    &mut l,
                    &["storage", "backup_sources"],
                    r#"[{"path": "/srv", "from": "/srv", "source": "tank", "device": null, "fstype": "zfs", "subvol": null}]"#,
                );
            }
            l
        };
        let lo = leave_all_out(&with("77", false));
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let srv = |p: &Plan| p.entries.iter().any(|e| e.path == "/srv");
        // The same one, imported during a run or not.
        for imported in [false, true] {
            let p = plan(&with("77", imported), &view).unwrap();
            assert!(!srv(&p) && p.said.iter().any(|l| l.contains("left out by setup")));
        }
        let p = plan(&with("88", true), &view).unwrap();
        assert!(srv(&p), "{:?}", p.said);
        assert!(
            !p.said.iter().any(|l| l.contains("left out")),
            "{:?}",
            p.said
        );
        let s = plan(&with("88", false), &view).unwrap_err();
        assert!(
            s.text
                .starts_with("ZFS pool tank (on vda21) isn't imported"),
            "{}",
            s.text
        );
    }

    /// QA 9: a run says what the dump warns of and what load would refuse
    /// in the layout, and saves the files all the same; setup stops on the
    /// latter.  A mounted file system bko-holt doesn't recognise can be left
    /// out, unless the system needs it.
    #[test]
    #[allow(clippy::too_many_lines, reason = "the layouts, one by one")]
    fn what_load_would_refuse() {
        let with = |content: &str, ty: &str, at: &str| {
            let mut l = corpus("debian13-4kn");
            let p = part(21, DATA, content, "")
                .replace(r#""mounted_at": []"#, &format!(r#""mounted_at": ["{at}"]"#));
            add(&mut l, PARTS, &format!("[{p}]"));
            add(
                &mut l,
                &["storage", "mounts"],
                &format!(
                    r#"[{{"target": "{at}", "source": "/dev/vda21", "fstype": "{ty}", "device": "vda21", "root": "/", "options": "rw"}}]"#
                ),
            );
            add(
                &mut l,
                &["storage", "backup_sources"],
                &format!(
                    r#"[{{"path": "{at}", "from": "{at}", "source": "/dev/vda21", "device": "vda21", "fstype": "{ty}", "subvol": null}}]"#
                ),
            );
            l
        };
        let said = |l: &Value, setup: &Setup<'_>| plan(l, setup).unwrap().said;
        // A warning load doesn't refuse for.
        let warning = "btrfs b-1: `btrfs subvolume list /` failed";
        let warned = |l: &mut Value| {
            l.put("warnings", Value::Arr(vec![Value::from(warning)]));
        };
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
        let lines = said(&l, &NONE);
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0], warning);
        assert!(
            lines[1].starts_with(
                "a restore would be refused: vda21: its XFS has a realtime section (4096 blocks"
            ),
            "{lines:?}"
        );
        let stop = plan_restorable(&l, &NONE).unwrap_err();
        assert_eq!(
            (stop.exit, stop.code, stop.text.as_str()),
            (Exit::Refused, "load_refuses", lines[1].as_str())
        );
        assert!(
            stop.text.ends_with(
                ": move its files to a file system it can make, or leave it out with setup"
            ),
            "{}",
            stop.text
        );
        let lo = leave_all_out(&l);
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let p = plan_restorable(&l, &view).unwrap();
        assert_eq!(
            p.entries,
            plan(&corpus("debian13-4kn"), &NONE).unwrap().entries
        );
        // What it doesn't recognise.
        let l = with("null", "reiserfs", "/data");
        let stop = plan_restorable(&l, &NONE).unwrap_err();
        assert_eq!(
            stop.text,
            "a restore would be refused: bko-holt doesn't recognise the file system on vda21 (reiserfs at /data), so it can't make it again: move its files to a file system it can make, or leave it out with setup (PARTUUID bc000000-0000-4000-8000-000000000021)"
        );
        assert_eq!(said(&l, &NONE), [stop.text]);
        let ids: Vec<LeftOutId> = uncovered(&l, &NONE)
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(
            ids,
            [LeftOutId::Partuuid(
                "bc000000-0000-4000-8000-000000000021".into()
            )]
        );
        let lo = left(ids);
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let p = plan_restorable(&l, &view).unwrap();
        assert_eq!(
            p.entries,
            plan(&corpus("debian13-4kn"), &NONE).unwrap().entries
        );
        assert_eq!(p.said.len(), 1, "{:?}", p.said);
        assert!(p.said[0].contains("left out by setup"), "{:?}", p.said);
        // At one of the system's own mount points it stays.
        let l = with("null", "reiserfs", "/var");
        assert_eq!(uncovered(&l, &NONE).unwrap(), []);
        let t = plan_restorable(&l, &NONE).unwrap_err().text;
        assert!(
            t.ends_with("setup can't leave it out: the system has it at /var"),
            "{t}"
        );
    }

    /// QA 9, 22: what load can't make stops setup only until it is left out,
    /// whatever it is: the restore is then of a layout without it.
    #[test]
    fn what_load_can_not_make_can_be_left_out() {
        let plain = plan(&corpus("debian13-4kn"), &NONE).unwrap();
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
            let mut disk = corpus("debian13-4kn");
            let p = part(31, DATA, &format!("{{{held}}}"), "");
            add(&mut disk, PARTS, &format!("[{p}]"));
            // In the place of the group's swap.
            let mut lv = corpus("elementary8");
            for (list, dev) in [("fstab", "resolves_to"), ("swaps", "device")] {
                lv.at_mut(&["storage", list])
                    .and_then(Value::as_array_mut)
                    .unwrap()
                    .retain(|e| e.get_str(dev) != Some("dm-1"));
            }
            lv.at_mut(&["storage", "dm_devices", "1"]).unwrap().put(
                "content",
                bko_holt::json::parse(&format!("{{{held}}}")).unwrap(),
            );
            let of_lv = plan(&corpus("elementary8"), &NONE).unwrap();
            for (l, dev, plain) in [(disk, "vda31", &plain), (lv, "dm-1", &of_lv)] {
                // (A volume has no other name than what it holds.)
                if dev == "dm-1" && !held.contains("uuid") {
                    continue;
                }
                let lo = leave_all_out(&l);
                let view = Setup {
                    left_out: &lo,
                    target_uuid: None,
                };
                let refused = |s: &Setup<'_>| plan_restorable(&l, s).err().map(|s| s.text);
                let (before, after) = (refused(&NONE), refused(&view));
                if (before.is_some(), lo.len(), &after) != (true, 1, &None) {
                    wrong.push(format!("{held} on {dev}: {before:?}, {lo:?}, {after:?}"));
                }
                assert_eq!(plan(&l, &view).unwrap().entries, plain.entries, "{held}");
                // (Nor has an older load anything to refuse.)
                let kept = stored::stored(&l, &view);
                let mut devs = coverage::each(&kept).into_iter();
                let d = devs
                    .find(|(d, _)| d.get_str("name") == Some(dev))
                    .unwrap()
                    .0;
                assert_eq!(d.get("content"), Some(&Value::Null), "{held}");
                assert!(d.str_at(&["left_out", "type"]).is_some(), "{held}");
            }
        }
        assert_eq!(wrong, Vec::<String>::new());
    }

    /// QA 22: a closed volume group with an LV that load can't make (RAID, a
    /// cache, a snapshot) or with a disk missing stops setup only until it is
    /// left out: the kept layout hasn't the group, opened at the run or not.
    /// One load can make stays: an older stick's asks about each of its LVs.
    #[test]
    fn a_closed_group_that_load_can_not_make() {
        const VGS: &[&str] = &["storage", "lvm", "volume_groups"];
        const PV: &str = r#""dev_size_bytes": 8589934592, "pe_start_bytes": 1048576, "pe_count": 2047, "status": ["ALLOCATABLE"]"#;
        let group = |segment: &str, second: &str, open: bool| {
            let mut l = corpus("gentoo");
            let holders = if open { r#"["dm-9"]"# } else { "[]" };
            let disk = format!(
                r#"[{{"name": "vdb", "path": "/dev/vdb", "kind": "disk", "size_bytes": 8589934592, "logical_sector_size": 512,
                     "links": [], "holders": {holders}, "slaves": [], "mounted_at": [], "partition_table": null, "partitions": [],
                     "content": {{"type": "LVM2_member", "usage": "raid", "uuid": "pv-1"}}}}]"#
            );
            add(&mut l, &["storage", "disks"], &disk);
            let active = if open { r#""dm-9""# } else { "null" };
            let vg = format!(
                r#"[{{"name": "vg1", "id": "vg-1", "extent_size_bytes": 4194304, "status": ["RESIZEABLE", "READ", "WRITE"], "seqno": 4,
                     "physical_volumes": [{{"name": "pv0", "id": "pv-1", "device_hint": "/dev/vdb", {PV}, "device": "vdb"}}{second}],
                     "logical_volumes": [{{"name": "old", "id": "lv-9", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": 4194304,
                       "segments": [{{"start_extent": 0, "extent_count": 1, {segment}}}], "active_device": {active}}}]}}]"#
            );
            add(&mut l, VGS, &vg);
            if open {
                let lv = format!(
                    r#"[{{"name": "dm-9", "path": "/dev/dm-9", "links": ["/dev/vg1/old"], "size_bytes": 4194304, "slaves": ["vdb"], "holders": [],
                         "mounted_at": [], "dm": {{"dm_name": "vg1-old", "target": "lvm", "vg": "vg1", "lv": "old"}}, "content": {}}}]"#,
                    fs("ext4", "e-9")
                );
                add(&mut l, &["storage", "dm_devices"], &lv);
            }
            l
        };
        let plain = plan(&corpus("gentoo"), &NONE).unwrap();
        let missing = format!(
            r#", {{"name": "pv1", "id": "pv-2", "device_hint": "/dev/vdc", {PV}, "device": null}}"#
        );
        let on_pv0 = r#""type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]"#;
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
            (on_pv0, missing.as_str()),
            (on_pv0, ""),
        ] {
            let stays = (segment, second) == (on_pv0, "");
            let l = group(segment, second, false);
            let lo = leave_all_out(&l);
            let view = Setup {
                left_out: &lo,
                target_uuid: None,
            };
            assert_eq!(lo.len(), 1, "{lo:?}");
            assert_eq!(lo[0].id, LeftOutId::Uuid("pv-1".into()));
            match plan_restorable(&l, &view) {
                Ok(p) => assert_eq!(p.entries, plain.entries, "{segment}"),
                Err(e) => wrong.push(format!("{segment}: {}", e.text)),
            }
            for l in [l, group(segment, second, true)] {
                let kept = stored::stored(&l, &view);
                let is = |g: &&Value| g.get_str("name") == Some("vg1");
                let there = kept.arr_at(VGS).iter().any(|g| is(&g));
                if there != stays {
                    wrong.push(format!("{segment}: the group is there: {there}"));
                }
                let mut disks = kept.arr_at(&["storage", "disks"]).iter();
                let vdb = disks.find(|d| d.get_str("name") == Some("vdb")).unwrap();
                assert_eq!(vdb.str_at(&["content", "type"]), Some("LVM2_member"));
                assert_eq!(vdb.get("left_out"), Some(&Value::Bool(true)));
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
        const DM: &[&str] = &["storage", "dm_devices"];
        const PV: &str = r#""dev_size_bytes": 8589934592, "pe_start_bytes": 1048576, "pe_count": 2047, "status": ["ALLOCATABLE"]"#;
        let group = |second: &str| {
            let mut l = corpus("gentoo");
            let disk = r#"[{"name": "vdb", "path": "/dev/vdb", "kind": "disk", "size_bytes": 8589934592, "logical_sector_size": 512,
                 "links": [], "holders": ["dm-9"], "slaves": [], "mounted_at": [], "partition_table": null, "partitions": [],
                 "content": {"type": "LVM2_member", "usage": "raid", "uuid": "pv-1"}}]"#;
            add(&mut l, &["storage", "disks"], disk);
            let vg = format!(
                r#"[{{"name": "vg1", "id": "vg-1", "extent_size_bytes": 4194304, "status": ["RESIZEABLE", "READ", "WRITE"], "seqno": 4,
                     "physical_volumes": [{{"name": "pv0", "id": "pv-1", "device_hint": "/dev/vdb", {PV}, "device": "vdb"}}{second}],
                     "logical_volumes": [{{"name": "old", "id": "lv-9", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": 4194304,
                       "segments": [{{"start_extent": 0, "extent_count": 1, "type": "striped", "stripe_count": 1, "stripes": ["pv0", 0]}}], "active_device": "dm-9"}}]}}]"#
            );
            add(&mut l, &["storage", "lvm", "volume_groups"], &vg);
            let lv = format!(
                r#"[{{"name": "dm-9", "path": "/dev/dm-9", "links": ["/dev/vg1/old"], "size_bytes": 4194304, "slaves": ["vdb"], "holders": [],
                     "mounted_at": [], "dm": {{"dm_name": "vg1-old", "target": "lvm", "vg": "vg1", "lv": "old"}}, "content": {}}}]"#,
                fs("ext4", "e-9")
            );
            add(&mut l, DM, &lv);
            l
        };
        let missing = format!(
            r#", {{"name": "pv1", "id": "pv-2", "device_hint": "/dev/vdc", {PV}, "device": null}}"#
        );
        let lost = "volume group vg1: its PV pv1 is on no device of the dump";
        for (second, mounted) in [
            (missing.as_str(), true),
            (missing.as_str(), false),
            ("", true),
            ("", false),
        ] {
            let case = format!("{second}, mounted: {mounted}");
            let mut l = group(second);
            if mounted {
                system_mounts(&mut l, "dm-9", "ext4", "/srv");
                let mut dms = l
                    .at_mut(DM)
                    .and_then(Value::as_array_mut)
                    .unwrap()
                    .iter_mut();
                let lv = dms.find(|d| d.get_str("name") == Some("dm-9")).unwrap();
                lv.put("mounted_at", Value::Arr(vec!["/srv".into()]));
            }
            // As the dump warns of it.
            l.put("warnings", bko_holt::load::refusals_warned(&l));
            let lo = leave_all_out(&l);
            assert_eq!(lo.len(), usize::from(!mounted), "{case}: {lo:?}");
            let view = Setup {
                left_out: &lo,
                target_uuid: None,
            };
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

    /// QA 9: an LV the dump couldn't activate stops neither setup nor a run:
    /// setup has no way to leave it out, and a restore takes the backup with
    /// `--accept-empty`.  Both say so.
    #[test]
    fn an_lv_the_dump_could_not_read() {
        let mut l = corpus("elementary8");
        for (list, key) in [
            ("fstab", "resolves_to"),
            ("swaps", "device"),
            ("dm_devices", "name"),
        ] {
            l.at_mut(&["storage", list])
                .and_then(Value::as_array_mut)
                .unwrap()
                .retain(|e| e.get_str(key) != Some("dm-1"));
        }
        let vg = &[
            "storage",
            "lvm",
            "volume_groups",
            "0",
            "logical_volumes",
            "1",
        ];
        l.at_mut(vg).unwrap().put("active_device", Value::Null);
        let run = plan(&l, &NONE).unwrap();
        let of = |s: &String| s.contains("wasn't active when the dump was made");
        assert!(
            run.said
                .iter()
                .any(|s| of(s) && s.contains("--accept-empty")),
            "{:?}",
            run.said
        );
        assert_eq!(uncovered(&l, &NONE).unwrap(), []);
        assert_eq!(plan_restorable(&l, &NONE).unwrap(), run);
    }

    /// QA 10: a partition with nothing bko-holt recognises on it (Windows
    /// under `BitLocker`) is refused until setup leaves it out, by its
    /// PARTUUID.  One of a type that is empty by design, or with something
    /// open on it, isn't said.
    #[test]
    fn a_partition_of_unknown_content() {
        let with = |parts: &[String]| {
            let mut l = corpus("debian13-4kn");
            add(&mut l, PARTS, &format!("[{}]", parts.join(",")));
            l
        };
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
        let stop = plan(&l, &NONE).unwrap_err();
        assert_eq!((stop.exit, stop.code), (Exit::Refused, "uncovered"));
        assert_eq!(
            stop.text,
            "vda21 (Microsoft basic data, 32 KiB) holds nothing bko-holt recognises and nothing mounts it, so what may be on it wouldn't be in the backup and a restore would make it empty: leave it out with setup (PARTUUID bc000000-0000-4000-8000-000000000021)\n\
             vda22 (type bfbfafe7-a34f-448a-9a5b-6213eb736c22, 32 KiB) holds nothing bko-holt recognises and nothing mounts it, so what may be on it wouldn't be in the backup and a restore would make it empty: leave it out with setup (PARTUUID bc000000-0000-4000-8000-000000000022)"
        );
        let ids: Vec<LeftOutId> = uncovered(&l, &NONE)
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(ids.len(), 2, "{ids:?}");
        let lo = left(ids);
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let p = plan_restorable(&l, &view).unwrap();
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
            &["storage", "fstab"],
            r#"[{"spec": "/dev/vda21", "file": "/boot", "type": "reiserfs", "options": "noauto", "resolves_to": "vda21"}]"#,
        );
        assert_eq!(uncovered(&l, &NONE).unwrap(), []);
        let t = plan(&l, &NONE).unwrap_err().text;
        assert!(
            t.ends_with(
                "would make it empty: setup can't leave it out: the system has it at /boot"
            ),
            "{t}"
        );
        // Containers this system may have no way to open.
        for (ty, what) in [
            ("geli", "GELI container"),
            ("DM_verity_hash", "dm-verity hash tree"),
            ("bcache", "bcache device"),
        ] {
            let c = format!(r#"{{"type": "{ty}", "usage": "crypto", "uuid": null}}"#);
            let l = with(&[part(21, DATA, &c, "")]);
            let t = plan(&l, &NONE).unwrap_err().text;
            assert!(
                t.starts_with(&format!("{what} vda21 ({ty}) isn't open")),
                "{t}"
            );
            assert_eq!(uncovered(&l, &NONE).unwrap().len(), 1, "{ty}");
        }
    }

    /// The devices of L that the kept layout of a run on it marks as left
    /// out, with nothing left out by setup.
    fn marked(l: &Value) -> Vec<String> {
        marked_in(&stored::stored(l, &NONE))
    }

    fn marked_in(kept: &Value) -> Vec<String> {
        let devs = coverage::each(kept).into_iter();
        devs.filter(|(d, _)| d.get("left_out") == Some(&Value::Bool(true)))
            .filter_map(|(d, _)| d.get_str("name").map(str::to_string))
            .collect()
    }

    /// QA 10: a volume or a whole disk with nothing recognised on it has no
    /// name setup leaves it out by, so it is said.  QA 22: the restore asks
    /// before it erases such a volume (it leaves such a disk alone), unless
    /// it holds only zeros.  So with an MBR and no partition on a disk
    /// (`BitLocker`'s boot sector ends as one does), and with a table on a
    /// volume whose partitions nothing shows (a virtual machine's disk in a
    /// LUKS container): the kept layout has no table there, for load to write.
    #[test]
    #[allow(clippy::too_many_lines)]
    fn a_volume_of_unknown_content() {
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
        let table = |dev: String, boot_code: &str| {
            let t = format!(
                r#""partition_table": {{"type": "dos", "problems": []}}, "boot_code": {{"kind": "unknown", "first_bytes": "{boot_code}"}}"#
            );
            dev.replace(r#""partition_table": null"#, &t)
        };
        let bitlocker = |dev| table(dev, "eb58902d4656452d46532d0002080000");
        let grub = "eb639000000000000000000000000000";
        let luks = r#"{"type": "crypto_LUKS", "usage": "crypto", "uuid": "l-1"}"#;
        let md = r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "md-1"}"#;
        let empty = "nothing bko-holt recognises is on it and nothing mounts it: not in the backup, and a restore makes it empty";
        for (list, held, dev, said) in [
            (
                "dm_devices",
                part(21, DATA, luks, r#""dm-7""#),
                volume(
                    "dm-7",
                    "/dev/mapper/private",
                    r#", "dm": {"dm_name": "private", "target": "crypt", "luks_uuid": "l-1"}"#,
                ),
                format!("dm-7 (/dev/mapper/private, 1 MiB): {empty}"),
            ),
            (
                "md_arrays",
                part(21, DATA, md, r#""md7""#),
                volume("md7", "/dev/md/data", ""),
                format!("md7 (1 MiB): {empty}"),
            ),
            (
                "disks",
                String::new(),
                volume("zd0", "/dev/zvol/tank/vm", ""),
                format!("zd0 (/dev/zvol/tank/vm, 1 MiB): {empty}"),
            ),
            (
                "disks",
                String::new(),
                volume("vdz", "/dev/disk/by-id/z", ""),
                "vdz (1 MiB): nothing bko-holt recognises is on it and nothing mounts it: not in the backup".into(),
            ),
            (
                "disks",
                String::new(),
                bitlocker(volume("vdz", "/dev/disk/by-id/z", "")),
                "vdz (1 MiB): nothing bko-holt recognises is on it and nothing mounts it: not in the backup".into(),
            ),
            (
                "md_arrays",
                part(21, DATA, md, r#""md7""#),
                bitlocker(volume("md7", "/dev/md/data", "")),
                format!("md7 (1 MiB): {empty}"),
            ),
            (
                "dm_devices",
                part(21, DATA, luks, r#""dm-7""#),
                table(volume("dm-7", "/dev/mapper/vm", ""), grub),
                format!("dm-7 (/dev/mapper/vm, 1 MiB): {empty}"),
            ),
            (
                "disks",
                String::new(),
                table(volume("zd0", "/dev/zvol/tank/vm", ""), grub),
                format!("zd0 (/dev/zvol/tank/vm, 1 MiB): {empty}"),
            ),
            (
                "disks",
                String::new(),
                table(volume("vdz", "/dev/disk/by-id/z", ""), grub),
                "vdz (1 MiB): nothing bko-holt recognises is on it and nothing mounts it: not in the backup".into(),
            ),
        ] {
            let mut l = corpus("debian13-4kn");
            add(&mut l, PARTS, &format!("[{held}]"));
            add(&mut l, &["storage", list], &dev);
            assert_eq!(plan(&l, &NONE).unwrap().said, [said], "{dev}");
            let name = bko_holt::json::parse(&dev).unwrap();
            let name = name.str_at(&["0", "name"]).unwrap();
            assert_eq!(marked(&l), [name]);
            let kept = stored::stored(&l, &NONE);
            let mut devs = coverage::each(&kept).into_iter();
            let (d, _) = devs.find(|(d, _)| d.get_str("name") == Some(name)).unwrap();
            assert_eq!(d.get("partition_table"), Some(&Value::Null), "{dev}");
            let zeros = blank::marked(l.clone(), &mut |_| blank::Look::Blank);
            assert_eq!(stored::stored(&zeros, &NONE), zeros);
        }
        // A disk with no partitions yet, whose GPT load makes.
        let mut l = corpus("debian13-4kn");
        let disk = table(volume("vdz", "/dev/disk/by-id/z", ""), grub);
        add(&mut l, &["storage", "disks"], &disk.replace("dos", "gpt"));
        assert_eq!(plan(&l, &NONE).unwrap().said, Vec::<String>::new());
        assert_eq!(stored::stored(&l, &NONE), l);
        // An LV (this one's swap taken off it), and what isn't one: a thin
        // pool with no thin LV yet.
        let mut l = corpus("elementary8");
        for (list, key) in [("fstab", "resolves_to"), ("swaps", "device")] {
            l.at_mut(&["storage", list])
                .and_then(Value::as_array_mut)
                .unwrap()
                .retain(|e| e.get_str(key) != Some("dm-1"));
        }
        l.at_mut(&["storage", "dm_devices"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .iter_mut()
            .find(|d| d.get_str("name") == Some("dm-1"))
            .unwrap()
            .put("content", Value::Null);
        assert_eq!(
            plan_restorable(&l, &NONE).unwrap().said,
            [format!("dm-1 (/dev/mapper/data-swap, 4 GiB): {empty}")]
        );
        let layer = |n: u32, layer: &str| {
            volume(
                &format!("dm-{n}"),
                "/dev/mapper/x",
                &format!(
                    r#", "dm": {{"target": "lvm", "vg": "x", "lv": "p", "lv_layer": "{layer}"}}"#
                ),
            )
            .replace(r#""holders": []"#, r#""holders": ["dm-9"]"#)
        };
        let mut l = corpus("debian13-4kn");
        add(&mut l, &["storage", "dm_devices"], &layer(7, "tmeta"));
        add(&mut l, &["storage", "dm_devices"], &layer(8, "tdata"));
        add(
            &mut l,
            &["storage", "dm_devices"],
            &volume(
                "dm-9",
                "/dev/mapper/x-p",
                r#", "dm": {"target": "lvm", "vg": "x", "lv": "p"}"#,
            )
            .replace(r#"["vda21"]"#, r#"["dm-7", "dm-8"]"#),
        );
        assert_eq!(
            plan(&l, &NONE).unwrap(),
            plan(&corpus("debian13-4kn"), &NONE).unwrap()
        );
    }

    /// QA 10: what is on a partition of an md array is judged as on a
    /// disk's.
    #[test]
    fn a_partition_of_an_array() {
        let mut l = corpus("debian13-4kn");
        let md = r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "md-1"}"#;
        add(
            &mut l,
            PARTS,
            &format!("[{}]", part(21, DATA, md, r#""md7""#)),
        );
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
        let ids: Vec<LeftOutId> = uncovered(&l, &NONE)
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(
            ids,
            [
                LeftOutId::Uuid("e-1".into()),
                LeftOutId::Partuuid("bc000000-0000-4000-8000-000000000032".into())
            ]
        );
    }

    /// L with partition DEV of it mounted at AT by the system.
    fn system_mounts(l: &mut Value, dev: &str, ty: &str, at: &str) {
        if let Some(Value::Arr(parts)) = l.at_mut(PARTS) {
            for p in parts.iter_mut().filter(|p| p.get_str("name") == Some(dev)) {
                p.put("mounted_at", Value::Arr(vec![Value::Str(at.into())]));
            }
        }
        let list = |k: &'static str| ["storage", k];
        let source = format!(
            r#"[{{"path": "{at}", "from": "{at}", "source": "/dev/{dev}", "device": "{dev}", "fstype": "{ty}", "subvol": null}}]"#
        );
        add(l, &list("backup_sources"), &source);
        let mount = format!(
            r#"[{{"target": "{at}", "source": "/dev/{dev}", "fstype": "{ty}", "device": "{dev}", "root": "/", "options": "rw"}}]"#
        );
        add(l, &list("mounts"), &mount);
        let line = format!(
            r#"[{{"spec": "/dev/{dev}", "file": "{at}", "type": "{ty}", "options": "defaults", "resolves_to": "{dev}"}}]"#
        );
        add(l, &list("fstab"), &line);
    }

    /// What setup would write for all of L that no backup has.
    pub(crate) fn leave_all_out(l: &Value) -> Vec<LeftOut> {
        let one = |i: Item| LeftOut {
            id: i.id,
            path: i.path,
        };
        uncovered(l, &NONE).unwrap().into_iter().map(one).collect()
    }

    /// QA 22, 10: on an MBR disk the kernel names a logical partition anew
    /// when one before it is deleted, and PARTUUIDs are such numbers: with
    /// the unformatted sda5 that setup left out deleted, /home's sda6 is
    /// sda5.  /home doesn't drop out of the backup: the run stops.
    #[test]
    fn a_partition_renumbered_onto_a_left_out_one() {
        let p = |n: u32, content: &str| {
            format!(
                r#"[{{"name": "vda{n}", "path": "/dev/vda{n}", "number": {n}, "type": "0x83", "uuid": "bc000001-{n:02x}",
                     "links": [], "size_bytes": 1073741824, "start_lba": {}, "sectors": 2097152, "holders": [], "slaves": [],
                     "mounted_at": [], "content": {content}}}]"#,
                40_000_000 + n * 2_100_000
            )
        };
        let home = |n: u32| p(n, &fs("ext4", "home-1"));
        let with = |parts: &[String], dev: &str| {
            let mut l = corpus("pclinuxos-bios");
            for x in parts {
                add(&mut l, PARTS, x);
            }
            system_mounts(&mut l, dev, "ext4", "/home");
            l
        };
        let before = with(&[p(5, "null"), home(6)], "vda6");
        let lo = leave_all_out(&before);
        assert_eq!(lo[0].id, LeftOutId::Partuuid("bc000001-05".into()));
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let in_tree = |p: &Plan| p.entries.iter().any(|e| e.path == "/home");
        assert!(in_tree(&plan(&before, &view).unwrap()));
        let after = with(&[home(5)], "vda5");
        assert!(in_tree(&plan(&after, &NONE).unwrap()));
        let s = plan(&after, &view).unwrap_err();
        assert_eq!((s.exit, s.code), (Exit::Refused, "uncovered"));
        assert_eq!(
            s.text,
            "vda5 (ext4, UUID home-1) isn't what setup left out as PARTUUID bc000001-05, which held nothing bko-holt recognises: run setup again, to back it up or to leave it out"
        );
    }

    /// QA 22, 10: a left-out entry covers what setup saw, not what comes to
    /// be there: a partition that holds something else since, or that the
    /// system has come to use, stops the run.  Somebody's own mount of it (a
    /// file manager's) doesn't.
    #[test]
    fn a_left_out_partition_put_to_use() {
        let with = |content: &str| {
            let mut l = corpus("debian13-4kn");
            // Another with the same UUID: only a PARTUUID tells them apart.
            let copy = part(22, DATA, &fs("ext4", "e-1"), "");
            let p = part(21, DATA, content, "");
            add(&mut l, PARTS, &format!("[{p},{copy}]"));
            l
        };
        let mounted = |content: &str, ty: &str, at: &str| {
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
                mounted(&other, "xfs", "/usr"),
                Some("which held nothing"),
            ),
            (
                with(none),
                mounted(&other, "xfs", "/srv"),
                Some("which held nothing"),
            ),
            (
                with(none),
                mounted(none, "reiserfs", "/srv"),
                Some("but fstab has it at /srv now"),
            ),
            (
                with(none),
                mounted(none, "reiserfs", "/var"),
                Some("but the system has it at /var now"),
            ),
            // Mounted and known to be: left out where setup saw it.
            (
                mounted(none, "reiserfs", "/srv"),
                mounted(none, "reiserfs", "/srv"),
                None,
            ),
            // A copy.
            (with(&ext4), with(&ext4), None),
            (with(&ext4), with(&other), Some("nothing mounts it")),
            (
                with(&ext4),
                mounted(&other, "xfs", "/srv"),
                Some("which held ext4 e-1"),
            ),
            (
                with(&ext4),
                mounted(&ext4, "ext4", "/srv"),
                Some("but fstab has it at /srv now"),
            ),
            // One with a UUID of its own.
            (with(&other), with(&other), None),
            (with(&other), mounted(&other, "xfs", "/srv"), None),
            (
                with(&other),
                mounted(&other, "xfs", "/home"),
                Some("but the system has it at /home now"),
            ),
        ] {
            let lo = leave_all_out(&then);
            let view = Setup {
                left_out: &lo,
                target_uuid: None,
            };
            let got = plan(&now, &view);
            match (&got, refused) {
                (Ok(_), None) => {}
                (Err(s), Some(why)) => {
                    assert!(
                        s.text.contains(why) && s.text.contains("setup"),
                        "{}",
                        s.text
                    );
                }
                _ => panic!("{refused:?}: {got:?}"),
            }
        }
    }

    /// Label record of pool NAME with GUID on partition DEV, in STATE.
    fn label(name: &str, guid: &str, state: u32, dev: &str) -> String {
        format!(
            r#"{{"name": "{name}", "pool_guid": "{guid}", "state": {state}, "member_devices": ["{dev}"]}}"#
        )
    }

    /// QA 2: a pool on a recorded disk that isn't imported is refused, by
    /// its GUID, unless setup left it out, but not one with an imported
    /// pool's name, nor a destroyed one, which is said.
    #[test]
    fn pools_not_imported() {
        const LABELS: &[&str] = &["storage", "zfs", "pools_from_labels"];
        let member = |guid: &str| {
            format!(r#"{{"type": "zfs_member", "usage": "filesystem", "uuid": "{guid}"}}"#)
        };
        // Beside no pool that is imported, and beside one that is.
        for name in ["debian13-4kn", "chimera-zfs"] {
            let base = corpus(name);
            let with = |label: &str| {
                let mut l = base.clone();
                add(
                    &mut l,
                    PARTS,
                    &format!("[{}]", part(21, DATA, &member("77"), "")),
                );
                if l.at(LABELS).is_none() {
                    l.at_mut(&["storage"]).unwrap().put(
                        "zfs",
                        bko_holt::json::parse(r#"{"pools_from_labels": [], "tools": null}"#)
                            .unwrap(),
                    );
                }
                add(&mut l, LABELS, &format!("[{label}]"));
                l
            };
            let entries = plan(&base, &NONE).unwrap().entries;
            let l = with(&label("tank", "77", 0, "vda21"));
            let s = plan(&l, &NONE).unwrap_err();
            assert_eq!((s.exit, s.code), (Exit::Refused, "uncovered"), "{name}");
            assert_eq!(
                s.text,
                "ZFS pool tank (on vda21) isn't imported, so nothing in it is in the backup and a restore wouldn't bring it back: import it (and mount what is in it) before the run, or leave it out with setup"
            );
            let ids: Vec<LeftOutId> = uncovered(&l, &NONE)
                .unwrap()
                .into_iter()
                .map(|i| i.id)
                .collect();
            let (name, guid) = ("tank".into(), "77".into());
            assert_eq!(ids, [LeftOutId::Pool { name, guid }]);
            let lo = left(ids);
            let view = Setup {
                left_out: &lo,
                target_uuid: None,
            };
            let p = plan(&l, &view).unwrap();
            assert_eq!(p.entries, entries);
            assert_eq!(
                p.said,
                ["ZFS pool tank (on vda21): left out by setup: a restore doesn't bring it back"]
            );
            // A destroyed one (`zpool import -D` brings it back, so the
            // restore asks); a spare's label, of no pool.
            let l = with(&label("tank", "77", 2, "vda21"));
            let p = plan(&l, &NONE).unwrap();
            assert_eq!(p.entries, entries);
            assert_eq!(
                p.said,
                ["ZFS pool tank (on vda21) was destroyed: not in the backup"]
            );
            assert_eq!(marked(&l), ["vda21"]);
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
                &["storage", "fstab"],
                r#"[{"spec": "tank/boot", "file": "/boot/grub", "type": "zfs", "options": "defaults", "resolves_to": null}]"#,
            );
            assert_eq!(uncovered(&l, &NONE).unwrap(), []);
            let t = plan(&l, &NONE).unwrap_err().text;
            assert!(
                t.ends_with("setup can't leave it out: the system has it at /boot/grub"),
                "{t}"
            );
        }
        // An earlier install's, with the imported one's name (the dump
        // warns of it): the restore asks.
        for state in [0, 1, 2] {
            let mut l = corpus("chimera-zfs");
            let old = part(21, DATA, &member("77"), "");
            add(&mut l, PARTS, &format!("[{old}]"));
            let label = label("rpool", "77", state, "vda21");
            add(&mut l, LABELS, &format!("[{label}]"));
            let p = plan(&l, &NONE).unwrap();
            assert_eq!(
                p.entries,
                plan(&corpus("chimera-zfs"), &NONE).unwrap().entries
            );
            assert_eq!(p.said, Vec::<String>::new());
            assert_eq!(marked(&l), ["vda21"], "state {state}");
        }
    }

    /// An old member of an array that runs without it has the label of the
    /// pool on that array, too, where the superblock is at the end: setup
    /// leaves it out all the same, also when the pool has a volume.
    #[test]
    fn an_old_member_of_an_array_with_a_pool() {
        let mut l = corpus("chimera-zfs");
        let md = r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "md-1"}"#;
        add(&mut l, PARTS, &format!("[{}]", part(21, DATA, md, "")));
        let labels: &[&str] = &["storage", "zfs", "pools_from_labels", "0", "member_devices"];
        add(&mut l, labels, r#"["vda21"]"#);
        let swap = r#"[{"name": "zd0", "path": "/dev/zd0", "kind": "disk", "links": ["/dev/zvol/rpool/swap"],
            "holders": [], "partitions": [], "content": {"type": "swap", "uuid": "s-1"}}]"#;
        add(&mut l, &["storage", "other_devices"], swap);
        let lo = leave_all_out(&l);
        assert_eq!(lo.len(), 1, "{lo:?}");
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        assert_eq!(uncovered(&l, &view).unwrap(), []);
        assert!(plan_restorable(&l, &view).is_ok());
    }

    /// A pool on an array that doesn't run is known by the array's members,
    /// and is left out with them.
    #[test]
    fn a_pool_on_an_array_that_does_not_run() {
        let mut l = corpus("chimera-zfs");
        let md = r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "md-1"}"#;
        let parts = [21, 22].map(|n| part(n, DATA, md, ""));
        add(&mut l, PARTS, &format!("[{}]", parts.join(",")));
        let label = label("tank", "77", 0, "vda21").replace(r#""vda21""#, r#""vda21", "vda22""#);
        let labels = &["storage", "zfs", "pools_from_labels"];
        add(&mut l, labels, &format!("[{label}]"));
        let t = plan(&l, &NONE).unwrap_err().text;
        assert!(t.contains("ZFS pool tank (on vda21, vda22) isn't"), "{t}");
        let lo = left([LeftOutId::Uuid("md-1".into())]);
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        assert_eq!(uncovered(&l, &view).unwrap(), []);
    }

    /// A config.json with KEYS: as a setup from before `asked_all` wrote it,
    /// and as one since does.
    fn configs(keys: &str) -> [Config; 2] {
        ["", r#""asked_all": true, "#].map(|asked| {
            let t = crate::config::tests::minimal();
            Config::parse(&t.replace(r#""disks""#, &format!("{keys}{asked}\"disks\""))).unwrap()
        })
    }

    /// QA 2, 10: an update stops no backup that worked: with a config.json
    /// from before setup asked about them, a run that finds a partition
    /// bko-holt recognises nothing on, or a pool that isn't imported, goes on
    /// and says what to do.  A run of one set up since is refused, as every
    /// run is for what setup always asked about, with all there is then.
    #[test]
    fn runs_of_an_earlier_setup_go_on() {
        let [before, since] = configs("");
        let base = corpus("chimera-zfs");
        let with = |parts: &[String]| {
            let mut l = base.clone();
            add(&mut l, PARTS, &format!("[{}]", parts.join(",")));
            let labels = &["storage", "zfs", "pools_from_labels"];
            add(
                &mut l,
                labels,
                &format!("[{}]", label("tank", "77", 1, "vda22")),
            );
            l
        };
        let member = r#"{"type": "zfs_member", "usage": "filesystem", "uuid": "77"}"#;
        let parts = [part(21, DATA, "null", ""), part(22, DATA, member, "")];
        let l = with(&parts);
        let (p, again) = plan_run(&l, &before).unwrap();
        assert_eq!(p, plan(&base, &NONE).unwrap());
        let unknown = format!("vda21 (type {DATA}, 32 KiB) holds nothing bko-holt recognises");
        for (line, what) in again
            .iter()
            .zip([unknown.as_str(), "ZFS pool tank (on vda22) isn't imported"])
        {
            assert!(
                line.starts_with(&format!(
                    "run `bko-backup setup` again, which hasn't asked about this yet: {what}"
                )),
                "{line}"
            );
        }
        assert_eq!(again.len(), 2, "{again:?}");
        // The restore asks about both.  (A look at them adds nothing.)
        let kept = stored::of_run(&l, &before);
        assert_eq!(marked_in(&kept), ["vda21", "vda22"]);
        let looked = blank::marked(l.clone(), &mut |_| blank::Look::Unknown);
        assert_eq!(stored::of_run(&looked, &before), kept);
        let s = plan_run(&l, &since).unwrap_err();
        assert_eq!((s.exit, s.code), (Exit::Refused, "uncovered"));
        assert_eq!(s.text.lines().count(), 2, "{}", s.text);
        assert_eq!(
            plan_run(&base, &since).unwrap(),
            (plan(&base, &NONE).unwrap(), vec![])
        );
        // What setup always asked about.
        let l = with(
            &[
                parts,
                [part(23, DATA, &fs("ntfs", "01D8"), ""), String::new()],
            ]
            .concat()[..3],
        );
        let s = plan_run(&l, &before).unwrap_err();
        assert!(
            s.text
                .starts_with("vda23 (ntfs, UUID 01D8) is on a recorded disk"),
            "{}",
            s.text
        );
        assert_eq!(s.text.lines().count(), 3, "{}", s.text);
    }

    /// Debian's layout with an md array on vda21 whose md7p1 is PARTITION.
    fn partition_of_an_array(partition: &str) -> Value {
        let mut l = corpus("debian13-4kn");
        let md = r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "md-1"}"#;
        let member = part(21, DATA, md, r#""md7""#);
        add(&mut l, PARTS, &format!("[{member}]"));
        let array = format!(
            r#"[{{"name": "md7", "path": "/dev/md7", "kind": "md", "slaves": ["vda21"], "holders": [], "links": [],
                "mounted_at": [], "content": null, "partition_table": {{"type": "gpt"}}, "partitions": [{partition}]}}]"#
        );
        add(&mut l, &["storage", "md_arrays"], &array);
        l
    }

    /// QA 10: the same for what an earlier setup didn't look at: a partition
    /// of an md array, a GELI container, a dm-verity hash tree, a bcache.
    #[test]
    fn what_an_earlier_setup_did_not_look_at() {
        let [before, since] = configs("");
        let plain = plan(&corpus("debian13-4kn"), &NONE).unwrap();
        for (ty, usage, on_a_disk) in [
            ("ext4", "filesystem", true),
            ("ntfs", "filesystem", true),
            ("crypto_LUKS", "crypto", true),
            ("LVM2_member", "raid", true),
            ("geli", "crypto", false),
            ("DM_verity_hash", "crypto", false),
            ("bcache", "other", false),
        ] {
            let held = format!(r#"{{"type": "{ty}", "usage": "{usage}", "uuid": "u-1"}}"#);
            let mut disk = corpus("debian13-4kn");
            add(
                &mut disk,
                PARTS,
                &format!("[{}]", part(21, DATA, &held, "")),
            );
            let array = partition_of_an_array(&part(31, DATA, &held, "").replace("vda31", "md7p1"));
            for (l, dev, asked) in [(disk, "vda21", on_a_disk), (array, "md7p1", false)] {
                let what = format!("{dev} ({ty}, UUID u-1)");
                let refused = |c: &Config| {
                    let s = plan_run(&l, c).unwrap_err();
                    assert_eq!((s.exit, s.code), (Exit::Refused, "uncovered"), "{what}");
                    assert!(s.text.contains(&what), "{what}: {}", s.text);
                };
                refused(&since);
                if asked {
                    refused(&before);
                    continue;
                }
                let (p, again) = plan_run(&l, &before).unwrap();
                assert_eq!(p.entries, plain.entries, "{what}");
                assert_eq!(again.len(), 1, "{what}: {again:?}");
                assert!(
                    again[0].starts_with(
                        "run `bko-backup setup` again, which hasn't asked about this yet: "
                    ) && again[0].contains(&what),
                    "{what}: {again:?}"
                );
                assert_eq!(marked_in(&stored::of_run(&l, &before)), [dev], "{what}");
            }
        }
    }

    /// QA 22: what an earlier setup left out by its UUID or name stays out
    /// where the system has come to use it, as in the runs before the
    /// update.  They go on, say what isn't in the backup and what to do, and
    /// a restore asks about it.
    #[test]
    fn what_an_earlier_setup_left_out_stays_out() {
        let mut disk = corpus("debian13-4kn");
        let home = part(21, DATA, &fs("ext4", "e-1"), "");
        add(&mut disk, PARTS, &format!("[{home}]"));
        system_mounts(&mut disk, "vda21", "ext4", "/home");
        for (l, entry, what) in [
            (disk, r#""uuid": "E-1""#, "/home (ext4 /dev/vda21)"),
            (
                corpus("void-zbm-enc"),
                r#""dataset": "zroot/home""#,
                "/home (zfs zroot/home)",
            ),
        ] {
            let left_out = format!(r#""left_out": [{{{entry}, "path": "/data"}}], "#);
            let [before, since] = configs(&left_out);
            let (p, again) = plan_run(&l, &before).unwrap();
            let mut rest = plan(&l, &NONE).unwrap().entries;
            rest.retain(|e| e.path != "/home");
            assert_eq!(p.entries, rest);
            assert_eq!(
                again,
                [format!(
                    "{what} is in what setup left out, but the system uses it now: run setup again, to back it up"
                )]
            );
            assert!(
                p.said
                    .contains(&format!("{what}: left out by setup: not in the backup, and a restore doesn't bring it back")),
                "{:?}",
                p.said
            );
            let kept = stored::of_run(&l, &before);
            let sources = kept.arr_at(&["storage", "backup_sources"]);
            assert!(sources.iter().all(|s| s.get_str("path") != Some("/home")));
            let s = plan_run(&l, &since).unwrap_err();
            assert_eq!((s.exit, s.code), (Exit::Refused, "uncovered"), "{what}");
            // Where setup saw it: nothing to say.
            let [before, _] = configs(&left_out.replace("/data", "/home"));
            let (p, again) = plan_run(&l, &before).unwrap();
            assert_eq!((p.entries, again), (rest, Vec::new()));
        }
        // One it didn't look at stays in the backup, as it was then.
        let p = part(31, DATA, &fs("ext4", "e-1"), "")
            .replace("vda31", "md7p1")
            .replace(r#""mounted_at": []"#, r#""mounted_at": ["/home"]"#);
        let mut l = partition_of_an_array(&p);
        system_mounts(&mut l, "md7p1", "ext4", "/home");
        let [before, _] = configs(r#""left_out": [{"uuid": "e-1", "path": "/data"}], "#);
        let all = plan(&l, &NONE).unwrap().entries;
        assert!(all.iter().any(|e| e.path == "/home"));
        let (p, again) = plan_run(&l, &before).unwrap();
        assert_eq!((p.entries, again), (all, Vec::new()));
        assert_eq!(stored::of_run(&l, &before), l);
    }

    /// The backup drive on a partition of a recorded array: an earlier
    /// setup's run went on, and does.
    #[test]
    fn the_target_where_an_earlier_setup_did_not_look() {
        let target = fs("ext4", "1b2c3d4e-0000-4000-8000-000000000001");
        let on = |dev: &str| {
            part(31, DATA, &target, "")
                .replace("vda31", dev)
                .replace(r#""mounted_at": []"#, r#""mounted_at": ["/run/x"]"#)
        };
        let why = "on a recorded disk: it would be in its own backup";
        let [before, since] = configs("");
        let array = partition_of_an_array(&on("md7p1"));
        let (_, again) = plan_run(&array, &before).unwrap();
        assert_eq!(again.len(), 1, "{again:?}");
        assert!(again[0].contains("is md7p1") && again[0].ends_with(why));
        assert_eq!(
            plan_run(&array, &since).unwrap_err().code,
            "target_recorded"
        );
        let mut disk = corpus("debian13-4kn");
        add(&mut disk, PARTS, &format!("[{}]", on("vda31")));
        for c in [&before, &since] {
            assert_eq!(plan_run(&disk, c).unwrap_err().code, "target_recorded");
        }
    }

    /// QA 10: a partition whose start is all zeros holds nothing: said, and
    /// refused by neither setup nor a run.
    #[test]
    fn a_partition_of_zeros() {
        let mut l = corpus("debian13-4kn");
        let parts = [part(21, DATA, "null", ""), part(22, DATA, "null", "")];
        add(&mut l, PARTS, &format!("[{}]", parts.join(",")));
        let mut read = Vec::new();
        let one = blank::marked(l.clone(), &mut |dev| {
            read.push(dev.to_string());
            match dev {
                "/dev/vda21" => blank::Look::Blank,
                _ => blank::Look::Unknown,
            }
        });
        // Only those nothing is recognised on are read.
        assert_eq!(read, ["/dev/vda21", "/dev/vda22"]);
        let items = uncovered(&one, &NONE).unwrap();
        assert_eq!(items.len(), 1, "{items:?}");
        assert!(items[0].why.starts_with("vda22 "), "{items:?}");
        let none = blank::marked(l, &mut |_| blank::Look::Blank);
        assert_eq!(uncovered(&none, &NONE).unwrap(), []);
        let p = plan_restorable(&none, &NONE).unwrap();
        assert_eq!(
            p.entries,
            plan(&corpus("debian13-4kn"), &NONE).unwrap().entries
        );
        let said = |dev: &str| {
            format!(
                "{dev} (type {DATA}, 32 KiB): its first 4 MiB are all zeros, so it holds nothing: not in the backup"
            )
        };
        assert_eq!(p.said, [said("vda21"), said("vda22")]);
    }

    /// QA 22: what the system needs isn't offered, though nothing mounts
    /// it: the refusal says why.
    #[test]
    fn what_the_system_needs_stays() {
        let refused = |l: &Value| {
            assert_eq!(uncovered(l, &NONE).unwrap(), []);
            plan(l, &NONE).unwrap_err().text
        };
        // /boot, noauto in fstab.
        let mut l = corpus("debian13-4kn");
        add(
            &mut l,
            PARTS,
            &format!("[{}]", part(21, DATA, &fs("ext4", "e-1"), "")),
        );
        add(
            &mut l,
            &["storage", "fstab"],
            r#"[{"spec": "UUID=e-1", "file": "/boot", "type": "ext4", "options": "noauto", "resolves_to": "vda21"}]"#,
        );
        let t = refused(&l);
        assert!(
            t.ends_with("mounts it too); setup can't leave it out: the system has it at /boot"),
            "{t}"
        );
        // The only ESP, once nothing mounts it.
        let mut l = corpus("debian13-4kn");
        let esp = |l: &mut Value, name: &str| {
            l.at_mut(&["storage", "backup_sources"])
                .and_then(Value::as_array_mut)
                .unwrap()
                .retain(|s| s.get_str("path") != Some("/boot/efi"));
            for p in l.at_mut(PARTS).and_then(Value::as_array_mut).unwrap() {
                if p.get_str("name") == Some(name) {
                    p.put("mounted_at", Value::Arr(Vec::new()));
                }
            }
            for k in ["fstab", "mounts"] {
                l.at_mut(&["storage", k])
                    .and_then(Value::as_array_mut)
                    .unwrap()
                    .retain(|e| e.get_str("file").or(e.get_str("target")) != Some("/boot/efi"));
            }
        };
        let name = l
            .arr_at(PARTS)
            .iter()
            .find(|p| p.get_str("type") == Some(bko_holt::parttable::ESP))
            .and_then(|p| p.get_str("name"))
            .unwrap()
            .to_string();
        esp(&mut l, &name);
        let t = refused(&l);
        assert!(t.contains("; setup can't leave it out: "), "{t}");
        // A second ESP can go, unless the machine started from it.
        let second = part(21, bko_holt::parttable::ESP, &fs("vfat", "AAAA-1"), "");
        let mut l = corpus("debian13-4kn");
        add(&mut l, PARTS, &format!("[{second}]"));
        assert_eq!(
            uncovered(&l, &NONE).unwrap()[0].id,
            LeftOutId::Uuid("AAAA-1".into())
        );
        let boot = r#"{"boot_current": "0003", "entries": [
            {"number": "0003", "device_path": ["HD(1,GPT,BC000000-0000-4000-8000-000000000021,0x800,0x1000)/File(x)"]}]}"#;
        l.at_mut(&["boot"])
            .unwrap()
            .put("efi", bko_holt::json::parse(boot).unwrap());
        let t = refused(&l);
        assert!(t.ends_with("the machine started from it"), "{t}");
        // An extended boot partition only systemd-boot reads.
        let xbootldr = part(21, bko_holt::parttable::XBOOTLDR, &fs("ext4", "e-1"), "");
        for (loader, stays) in [("GRUB 2.14", false), ("systemd-boot 262.2", true)] {
            let mut l = corpus("debian13-4kn");
            add(&mut l, PARTS, &format!("[{xbootldr}]"));
            let li = format!(r#"{{"loader_interface": {{"loader_info": "{loader}"}}}}"#);
            l.at_mut(&["boot"])
                .unwrap()
                .put("efi", bko_holt::json::parse(&li).unwrap());
            if stays {
                assert!(refused(&l).ends_with("the backup has no /boot"));
            } else {
                assert_eq!(uncovered(&l, &NONE).unwrap().len(), 1);
            }
        }
    }

    const NONE: Setup<'static> = Setup {
        left_out: &[],
        target_uuid: None,
    };

    fn shown(p: &Plan) -> Vec<String> {
        p.entries
            .iter()
            .map(|e| {
                let how = match &e.origin {
                    Origin::Live { from } if *from == e.path => "live",
                    Origin::Live { .. } => "moved",
                    Origin::Hint(_) => "hint",
                    Origin::Unmounted(_) => "unmounted",
                    Origin::View(_) => "view",
                    Origin::Nested(_) => "nested",
                };
                format!("{} {} {how}", e.path, e.source)
            })
            .collect()
    }

    #[test]
    fn corpus_trees() {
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
        let p = plan(&corpus("solus49"), &NONE).unwrap();
        assert_eq!(p.entries.len(), 2);
        let p = plan(&corpus("bs1-ubuntu2610-zfsenc"), &NONE).unwrap();
        assert_eq!(p.entries.len(), 18);
        // No / (Tiny Hat): refused, as Ubuntu Core is (special.rs first).
        let s = plan(&corpus("tinyhat64"), &NONE).unwrap_err();
        assert_eq!((s.exit, s.code), (Exit::Refused, "no_root"));
        // Proxmox's ESPs, which nothing mounts (special.rs refuses it first).
        let s = plan(&corpus("proxmox9-mirror"), &NONE).unwrap_err();
        assert_eq!(s.code, "uncovered");
        assert_eq!(s.text.lines().count(), 2, "{}", s.text);
    }

    /// F16: an encrypted dataset with its key unloaded, a canmount=noauto
    /// one nothing mounts, one canmount=on nothing mounts.
    #[test]
    fn corpus_datasets() {
        let mut l = corpus("void-zbm-enc");
        let add = bko_holt::json::parse(
            r#"[{"name": "zroot/locked", "type": "filesystem", "mountpoint": "/locked", "canmount": "on", "mounted": "no", "keystatus": "unavailable", "encryption": "aes-256-gcm", "encryptionroot": "zroot/locked"},
                {"name": "zroot/noauto", "type": "filesystem", "mountpoint": "/srv/noauto", "canmount": "noauto", "mounted": "no", "keystatus": "available"},
                {"name": "zroot/data", "type": "filesystem", "mountpoint": "/data", "canmount": "on", "mounted": "no", "keystatus": "available"}]"#,
        )
        .unwrap();
        l.at_mut(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array_mut)
            .unwrap()
            .extend(add.as_array().unwrap().iter().cloned());
        let ids: Vec<LeftOutId> = uncovered(&l, &NONE)
            .unwrap()
            .into_iter()
            .map(|i| i.id)
            .collect();
        assert_eq!(
            ids,
            [
                LeftOutId::Dataset("zroot/locked".into()),
                LeftOutId::Dataset("zroot/noauto".into())
            ]
        );
        let s = plan(&l, &NONE).unwrap_err();
        assert_eq!((s.exit, s.code), (Exit::Refused, "zfs_key"));
        let lines: Vec<&str> = s.text.lines().collect();
        assert_eq!(lines.len(), 2, "{}", s.text);
        assert!(lines[0].starts_with(
            "ZFS dataset zroot/locked (/locked) is encrypted and its key isn't loaded"
        ));
        assert!(lines[1].starts_with(
            "ZFS dataset zroot/noauto (canmount=noauto, mountpoint /srv/noauto) isn't mounted"
        ));
        let lo = [
            LeftOut {
                id: LeftOutId::Dataset("zroot/locked".into()),
                path: Some("/locked".into()),
            },
            LeftOut {
                id: LeftOutId::Dataset("zroot/noauto".into()),
                path: None,
            },
        ];
        let p = plan(
            &l,
            &Setup {
                left_out: &lo,
                target_uuid: None,
            },
        )
        .unwrap();
        assert!(
            shown(&p).contains(&"/data zroot/data unmounted".to_string()),
            "{:?}",
            shown(&p)
        );
        assert_eq!(p.said.len(), 3, "{:?}", p.said);
        // The target on a recorded disk: the ESP's UUID.
        let esp = coverage::devices(&l)
            .into_iter()
            .find(|d| d.name == "vda1")
            .and_then(|d| d.uuid)
            .unwrap();
        let s = plan(
            &l,
            &Setup {
                left_out: &lo,
                target_uuid: Some(&esp),
            },
        )
        .unwrap_err();
        assert_eq!(s.code, "target_recorded");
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
        let base = corpus("void-zbm-enc");
        let mut l = base.clone();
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
            set("swap", "-", "-", 60),
            set("vm", "-", "-", 60).replace("zroot/", "tank/"),
        ];
        let sets = format!("[{}]", sets.join(","));
        add(&mut l, &["storage", "zfs", "tools", "datasets"], &sets);
        let swap = r#"[{"name": "zd0", "path": "/dev/zd0", "kind": "disk", "links": ["/dev/zvol/zroot/swap"],
            "slaves": [], "holders": [], "size_bytes": 1048576, "mounted_at": [], "partition_table": null, "partitions": [],
            "content": {"type": "swap", "usage": "other", "uuid": "s-1"}}]"#;
        add(&mut l, &["storage", "disks"], swap);
        let be = r#"[{"path": "/run/bko-be/be", "from": null, "device": null, "fstype": "zfs", "source": "zroot/be", "subvol": null,
            "mount": {"device": "zroot/be", "fstype": "zfs", "options": "ro"}}]"#;
        add(&mut l, &["storage", "backup_sources"], be);
        let p = plan(&l, &NONE).unwrap();
        let of_be = |e: &&Entry| e.source == "zroot/be";
        assert_eq!(p.entries.iter().filter(of_be).count(), 1);
        assert_eq!(
            p.entries.len(),
            plan(&base, &NONE).unwrap().entries.len() + 1
        );
        let empty = "so not in the backup: a restore makes";
        assert_eq!(
            p.said,
            [
                format!("ZFS dataset zroot/off (canmount=off) isn't mounted, {empty} it empty"),
                format!(
                    "ZFS datasets zroot/a, zroot/b (mountpoint=legacy) aren't mounted, {empty} them empty"
                ),
                format!(
                    "ZFS dataset zroot/received (mountpoint=none) isn't mounted, {empty} it empty"
                ),
                format!("ZFS volume zroot/shut has no device, {empty} it empty"),
            ]
        );
        let kept = stored::stored(&l, &NONE);
        let sets = kept.arr_at(&["storage", "zfs", "tools", "datasets"]);
        let left_out = sets
            .iter()
            .filter(|d| d.get("left_out") == Some(&Value::Bool(true)));
        assert_eq!(
            left_out
                .filter_map(|d| d.get_str("name"))
                .collect::<Vec<_>>(),
            [
                "zroot/a",
                "zroot/b",
                "zroot/off",
                "zroot/received",
                "zroot/shut"
            ]
        );
        // (Where udev says of no device which volume it is.)
        let links = l.at_mut(&["storage", "disks", "1"]).unwrap();
        links.put("links", Value::Arr(Vec::new()));
        let said = plan(&l, &NONE).unwrap().said;
        assert!(!said.iter().any(|t| t.contains("ZFS volume")), "{said:?}");
    }

    /// What setup left out isn't in the tree, mounted or not, and is said
    /// once; `/` stays.
    #[test]
    fn left_out_not_in_the_tree() {
        let l = corpus("void-zbm-enc");
        let esp = coverage::devices(&l)
            .into_iter()
            .find(|d| d.name == "vda1")
            .and_then(|d| d.uuid)
            .unwrap();
        let lo = [
            LeftOut {
                id: LeftOutId::Dataset("zroot/home".into()),
                path: Some("/home".into()),
            },
            LeftOut {
                id: LeftOutId::Uuid(esp.to_lowercase()),
                path: Some("/boot/efi".into()),
            },
            LeftOut {
                id: LeftOutId::Dataset("zroot/ROOT/void".into()),
                path: None,
            },
        ];
        let p = plan(
            &l,
            &Setup {
                left_out: &lo,
                target_uuid: None,
            },
        )
        .unwrap();
        assert_eq!(
            shown(&p),
            [
                "/ zroot/ROOT/void live",
                "/run/bko-be/void-6.18 zroot/ROOT/void-6.18 hint"
            ]
        );
        assert_eq!(p.said.len(), 2, "{:?}", p.said);
        assert!(
            p.said[0]
                .starts_with("/boot/efi (vfat /dev/vda1): left out by setup: not in the backup")
        );
        assert!(p.said[1].starts_with("/home (zfs zroot/home): left out by setup"));
    }

    /// QA 9, 19 and 22: a pool with a space in its name (`+` in udev's link
    /// to a volume of it) is planned, taken by load's own plan and left out
    /// by its name as any other.
    #[test]
    fn a_pool_with_a_space_in_its_name() {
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
            let spaced = bko_holt::json::parse(&spaced).unwrap();
            let paths = |l: &Value, view: &Setup<'_>| -> Vec<String> {
                let p = plan_restorable(l, view).unwrap();
                p.entries.into_iter().map(|e| e.path).collect()
            };
            let mut all = paths(&plain, &NONE);
            assert_eq!(paths(&spaced, &NONE), all, "{name}");
            let lo = [LeftOut {
                id: LeftOutId::Dataset(format!("my {ds}")),
                path: Some("/home".into()),
            }];
            let view = Setup {
                left_out: &lo,
                target_uuid: None,
            };
            all.retain(|p| p != "/home");
            assert_eq!(paths(&spaced, &view), all, "{name}");
        }
    }

    /// A file system mounted at a path that isn't UTF-8 (U+FFFD in the
    /// dump) is refused, unless setup left it out.
    #[test]
    fn a_mount_point_the_dump_cant_name() {
        let l = |source: &str| {
            let text = r#"{"storage": {"disks": [{"name": "vda", "partitions": [
                {"name": "vda1", "mounted_at": ["/"],
                 "content": {"type": "ext4", "usage": "filesystem", "uuid": "U-1"}},
                {"name": "vda2", "mounted_at": ["/mnt/caf\ufffd"],
                 "content": {"type": "ext4", "usage": "filesystem", "uuid": "U-2"}}]}],
                "backup_sources": [
                {"path": "/", "from": "/", "device": "vda1", "fstype": "ext4", "source": "/dev/vda1"},
                {"path": "/mnt/caf\ufffd", "from": "/mnt/caf\ufffd", SOURCE}]}}"#;
            bko_holt::json::parse(&text.replace("SOURCE", source)).unwrap()
        };
        let lo = [LeftOut {
            id: LeftOutId::Uuid("U-2".into()),
            path: None,
        }];
        let left = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        let own = l(r#""device": "vda2", "fstype": "ext4", "source": "/dev/vda2""#);
        let s = plan(&own, &NONE).unwrap_err();
        assert_eq!((s.exit, s.code), (Exit::Refused, "uncovered"));
        assert!(
            s.text
                .starts_with("/dev/vda2 (ext4): its mount point /mnt/caf\u{fffd} isn't UTF-8"),
            "{}",
            s.text
        );
        assert_eq!(shown(&plan(&own, &left).unwrap()), ["/ /dev/vda1 live"]);
        // Two mounts whose paths differ only in that byte: the dump's
        // sources have one, here a USB stick's.
        let usb = l(r#""device": null, "fstype": "vfat", "source": "/dev/sdb1""#);
        let s = plan(&usb, &NONE).unwrap_err();
        assert_eq!((s.exit, s.code), (Exit::Refused, "uncovered"));
        assert!(s.text.starts_with("vda2 (ext4, UUID U-2)"), "{}", s.text);
        assert_eq!(shown(&plan(&usb, &left).unwrap()), ["/ /dev/vda1 live"]);
    }

    /// QA 22 and 42: setup can leave a file system at such a path out, as
    /// anything else no backup would have, unless it is in the tree at a
    /// path that can be named too: that would go with it.
    #[test]
    fn a_mount_point_the_dump_cant_name_left_out() {
        const BAD: &str = "/mnt/caf\\ufffd";
        let l = |ty: &str, sources: &[(&str, &str)]| {
            let mut l = corpus("debian13-4kn");
            let at: Vec<String> = sources.iter().map(|(p, _)| format!("{p:?}")).collect();
            let p = part(21, DATA, &fs(ty, "e-1"), "").replace(
                r#""mounted_at": []"#,
                &format!(r#""mounted_at": [{}]"#, at.join(", ").replace(r"\\", r"\")),
            );
            add(&mut l, PARTS, &format!("[{p}]"));
            for (p, sub) in sources {
                let s = format!(
                    r#"[{{"path": "{p}", "from": "{p}", "source": "/dev/vda21", "device": "vda21",
                        "fstype": "{ty}", "subvol": {sub}}}]"#
                );
                add(&mut l, &["storage", "backup_sources"], &s);
            }
            l
        };
        let rest = plan(&corpus("debian13-4kn"), &NONE).unwrap().entries;
        let ext4 = l("ext4", &[(BAD, "null")]);
        let item = &uncovered(&ext4, &NONE).unwrap()[0];
        assert_eq!(item.id, LeftOutId::Uuid("e-1".into()));
        let t = plan_restorable(&ext4, &NONE).unwrap_err().text;
        assert_eq!(
            t,
            format!(
                "{}: mount it at another path, or leave it out with setup",
                item.why
            )
        );
        let lo = left([item.id.clone()]);
        let view = Setup {
            left_out: &lo,
            target_uuid: None,
        };
        assert_eq!(uncovered(&ext4, &view).unwrap(), []);
        assert_eq!(plan_restorable(&ext4, &view).unwrap().entries, rest);
        // Another subvolume of it at /srv.
        let btrfs = l("btrfs", &[(BAD, r#""/a""#), ("/srv", r#""/b""#)]);
        assert_eq!(uncovered(&btrfs, &NONE).unwrap(), []);
        let t = plan(&btrfs, &NONE).unwrap_err().text;
        assert!(
            t.ends_with("setup can't leave it out: it is in the backup at /srv too"),
            "{t}"
        );
    }

    /// Every Linux system of the corpus that isn't refused in v1 plans, and
    /// nothing is said of it but the dump's warnings: load takes each.
    #[test]
    fn corpus_linux_plans() {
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
            let mut l = bko_holt::json::parse(&t).unwrap();
            if l.at(&["storage", "backup_sources"]).is_none() {
                continue;
            }
            // Setup's dump keeps no LUKS2 header, as this machine has none
            // of the file's.
            l.at_mut(&["storage"])
                .unwrap()
                .put("luks_headers", Value::Arr(Vec::new()));
            // Refused in v1 before the plan (special.rs), or not Linux.
            let refused = match name.as_str() {
                "gnomeos51" | "gnomeos51-tpm" => Some("raw_source"),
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

    #[test]
    fn refusals_all_said() {
        let mut r = Refusals::default();
        assert!(r.clone().result().is_ok());
        r.add("a", "one".into());
        r.add("b", "two".into());
        r.add("c", "one".into());
        let s = r.result().unwrap_err();
        assert_eq!(
            (s.exit, s.code, s.text.as_str()),
            (Exit::Refused, "a", "one\ntwo")
        );
    }
}
