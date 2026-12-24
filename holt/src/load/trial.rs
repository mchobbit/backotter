//! What load would do with the disks of a dump, asked of load itself: its own
//! checks and its own plan, over the dump's storage alone, each disk to a
//! target of its own size.
//!
//! `dump` asks it before it takes what a disk holds itself for all there is on
//! it, over what is left of an older table (`crate::wholedisk`): with the table
//! gone load makes that or refuses the layout.  A list, kept there, of what
//! load refuses fell behind load's refusals each time one was added.

use super::commands;
use super::layout::{FORMATS, Layout};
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

fn plan(storage: Value) -> Says {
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
    // (`build` says this one only where it has no other problem.)
    let nowhere = b.nowhere.iter().map(|d| format!("{d} has no device"));
    Says {
        refuses: sizes
            .chain(b.problems.iter().cloned())
            .chain(nowhere)
            .collect(),
        steps: steps.map(bare).collect(),
    }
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
