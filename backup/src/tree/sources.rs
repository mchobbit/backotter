//! The dump's `storage.backup_sources`, read strictly, and which of them make
//! the tree (docs/design/bko-backup.md, Run step 8):
//!
//! - One the running system mounts is bound from its live mount point.
//! - One it doesn't mount (`from` null: an inactive ZFS boot environment, an
//!   ESP nothing mounts) is mounted read-only as its hint says.
//! - One with neither is refused by name (`unhinted_check`, as
//!   bs1-backup's), and so is a raw partition or volume (a system refused in
//!   v1 has them).
//! - One that isn't on the recorded disks (a network file system, a data
//!   pool on another disk) isn't in the tree. The dump made with
//!   `--only-disk` keeps every source whose device it can't place;
//!   `others.rs` judges those disks.

use super::{Entry, Hint, Origin, Refusals, components, path_ok};
use bko_holt::json::Value;
use bko_holt::load::commands::{Taken, label_taken};
use bko_holt::load::layout::Layout;
use std::collections::BTreeSet;

/// One `storage.backup_sources` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub path: String,
    /// Where the running system mounts it; None: it doesn't.
    pub from: Option<String>,
    /// The kernel name of its device, where the dump placed it on a
    /// device it describes (so on a recorded disk).
    pub device: Option<String>,
    pub fstype: String,
    /// The mount's source: a device path or a ZFS dataset.
    pub source: String,
    pub subvol: Option<String>,
    pub hint: Option<Hint>,
}

/// The layout's `storage.backup_sources`, in its order.
///
/// # Errors
///
/// The list is missing, an entry isn't one this bko-backup can follow, or
/// two have the same path.
pub fn parse(layout: &Value) -> Result<Vec<Source>, String> {
    // autorewritten
    let list = layout
        .at(&["storage", "backup_sources"])
        .and_then(Value::as_array)
        .ok_or("the dump has no storage.backup_sources")?;
    let mut seen = BTreeSet::new();
    let mut sources = Vec::with_capacity(list.len());
    for (i, entry) in list.iter().enumerate() {
        let source = one(entry).map_err(|e| format!("storage.backup_sources[{i}]: {e}"))?;
        if !seen.insert(source.path.clone()) {
            let path = source.path;
            return Err(format!("storage.backup_sources: {path} is there twice"));
        }
        sources.push(source);
    }
    Ok(sources)
}

/// V's string KEY, which must be there: not empty, and with no NUL, which no
/// path or argument can hold.
fn text(v: &Value, key: &str) -> Result<String, String> {
    match v.get(key) {
        None => Err(format!("no {key}")),
        Some(Value::Str(s)) if !s.is_empty() && !s.contains('\0') => Ok(s.clone()),
        Some(_) => Err(format!("{key} isn't a string of one or more characters")),
    }
}

/// `text`, or None where V has no KEY, or a null.
fn maybe_text(v: &Value, key: &str) -> Result<Option<String>, String> {
    match v.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => text(v, key).map(Some),
    }
}

/// One ENTRY of the list.
fn one(entry: &Value) -> Result<Source, String> {
    // autorewritten
    let path = text(entry, "path")?;
    if !path_ok(&path) {
        return Err(format!("path {path:?} isn't a plain absolute path"));
    }
    let from = maybe_text(entry, "from")?;
    if let Some(from) = &from
        && !path_ok(from)
    {
        return Err(format!("{path}: from {from:?} isn't a plain absolute path"));
    }
    let device = maybe_text(entry, "device")?;
    if device.as_ref().is_some_and(|d| d.contains('/')) {
        return Err(format!("{path}: device {device:?} isn't a kernel name"));
    }
    let fstype = text(entry, "fstype")?;
    let source = text(entry, "source")?;
    let subvol = maybe_text(entry, "subvol")?;
    let hint = match entry.get("mount") {
        None | Some(Value::Null) => None,
        Some(m) => Some(hint(m).map_err(|e| format!("{path}: its mount hint: {e}"))?),
    };
    Ok(Source {
        path,
        from,
        device,
        fstype,
        source,
        subvol,
        hint,
    })
}

/// The `bko-holt` subcommands a hint's command may name, run with the
/// bundle's bko-holt: both mount read-only and write nothing to the device.
pub const HINT_COMMANDS: &[&str] = &["ro-mount", "xfs-mount"];

/// Whether W, a hint's device or options, can be a word for `mount`: nothing
/// an option parser could take for an option, no white space or control
/// character.  (`command_ok` checks the words of a hint's command.)
fn word_ok(w: &str) -> bool {
    let plain = |c: char| !c.is_whitespace() && !c.is_control();
    !w.is_empty() && !w.starts_with('-') && w.chars().all(plain)
}

/// Whether T can be a file system type's name.
fn fstype_ok(t: &str) -> bool {
    let plain = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
    !t.starts_with('-') && t.bytes().all(plain)
}

/// A source's mount hint M.
fn hint(m: &Value) -> Result<Hint, String> {
    // autorewritten
    let device = text(m, "device")?;
    let fstype = text(m, "fstype")?;
    // ZFS allows spaces in a dataset's name (a boot environment's).
    let mountable = if fstype == "zfs" {
        word_ok(&device.replace(' ', "_"))
    } else {
        word_ok(&device)
    };
    if !mountable {
        return Err(format!("device {device:?} can't be given to mount"));
    }
    if !fstype_ok(&fstype) {
        return Err(format!("fstype {fstype:?} isn't a file system type's name"));
    }
    let options = text(m, "options")?;
    if !word_ok(&options) || !options.split(',').any(|o| o == "ro") {
        return Err(format!(
            "options {options:?}: a read-only mount's (\"ro\" among them) are needed"
        ));
    }
    let command = match m.get("command") {
        None | Some(Value::Null) => None,
        Some(c) => Some(command(c)?),
    };
    Ok(Hint {
        device,
        fstype,
        options,
        command,
    })
}

/// The words of a hint's command C.
fn command(c: &Value) -> Result<Vec<String>, String> {
    let list = c.as_array().ok_or("command isn't a list of words")?;
    let words: Vec<String> = list
        .iter()
        .map(|w| w.as_str().map(str::to_string))
        .collect::<Option<_>>()
        .ok_or("command holds something other than words")?;
    command_ok(&words)?;
    Ok(words)
}

/// Refuses WORDS unless they are `bko-holt SUB ARGS... MOUNTPOINT` with SUB
/// one of `HINT_COMMANDS`.  The ARGS, one or more, may be flags (`-t TYPE`);
/// the tool puts its own mount point in place of the last word.
fn command_ok(words: &[String]) -> Result<(), String> {
    // autorewritten
    let sub = match words {
        [exe, sub, _, .., _mountpoint] if exe == "bko-holt" => sub,
        _ => {
            return Err(format!(
                "command {words:?} isn't `bko-holt SUBCOMMAND ARGS... MOUNTPOINT`"
            ));
        }
    };
    if !HINT_COMMANDS.contains(&sub.as_str()) {
        return Err(format!(
            "command `bko-holt {sub}`: this bko-backup runs only bko-holt {}",
            HINT_COMMANDS.join(" and ")
        ));
    }
    let bad = |w: &&String| w.is_empty() || w.chars().any(char::is_control);
    match words.iter().find(bad) {
        Some(w) => Err(format!("command word {w:?}")),
        None => Ok(()),
    }
}

/// The pool that ZFS dataset (or snapshot) DS is in.
pub fn pool_of(ds: &str) -> &str {
    ds.split_once(['/', '@']).map_or(ds, |(pool, _)| pool)
}

/// A pool the dump found on its disks by its vdev labels
/// (`storage.zfs.pools_from_labels`): with `--only-disk`, one on the
/// recorded disks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelPool {
    pub name: String,
    /// Empty: its label has none.
    pub guid: String,
    /// The devices with its labels, by kernel name (none that is an md
    /// member, but for a pool that isn't imported and is on nothing else).
    pub on: Vec<String>,
    /// The name it is imported under; None: it isn't.
    pub imported: Option<String>,
    /// It isn't imported, and another pool of its name is (an earlier
    /// install's rpool beside this one's).
    pub namesake: bool,
    /// The device of it that has something else on it now: load has no way
    /// through for that, and setup none to leave the pool out.
    pub taken: Option<Taken>,
}

/// Where a layout has the records of the vdev labels.
const LABELS: &[&str] = &["storage", "zfs", "pools_from_labels"];

/// The pools of LAYOUT's vdev labels.  Which are imported goes by GUID where
/// both have one, as `bko-holt load` tells them, else by name.
pub fn label_pools(layout: &Value) -> Vec<LabelPool> {
    // autorewritten
    let labels = layout.arr_at(LABELS);
    if labels.is_empty() {
        return Vec::new();
    }
    let imported = imported_pools(layout);
    let md_members = md_members(layout);
    let pool = |(label, taken): (&Value, Option<Taken>)| {
        // (The label of a spare or cache device names no pool.)
        let name = label.get_str("name").filter(|n| !n.is_empty())?;
        let guid = guid(label.get("pool_guid"));
        let now = imported
            .iter()
            .find(|(its_name, its_guid)| match (&guid, its_guid) {
                (Some(guid), Some(its_guid)) => guid == its_guid,
                _ => *its_name == name,
            })
            .map(|(its_name, _)| (*its_name).to_string());
        Some(LabelPool {
            name: name.to_string(),
            on: devices_of(label, &md_members, now.is_some()),
            namesake: now.is_none() && imported.iter().any(|(n, _)| *n == name),
            guid: guid.unwrap_or_default(),
            imported: now,
            taken,
        })
    };
    let records = labels.iter().zip(labels_taken(layout));
    records.filter_map(pool).collect()
}

/// The name and GUID of each pool that was imported when LAYOUT was dumped.
fn imported_pools(layout: &Value) -> Vec<(&str, Option<String>)> {
    layout
        .arr_at(&["storage", "zfs", "tools", "imported_pools"])
        .iter()
        .filter_map(|p| Some((p.get_str("name")?, guid(p.at(&["properties", "guid"])))))
        .collect()
}

/// The GUID that V holds, as text or as a number; "" and "-" are none.
fn guid(v: Option<&Value>) -> Option<String> {
    let text = match v? {
        Value::Str(s) => s.clone(),
        number => number.as_u64()?.to_string(),
    };
    (!text.is_empty() && text != "-").then_some(text)
}

/// The kernel names of LAYOUT's devices with an md superblock.
fn md_members(layout: &Value) -> BTreeSet<&str> {
    super::coverage::each(layout)
        .into_iter()
        .filter(|(d, _)| d.str_at(&["content", "type"]) == Some("linux_raid_member"))
        .filter_map(|(d, _)| d.get_str("name"))
        .collect()
}

/// `LabelPool::on` of LABEL's pool, which is IMPORTED or not.
///
/// An md member whose superblock is at its end has the label of the pool on
/// the array, too, also one that the array runs without: the pool isn't on
/// it.  Only a pool that is on nothing else may be in an array that doesn't
/// run; an imported one isn't (such a superblock is older than the pool).
fn devices_of(label: &Value, md_members: &BTreeSet<&str>, imported: bool) -> Vec<String> {
    // autorewritten
    let devices = label.arr_at(&["member_devices"]).iter();
    let (members, on): (Vec<_>, Vec<_>) = devices
        .filter_map(Value::as_str)
        .map(str::to_string)
        .partition(|d| md_members.contains(d.as_str()));
    if on.is_empty() && !imported {
        members
    } else {
        on
    }
}

/// `label_taken` of each record of LAYOUT's vdev labels, a spare's or cache
/// device's too; None for all where load can't read LAYOUT.
pub fn labels_taken(layout: &Value) -> Vec<Option<Taken>> {
    // autorewritten
    let labels = layout.arr_at(LABELS);
    if labels.is_empty() {
        // (Spares the copy below.)
        return Vec::new();
    }
    match Layout::from_json(layout.clone()) {
        Ok(read) => labels.iter().map(|l| label_taken(&read, l)).collect(),
        Err(_) => vec![None; labels.len()],
    }
}

/// The names of the pools the dump found on its disks, a `namesake` aside:
/// the pool that has its name now may be on another disk.  An imported pool
/// goes by the name it is imported under, not by its label's.
pub fn layout_pools(layout: &Value) -> BTreeSet<String> {
    label_pools(layout)
        .into_iter()
        .filter(|p| !p.namesake)
        .map(|p| p.imported.unwrap_or(p.name))
        .collect()
}

/// Whether S is on the recorded disks: the dump placed its device, or it is
/// a dataset of one of their POOLS (and so is what its hint mounts).
pub fn on_recorded(s: &Source, pools: &BTreeSet<String>) -> bool {
    let recorded = |ds: &str| pools.contains(pool_of(ds));
    s.device.is_some()
        || (s.fstype == "zfs"
            && recorded(&s.source)
            && s.hint.as_ref().is_none_or(|h| recorded(&h.device)))
}

/// The tree's entries from SOURCES, parents first, and what is said of the
/// sources that aren't on the recorded disks.  POOLS are the pools on those
/// disks; refusals go to R.
pub fn select(
    sources: &[Source],
    pools: &BTreeSet<String>,
    r: &mut Refusals,
) -> (Vec<Entry>, Vec<String>) {
    // autorewritten
    let mut entries = Vec::new();
    let mut said = Vec::new();
    for s in sources {
        let (path, fstype, source) = (&s.path, &s.fstype, &s.source);
        if fstype == "raw" {
            r.add(
                "raw_source",
                format!(
                    "{path}: a raw partition or volume ({source}), which this bko-backup doesn't back up (a system with them is refused in v1)"
                ),
            );
        } else if !on_recorded(s, pools) {
            said.push(format!(
                "{path} ({fstype} {source}) isn't on the recorded disks: not in the backup"
            ));
        } else if let Some(origin) = origin(s) {
            entries.push(Entry {
                path: path.clone(),
                fstype: fstype.clone(),
                source: source.clone(),
                device: s.device.clone(),
                subvol: s.subvol.clone(),
                origin,
            });
        } else {
            r.add(
                "unhinted",
                format!(
                    "{path} ({fstype} {source}): the running system doesn't mount it and the dump says no way to mount it for the backup, so a restore would make it empty"
                ),
            );
        }
    }
    sort_parents_first(&mut entries);
    (entries, said)
}

/// Where S's files come from: the live mount if there is one, else the hint;
/// None with neither.
fn origin(s: &Source) -> Option<Origin> {
    match &s.from {
        Some(from) => Some(Origin::Live { from: from.clone() }),
        None => s.hint.clone().map(Origin::Hint),
    }
}

/// Sorts by path component by component: a parent always before what is
/// under it (`/a`, `/a/b`, `/a-b`; plain byte order would put `/a-b`
/// between the first two).
pub fn sort_parents_first(entries: &mut [Entry]) {
    entries.sort_by(|a, b| components(&a.path).cmp(&components(&b.path)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::json::parse as json;

    fn layout(sources: &str) -> Value {
        json(&format!(
            r#"{{"storage": {{"backup_sources": [{sources}], "zfs": {{"pools_from_labels": [{{"name": "zroot"}}]}}}}}}"#
        ))
        .unwrap()
    }

    #[test]
    fn read_strictly() {
        let ok = layout(
            r#"{"path": "/", "from": "/", "device": "vda2", "fstype": "ext4", "source": "/dev/vda2", "subvol": null},
               {"path": "/run/bko-be/b", "from": null, "device": null, "fstype": "zfs", "source": "zroot/ROOT/b", "subvol": null,
                "mount": {"device": "zroot/ROOT/b", "fstype": "zfs", "options": "ro,zfsutil,nodev,nosuid,noexec"}},
               {"path": "/part-future", "from": null, "device": "dm-6", "fstype": "btrfs", "source": "/dev/mapper/r",
                "mount": {"device": "/dev/mapper/r", "fstype": "btrfs", "options": "ro,nodev",
                          "command": ["bko-holt", "ro-mount", "/dev/mapper/r", "/part-future"]}},
               {"path": "/run/bko-be/my be", "from": null, "device": null, "fstype": "zfs", "source": "zroot/ROOT/my be",
                "mount": {"device": "zroot/ROOT/my be", "fstype": "zfs", "options": "ro,zfsutil,nodev,nosuid,noexec"}}"#,
        );
        let s = parse(&ok).unwrap();
        assert_eq!(s.len(), 4);
        assert_eq!(s[1].hint.as_ref().unwrap().device, "zroot/ROOT/b");
        assert_eq!(
            s[2].hint.as_ref().unwrap().command.as_ref().unwrap().len(),
            4
        );
        assert_eq!(s[3].hint.as_ref().unwrap().device, "zroot/ROOT/my be");
        for (bad, why) in [
            (
                r#"{"path": "rel", "from": "/", "fstype": "ext4", "source": "/dev/x"}"#,
                "plain absolute",
            ),
            (
                r#"{"path": "/a/../b", "from": "/", "fstype": "ext4", "source": "/dev/x"}"#,
                "plain absolute",
            ),
            (
                r#"{"path": "/a/", "from": "/", "fstype": "ext4", "source": "/dev/x"}"#,
                "plain absolute",
            ),
            (
                r#"{"path": "/a", "from": "/a", "device": "../x", "fstype": "ext4", "source": "/dev/x"}"#,
                "kernel name",
            ),
            (
                r#"{"path": "/a", "from": null, "fstype": "ext4", "source": "/dev/x", "mount": {"device": "/dev/x", "fstype": "ext4", "options": "rw"}}"#,
                "read-only",
            ),
            (
                r#"{"path": "/a", "from": null, "fstype": "ext4", "source": "/dev/x", "mount": {"device": "-o", "fstype": "ext4", "options": "ro"}}"#,
                "can't be given",
            ),
            (
                r#"{"path": "/a", "from": null, "fstype": "ext4", "source": "/dev/x", "mount": {"device": "/dev/x y", "fstype": "ext4", "options": "ro"}}"#,
                "can't be given",
            ),
            (
                r#"{"path": "/a", "from": null, "fstype": "ext4", "source": "/dev/x", "mount": {"device": "/dev/x", "fstype": "ext 4", "options": "ro"}}"#,
                "type's name",
            ),
            (
                r#"{"path": "/a", "from": null, "fstype": "ext4", "source": "/dev/x", "mount": {"device": "/dev/x", "fstype": "ext4", "options": "ro", "command": ["sh", "-c", "x", "/a"]}}"#,
                "isn't `bko-holt",
            ),
            (
                r#"{"path": "/a", "from": null, "fstype": "ext4", "source": "/dev/x", "mount": {"device": "/dev/x", "fstype": "ext4", "options": "ro", "command": ["bko-holt", "zfs-mount", "-r", "d", "/a"]}}"#,
                "runs only",
            ),
        ] {
            let e = parse(&layout(bad)).unwrap_err();
            assert!(e.contains(why), "{bad}: {e}");
        }
        let twice = layout(
            r#"{"path": "/", "from": "/", "fstype": "ext4", "source": "/dev/x"}, {"path": "/", "from": "/", "fstype": "ext4", "source": "/dev/x"}"#,
        );
        assert!(parse(&twice).unwrap_err().contains("twice"));
        assert!(parse(&json("{}").unwrap()).is_err());
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    fn chosen_for_the_tree() {
        let l = layout(
            r#"{"path": "/", "from": "/", "device": null, "fstype": "zfs", "source": "zroot/ROOT/void"},
               {"path": "/a-b", "from": "/a-b", "device": "vdb1", "fstype": "xfs", "source": "/dev/vdb1"},
               {"path": "/a/b", "from": "/a/b", "device": "vdb2", "fstype": "ext4", "source": "/dev/vdb2"},
               {"path": "/a", "from": "/a", "device": "vdb3", "fstype": "ext4", "source": "/dev/vdb3"},
               {"path": "/nfs", "from": "/nfs", "device": null, "fstype": "nfs4", "source": "host:/x"},
               {"path": "/tank", "from": "/tank", "device": null, "fstype": "zfs", "source": "tank"},
               {"path": "/run/bko-be/b", "from": null, "device": null, "fstype": "zfs", "source": "zroot/ROOT/b",
                "mount": {"device": "zroot/ROOT/b", "fstype": "zfs", "options": "ro,zfsutil"}},
               {"path": "/gone", "from": null, "device": "vdb4", "fstype": "ext4", "source": "/dev/vdb4"},
               {"path": "/.bko-holt/rawpart/x.img", "from": null, "device": "vda3", "fstype": "raw", "source": "/dev/vda3"}"#,
        );
        let s = parse(&l).unwrap();
        let mut r = Refusals::default();
        let (e, said) = select(&s, &layout_pools(&l), &mut r);
        let paths: Vec<&str> = e.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, ["/", "/a", "/a/b", "/a-b", "/run/bko-be/b"]);
        assert!(matches!(&e[4].origin, Origin::Hint(h) if h.fstype == "zfs"));
        assert!(matches!(&e[1].origin, Origin::Live { from } if from == "/a"));
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(said[0].starts_with("/nfs (nfs4 host:/x)"), "{said:?}");
        assert!(said[1].starts_with("/tank (zfs tank)"), "{said:?}");
        let codes: Vec<&str> = r.list.iter().map(|(c, _)| *c).collect();
        assert_eq!(codes, ["unhinted", "raw_source"]);
        assert!(r.list[0].1.starts_with("/gone (ext4 /dev/vdb4)"));
    }

    /// QA 2: which pool is imported goes by its GUID: the imported pool of
    /// an old one's name may be on another disk.
    #[test]
    fn pools_by_guid() {
        let l = json(
            r#"{"storage": {"zfs": {
                "pools_from_labels": [
                    {"name": "rpool", "pool_guid": "1", "state": 0, "member_devices": ["vda3"]},
                    {"name": "was", "pool_guid": 5, "state": 0, "member_devices": ["vda4"]},
                    {"name": "tank", "pool_guid": "3", "state": 1, "member_devices": ["vda5"]},
                    {"name": "old", "pool_guid": "4", "state": 2, "member_devices": ["vda6", "vda7"]},
                    {"name": null, "pool_guid": "", "state": 3, "member_devices": ["vda8"]}],
                "tools": {"imported_pools": [
                    {"name": "rpool", "properties": {"guid": "1"}},
                    {"name": "now", "properties": {"guid": "5"}},
                    {"name": "tank", "properties": {"guid": "2"}}]}}}}"#,
        )
        .unwrap();
        let got: Vec<(String, Option<String>, bool)> = label_pools(&l)
            .into_iter()
            .map(|p| (p.name, p.imported, p.namesake))
            .collect();
        let s = |x: &str| x.to_string();
        assert_eq!(
            got,
            [
                (s("rpool"), Some(s("rpool")), false),
                (s("was"), Some(s("now")), false),
                (s("tank"), None, true),
                (s("old"), None, false),
            ]
        );
        assert_eq!(
            layout_pools(&l).into_iter().collect::<Vec<_>>(),
            ["now", "old", "rpool"]
        );
    }
}
