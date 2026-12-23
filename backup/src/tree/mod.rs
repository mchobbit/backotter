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

pub mod coverage;
pub mod others;
pub mod restorable;
pub mod sources;

#[cfg(target_os = "linux")]
pub mod build;
#[cfg(target_os = "linux")]
pub mod facts;
#[cfg(target_os = "linux")]
pub mod prepare;

use crate::config::{Config, LeftOutId, Target};
use crate::exit::{Exit, Stop};
use bko_holt::json::Value;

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
    pub left_out: &'a [crate::config::LeftOut],
    /// The local target's file system UUID.
    pub target_uuid: Option<&'a str>,
}

impl<'a> Setup<'a> {
    pub fn of(c: &'a Config) -> Self {
        Setup {
            left_out: &c.left_out,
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

    /// Whether setup left out what the partition with PARTUUID U holds.
    fn left_out_partuuid(&self, u: &str) -> bool {
        self.left_out
            .iter()
            .any(|l| matches!(&l.id, LeftOutId::Partuuid(x) if x.eq_ignore_ascii_case(u)))
    }

    /// Whether setup left out what device D holds, by its UUID or its
    /// partition's PARTUUID.
    pub fn left_out_device(&self, d: &coverage::Dev) -> bool {
        d.uuid.as_deref().is_some_and(|u| self.left_out_uuid(u))
            || d.partuuid
                .as_deref()
                .is_some_and(|u| self.left_out_partuuid(u))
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
            LeftOutId::Uuid(_) | LeftOutId::Partuuid(_) => false,
        })
    }

    /// Whether setup left out what ID names.
    pub fn left_out_id(&self, id: &LeftOutId) -> bool {
        match id {
            LeftOutId::Uuid(u) => self.left_out_uuid(u),
            LeftOutId::Partuuid(u) => self.left_out_partuuid(u),
            LeftOutId::Dataset(d) => self.left_out_dataset(d),
        }
    }

    /// One line per left-out entry, said in every result (Run step 4).
    pub fn left_out_lines(&self) -> Vec<String> {
        self.left_out
            .iter()
            .map(|l| {
                format!(
                    "{} is left out: a restore doesn't bring it back",
                    l.shown()
                )
            })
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
    /// What it is and why it isn't in the backup.
    pub why: String,
}

impl Item {
    /// Whether answer entry E names it (a UUID in any case).
    pub fn named(&self, e: &str) -> bool {
        match &self.id {
            LeftOutId::Uuid(x) | LeftOutId::Partuuid(x) => e.eq_ignore_ascii_case(x),
            LeftOutId::Dataset(x) => e == x,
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
        way_out: Result<LeftOutId, String>,
    ) {
        let first = |then: &str| match todo {
            "" => String::new(),
            t => format!("{t}{then}"),
        };
        match way_out {
            Ok(id) => {
                // The other names are in WHY.
                let by = match &id {
                    LeftOutId::Partuuid(u) => format!(" (PARTUUID {u})"),
                    LeftOutId::Uuid(_) | LeftOutId::Dataset(_) => String::new(),
                };
                self.add(
                    code,
                    format!("{why}: {}leave it out with setup{by}", first(", or ")),
                );
                if !self.items.iter().any(|i| i.id == id) {
                    self.items.push(Item { id, why });
                }
            }
            Err(no) => self.add(
                code,
                format!("{why}: {}setup can't leave it out: {no}", first("; ")),
            ),
        }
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

/// `plan` for setup, which stops too on what a restore would be refused
/// for: no backup of the machine could be restored.  A run on one already
/// set up says it only (`plan`), as its files are worth saving all the same.
///
/// # Errors
///
/// `plan`'s, and a layout load would refuse (exit 3).
pub fn plan_restorable(layout: &Value, setup: &Setup<'_>) -> Result<Plan, Stop> {
    let (plan, mut r) = judge(layout, setup)?;
    r.list.extend(unrestorable(layout, setup).list);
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
    items.extend(unrestorable(layout, setup).items);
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
    let dropped = drop_left_out(&mut entries, &devs, setup, &mut said);
    coverage::target(&devs, setup, &mut r);
    coverage::filesystems(&devs, &entries, setup, &mut said, &mut r);
    coverage::unrecognised(&devs, &entries, setup, &mut said, &mut r);
    coverage::subvolumes(layout, setup, &mut said, &mut r);
    coverage::pools(layout, &devs, setup, &mut said, &mut r);
    coverage::zfs(
        &coverage::datasets(layout),
        &mut entries,
        setup,
        &dropped,
        &mut said,
        &mut r,
    );
    coverage::named(&entries, &devs, &mut r);
    said.extend(restorable::warnings(layout));
    let refused = unrestorable(layout, setup).list;
    said.extend(refused.into_iter().map(|(_, t)| t));
    Ok((Plan { entries, said }, r))
}

/// The entries setup left out (by their file system's device, or their
/// dataset or one it is under) taken out of ENTRIES, each said: they
/// aren't backed up, as the result's left-out lines say.  `/` stays (it
/// can't be left out; setup records its disk).  Returns the datasets taken
/// out, which `coverage::zfs` doesn't say again.
fn drop_left_out(
    entries: &mut Vec<Entry>,
    devs: &[coverage::Dev],
    setup: &Setup<'_>,
    said: &mut Vec<String>,
) -> std::collections::BTreeSet<String> {
    let mut dropped = std::collections::BTreeSet::new();
    let left_out = coverage::left_out(devs, setup);
    entries.retain(|e| {
        if e.path == "/" {
            return true;
        }
        let out = if e.fstype == "zfs" {
            setup.left_out_dataset(&e.source)
        } else {
            let dev = e.device.as_deref().or(match &e.origin {
                Origin::Hint(h) | Origin::Unmounted(h) => Some(h.device.as_str()),
                Origin::Live { .. } | Origin::View(_) | Origin::Nested(_) => None,
            });
            dev.and_then(|n| {
                devs.iter().find(|d| {
                    d.name == n
                        || n.strip_prefix("/dev/") == Some(d.name.as_str())
                        || d.path.as_deref() == Some(n)
                        || d.links.iter().any(|l| l == n)
                })
            })
            .is_some_and(|d| left_out.contains(&d.name))
        };
        if out {
            said.push(format!(
                "{} ({} {}): left out by setup: not in the backup, and a restore doesn't bring it back",
                e.path, e.fstype, e.source
            ));
            if e.fstype == "zfs" {
                dropped.insert(e.source.clone());
            }
        }
        !out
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
        let partuuid =
            |n: u32| LeftOutId::Partuuid(format!("bc000000-0000-4000-8000-0000000000{n}"));
        let items = uncovered(&l, &NONE).unwrap();
        let ids: Vec<LeftOutId> = items.iter().map(|i| i.id.clone()).collect();
        assert_eq!(
            ids,
            [
                uuid("01D8"),
                partuuid(22),
                partuuid(23),
                partuuid(24),
                uuid("l-1"),
                uuid("md-1"),
                partuuid(29)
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

    /// QA 9: a run says what the dump warns of and what load would refuse
    /// in the layout, and saves the files all the same; setup stops on the
    /// latter.  A mounted file system bko-holt doesn't recognise can be left
    /// out, unless the system needs it.
    #[test]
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
        assert_eq!(uncovered(&l, &NONE).unwrap(), []);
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

    /// QA 10: a volume or a whole disk with nothing recognised on it has no
    /// name setup leaves it out by, so it is said.
    #[test]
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
        ] {
            let mut l = corpus("debian13-4kn");
            add(&mut l, PARTS, &format!("[{held}]"));
            add(&mut l, &["storage", list], &dev);
            assert_eq!(plan(&l, &NONE).unwrap().said, [said], "{dev}");
        }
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
            assert_eq!(ids, [LeftOutId::Dataset("tank".into())]);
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
            // A destroyed one; a spare's label, of no pool.
            let p = plan(&with(&label("tank", "77", 2, "vda21")), &NONE).unwrap();
            assert_eq!(p.entries, entries);
            assert_eq!(
                p.said,
                ["ZFS pool tank (on vda21) was destroyed: not in the backup"]
            );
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
        // warns of it).
        let mut l = corpus("chimera-zfs");
        add(
            &mut l,
            LABELS,
            &format!("[{}]", label("rpool", "77", 1, "vda21")),
        );
        let p = plan(&l, &NONE).unwrap();
        assert_eq!(
            p.entries,
            plan(&corpus("chimera-zfs"), &NONE).unwrap().entries
        );
        assert_eq!(p.said, Vec::<String>::new());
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
                path: None,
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
            let lo = left([LeftOutId::Dataset(format!("my {ds}"))]);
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
