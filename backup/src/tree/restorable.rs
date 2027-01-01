//! Whether a restore would take the layout (docs/design/bko-backup.md,
//! Setup step 3 and Run step 4): the dump's own warnings, all said, and
//! what `bko-holt load` would refuse in it.  Setup stops on the latter: the
//! machine couldn't be restored from any backup.  A run on one already set
//! up says it and saves the files all the same.
//!
//! Load itself judges: its plan of the layout, onto the disks it came from,
//! so that nothing here has to know what load can make.  The plan writes
//! nothing, and reads nothing but the LUKS2 headers the dump kept.

use super::coverage::{self, Dev};
use super::sources::labels_taken;
use super::stored::stored;
use super::{Refusals, Setup, printable};
use crate::config::LeftOut;
use bko_holt::json::Value;
use bko_holt::load::codes::{Problem, ProblemCode};
use bko_holt::load::layout::Layout;
use bko_holt::load::target::Mapping;
use bko_holt::load::{Options, commands, sizes};
use bko_holt::report::warns_of_disks_left_out;
use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};

/// Load's problems that aren't the layout's: the restore asks for a key,
/// and coverage judges a pool that isn't imported (`coverage::pools`).
const ANSWERED: &[ProblemCode] = &[
    ProblemCode::KeyNeeded,
    ProblemCode::KeptHeaderKeyNeeded,
    ProblemCode::KeyFileUnrestorable,
    ProblemCode::KeyNameUnusable,
    ProblemCode::ZfsNotImported,
];

/// The code of what a restore only asks about, `--accept-empty` the answer:
/// an LV the dump couldn't activate, which setup can't leave out, and the
/// seed device of a btrfs, all of whose files are in the backup.
pub const ASKED: &str = "load_asks";

/// The way to keep the files that are on something load can't make.
const MOVE: &str = "move its files to a file system it can make";

/// What the dump warns of, but for the mounts on disks that aren't recorded:
/// `others::check` says each of those, with its disk.  Each is one line
/// (`printable`), whatever mount points it names.
pub fn warnings(layout: &Value) -> Vec<String> {
    let all = layout.arr_at(&["warnings"]).iter();
    all.filter_map(Value::as_str)
        .filter(|w| !warns_of_disks_left_out(w))
        .map(|w| printable(w).into_owned())
        .collect()
}

/// How many problems load finds in kept layout L, but for the `ANSWERED` and
/// what it only asks about: `ASKED`'s, and, once setup has left it out, a
/// file system it doesn't recognise.
pub(super) fn refusals(l: &Value) -> usize {
    // autorewritten
    let asks_about = [
        ProblemCode::FsUnrecognised,
        ProblemCode::LvUnread,
        ProblemCode::OnlyCopy,
    ];
    problems(l)
        .iter()
        .filter(|p| !ANSWERED.contains(&p.code) && !asks_about.contains(&p.code))
        .count()
}

/// What load would refuse in LAYOUT, whose devices are DEVS, as the backup
/// keeps it (`stored`).  A mounted file system it doesn't recognise can be
/// left out by setup: the restore then asks whether it may come back empty.
/// So can a device with something on it that load can't make, and what is
/// mounted on firmware RAID, which goes with it (`coverage::left_out`).
pub fn refused(layout: &Value, devs: &[Dev], setup: &Setup<'_>) -> Refusals {
    // autorewritten
    let mut r = Refusals::default();
    let left_out = coverage::left_out(devs, setup);
    // `coverage::pools` refuses a pool that load has no way through for.
    let by_pools: Vec<String> = labels_taken(layout)
        .into_iter()
        .flatten()
        .filter(|t| !left_out.contains(&t.dev))
        .map(|t| t.refusal())
        .collect();
    for p in problems(&stored(layout, setup)) {
        if ANSWERED.contains(&p.code) || by_pools.contains(&p.text) {
            continue;
        }
        match p.code {
            ProblemCode::LvUnread | ProblemCode::OnlyCopy => r.add(ASKED, refused_for(&p.text)),
            ProblemCode::FsUnrecognised => unrecognised(&mut r, &p, devs, &left_out),
            _ => unmakeable(&mut r, &p.text, devs, &left_out),
        }
    }
    for disk in unusable_disks(layout, devs, &left_out) {
        let why = format!(
            "nothing on disk {disk} (in a multipath or dmraid mapping) is in the backup: leave the disk out with setup"
        );
        r.add("load_refuses", refused_for(&why));
    }
    r
}

/// P, a mounted file system that load doesn't recognise, in R, unless its
/// device is in `LEFT_OUT`.
fn unrecognised(r: &mut Refusals, p: &Problem, devs: &[Dev], left_out: &BTreeSet<String>) {
    // autorewritten
    let name = p.str_field("dev").unwrap_or_default();
    let Some(d) = devs.iter().find(|d| d.name == name) else {
        return unmakeable(r, &p.text, devs, left_out);
    };
    if left_out.contains(name) {
        return;
    }
    let why = format!(
        "bko-holt doesn't recognise the file system on {name} ({} at {}), so it can't make it again",
        printable(p.str_field("type").unwrap_or("?")),
        printable(p.str_field("mount").unwrap_or("?"))
    );
    let way_out = coverage::way_out(d, devs);
    r.uncovered("load_refuses", refused_for(&why), MOVE, way_out);
}

/// TEXT, a problem of load's with something it can't make, in R: once for
/// each device setup can leave out for it (`blamed`), else by itself.
fn unmakeable(r: &mut Refusals, text: &str, devs: &[Dev], left_out: &BTreeSet<String>) {
    // autorewritten
    let blamed = blamed(text, devs, left_out);
    if blamed.is_empty() {
        r.add("load_refuses", refused_for(text));
    }
    for (d, way_out) in blamed {
        let why = if text.starts_with(&d.name) {
            refused_for(text)
        } else {
            refused_for(&format!("{} is on {text}", coverage::shown(d)))
        };
        let todo = if d.mounted { MOVE } else { "" };
        r.uncovered("load_refuses", why, todo, Ok(way_out));
    }
}

/// The disks of LAYOUT that load would stop at and that have nothing in the
/// backup (`empty`), but for those in `LEFT_OUT`: a disk of a multipath or
/// dmraid mapping has a table and no partitions in the dump.
fn unusable_disks<'a>(
    layout: &'a Value,
    devs: &[Dev],
    left_out: &BTreeSet<String>,
) -> Vec<&'a str> {
    // autorewritten
    let has = |disk: &Value, key: &str| disk.get(key).is_some_and(|v| !v.is_null());
    let bare = |disk: &&Value| {
        has(disk, "partition_table")
            && !has(disk, "content")
            && disk.arr_at(&["partitions"]).is_empty()
    };
    let nothing_kept = |name: &&str| {
        let mut mapped = devs.iter().filter(|d| !d.holders.is_empty());
        let disk = mapped.find(|d| d.name == *name);
        disk.is_some_and(|d| !left_out.contains(*name) && empty(d, devs, left_out))
    };
    let disks = layout.arr_at(&["storage", "disks"]).iter();
    disks
        .filter(bare)
        .filter_map(|disk| disk.get_str("name"))
        .filter(nothing_kept)
        .collect()
}

/// Whether nothing on D is in the backup: it, or all that is open on it, is
/// in `LEFT_OUT` or has nothing that bko-holt recognises.
fn empty(d: &Dev, devs: &[Dev], left_out: &BTreeSet<String>) -> bool {
    if left_out.contains(&d.name) {
        return true;
    }
    let holds_files = d.mounted || d.fstype.is_some() && d.holders.is_empty();
    let mut open_on_it = devs.iter().filter(|o| o.on.contains(&d.name));
    !holds_files && open_on_it.all(|o| empty(o, devs, left_out))
}

/// The line for WHY, a reason load has to refuse the layout.
fn refused_for(why: &str) -> String {
    format!("a restore would be refused: {why}")
}

/// What setup can leave out so that load doesn't refuse the layout for TEXT,
/// a problem that begins with a device: that one, with nothing open on it; of
/// firmware RAID, what is mounted there (`coverage::filesystems` refuses the
/// rest).  Nothing when one of them has no way out (`coverage::way_out`): the
/// system needs it, say.
fn blamed<'a>(text: &str, devs: &'a [Dev], left_out: &BTreeSet<String>) -> Vec<(&'a Dev, LeftOut)> {
    // autorewritten
    let raid = devs
        .iter()
        .find(|d| d.firmware && begins_with(text, "md array ", &d.name));
    let on_raid = raid.map(|d| coverage::with_open(devs, d.on.iter().cloned().collect()));
    let at_fault = |d: &&Dev| match &on_raid {
        Some(on_raid) => d.mounted && on_raid.contains(&d.name),
        None => d.holders.is_empty() && begins_with(text, "", &d.name),
    };
    devs.iter()
        .filter(at_fault)
        .filter(|d| !left_out.contains(&d.name))
        .map(|d| Some((d, coverage::way_out(d, devs).ok()?)))
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// Whether TEXT begins with KIND and the device NAME, whole: a colon comes
/// next, or first what it is mapped as (`dm-1 (vg-swap): `).
fn begins_with(text: &str, kind: &str, name: &str) -> bool {
    let after_name = text
        .strip_prefix(kind)
        .and_then(|rest| rest.strip_prefix(name));
    after_name.is_some_and(|rest| {
        let mapping = rest.strip_prefix(" (").and_then(|m| m.split_once(')'));
        let rest = mapping.map_or(rest, |(_, after)| after);
        rest.starts_with(": ")
    })
}

/// The problems of load's plan of LAYOUT, each disk its own target.
fn problems(layout: &Value) -> Vec<Problem> {
    // autorewritten
    let l = match Layout::from_json(layout.clone()) {
        Ok(l) => l,
        Err(e) => return vec![e.into()],
    };
    let mut options = Options::new("layout.json");
    options.luks_header_dir = header_dir(layout);
    let used = l.disks.iter().filter(|d| d.used);
    let onto_itself = Mapping {
        pairs: used.map(|d| (d.name.clone(), d.name.clone())).collect(),
        ..Mapping::default()
    };
    // A panic there must not cost a run its backup (and nothing of these
    // three is used again after one).
    let plan = || commands::build(&l, &options, &onto_itself).coded_problems();
    let Ok(mut found) = catch_unwind(AssertUnwindSafe(plan)) else {
        return vec!["bko-holt load panicked on this layout".to_string().into()];
    };
    // (Load looks for these as it maps the disks.)
    found.0.extend(sizes::problems(layout));
    found.0
}

/// The folder of the LUKS2 headers the dump of LAYOUT kept.
fn header_dir(layout: &Value) -> Option<String> {
    let headers = layout.arr_at(&["storage", "luks_headers"]).iter();
    let mut dirs = headers.filter_map(|h| h.get_str("written_to")?.rsplit_once('/'));
    dirs.next().map(|(dir, _)| dir.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::LeftOutId;
    use crate::tree::tests::{add, corpus, leave_all_out, part};
    use bko_holt::testutil::TempDir;

    const DATA: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    const PARTS: &[&str] = &["storage", "disks", "0", "partitions"];

    const XFS: &str =
        r#"{"type": "xfs", "usage": "filesystem", "uuid": "x-1", "realtime_blocks": 4096}"#;

    fn json(text: &str) -> Value {
        bko_holt::json::parse(text).unwrap()
    }

    fn setup(left_out: &[LeftOut]) -> Setup<'_> {
        Setup {
            left_out,
            target_uuid: None,
        }
    }

    /// Debian's layout with the partition vda21 holding CONTENT, mounted as TY
    /// at AT unless that is empty.
    fn with(content: &str, ty: &str, at: &str) -> Value {
        // autorewritten
        let mut l = corpus("debian13-4kn");
        let mut p = part(21, DATA, content, "");
        if !at.is_empty() {
            p = p.replace(r#""mounted_at": []"#, &format!(r#""mounted_at": ["{at}"]"#));
            let source = format!(
                r#"[{{"path": "{at}", "from": "{at}", "source": "/dev/vda21", "device": "vda21", "fstype": "{ty}", "subvol": null}}]"#
            );
            add(&mut l, &["storage", "backup_sources"], &source);
            let mount = format!(
                r#"[{{"target": "{at}", "source": "/dev/vda21", "fstype": "{ty}", "device": "vda21", "root": "/", "options": "rw"}}]"#
            );
            add(&mut l, &["storage", "mounts"], &mount);
        }
        add(&mut l, PARTS, &format!("[{p}]"));
        l
    }

    /// Firmware RAID on vdb and vdc.  The name of its second partition is in
    /// load's words on it, too.
    const VOLUME: &str = r#"[{"name": "md126", "path": "/dev/md126", "kind": "md", "links": [], "slaves": ["vdb", "vdc"], "holders": [],
        "size_bytes": 1048576, "mounted_at": [], "content": null, "partition_table": {"type": "dos", "disk_signature": "5eed0001"},
        "md": {"metadata_version": "external:/md127/0", "level": "raid1"},
        "partitions": [{"name": "md126p1", "path": "/dev/md126p1", "number": 1, "links": [], "holders": [], "mounted_at": ["/mnt/w"],
            "size_bytes": 32768, "start_lba": 64, "sectors": 64, "type": "0x07",
            "content": {"type": "ntfs", "usage": "filesystem", "uuid": "01D8"}},
            {"name": "md127", "path": "/dev/md127", "number": 2, "links": [], "holders": [], "mounted_at": ["/mnt/x"],
            "size_bytes": 32768, "start_lba": 128, "sectors": 64, "type": "0x83",
            "content": {"type": "ext4", "usage": "filesystem", "uuid": "e-1"}}]}]"#;

    fn disk(name: &str, holders: &str) -> String {
        format!(
            r#"[{{"name": "{name}", "path": "/dev/{name}", "kind": "disk", "links": [], "slaves": [], "holders": [{holders}],
                "partition_table": {{"type": "dos", "disk_signature": "5eed0001"}}, "partitions": [], "content": null, "mounted_at": []}}]"#
        )
    }

    const DISKS: &[&str] = &["storage", "disks"];

    /// What `refused` says of L, with DEVS, when setup left out `LEFT_OUT`:
    /// each reason with its code, load's own words as `LOAD`; and in `[]` what
    /// it offers to leave out, and where that is mounted.
    fn judged(l: &Value, devs: &[Dev], left_out: &[LeftOut]) -> String {
        // autorewritten
        let r = refused(l, devs, &setup(left_out));
        let said = r
            .list
            .iter()
            .map(|(code, text)| format!("{code}: {text}\n"));
        let offers = r.items.iter().map(|i| {
            assert!(r.list.iter().any(|(_, text)| text.starts_with(&i.why)));
            format!("[{:?} {:?}]\n", i.id, i.path)
        });
        let all: String = said.chain(offers).collect();
        let words = problems(l).into_iter().map(|p| p.text);
        words.fold(all, |all, text| all.replace(&text, "LOAD"))
    }

    /// The entry that leaves out vda21, named anew in DEVS alone, so that the
    /// layout keeps it.
    fn left_out_by_name(devs: &mut [Dev]) -> [LeftOut; 1] {
        let d = devs.iter_mut().find(|d| d.name == "vda21").unwrap();
        d.partuuid = Some("anew".into());
        let partuuid = "anew".to_string();
        let id = match d.holds() {
            Some(holds) => LeftOutId::Held { partuuid, holds },
            None => LeftOutId::Partuuid(partuuid),
        };
        [LeftOut { id, path: None }]
    }

    /// All but strings, and the line on the disks left out, is passed over.
    #[test]
    fn the_dumps_warnings() {
        let l = json(
            r#"{"warnings": ["b", 7, "/srv is on disks left out: not in the backup", null, "a", "b", "on disks left out"]}"#,
        );
        assert_eq!(warnings(&l), ["b", "a", "b", "on disks left out"]);
        assert_eq!(warnings(&json("{}")), [""; 0]);
    }

    /// A partition with something load can't make again: what is said of it, by
    /// what it is and where it is mounted, and that it is no more once it is
    /// left out, unless the system needs it.
    #[test]
    fn a_file_system_load_can_not_make() {
        // autorewritten
        let bigger = r#"{"type": "ext4", "usage": "filesystem", "uuid": "e-2", "size_bytes": 1099511627776}"#;
        let mut said = Vec::new();
        // What `refusals` counts too, which is none load doesn't recognise.
        for (content, ty, at, counted) in [
            ("null", "reiserfs", "/data", 0),
            ("null", "reiserfs", "/var", 0),
            (XFS, "xfs", "/data", 1),
            (XFS, "xfs", "/var", 1),
            (XFS, "xfs", "", 1),
            (bigger, "", "", 1),
        ] {
            let l = with(content, ty, at);
            let devs = coverage::devices(&l);
            said.push(format!("{ty} at {at:?}\n{}", judged(&l, &devs, &[])));
            assert_eq!(refusals(&l), counted, "{ty} {at}");
            let then = judged(&l, &devs, &leave_all_out(&l));
            assert_eq!(then.is_empty(), at != "/var", "{then}");
        }
        // Of a device that isn't among those given, load's own words; of one
        // left out by those alone, none.
        let l = with("null", "reiserfs", "/data");
        said.push(judged(&l, &[], &[]));
        let mut devs = coverage::devices(&l);
        let left_out = left_out_by_name(&mut devs);
        assert_eq!(judged(&l, &devs, &left_out), "");
        assert_eq!(
            said.concat(),
            "reiserfs at \"/data\"
load_refuses: a restore would be refused: bko-holt doesn't recognise the file system on vda21 \
(reiserfs at /data), so it can't make it again: move its files to a file system it can make, or \
leave it out with setup (PARTUUID bc000000-0000-4000-8000-000000000021)
[Partuuid(\"bc000000-0000-4000-8000-000000000021\") Some(\"/data\")]
reiserfs at \"/var\"
load_refuses: a restore would be refused: bko-holt doesn't recognise the file system on vda21 \
(reiserfs at /var), so it can't make it again: move its files to a file system it can make; setup \
can't leave it out: the system has it at /var
xfs at \"/data\"
load_refuses: a restore would be refused: LOAD: move its files to a file system it can make, or \
leave it out with setup
[Uuid(\"x-1\") Some(\"/data\")]
xfs at \"/var\"
load_refuses: a restore would be refused: LOAD
xfs at \"\"
load_refuses: a restore would be refused: LOAD: leave it out with setup
[Uuid(\"x-1\") None]
 at \"\"
load_refuses: a restore would be refused: LOAD: leave it out with setup
[Uuid(\"e-2\") None]
load_refuses: a restore would be refused: LOAD
"
        );
    }

    /// What a restore only asks about has a code of its own.
    #[test]
    fn a_volume_the_dump_could_not_read() {
        // autorewritten
        let mut l = corpus("elementary8");
        for (list, key) in [
            ("fstab", "resolves_to"),
            ("swaps", "device"),
            ("dm_devices", "name"),
        ] {
            let list = l.at_mut(&["storage", list]).and_then(Value::as_array_mut);
            list.unwrap().retain(|e| e.get_str(key) != Some("dm-1"));
        }
        let lv = "storage lvm volume_groups 0 logical_volumes 1";
        let lv: Vec<&str> = lv.split(' ').collect();
        l.at_mut(&lv).unwrap().put("active_device", Value::Null);
        assert_eq!(
            judged(&l, &coverage::devices(&l), &[]),
            "load_asks: a restore would be refused: LOAD
"
        );
        assert_eq!(refusals(&l), 0);
    }

    /// The seed device of a btrfs, the files of which are in the backup.
    #[test]
    fn a_seed_device() {
        // autorewritten
        let device = |n: u32, uuid: &str, devices: u32| {
            let content = format!(
                r#"{{"type": "btrfs", "usage": "filesystem", "uuid": "{uuid}", "num_devices": {devices}, "device": {{"uuid": "d-{n}", "devid": {n}}}}}"#
            );
            // (Load makes no btrfs on less than 109 MiB.)
            part(n, DATA, &content, "").replace("32768", "268435456")
        };
        let mut l = corpus("debian13-4kn");
        let parts = [device(21, "b-1", 1), device(22, "b-2", 2)].join(",");
        add(&mut l, PARTS, &format!("[{parts}]"));
        let fs = r#"[{"uuid": "b-2", "label": null, "devices": ["vda22"], "seeds": [{"uuid": "b-1", "device": "vda21"}],
            "mounted": true, "mounted_subvolumes": [], "subvolumes": null}]"#;
        add(&mut l, &["storage", "btrfs"], fs);
        assert_eq!(
            judged(&l, &coverage::devices(&l), &[]),
            "load_asks: a restore would be refused: LOAD\n"
        );
        assert_eq!(refusals(&l), 0);
    }

    /// Each other of the `ANSWERED`: load has it, and neither `refusals` nor
    /// `refused` does.
    #[test]
    fn what_isnt_the_layouts() {
        // autorewritten
        let keyed = |name: &str, key_file: &str| {
            let text = corpus("elementary8-luks").pretty();
            let mut l = json(&text.replace("cryptdata", name));
            let line = l.at_mut(&["storage", "crypttab", "0"]).unwrap();
            line.put("key_file", key_file);
            l
        };
        let mut pool = corpus("debian13-4kn");
        let member = r#"{"type": "zfs_member", "usage": "filesystem", "uuid": "77"}"#;
        add(
            &mut pool,
            PARTS,
            &format!("[{}]", part(21, DATA, member, "")),
        );
        let label =
            r#"[{"name": "tank", "pool_guid": "77", "state": 0, "member_devices": ["vda21"]}]"#;
        add(&mut pool, &["storage", "zfs", "pools_from_labels"], label);
        // How many more load has: five things can't have that name.
        for (code, l, more) in [
            (ProblemCode::KeyNeeded, corpus("void-zbm-enc"), 0),
            (ProblemCode::KeyFileUnrestorable, keyed("x", "/dev/usb"), 0),
            (ProblemCode::KeyNameUnusable, keyed("..", "/etc/key"), 5),
            (ProblemCode::ZfsNotImported, pool, 0),
        ] {
            let found = problems(&l);
            assert!(found.iter().any(|p| p.code == code), "{found:?}");
            assert_eq!((found.len(), refusals(&l)), (more + 1, more), "{code:?}");
            let refused = "load_refuses: a restore would be refused: LOAD\n".repeat(more);
            assert_eq!(judged(&l, &coverage::devices(&l), &[]), refused, "{code:?}");
        }
    }

    /// A key that load needs is no refusal.  The LUKS2 header is looked for in
    /// the folder of the first that the dump says it wrote.
    #[test]
    fn a_kept_luks_header() {
        // autorewritten
        let t = TempDir::new("bkob-restorable");
        let mut l = corpus("deepin25");
        let headers = l.at_mut(&["storage", "luks_headers"]).unwrap();
        let headers = headers.as_array_mut().unwrap();
        let dir = t.path().display().to_string();
        headers[0].put("written_to", Value::from(format!("{dir}/x.img")));
        headers.insert(0, json(r#"{"written_to": null}"#));
        headers.insert(1, json(r#"{"written_to": "bare"}"#));
        headers.push(json(r#"{"written_to": "/elsewhere/x"}"#));
        let codes: Vec<ProblemCode> = problems(&l).iter().map(|p| p.code).collect();
        let key = ProblemCode::KeptHeaderKeyNeeded;
        assert_eq!(codes, [ProblemCode::Other, key]);
        assert_eq!(refusals(&l), 1);
        let looked_in = format!("the LUKS2 header the dump kept: {dir}/luks2-header-");
        let text = &problems(&l)[0].text;
        assert!(text.contains(&looked_in), "{text}");
        let said = judged(&l, &coverage::devices(&l), &[]);
        assert_eq!(said, "load_refuses: a restore would be refused: LOAD\n");
    }

    #[test]
    fn no_layout_at_all() {
        let l = json("{}");
        assert_eq!(
            judged(&l, &[], &[]),
            "load_refuses: a restore would be refused: LOAD
"
        );
        assert_eq!(refusals(&l), 1);
    }

    /// `coverage::pools` has said why of a device with an old pool's label.
    #[test]
    fn an_old_label_is_said_once() {
        // autorewritten
        let mut l = corpus("chimera-zfs");
        let xfs = r#"{"type": "zfs_member", "usage": "filesystem", "uuid": "77", "other_signatures": ["xfs"]}"#;
        add(&mut l, PARTS, &format!("[{}]", part(21, DATA, xfs, "")));
        let label = r#"[{"name": null, "pool_guid": "", "state": 3, "member_devices": ["vda21"]}]"#;
        add(&mut l, &["storage", "zfs", "pools_from_labels"], label);
        assert_eq!(refusals(&l), 1);
        let mut devs = coverage::devices(&l);
        assert_eq!(judged(&l, &devs, &[]), "");
        // Not where that has left the device out.
        let left_out = left_out_by_name(&mut devs);
        let said = judged(&l, &devs, &left_out);
        assert_eq!(said, "load_refuses: a restore would be refused: LOAD\n");
    }

    /// What is mounted on firmware RAID can be left out, and the RAID is then.
    #[test]
    fn firmware_raid() {
        // autorewritten
        let mut l = corpus("debian13-4kn");
        for d in ["vdb", "vdc"] {
            add(&mut l, DISKS, &disk(d, r#""md126""#));
        }
        add(&mut l, &["storage", "md_arrays"], VOLUME);
        let devs = coverage::devices(&l);
        let said = judged(&l, &devs, &[]);
        // (Load stops at the tables of the test's disks, too.)
        let of_raid = said.lines().filter(|t| !t.ends_with("refused: LOAD"));
        assert_eq!(of_raid.collect::<Vec<_>>().join("\n"), "load_refuses: a restore would be refused: md126p1 (ntfs, UUID 01D8) is on LOAD: move its files to \
a file system it can make, or leave it out with setup
load_refuses: a restore would be refused: md127 (ext4, UUID e-1) is on LOAD: move its files to \
a file system it can make, or leave it out with setup
[Uuid(\"01D8\") Some(\"/mnt/w\")]
[Uuid(\"e-1\") Some(\"/mnt/x\")]");
        assert_eq!(judged(&l, &devs, &leave_all_out(&l)), "");
    }

    /// A disk of a mapping with nothing in the backup has to be left out; not
    /// one with a partition, a content, no table, or nothing open on it.
    #[test]
    fn disks_of_a_mapping() {
        // autorewritten
        let mapped = disk("vdb", r#""dm-90""#);
        let said = |disk: &str| {
            let mut l = corpus("debian13-4kn");
            add(&mut l, DISKS, disk);
            let said = judged(&l, &coverage::devices(&l), &[]);
            let of_mapping = said.lines().filter(|t| t.contains("mapping"));
            of_mapping.collect::<Vec<_>>().join("\n")
        };
        assert_eq!(
            said(&mapped),
            "load_refuses: a restore would be refused: nothing on disk vdb (in a multipath or dmraid mapping) \
is in the backup: leave the disk out with setup"
        );
        let untold = mapped.replace(r#""content": null, "#, "");
        assert_ne!(untold, mapped);
        assert_eq!(said(&untold), said(&mapped));
        let swap = r#""content": {"type": "swap", "usage": "other", "uuid": "s-1"}"#;
        let no_table = r#""partition_table": null, "x": {"type""#;
        let parts = format!(r#""partitions": [{}]"#, part(31, DATA, "null", ""));
        for other in [
            disk("vdb", ""),
            mapped.replace(r#""content": null"#, swap),
            mapped.replace(r#""partition_table": {"type""#, no_table),
            mapped.replace(r#""partitions": []"#, &parts),
        ] {
            assert_ne!(other, mapped);
            assert_eq!(said(&other), "", "{other}");
        }
        // With no table and nothing on it, it is no target of load's.
        let mut l = corpus("debian13-4kn");
        add(
            &mut l,
            DISKS,
            &mapped.replace(r#""partition_table": {"type""#, no_table),
        );
        assert_eq!(problems(&l), [""; 0]);
    }

    /// NAME open on ON, with nothing on it.
    fn dev(name: &str, on: &[&str]) -> Dev {
        Dev {
            name: name.into(),
            on: on.iter().map(ToString::to_string).collect(),
            uuid: Some(format!("u-{name}")),
            ..Dev::default()
        }
    }

    fn names(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(ToString::to_string).collect()
    }

    /// With a1 and a2 open on a, and a3 on a2.
    #[test]
    fn devices_with_nothing_in_the_backup() {
        // autorewritten
        let mut devs = [
            dev("a", &[]),
            dev("a1", &["a"]),
            dev("a2", &["a"]),
            dev("a3", &["a2"]),
            dev("b", &[]),
            dev("c", &[]),
            dev("d", &[]),
        ];
        for open in [0, 2] {
            devs[open].holders = vec!["x".into()];
        }
        for recognised in [0, 3, 4] {
            devs[recognised].fstype = Some("ext4".into());
        }
        devs[5].mounted = true;
        for (left_out, want) in [
            (&[][..], "a1 d"),
            (&["a3"], "a a1 a2 a3 d"),
            (&["a2", "c"], "a a1 a2 c d"),
        ] {
            let left_out = names(left_out);
            let found = devs.iter().filter(|d| empty(d, &devs, &left_out));
            let found: Vec<&str> = found.map(|d| d.name.as_str()).collect();
            assert_eq!(found.join(" "), want, "{left_out:?}");
        }
    }

    /// Which device a problem's text blames, by the device it begins with.
    #[test]
    fn whom_a_problem_blames() {
        // autorewritten
        let mut devs = [
            dev("sda1", &[]),
            dev("dm-1", &[]),
            dev("sda2", &[]),
            dev("sda3", &[]),
            dev("sdb", &[]),
            dev("sdc", &[]),
            dev("md0", &["sdb", "sdc"]),
            dev("md0p1", &["md0"]),
            dev("md0p2", &["md0"]),
            dev("md0p3", &["md0"]),
            dev("md1", &["sda1"]),
            dev("md1p1", &["md1"]),
        ];
        // sda2 is open, the system needs sda3, and only md0 is firmware's.
        devs[2].holders = vec!["dm-1".into()];
        devs[3].needed = Some("x".into());
        devs[6].firmware = true;
        for mounted in [7, 8, 11] {
            devs[mounted].mounted = true;
        }
        let found = |devs: &[Dev], text: &str, left_out: &[&str]| {
            let on = blamed(text, devs, &names(left_out));
            for (d, way_out) in &on {
                assert_eq!(way_out.id, LeftOutId::Uuid(format!("u-{}", d.name)));
            }
            let on: Vec<&str> = on.iter().map(|(d, _)| d.name.as_str()).collect();
            on.join(" ")
        };
        for (text, left_out, want) in [
            ("sda1: x", &[][..], "sda1"),
            ("sda1: x", &["sda1"], ""),
            ("sda1 (vg-swap): x", &[], "sda1"),
            ("dm-1 (vg-swap): x: y", &[], "dm-1"),
            ("dm-1 (vg-swap) x: y", &[], ""),
            ("dm-1 (vg-swap) x (y): z", &[], ""),
            ("dm-1 vg-swap: x", &[], ""),
            ("dm-1:x", &[], ""),
            ("sda: x", &[], ""),
            ("sda11: x", &[], ""),
            ("the sda1: x", &[], ""),
            ("sda2: x", &[], ""),
            ("sda3: x", &[], ""),
            ("md array md0: x", &[], "md0p1 md0p2"),
            ("md array md0: x", &["md0p1"], "md0p2"),
            ("md array md1: x", &[], ""),
            ("md0: x", &[], "md0"),
        ] {
            assert_eq!(found(&devs, text, left_out), want, "{text} {left_out:?}");
        }
        // One that has to stay keeps the others.
        devs[8].needed = Some("x".into());
        assert_eq!(found(&devs, "md array md0: x", &[]), "");
        assert_eq!(found(&devs, "md array md0: x", &["md0p2"]), "md0p1");
    }
}
