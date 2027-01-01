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

use super::{Entry, Hint, Origin, Refusals, components, fs_shown, path_ok, printable};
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
            let path = printable(&source.path);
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
    let shown = printable(&path);
    let from = maybe_text(entry, "from")?;
    if let Some(from) = &from
        && !path_ok(from)
    {
        return Err(format!(
            "{shown}: from {from:?} isn't a plain absolute path"
        ));
    }
    let device = maybe_text(entry, "device")?;
    if device.as_ref().is_some_and(|d| d.contains('/')) {
        return Err(format!("{shown}: device {device:?} isn't a kernel name"));
    }
    let fstype = text(entry, "fstype")?;
    let source = text(entry, "source")?;
    let subvol = maybe_text(entry, "subvol")?;
    let hint = match entry.get("mount") {
        None | Some(Value::Null) => None,
        Some(m) => Some(hint(m).map_err(|e| format!("{shown}: its mount hint: {e}"))?),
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
        let what = fs_shown(path, fstype, source);
        if fstype == "raw" {
            r.add(
                "raw_source",
                format!(
                    "{}: a raw partition or volume ({}), which this bko-backup doesn't back up (a system with them is refused in v1)",
                    printable(path),
                    printable(source)
                ),
            );
        } else if !on_recorded(s, pools) {
            said.push(format!(
                "{what} isn't on the recorded disks: not in the backup"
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
                    "{what}: the running system doesn't mount it and the dump says no way to mount it for the backup, so a restore would make it empty"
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

    /// TABLE's lines, each `IN => OUT`.
    fn cases(table: &str) -> impl Iterator<Item = (&str, &str)> {
        let lines = table.trim().lines();
        lines.map(|l| l.trim().split_once(" => ").expect(l))
    }

    fn json(text: &str) -> Value {
        bko_holt::json::parse(text).unwrap_or_else(|e| panic!("{text}: {e:?}"))
    }

    /// A layout with SOURCES, whose disks have the pool zroot.
    fn layout(sources: &str) -> Value {
        json(&format!(
            r#"{{"storage": {{"backup_sources": [{sources}], "zfs": {{"pools_from_labels": [{{"name": "zroot"}}]}}}}}}"#
        ))
    }

    fn read(sources: &str) -> Result<Vec<Source>, String> {
        parse(&layout(sources))
    }

    /// A source with every key; CHANGES, `"KEY": VALUE, ...`, go over it.
    fn changed(changes: &str) -> String {
        let mut s = json(
            r#"{"path": "/a", "from": null, "device": "vda1", "fstype": "ext4", "source": "/dev/vda1", "subvol": null,
                "mount": {"device": "/dev/vda1", "fstype": "ext4", "options": "ro"}}"#,
        );
        for (key, value) in json(&format!("{{{changes}}}")).as_object().unwrap() {
            s.put(key, value.clone());
        }
        s.compact()
    }

    /// What `parse` says of ENTRY, alone in the list.
    fn refused(entry: &str) -> String {
        let e = read(entry).expect_err(entry);
        let why = e.strip_prefix("storage.backup_sources[0]: ");
        why.unwrap_or_else(|| panic!("{e}")).to_string()
    }

    /// What `parse` says of the mount hint HINT.
    fn hint_refused(hint: &str) -> String {
        let e = refused(&changed(&format!(r#""mount": {hint}"#)));
        let why = e.strip_prefix("/a: its mount hint: ");
        why.unwrap_or_else(|| panic!("{e}")).to_string()
    }

    /// A source of no device, mounted nowhere, without a hint.
    fn source(path: &str, fstype: &str, source: &str) -> Source {
        // autorewritten
        Source {
            path: path.into(),
            from: None,
            device: None,
            fstype: fstype.into(),
            source: source.into(),
            subvol: None,
            hint: None,
        }
    }

    fn mount(device: &str, fstype: &str, options: &str) -> Hint {
        Hint {
            device: device.into(),
            fstype: fstype.into(),
            options: options.into(),
            command: None,
        }
    }

    fn live(from: &str) -> Origin {
        Origin::Live { from: from.into() }
    }

    fn entry(path: &str, fstype: &str, source: &str, dev: Option<&str>, origin: Origin) -> Entry {
        Entry {
            path: path.into(),
            fstype: fstype.into(),
            source: source.into(),
            device: dev.map(Into::into),
            subvol: None,
            origin,
        }
    }

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(ToString::to_string).collect()
    }

    // ---- the list

    #[test]
    fn read_strictly() {
        // autorewritten
        let got = read(
            r#"{"path": "/", "from": "/live", "device": "vda2", "fstype": "btrfs", "source": "/dev/vda2", "subvol": "/@"},
               {"path": "/run/bko-be/my be", "from": "/my be", "fstype": "zfs", "source": "zroot/ROOT/x",
                "mount": {"device": "zroot/ROOT/my be", "fstype": "zfs", "options": "ro,zfsutil,nodev,nosuid,noexec"}},
               {"path": "/part-future", "device": "dm-6", "fstype": "btrfs", "source": "/dev/mapper/r",
                "mount": {"device": "/dev/mapper/s", "fstype": "auto", "options": "nodev,ro",
                          "command": ["bko-holt", "ro-mount", "/dev/mapper/r", "/part-future"]}},
               {"path": "/b", "from": null, "device": null, "fstype": "xfs", "source": "/dev/x", "subvol": null, "mount": null}"#,
        );
        let command = ["bko-holt", "ro-mount", "/dev/mapper/r", "/part-future"];
        let my_be = mount("zroot/ROOT/my be", "zfs", "ro,zfsutil,nodev,nosuid,noexec");
        let want = [
            Source {
                from: Some("/live".into()),
                device: Some("vda2".into()),
                subvol: Some("/@".into()),
                ..source("/", "btrfs", "/dev/vda2")
            },
            Source {
                from: Some("/my be".into()),
                hint: Some(my_be),
                ..source("/run/bko-be/my be", "zfs", "zroot/ROOT/x")
            },
            Source {
                device: Some("dm-6".into()),
                hint: Some(Hint {
                    command: Some(command.map(Into::into).into()),
                    ..mount("/dev/mapper/s", "auto", "nodev,ro")
                }),
                ..source("/part-future", "btrfs", "/dev/mapper/r")
            },
            source("/b", "xfs", "/dev/x"),
        ];
        assert_eq!(got.unwrap(), want);
    }

    #[test]
    fn the_list_itself() {
        // autorewritten
        assert_eq!(read(""), Ok(vec![]));
        for none in [
            "{}",
            r#"{"storage": {}}"#,
            r#"{"backup_sources": []}"#,
            r#"{"storage": {"backup_sources": null}}"#,
            r#"{"storage": {"backup_sources": {}}}"#,
        ] {
            let e = parse(&json(none)).unwrap_err();
            assert_eq!(e, "the dump has no storage.backup_sources", "{none}");
        }
        // Two of one path, whatever else they have; the first fault is said.
        let (a, b) = (changed(""), changed(r#""path": "/b""#));
        let other_a = r#"{"path": "/a", "fstype": "xfs", "source": "x"}"#;
        for (list, want) in [
            (format!("{a}, {b}, {other_a}, {{}}"), ": /a is there twice"),
            (format!("{a}, {b}, {{}}, {a}"), "[2]: no path"),
            (format!("{a}, null"), "[1]: no path"),
        ] {
            let want = format!("storage.backup_sources{want}");
            assert_eq!(read(&list), Err(want), "{list}");
        }
    }

    /// The first fault is said: what comes after it is wrong too, or missing.
    #[test]
    fn a_source_that_can_not_be_followed() {
        // autorewritten
        for (bad, want) in cases(
            r#"
            7 => no path
            {"from": 1} => no path
            {"path": "rel", "from": 1} => path "rel" isn't a plain absolute path
            {"path": "/a/../b", "from": 1} => path "/a/../b" isn't a plain absolute path
            {"path": "/a/", "from": 1} => path "/a/" isn't a plain absolute path
            {"path": "/a", "from": 1, "device": 1} => from isn't a string of one or more characters
            {"path": "/a", "from": "/b/.", "device": 1} => /a: from "/b/." isn't a plain absolute path
            {"path": "/a", "from": "b", "device": "a/b"} => /a: from "b" isn't a plain absolute path
            {"path": "/a", "device": 1, "fstype": 1} => device isn't a string of one or more characters
            {"path": "/a", "device": "../x", "fstype": 1} => /a: device Some("../x") isn't a kernel name
            {"path": "/a", "source": 1} => no fstype
            {"path": "/a", "fstype": "", "source": 1} => fstype isn't a string of one or more characters
            {"path": "/a", "fstype": "ext4", "subvol": 1} => no source
            {"path": "/a", "fstype": "ext4", "source": 1, "subvol": 1} => source isn't a string of one or more characters
            {"path": "/a", "fstype": "ext4", "source": "x", "subvol": 1, "mount": 1} => subvol isn't a string of one or more characters
            {"path": "/a", "fstype": "ext4", "source": "x", "mount": {}} => /a: its mount hint: no device
            {"path": "/a", "fstype": "ext4", "source": "x", "mount": "ro"} => /a: its mount hint: no device"#,
        ) {
            assert_eq!(refused(bad), want, "{bad}");
        }
    }

    /// Text is a string with something in it, and no NUL; and what every
    /// source has isn't null.
    #[test]
    fn what_is_no_text() {
        // autorewritten
        let needed = ["path", "fstype", "source"];
        for key in ["path", "from", "device", "fstype", "source", "subvol"] {
            let null = needed.contains(&key).then_some("null");
            let bad = [r#""""#, r#""/a\u0000b""#, "7", r#"["/a"]"#, "false"];
            for value in bad.into_iter().chain(null) {
                assert_eq!(
                    refused(&changed(&format!(r#""{key}": {value}"#))),
                    format!("{key} isn't a string of one or more characters"),
                    "{value}"
                );
            }
        }
        let space = read(&changed(r#""source": " ""#)).unwrap();
        assert_eq!(space[0].source, " ");
    }

    // ---- hints

    /// The first fault is said: what comes after it is wrong too, or missing.
    #[test]
    fn a_hint_that_can_not_be_followed() {
        // autorewritten
        for (bad, want) in cases(
            r#"
            {"fstype": 1} => no device
            {"device": 1} => device isn't a string of one or more characters
            {"device": "-o", "options": 1} => no fstype
            {"device": "-o", "fstype": 1} => fstype isn't a string of one or more characters
            {"device": "-o", "fstype": "ext 4"} => device "-o" can't be given to mount
            {"device": "/dev/x y", "fstype": "ext 4"} => device "/dev/x y" can't be given to mount
            {"device": "/dev/x\u00a0y", "fstype": "ext 4"} => device "/dev/x\u{a0}y" can't be given to mount
            {"device": "/dev/x\u0007", "fstype": "ext 4"} => device "/dev/x\u{7}" can't be given to mount
            {"device": "/dev/x\u0080", "fstype": "ext 4"} => device "/dev/x\u{80}" can't be given to mount
            {"device": "/dev/x\u0085", "fstype": "ext 4"} => device "/dev/x\u{85}" can't be given to mount
            {"device": "z/a\tb", "fstype": "zfs"} => device "z/a\tb" can't be given to mount
            {"device": "-z/a b", "fstype": "zfs"} => device "-z/a b" can't be given to mount
            {"device": "x", "fstype": "ext 4", "options": 1} => fstype "ext 4" isn't a file system type's name
            {"device": "x", "fstype": "-ext4", "options": 1} => fstype "-ext4" isn't a file system type's name
            {"device": "x", "fstype": "ext4,xfs"} => fstype "ext4,xfs" isn't a file system type's name
            {"device": "x", "fstype": "éxt4"} => fstype "éxt4" isn't a file system type's name
            {"device": "x", "fstype": "ext4", "command": 1} => no options
            {"device": "x", "fstype": "ext4", "options": 1, "command": 1} => options isn't a string of one or more characters"#,
        ) {
            assert_eq!(hint_refused(bad), want, "{bad}");
        }
        for options in ["rw", "nodev,erofs,ro=1", "-o,ro", "ro,x y"] {
            let bad = format!(
                r#"{{"device": "x", "fstype": "ext4", "options": "{options}", "command": 1}}"#
            );
            let want =
                format!(r#"options "{options}": a read-only mount's ("ro" among them) are needed"#);
            assert_eq!(hint_refused(&bad), want);
        }
    }

    #[test]
    fn a_hint_that_can_be_followed() {
        // autorewritten
        for (device, fstype, options) in [
            ("zroot/ROOT/my own be", "zfs", "zfsutil,ro"),
            (" zroot", "zfs", "ro"),
            ("/dev/disk/by-id/a-b", "fuse.x_y-2", "nodev,ro,noexec"),
            ("UUID=1-2", "Ext4", "ro"),
        ] {
            let got = hint(&json(&format!(
                r#"{{"device": "{device}", "fstype": "{fstype}", "options": "{options}"}}"#
            )));
            assert_eq!(got, Ok(mount(device, fstype, options)));
        }
    }

    #[test]
    fn a_command_of_a_hint() {
        // autorewritten
        assert_eq!(HINT_COMMANDS, ["ro-mount", "xfs-mount"]);
        let with = |command: &str| {
            format!(r#"{{"device": "x", "fstype": "xfs", "options": "ro", "command": {command}}}"#)
        };
        for good in [
            "null",
            r#"["bko-holt","ro-mount","/dev/x","/a"]"#,
            r#"["bko-holt","xfs-mount","-t","my type","/dev/x","-"]"#,
        ] {
            let words = hint(&json(&with(good))).unwrap().command;
            assert_eq!(words.map_or(Value::Null, Value::from), json(good));
        }
        for (bad, want) in cases(
            r#"
            "ro-mount" => command isn't a list of words
            {} => command isn't a list of words
            ["sh", 1, "x", "/a"] => command holds something other than words
            [] => command [] isn't `bko-holt SUBCOMMAND ARGS... MOUNTPOINT`
            ["sh", "ro-mount", "x", "/a"] => command ["sh", "ro-mount", "x", "/a"] isn't `bko-holt SUBCOMMAND ARGS... MOUNTPOINT`
            ["/usr/bin/bko-holt", "ro-mount", "x", "/a"] => command ["/usr/bin/bko-holt", "ro-mount", "x", "/a"] isn't `bko-holt SUBCOMMAND ARGS... MOUNTPOINT`
            ["bko-holt", "zfs-mount", "/a"] => command ["bko-holt", "zfs-mount", "/a"] isn't `bko-holt SUBCOMMAND ARGS... MOUNTPOINT`
            ["bko-holt", "zfs-mount", "", "/a"] => command `bko-holt zfs-mount`: this bko-backup runs only bko-holt ro-mount and xfs-mount
            ["bko-holt", "", "-r", "d", "/a"] => command `bko-holt `: this bko-backup runs only bko-holt ro-mount and xfs-mount
            ["bko-holt", "ro-mount", "", "\n", "/a"] => command word ""
            ["bko-holt", "ro-mount", "x\u0085", "/a"] => command word "x\u{85}"
            ["bko-holt", "ro-mount", "x", "/a\n"] => command word "/a\n""#,
        ) {
            assert_eq!(hint_refused(&with(bad)), want, "{bad}");
        }
    }

    // ---- pools

    #[test]
    fn the_pool_of_a_dataset() {
        // autorewritten
        for (dataset, pool) in [
            ("tank", "tank"),
            ("tank/a/b", "tank"),
            ("tank@s", "tank"),
            ("tank/a@s", "tank"),
            ("tank@s/x", "tank"),
            ("my pool/a", "my pool"),
            ("/a", ""),
            ("", ""),
        ] {
            assert_eq!(pool_of(dataset), pool, "{dataset:?}");
        }
    }

    /// A layout that `bko-holt load` takes, with LABELS.  Four pools are
    /// imported: one without a name (GUID 9), rpool (GUID 1), `now` (GUID 5,
    /// a number) and `bare`, without a GUID.  Of the devices, a1 and a2 are
    /// a pool's, `both` too, with something else on it; m1 to m4 are md
    /// members, each in another part of the layout; one has no name.
    fn labelled(labels: &str) -> Value {
        // autorewritten
        json(&format!(
            r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13"}}, "storage": {{
                "disks": [{{"name": "a", "partitions": [
                    {{"name": "a1", "content": {{"type": "zfs_member"}}}},
                    {{"name": "a2", "content": {{"type": "zfs_member"}}}},
                    {{"name": "m1", "content": {{"type": "linux_raid_member"}}}}]}}],
                "md_arrays": [{{"name": "m2", "content": {{"type": "linux_raid_member"}}}}],
                "dm_devices": [{{"name": "both", "content": {{"type": "zfs_member", "other_signatures": ["xfs"]}}}},
                    {{"content": {{"type": "linux_raid_member"}}}},
                    {{"name": "m3", "content": {{"type": "linux_raid_member"}}}}],
                "other_devices": [{{"name": "m4", "content": {{"type": "linux_raid_member"}}}}],
                "zfs": {{"pools_from_labels": [{labels}], "tools": {{"imported_pools": [
                    {{"properties": {{"guid": "9"}}}},
                    {{"name": "rpool", "properties": {{"guid": "1"}}}},
                    {{"name": "now", "properties": {{"guid": 5}}}},
                    {{"name": "bare", "properties": {{"guid": "-"}}}}]}}}}}}}}"#
        ))
    }

    /// The pool of LABEL, the only one of `labelled`.
    fn pool(label: &str) -> LabelPool {
        let mut all = label_pools(&labelled(label));
        assert_eq!(all.len(), 1, "{label}");
        all.remove(0)
    }

    /// QA 2: which pool is imported goes by its GUID: the imported pool of
    /// an old one's name may be on another disk.
    #[test]
    fn pools_by_guid() {
        // autorewritten
        for (name, label, guid, imported, namesake) in [
            ("rpool", r#""1""#, "1", Some("rpool"), false),
            ("was", "5", "5", Some("now"), false),
            ("was", r#""5""#, "5", Some("now"), false),
            ("rpool", r#""2""#, "2", None, true),
            // (Its GUID, though another has its name.)
            ("rpool", r#""5""#, "5", Some("now"), false),
            ("old", r#""4""#, "4", None, false),
            ("old", r#""9""#, "9", None, false),
            // By name, where one of the two has no GUID.
            ("rpool", "null", "", Some("rpool"), false),
            ("rpool", r#""""#, "", Some("rpool"), false),
            ("rpool", r#""-""#, "", Some("rpool"), false),
            ("rpool", "-1", "", Some("rpool"), false),
            ("bare", r#""4""#, "4", Some("bare"), false),
            // (The first that can be it.)
            ("bare", r#""5""#, "5", Some("now"), false),
            ("old", "null", "", None, false),
        ] {
            let want = LabelPool {
                name: name.into(),
                guid: guid.into(),
                on: vec![],
                imported: imported.map(Into::into),
                namesake,
                taken: None,
            };
            let label = format!(r#"{{"name": "{name}", "pool_guid": {label}}}"#);
            assert_eq!(pool(&label), want, "{label}");
        }
    }

    #[test]
    fn pools_of_a_layout() {
        // autorewritten
        let l = labelled(
            r#"{"name": "rpool", "pool_guid": "2"}, {"name": "was", "pool_guid": "5"}, {"name": null, "state": 3},
               {"name": "", "state": 4}, {"pool_guid": "1"}, {"name": "old", "pool_guid": "4"}"#,
        );
        let got = label_pools(&l).into_iter().map(|p| p.name);
        assert_eq!(got.collect::<Vec<_>>(), ["rpool", "was", "old"]);
        assert_eq!(layout_pools(&l), names(&["now", "old"]));
        assert_eq!(label_pools(&json("{}")), []);
        assert_eq!(layout_pools(&json("{}")), names(&[]));
    }

    /// An md member is no device of the pool on the array, unless the pool
    /// isn't imported and is on nothing else.
    #[test]
    fn the_devices_of_a_pool() {
        // autorewritten
        for (name, devices, want) in [
            ("old", r#""a2", "a1""#, "a2 a1"),
            ("old", r#""m1", "a2", "m2", "a1""#, "a2 a1"),
            ("old", r#""m4", "m3", "m2", "m1""#, "m4 m3 m2 m1"),
            ("rpool", r#""a1", "m1", "m2", "m3", "m4""#, "a1"),
            ("rpool", r#""m1""#, ""),
            ("old", r#"7, "gone", null"#, "gone"),
        ] {
            let label = format!(r#"{{"name": "{name}", "member_devices": [{devices}]}}"#);
            assert_eq!(pool(&label).on.join(" "), want, "{label}");
        }
    }

    #[test]
    fn a_device_with_something_else_on_it() {
        // autorewritten
        let mut l = labelled(
            r#"{"name": null, "state": 3, "member_devices": ["both"]},
               {"name": "fine", "pool_guid": "6", "member_devices": ["a1"]},
               {"name": "tank", "pool_guid": "7", "member_devices": ["a2", "both"]}"#,
        );
        let taken = labels_taken(&l);
        let [Some(spare), None, Some(tank)] = &taken[..] else {
            panic!("{taken:?}")
        };
        assert_eq!((&*spare.dev, &*tank.dev), ("both", "both"));
        assert!(spare.why.contains("spare"), "{spare:?}");
        assert!(tank.why.contains("tank"), "{tank:?}");
        // Each pool has its own, though the spare's label is none's.
        let got = label_pools(&l).into_iter().map(|p| (p.name, p.taken));
        assert_eq!(
            got.collect::<Vec<_>>(),
            [("fine".into(), None), ("tank".into(), Some(tank.clone()))]
        );

        // A layout that load wouldn't take: nothing is known of any.
        l.put("schema", 0u64);
        assert_eq!(labels_taken(&l), [None, None, None]);
        assert_eq!(label_pools(&l).len(), 2);
        assert_eq!(labels_taken(&labelled("")), []);
    }

    // ---- the choice

    #[test]
    fn on_the_recorded_disks() {
        // autorewritten
        let pools = names(&["rpool", "tank2", "ext4"]);
        for (device, fstype, dataset, hinted, want) in [
            (Some("vda1"), "ext4", "/dev/vda1", None, true),
            (Some("zd0"), "zfs", "tank", None, true),
            (None, "ext4", "/dev/vda1", Some("/dev/vda1"), false),
            (None, "ext4", "rpool", None, false),
            (None, "zfs", "rpool/a", None, true),
            (None, "zfs", "rpool@s", None, true),
            // (A pool's name that begins with another's.)
            (None, "zfs", "rpool2/a", None, false),
            (None, "zfs", "tank/a", None, false),
            (None, "zfs", "rpool/a", Some("rpool/b"), true),
            (None, "zfs", "rpool/a", Some("tank/a"), false),
            (None, "zfs", "tank/a", Some("rpool/a"), false),
            (None, "zfs", "rpool/a", Some("rpool2/a"), false),
            (None, "zfs", "rpool2/a", Some("rpool/a"), false),
        ] {
            let s = Source {
                device: device.map(Into::into),
                hint: hinted.map(|d| mount(d, fstype, "ro")),
                ..source("/a", fstype, dataset)
            };
            assert_eq!(on_recorded(&s, &pools), want, "{s:?}");
        }
    }

    /// Any user can mount a FUSE file system on a directory of any name: no
    /// line is forged by it, and no escape sequence reaches a terminal.
    #[test]
    fn said_without_control_characters() {
        let odd = "/home/u/\x1b[2J\nbko-backup: checked";
        let shown = r"/home/u/\u{1b}[2J\nbko-backup: checked";
        let fuse = Source {
            from: Some(odd.into()),
            ..source(odd, "fuse.\x1b", "u@h:\r\u{9b}")
        };
        let plain = source(r"/caf\u{e9} \x1b é", "fuse.sshfs", "u@h:");
        let raw = source("/r\n", "raw", "/dev/\n");
        let unhinted = Source {
            device: Some("vda1".into()),
            ..source("/u\n", "ext4", "/dev/\n")
        };
        let mut r = Refusals::default();
        let (_, said) = select(&[fuse, plain, raw, unhinted], &names(&[]), &mut r);
        let isnt = "isn't on the recorded disks: not in the backup";
        let want = [
            format!(r"{shown} (fuse.\u{{1b}} u@h:\r\u{{9b}}) {isnt}"),
            format!(r"/caf\u{{e9}} \x1b é (fuse.sshfs u@h:) {isnt}"),
        ];
        assert_eq!(said, want);
        let texts: Vec<&str> = r.list.iter().map(|(_, text)| &**text).collect();
        assert!(texts[0].starts_with(r"/r\n: a raw partition or volume (/dev/\n)"));
        assert!(texts[1].starts_with(r"/u\n (ext4 /dev/\n): the running"));
        let twice = r#"{"path": "/a\n", "fstype": "ext4", "source": "x"}"#;
        let why = read(&format!("{twice}, {twice}")).unwrap_err();
        assert_eq!(why, r"storage.backup_sources: /a\n is there twice");
        let why = refused(r#"{"path": "/a\n", "fstype": "ext4", "source": "x", "from": "b"}"#);
        assert_eq!(why, r#"/a\n: from "b" isn't a plain absolute path"#);
    }

    #[test]
    fn chosen_for_the_tree() {
        // autorewritten
        let l = layout(
            r#"{"path": "/", "from": "/", "device": null, "fstype": "zfs", "source": "zroot/ROOT/void"},
               {"path": "/a-b", "from": "/a-b", "device": "vdb1", "fstype": "xfs", "source": "/dev/vdb1"},
               {"path": "/a/b", "from": "/a/b", "device": "vdb2", "fstype": "ext4", "source": "/dev/vdb2"},
               {"path": "/a", "from": "/live/a", "device": "vdb3", "fstype": "btrfs", "source": "/dev/vdb3", "subvol": "/@a",
                "mount": {"device": "/dev/vdb3", "fstype": "btrfs", "options": "ro"}},
               {"path": "/nfs", "from": "/nfs", "device": null, "fstype": "nfs4", "source": "host:/x"},
               {"path": "/tank", "from": null, "device": null, "fstype": "zfs", "source": "tank"},
               {"path": "/run/bko-be/b", "from": null, "device": null, "fstype": "zfs", "source": "zroot/ROOT/b",
                "mount": {"device": "zroot/ROOT/b", "fstype": "zfs", "options": "ro,zfsutil"}},
               {"path": "/gone", "from": null, "device": "vdb4", "fstype": "ext4", "source": "/dev/vdb4"},
               {"path": "/.bko-holt/rawpart/x.img", "from": null, "device": "vda3", "fstype": "raw", "source": "/dev/vda3"},
               {"path": "/y.img", "from": "/y", "device": null, "fstype": "raw", "source": "/dev/vdz"},
               {"path": "/z", "from": "/z", "device": "vdb5", "fstype": "ext4", "source": "/dev/vdb5"}"#,
        );
        let mut r = Refusals::default();
        let (entries, said) = select(&parse(&l).unwrap(), &layout_pools(&l), &mut r);

        let hint = Origin::Hint(mount("zroot/ROOT/b", "zfs", "ro,zfsutil"));
        let want = [
            entry("/", "zfs", "zroot/ROOT/void", None, live("/")),
            Entry {
                subvol: Some("/@a".into()),
                ..entry("/a", "btrfs", "/dev/vdb3", Some("vdb3"), live("/live/a"))
            },
            entry("/a/b", "ext4", "/dev/vdb2", Some("vdb2"), live("/a/b")),
            entry("/a-b", "xfs", "/dev/vdb1", Some("vdb1"), live("/a-b")),
            entry("/run/bko-be/b", "zfs", "zroot/ROOT/b", None, hint),
            entry("/z", "ext4", "/dev/vdb5", Some("vdb5"), live("/z")),
        ];
        assert_eq!(entries, want);
        let want = [
            "/nfs (nfs4 host:/x) isn't on the recorded disks: not in the backup",
            "/tank (zfs tank) isn't on the recorded disks: not in the backup",
        ];
        assert_eq!(said, want);
        let want = [
            (
                "unhinted",
                "/gone (ext4 /dev/vdb4): the running system doesn't mount it and the dump says no way to mount it for the backup, so a restore would make it empty",
            ),
            (
                "raw_source",
                "/.bko-holt/rawpart/x.img: a raw partition or volume (/dev/vda3), which this bko-backup doesn't back up (a system with them is refused in v1)",
            ),
            // (Also one that isn't on the recorded disks.)
            (
                "raw_source",
                "/y.img: a raw partition or volume (/dev/vdz), which this bko-backup doesn't back up (a system with them is refused in v1)",
            ),
        ];
        assert_eq!(r.list, want.map(|(code, why)| (code, why.to_string())));
        assert_eq!(r.items, []);
    }

    #[test]
    fn parents_first() {
        // autorewritten
        // Each has a source of its own, which tells those of one path apart.
        let entries = |paths: &[&str]| -> Vec<Entry> {
            let numbered = paths.iter().zip(0..);
            let entry = |(path, i): (&&str, i32)| entry(path, "", &i.to_string(), None, live("/"));
            numbered.map(entry).collect()
        };
        let sorted = [
            "/", "/a", "/a/b", "/a/b/c", "/a/c", "/a-b", "/a-b/a", "/b", "/ba",
        ];
        let mut paths = sorted;
        paths.reverse();
        for _ in 0..2 {
            let mut got = entries(&paths);
            sort_parents_first(&mut got);
            let got: Vec<&str> = got.iter().map(|e| e.path.as_str()).collect();
            assert_eq!(got, sorted);
            paths.rotate_left(4);
        }
        // The same place, however written, stays in its order. (So many, since
        // an unstable sort keeps the order of a few.)
        let mut got = entries(&[&["/b/", "/b"].repeat(50)[..], &["/a"]].concat());
        let mut want = got.clone();
        want.rotate_right(1);
        sort_parents_first(&mut got);
        assert_eq!(got, want);
    }
}
