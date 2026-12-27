//! What load would do with the disks of a dump, asked of load itself: its own
//! checks and its own plan, over the dump's storage alone, each disk to a
//! target of its own size.
//!
//! `dump` asks it before it takes what a disk holds itself for all there is on
//! it, over what is left of an older table (`crate::wholedisk`): with the table
//! gone load makes that or refuses the layout.  A list, kept there, of what
//! load refuses fell behind load's refusals each time one was added.

use super::codes::{Problem, ProblemCode};
use super::commands;
use super::layout::{FORMATS, Layout, impossible_numbers};
use super::target::Mapping;
use super::{Options, Stage};
use crate::json::{Obj, Value};
use std::collections::BTreeSet;

/// What load says of a dump's storage.
#[derive(Debug)]
pub(crate) struct Says {
    /// Why it refuses the layout.
    pub(crate) refuses: BTreeSet<String>,
    /// What its assemble and format stages run.
    steps: Vec<String>,
}

impl Says {
    /// Whether load makes anything of what the disk NAME holds itself: a step
    /// of assemble or format names it.
    pub(crate) fn makes(&self, name: &str) -> bool {
        let path = format!("/dev/{name}");
        let of = |s: &String| {
            s.match_indices(&path)
                .filter_map(|(at, _)| s.get(at + path.len()..))
                .any(|rest| !rest.starts_with(|c: char| c.is_ascii_alphanumeric()))
        };
        self.steps.iter().any(of)
    }
}

/// What load says of a Linux system's dump whose `storage` is STORAGE, given
/// the option it has for each disk whose table is all it could make of that:
/// `--leave-out-disk` where it can't make the table either, or `--accept-empty`
/// where a mount or fstab names the disk.  Not that such a dump has no boot
/// loader.  None: its plan broke off (a panic), so nothing is known.
pub(crate) fn says(storage: Value) -> Option<Says> {
    let of = |storage| super::caught(|| plan(storage)).ok();
    let mut says = of(storage)?;
    let always = of(Obj::new().build())?.refuses;
    says.refuses.retain(|p| !always.contains(p));
    Some(says)
}

/// Takes out of STORAGE each content of a partition or a volume with a number
/// that no device has (`impossible_numbers`).  Load refuses the dump for it,
/// whatever the disks hold that are asked about (never such a one: a whole
/// disk or array); or it doesn't look at it, for it makes nothing of it
/// (sizes.rs `unmade`: a raw volume's, a raw partition's, what crypttab makes
/// at each boot), which STORAGE alone doesn't say.  Here it would refuse
/// everything, and each disk would keep its older table for that.
fn without_impossible(storage: &mut Value) {
    let of = |c: &Value| {
        let d = Obj::new().set("content", c.clone()).build();
        let disks = Obj::new().set("disks", vec![d]).build();
        impossible_numbers(&Obj::new().set("storage", disks).build()).is_some()
    };
    let clear = |d: &mut Value| {
        if d.get("content").is_some_and(of) {
            d.put("content", Value::Null);
        }
    };
    let list = |d: &mut Value, k: &str, f: &dyn Fn(&mut Value)| {
        let a = d.get_mut(k).and_then(Value::as_array_mut);
        a.into_iter().flatten().for_each(f);
    };
    let parts = |d: &mut Value| list(d, "partitions", &clear);
    list(storage, "disks", &parts);
    list(storage, "dm_devices", &|d| {
        clear(d);
        parts(d);
    });
}

fn plan(mut storage: Value) -> Says {
    without_impossible(&mut storage);
    let os = Obj::new().set("id", "debian").set("version_id", "13");
    let v = Obj::new()
        .set("format", FORMATS[0])
        .set("schema", crate::report::SCHEMA)
        .set("os", os.build())
        .set("storage", storage)
        .build();
    let mut l = match Layout::from_json(v) {
        Ok(l) => l,
        Err(e) => {
            return Says {
                refuses: BTreeSet::from([e]),
                steps: Vec::new(),
            };
        }
    };
    let disks = l.v.at(&["storage", "disks"]).and_then(Value::as_array);
    let unmade = disks.into_iter().flatten();
    let unmade = unmade.filter(|d| super::unmakeable::why(&l.v, d).is_some());
    let out: Vec<String> = unmade
        .filter_map(|d| Some(d.get("name")?.as_str()?.to_string()))
        .collect();
    for name in out {
        let left = l.leave_out_disks(&[name]);
        if left.problems.is_empty() {
            l = left.layout;
        }
    }
    let mut opts = Options::new("");
    let named = super::unrecognised::named(&l.v).into_iter();
    opts.accept_empty = named.map(|n| n.name).collect();
    let disks = l.disks.iter().filter(|d| d.used);
    let mapping = Mapping {
        pairs: disks.map(|d| (d.name.clone(), d.name.clone())).collect(),
        ..Mapping::default()
    };
    let b = commands::build(&l, &opts, &mapping);
    let sizes = super::sizes::problems(&l.v).into_iter().map(|p| p.text);
    let steps = [Stage::Assemble, Stage::Format].into_iter();
    let steps = steps.flat_map(|s| b.stage(s)).filter(|c| !c.is_note());
    // (Less the comments, which may name a device that the step isn't on.)
    let bare = |c: &commands::Cmd| {
        commands::Cmd {
            why: None,
            ..c.clone()
        }
        .shell()
    };
    // (The text of a pool that isn't imported names its devices: with one of
    // them gone it is still the same reason, `Says` are compared by them.)
    let reason = |p: &Problem| match p.code {
        ProblemCode::ZfsNotImported => format!(
            "{} {} {}",
            p.code.as_str(),
            p.str_field("pool").unwrap_or_default(),
            p.str_field("guid").unwrap_or_default()
        ),
        _ => p.text.clone(),
    };
    // (`build` says this one only where it has no other problem.)
    let nowhere = b.nowhere.iter().map(|d| format!("{d} has no device"));
    Says {
        refuses: sizes
            .chain(b.coded_problems().iter().map(reason))
            .chain(nowhere)
            .collect(),
        steps: steps.map(bare).collect(),
    }
}

/// Why load would refuse a restore of the whole dump LAYOUT, whatever disks it
/// is given: its own checks and plan, each disk to a blank one of its size.
/// For a backup, to say so before it is made.  Not what depends on the PC or
/// the stick it is restored with.
pub(crate) fn whole(layout: &Value) -> Vec<String> {
    let l = match Layout::from_json(layout.clone()) {
        Ok(l) => l,
        Err(e) => return vec![e],
    };
    let of = || {
        let disks = l.disks.iter().filter(|d| d.used);
        let mapping = Mapping {
            pairs: disks.map(|d| (d.name.clone(), d.name.clone())).collect(),
            ..Mapping::default()
        };
        let sizes = super::sizes::problems(&l.v).into_iter().map(|p| p.text);
        let b = commands::build(&l, &Options::new(""), &mapping);
        let nowhere = b.nowhere.iter().map(|d| format!("{d} has no device"));
        let mut out: Vec<String> = sizes.collect();
        out.extend(b.coded_problems().into_iter().map(|p| p.text));
        out.extend(nowhere);
        out
    };
    super::caught(of).unwrap_or_else(|_| vec!["bko-holt load can't plan it".into()])
}

/// Whether load refuses the content C whatever else a dump has: the only
/// thing on its only disk, of 1 PiB.  Never of a part of something on several
/// devices: that may take the others.
pub(crate) fn refuses(c: &Value) -> bool {
    let part = match c.get("type").and_then(Value::as_str) {
        Some("LVM2_member" | "linux_raid_member" | "zfs_member") => true,
        Some("btrfs") => c.get("num_devices").and_then(Value::as_u64) != Some(1),
        Some("xfs") => c.get("log_internal") == Some(&Value::Bool(false)),
        _ => false,
    };
    if part {
        return false;
    }
    let disk = Obj::new()
        .set("name", "sda")
        .set("size_bytes", 1u64 << 50)
        .set("content", c.clone());
    let storage = Obj::new().set("disks", vec![disk.build()]).build();
    says(storage).is_none_or(|s| !s.refuses.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step that names a disk's path, not a longer one's.
    #[test]
    fn what_a_step_makes() {
        let says = |step: &str| Says {
            refuses: BTreeSet::new(),
            steps: vec![step.to_string()],
        };
        let s = says("mkfs.btrfs -f /dev/sdb /dev/sdc\n");
        assert!(s.makes("sdb") && s.makes("sdc") && !s.makes("sd"));
        let s = says("mke2fs /dev/sdb1; cat /dev/sdaa");
        assert!(!s.makes("sdb") && !s.makes("sda") && s.makes("sdaa"));
    }

    /// A number no device has, on another disk's partition or on a volume,
    /// says nothing of what the disk itself holds: load refuses the dump for it
    /// or, a raw volume's say, passes over it.  One of the disk's own does.
    #[test]
    fn a_number_no_device_has() {
        let ext4 = |more: &str| {
            format!(r#"{{"type": "ext4", "uuid": "u", "block_size": 4096, "blocks": 65536{more}}}"#)
        };
        let odd = ext4(r#", "reserved_blocks": 1152921504606846976"#);
        let of = |own: &str, other: &str| {
            let v = crate::json::parse(&format!(
                r#"{{"disks": [{{"name": "sdb", "size_bytes": 1073741824, "content": {own}}},
                    {{"name": "sdc", "size_bytes": 1073741824, "partition_table": {{"type": "gpt"}}, "content": null,
                     "partitions": [{{"name": "sdc1", "number": 1, "size_bytes": 536870912, "content": {other}}}]}}],
                 "dm_devices": [{{"name": "dm-0", "size_bytes": 536870912, "content": {other}}}]}}"#
            ));
            says(v.unwrap()).unwrap()
        };
        assert!(of(&ext4(""), &odd).makes("sdb"));
        let own = of(&odd, "null");
        assert!(!own.makes("sdb") && own.refuses.len() == 1, "{own:?}");
    }

    /// A content load makes, one it doesn't, and one that needs another disk.
    #[test]
    fn a_content_alone() {
        let of = |json: &str| refuses(&crate::json::parse(json).unwrap());
        assert!(!of(r#"{"type": "swap", "size_bytes": 1048576}"#));
        assert!(of(r#"{"type": "erofs"}"#));
        assert!(of(r#"{"type": "no such type"}"#));
        assert!(!of(r#"{"type": "LVM2_member"}"#));
        assert!(!of(r#"{"type": "btrfs", "num_devices": 2}"#));
    }
}
