//! The one question about what bko-backup left out.
//!
//! Its setup leaves a thing out as it is told, and says some that it has no
//! question for; the layout in its system.json marks each (`left_out`;
//! docs/design/bko-backup.md, "system.json"; no dump does).  With such a
//! mark, a run that would erase something on a target that isn't blank asks:
//! a plan problem, `only_copy`, that names what isn't in the backup, which
//! `--accept-empty /dev/TARGET` answers.  Nothing works out whether any of it
//! is on that disk.  What this rescue session's load wrote there isn't asked
//! about.

use super::Options;
use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, ZERO_HEAD, zvol_of};
use super::layout::Layout;
use super::target::{self, Mapping, System, TargetDisk};
use super::unrecognised::called;
use crate::bytes::{ByteSource, is_zero};
use crate::json::Value;
use crate::report::human;
use crate::sys::Sys;

/// What D held when it was left out; None for what wasn't.  Its mark is
/// `true`, or, where the layout has no `content` for it (one that load
/// would refuse, or take for something to make again), that content.
fn held(d: &Value) -> Option<&Value> {
    match d.get("left_out")? {
        Value::Bool(true) => Some(d.get("content").unwrap_or(&Value::Null)),
        c @ Value::Obj(_) => Some(c),
        _ => None,
    }
}

/// Whether source device DEV was left out.
pub(super) fn is(layout: &Layout, dev: &str) -> bool {
    layout.device(dev).and_then(held).is_some()
}

/// Everything LAYOUT marks, as a person knows it: `vda3 (ntfs "Windows", 300
/// GiB)`, `ZFS dataset tank/old` (with it goes what is under it).
fn things(layout: &Layout) -> Vec<String> {
    let mut out = Vec::new();
    for list in ["disks", "md_arrays", "dm_devices", "other_devices"] {
        for whole in layout.arr(&["storage", list]) {
            for d in std::iter::once(whole).chain(whole.arr_at(&["partitions"])) {
                out.extend(held(d).map(|c| format!("{} ({})", name(d), what(d, c))));
            }
        }
    }
    let sets = layout.arr(&["storage", "zfs", "tools", "datasets"]).iter();
    let sets: Vec<&str> = sets
        .filter(|d| held(d).is_some())
        .filter_map(|d| d.get_str("name"))
        .collect();
    let under = |x: &str| {
        let on = |ds: &&str| x.strip_prefix(ds).is_some_and(|r| r.starts_with('/'));
        sets.iter().any(on)
    };
    let tops = sets.iter().filter(|x| !under(x));
    out.extend(tops.map(|x| format!("ZFS dataset {x}")));
    out
}

/// How many of them `said` names (Docker's datasets may be hundreds).
const NAMED: usize = 8;

/// `things`, in a sentence; None where LAYOUT marks nothing.
fn said(layout: &Layout) -> Option<String> {
    let all = things(layout);
    let (named, more) = all.split_at(all.len().min(NAMED));
    let named = named.join(", ");
    match more.len() {
        0 => (!all.is_empty()).then_some(named),
        n => Some(format!("{named} and {n} more")),
    }
}

/// What a person calls device D: a volume by its group or pool, a mapping by
/// its own name.
fn name(d: &Value) -> String {
    let mut links = d.arr_at(&["links"]).iter().filter_map(Value::as_str);
    if let Some(volume) = links.find_map(zvol_of) {
        return volume;
    }
    let dev = d.get_str("name").unwrap_or_default();
    match d.str_at(&["dm", "dm_name"]) {
        Some(mapping) if called(d, dev) == dev => format!("mapper/{mapping}"),
        _ => called(d, dev),
    }
}

/// What C, the content of device D, is, and D's size.
fn what(d: &Value, c: &Value) -> String {
    let ty = match c.get_str("type").or_else(|| d.get_str("type_name")) {
        Some("crypto_LUKS") => "LUKS container",
        Some("linux_raid_member") => "md array member",
        Some("LVM2_member") => "LVM physical volume",
        Some("zfs_member") => "ZFS pool",
        Some(ty) => ty,
        None => "nothing bko-holt recognises",
    };
    let label = c.get_str("label").filter(|l| !l.is_empty());
    let label = label.map(|l| format!(" \"{l}\"")).unwrap_or_default();
    let size = human(d.get_u64("size_bytes").unwrap_or(0));
    format!("{ty}{label}, {size}")
}

/// Whether T holds nothing, and that can be read (`TargetDisk::blank` is true
/// too of a disk that can't be, and of data nothing recognises).
fn blank(sys: &Sys, t: &TargetDisk) -> bool {
    t.blank()
        && sys.open_dev(&t.path()).is_some_and(|f| {
            let head = f.read_at(0, ZERO_HEAD as usize);
            head.len() as u64 == f.size().min(ZERO_HEAD) && !head.is_empty() && is_zero(&head)
        })
}

/// A plan problem for each target that isn't blank and that this run would
/// erase something on (WRITES, as `plan::would_run` has them), where LAYOUT
/// marks something as left out.
pub(super) fn problems(
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    mapping: &Mapping,
    writes: impl FnOnce() -> Vec<(String, Vec<&'static str>)>,
) -> Vec<Problem> {
    let Some(things) = said(layout) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ((src, _), (tgt, w)) in mapping.pairs.iter().zip(writes()) {
        let (Some(d), Some(t)) = (layout.disk(src), system.disk(&tgt)) else {
            continue;
        };
        let dev = t.path();
        let asks = !w.is_empty() && !opts.accept_empty.contains(&dev);
        let ours = target::load_wrote(layout, d, t, sys)
            || super::status::partition_unfinished_on(layout, src, t, sys);
        if !asks || ours || blank(sys, t) {
            continue;
        }
        let holds = match (t.signatures.is_empty(), &t.table) {
            (false, _) => t.signatures.join("; "),
            (true, Some(_)) => "a partition table".to_string(),
            (true, None) => "bko-holt can't tell what is on it".to_string(),
        };
        out.push(
            Problem::new(
                ProblemCode::OnlyCopy,
                format!(
                    "{dev}: it isn't blank ({holds}), and the restore would erase everything on it; not in the backup, as bko-backup left it out: {things}; copy off what you still need, or give --accept-empty {dev} to restore all the same"
                ),
            )
            .with("dev", dev.as_str())
            .with("target", t.b.name.as_str())
            .with("type", "")
            .with("mount", "")
            .with("left_out", things.as_str())
            .with("contents", t.signatures.clone()),
        );
    }
    out
}

/// The plan's note of what LAYOUT marks.
pub(super) fn note(layout: &Layout) -> Option<String> {
    let things = said(layout)?;
    Some(format!(
        "not in the backup, as bko-backup left it out: {things}: it comes back empty, or not at all"
    ))
}

impl Builder<'_> {
    /// Whether --accept-empty's NAME is a target that `problems` may ask
    /// about.
    pub(super) fn accepts_left_out(&self, name: &str) -> bool {
        let mut targets = self.names.mapping.pairs.iter().map(|(_, t)| t.as_str());
        targets.any(|t| name.strip_prefix("/dev/") == Some(t)) && said(self.layout).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each kind of thing that can be left out, by the name a person knows it
    /// by, once; and nothing where nothing is marked.
    #[test]
    fn what_is_named() {
        let text = r#"{"format": "bko-holt", "schema": 1, "os": {"id": "debian", "version_id": "13"}, "storage": {
            "disks": [{"name": "sda", "size_bytes": 1099511627776, "partitions": [
                {"name": "sda1", "size_bytes": 1048576, "content": {"type": "ext4"}},
                {"name": "sda2", "size_bytes": 322122547200, MARK, "content": {"type": "ntfs", "label": "Windows"}},
                {"name": "sda3", "size_bytes": 1073741824, "type_name": "Microsoft basic data", MARK, "content": null},
                {"name": "sda4", "size_bytes": 1073741824, "MARKED": {"type": "crypto_LUKS"}, "content": null}]},
                {"name": "sdb", "size_bytes": 1073741824, "MARKED": {"type": "zfs_member", "label": "tank"}, "content": null}],
            "md_arrays": [{"name": "md0", "size_bytes": 1073741824, MARK, "content": {"type": "xfs", "label": ""}}],
            "dm_devices": [
                {"name": "dm-0", "size_bytes": 1073741824, "dm": {"dm_name": "vg-old", "vg": "vg", "lv": "old"}, MARK, "content": null},
                {"name": "dm-1", "size_bytes": 1073741824, "dm": {"dm_name": "vault"}, MARK, "content": {"type": "ext4"}}],
            "other_devices": [{"name": "zd0", "size_bytes": 1073741824, "links": ["/dev/zvol/my+tank/vm"], MARK, "content": {"type": "ntfs"}}],
            "zfs": {"tools": {"datasets": [
                {"name": "tank/old", MARK}, {"name": "tank/old/a", MARK}, {"name": "tank/older", MARK}, {"name": "tank/kept"}]}}}}"#;
        let layout = |mark: &str| {
            let text = text
                .replace("MARKED", mark)
                .replace("MARK", &format!("\"{mark}\": true"));
            Layout::from_json(crate::json::parse(&text).unwrap()).unwrap()
        };
        let l = layout("left_out");
        let all = [
            r#"sda2 (ntfs "Windows", 300 GiB)"#,
            "sda3 (Microsoft basic data, 1 GiB)",
            "sda4 (LUKS container, 1 GiB)",
            r#"sdb (ZFS pool "tank", 1 GiB)"#,
            "md0 (xfs, 1 GiB)",
            "vg/old (nothing bko-holt recognises, 1 GiB)",
            "mapper/vault (ext4, 1 GiB)",
            "my tank/vm (ntfs, 1 GiB)",
            "ZFS dataset tank/old",
            "ZFS dataset tank/older",
        ];
        assert_eq!(things(&l), all);
        assert_eq!(said(&l), Some(all[..8].join(", ") + " and 2 more"));
        assert_eq!(said(&layout("x")), None);
    }
}
