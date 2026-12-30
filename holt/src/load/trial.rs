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
        // (After /dev/sda, a letter or digit is of another's name: sdaa, sda1.)
        let longer = |rest: &str| rest.starts_with(|c: char| c.is_ascii_alphanumeric());
        let named = |step: &String| step.split(&path).skip(1).any(|rest| !longer(rest));
        self.steps.iter().any(named)
    }
}

/// What load says of a Linux system's dump whose `storage` is STORAGE, with
/// the options a user has for it: `--leave-out-disk` for each disk whose table
/// load can't make, where it can be left out, `--accept-empty` for each device
/// that a mount or fstab names and that has nothing on it that load knows.
/// Less what it says of a dump with no storage at all (that it has no boot
/// loader, say): this one has nothing else either.  None: its plan broke off (a
/// panic), so nothing is known.
pub(crate) fn says(storage: Value) -> Option<Says> {
    let ask = |storage| super::caught(|| plan(storage)).ok();
    let mut says = ask(storage)?;
    let always = ask(Obj::new().build())?.refuses;
    says.refuses.retain(|why| !always.contains(why));
    Some(says)
}

/// Takes out of STORAGE each content of a disk's or a volume's partition, or a
/// volume, with a number that no device has (`impossible_numbers`): here load
/// would refuse everything for it, and each disk would keep its older table for
/// that.
///
/// It says nothing of the disks that are asked about, whose own content is a
/// whole disk's or array's and stays.  Load refuses the dump for it whatever they
/// hold; or doesn't look at it, as it makes nothing of it (sizes.rs `unmade`: a
/// raw volume's, a raw partition's, what crypttab makes at each boot), which
/// STORAGE alone doesn't say.
fn without_impossible(storage: &mut Value) {
    for disk in entries_mut(storage, "disks") {
        entries_mut(disk, "partitions").for_each(clear_impossible);
    }
    for volume in entries_mut(storage, "dm_devices") {
        clear_impossible(volume);
        entries_mut(volume, "partitions").for_each(clear_impossible);
    }
}

/// The entries of OF's list KEY, none where it has no such list.
fn entries_mut<'a>(of: &'a mut Value, key: &str) -> impl Iterator<Item = &'a mut Value> {
    let list = of.get_mut(key).and_then(Value::as_array_mut);
    list.into_iter().flatten()
}

/// Takes the content of DEVICE out if it has a number that no device has.
fn clear_impossible(device: &mut Value) {
    // autorewritten
    let Some(content) = device.get("content") else {
        return;
    };
    // (`impossible_numbers` takes a layout: one with this content alone.)
    let disk = Obj::new().set("content", content.clone()).build();
    let storage = Obj::new().set("disks", vec![disk]).build();
    if impossible_numbers(&Obj::new().set("storage", storage).build()).is_some() {
        device.put("content", Value::Null);
    }
}

/// What load's plan says of STORAGE, with what it says of any dump that is no
/// more than a storage (`says` takes that out).
fn plan(mut storage: Value) -> Says {
    // autorewritten
    without_impossible(&mut storage);
    let os = Obj::new().set("id", "debian").set("version_id", "13");
    let dump = Obj::new()
        .set("format", FORMATS[0])
        .set("schema", crate::report::SCHEMA)
        .set("os", os.build())
        .set("storage", storage)
        .build();
    let layout = match Layout::from_json(dump) {
        Ok(layout) => without_unmakeable(layout),
        Err(why) => {
            return Says {
                refuses: BTreeSet::from([why]),
                steps: Vec::new(),
            };
        }
    };

    let mut opts = Options::new("");
    let named = super::unrecognised::named(&layout.v).into_iter();
    opts.accept_empty = named.map(|n| n.name).collect();
    let used = layout.disks.iter().filter(|d| d.used);
    let mapping = Mapping {
        pairs: used.map(|d| (d.name.clone(), d.name.clone())).collect(),
        ..Mapping::default()
    };
    let built = commands::build(&layout, &opts, &mapping);

    // (Load finds these where it maps the disks to targets, not in `build`.)
    let sizes = super::sizes::problems(&layout.v)
        .into_iter()
        .map(|p| p.text);
    // (`build` has a problem for these only where it has no other.)
    let nowhere = built.nowhere.iter().map(|d| format!("{d} has no device"));
    let steps = [Stage::Assemble, Stage::Format].into_iter();
    let steps = steps.flat_map(|s| built.stage(s)).filter(|c| !c.is_note());
    Says {
        refuses: sizes
            .chain(built.coded_problems().iter().map(reason))
            .chain(nowhere)
            .collect(),
        steps: steps.map(without_comment).collect(),
    }
}

/// Whether load refuses the content C whatever else a dump has: the only
/// thing on its only disk, of 1 PiB.  Never of a part of something on several
/// devices: that may take the others.
pub(crate) fn refuses(c: &Value) -> bool {
    // autorewritten
    let needs_others = match c.get_str("type") {
        Some("LVM2_member" | "linux_raid_member" | "zfs_member") => true,
        Some("btrfs") => c.get_u64("num_devices") != Some(1),
        Some("xfs") => c.get_bool("log_internal") == Some(false),
        _ => false,
    };
    if needs_others {
        return false;
    }
    let disk = Obj::new()
        .set("name", "sda")
        .set("size_bytes", 1u64 << 50)
        .set("content", c.clone());
    let storage = Obj::new().set("disks", vec![disk.build()]).build();
    says(storage).is_none_or(|s| !s.refuses.is_empty())
}

/// LAYOUT without each disk whose table load can't make, where it lets that
/// disk be left out.
fn without_unmakeable(mut layout: Layout) -> Layout {
    // autorewritten
    let v = &layout.v;
    let disks = v.arr_at(&["storage", "disks"]).iter();
    let unmakeable: Vec<String> = disks
        .filter(|d| super::unmakeable::why(v, d).is_some())
        .filter_map(|d| Some(d.get_str("name")?.to_string()))
        .collect();
    // (One at a time: one that has to stay doesn't keep the others.)
    for name in unmakeable {
        let left = layout.leave_out_disks(&[name]);
        if left.problems.is_empty() {
            layout = left.layout;
        }
    }
    layout
}

/// The problem P as `Says` are compared by it.  The text of a pool that isn't
/// imported names its devices: with one of them gone the reason is the same.
fn reason(p: &Problem) -> String {
    let field = |key| p.str_field(key).unwrap_or_default();
    match p.code {
        ProblemCode::ZfsNotImported => {
            format!("{} {} {}", p.code.as_str(), field("pool"), field("guid"))
        }
        _ => p.text.clone(),
    }
}

/// The step C in a shell, less its comment: that may name a device that the
/// step isn't on (`Says::makes`).
fn without_comment(c: &commands::Cmd) -> String {
    let mut bare = c.clone();
    bare.why = None;
    bare.shell()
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
