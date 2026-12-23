//! The dump's `storage.backup_sources`, read strictly, and the ones on the
//! recorded disks chosen for the tree (docs/design/bko-backup.md, Run step
//! 8): each source the running system mounts is bound from its live mount
//! point; one it doesn't mount (`from` null: an inactive ZFS boot
//! environment, an ESP nothing mounts) is mounted read-only as its hint
//! says.  A source with neither is refused by name (`unhinted_check`, as
//! bs1-backup's), and so is a raw partition or volume (a system refused in
//! v1 has them).  Sources that aren't on the recorded disks (a network file
//! system, a data pool on another disk) aren't in the tree: the dump made
//! with `--only-disk` keeps every one whose device it can't place, and
//! `others.rs` judges those disks.

use super::{Entry, Hint, Origin, Refusals, components, path_ok};
use bko_holt::json::Value;
use std::collections::BTreeSet;

/// One `storage.backup_sources` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub path: String,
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

/// The `bko-holt` subcommands a hint's command may name, run with the
/// bundle's bko-holt: both mount read-only and write nothing to the device.
pub const HINT_COMMANDS: &[&str] = &["ro-mount", "xfs-mount"];

/// The layout's `storage.backup_sources`.
///
/// # Errors
///
/// The list is missing or an entry isn't one this bko-backup can follow.
pub fn parse(layout: &Value) -> Result<Vec<Source>, String> {
    let Some(list) = layout
        .at(&["storage", "backup_sources"])
        .and_then(Value::as_array)
    else {
        return Err("the dump has no storage.backup_sources".into());
    };
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, s) in list.iter().enumerate() {
        let src = one(s).map_err(|e| format!("storage.backup_sources[{i}]: {e}"))?;
        if !seen.insert(src.path.clone()) {
            return Err(format!(
                "storage.backup_sources: {} is there twice",
                src.path
            ));
        }
        out.push(src);
    }
    Ok(out)
}

fn text(v: &Value, k: &str) -> Result<String, String> {
    match v.get(k) {
        Some(Value::Str(s)) if !s.is_empty() && !s.contains('\0') => Ok(s.clone()),
        Some(_) => Err(format!("{k} isn't a string of one or more characters")),
        None => Err(format!("no {k}")),
    }
}

fn maybe_text(v: &Value, k: &str) -> Result<Option<String>, String> {
    match v.get(k) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => text(v, k).map(Some),
    }
}

fn one(s: &Value) -> Result<Source, String> {
    let path = text(s, "path")?;
    if !path_ok(&path) {
        return Err(format!("path {path:?} isn't a plain absolute path"));
    }
    let from = maybe_text(s, "from")?;
    if let Some(f) = &from {
        if !path_ok(f) {
            return Err(format!("{path}: from {f:?} isn't a plain absolute path"));
        }
    }
    let device = maybe_text(s, "device")?;
    if device.as_deref().is_some_and(|d| d.contains('/')) {
        return Err(format!("{path}: device {device:?} isn't a kernel name"));
    }
    let fstype = text(s, "fstype")?;
    let source = text(s, "source")?;
    let subvol = maybe_text(s, "subvol")?;
    let hint = match s.get("mount") {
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

/// A word a hint gives `mount` or bko-holt: nothing an option parser
/// could take for an option, no white space or control character.
fn word_ok(w: &str) -> bool {
    !w.is_empty() && !w.starts_with('-') && !w.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn hint(m: &Value) -> Result<Hint, String> {
    let device = text(m, "device")?;
    let fstype = text(m, "fstype")?;
    // ZFS allows spaces in a dataset's name (a boot environment's).
    let word = if fstype == "zfs" {
        device.replace(' ', "_")
    } else {
        device.clone()
    };
    if !word_ok(&word) {
        return Err(format!("device {device:?} can't be given to mount"));
    }
    if !fstype
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        || fstype.starts_with('-')
    {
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
        Some(Value::Arr(a)) => {
            let words: Vec<String> = a
                .iter()
                .map(|w| w.as_str().map(str::to_string))
                .collect::<Option<_>>()
                .ok_or("command holds something other than words")?;
            command_ok(&words)?;
            Some(words)
        }
        Some(_) => return Err("command isn't a list of words".into()),
    };
    Ok(Hint {
        device,
        fstype,
        options,
        command,
    })
}

/// A hint's command is `bko-holt SUB ARGS... MOUNTPOINT` with SUB one of
/// `HINT_COMMANDS`; its last word is replaced by the tool's own mount
/// point.  Its arguments may be flags (`-t TYPE`).
fn command_ok(c: &[String]) -> Result<(), String> {
    match c {
        [exe, sub, args @ .., _at] if exe == "bko-holt" && !args.is_empty() => {
            if !HINT_COMMANDS.contains(&sub.as_str()) {
                return Err(format!(
                    "command `bko-holt {sub}`: this bko-backup runs only bko-holt {}",
                    HINT_COMMANDS.join(" and ")
                ));
            }
            if let Some(w) = c
                .iter()
                .find(|w| w.is_empty() || w.chars().any(char::is_control))
            {
                return Err(format!("command word {w:?}"));
            }
            Ok(())
        }
        _ => Err(format!(
            "command {c:?} isn't `bko-holt SUBCOMMAND ARGS... MOUNTPOINT`"
        )),
    }
}

/// The pool a ZFS dataset (or snapshot) is in.
pub fn pool_of(ds: &str) -> &str {
    ds.split(['/', '@']).next().unwrap_or(ds)
}

/// The names of the pools the dump found on its disks (vdev labels:
/// `storage.zfs.pools_from_labels`): with `--only-disk`, the recorded
/// disks' pools.
pub fn layout_pools(layout: &Value) -> BTreeSet<String> {
    layout
        .arr_at(&["storage", "zfs", "pools_from_labels"])
        .iter()
        .filter_map(|p| p.get_str("name"))
        .map(str::to_string)
        .collect()
}

/// Whether S is on the recorded disks: the dump placed its device, or it
/// is a dataset of one of their pools.
pub fn on_recorded(s: &Source, pools: &BTreeSet<String>) -> bool {
    if s.device.is_some() {
        return true;
    }
    if s.fstype != "zfs" {
        return false;
    }
    let ds = s
        .hint
        .as_ref()
        .map_or(s.source.as_str(), |h| h.device.as_str());
    pools.contains(pool_of(ds)) && pools.contains(pool_of(&s.source))
}

/// The tree's entries from SOURCES, parents first, and what is said of
/// the sources left out of it; refusals go to R.
pub fn select(
    sources: &[Source],
    pools: &BTreeSet<String>,
    r: &mut Refusals,
) -> (Vec<Entry>, Vec<String>) {
    let mut entries = Vec::new();
    let mut said = Vec::new();
    for s in sources {
        if s.fstype == "raw" {
            r.add(
                "raw_source",
                format!(
                    "{}: a raw partition or volume ({}), which this bko-backup doesn't back up (a system with them is refused in v1)",
                    s.path, s.source
                ),
            );
            continue;
        }
        if !on_recorded(s, pools) {
            said.push(format!(
                "{} ({} {}) isn't on the recorded disks: not in the backup",
                s.path, s.fstype, s.source
            ));
            continue;
        }
        let origin = match (&s.from, &s.hint) {
            (Some(f), _) => Origin::Live { from: f.clone() },
            (None, Some(h)) => Origin::Hint(h.clone()),
            (None, None) => {
                r.add(
                    "unhinted",
                    format!(
                        "{} ({} {}): the running system doesn't mount it and the dump says no way to mount it for the backup, so a restore would make it empty",
                        s.path, s.fstype, s.source
                    ),
                );
                continue;
            }
        };
        entries.push(Entry {
            path: s.path.clone(),
            fstype: s.fstype.clone(),
            source: s.source.clone(),
            device: s.device.clone(),
            subvol: s.subvol.clone(),
            origin,
        });
    }
    sort_parents_first(&mut entries);
    (entries, said)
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
}
