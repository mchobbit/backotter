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
    use crate::json::parse;

    /// An ext4 of 256 MiB; MORE is further members, each after a comma.
    fn ext4(more: &str) -> String {
        format!(r#"{{"type": "ext4", "uuid": "u", "block_size": 4096, "blocks": 65536{more}}}"#)
    }

    /// A disk or volume of 1 GiB that holds CONTENT itself; MORE as for `ext4`.
    fn device(name: &str, content: &str, more: &str) -> String {
        format!(r#"{{"name": "{name}", "size_bytes": 1073741824, "content": {content}{more}}}"#)
    }

    /// What load says of DISKS; MORE is the storage's other members.
    fn says_of(disks: &[String], more: &str) -> Says {
        let storage = format!(r#"{{"disks": [{}]{more}}}"#, disks.join(", "));
        says(parse(&storage).unwrap()).unwrap()
    }

    fn refusals(says: &Says) -> Vec<&str> {
        says.refuses.iter().map(String::as_str).collect()
    }

    /// An MBR with no partition: load can't make that.
    const EMPTY_MBR: &str = r#", "partition_table": {"type": "dos"}, "partitions": []"#;

    #[test]
    fn a_step_makes_what_it_names_whole() {
        // autorewritten
        let says = |step: &str| Says {
            refuses: BTreeSet::new(),
            steps: vec!["# check: /dev/sdd is swap\n".to_string(), step.to_string()],
        };
        let s = says("mkfs.btrfs -f /dev/sdb /dev/sdc\n");
        assert!(s.makes("sdb") && s.makes("sdc") && !s.makes("sd"));
        let s = says("mke2fs /dev/sdb1; cat /dev/sdaa");
        assert!(!s.makes("sdb") && !s.makes("sda") && s.makes("sdaa"));
        // A longer name first doesn't hide it.
        assert!(says("cat /dev/sdb1 /dev/sdb").makes("sdb"));
    }

    /// Not even for the boot loader and the / that no such dump has.
    #[test]
    fn a_disk_that_load_makes_is_refused_for_nothing() {
        let says = says_of(&[device("sdb", &ext4(""), "")], "");
        assert!(says.makes("sdb"));
        assert_eq!(refusals(&says), [""; 0]);
    }

    #[test]
    fn a_disk_with_a_table_load_cant_make_is_left_out() {
        let disks = [
            device("sda", "null", EMPTY_MBR),
            device("sdb", &ext4(""), ""),
            device("sdc", "null", EMPTY_MBR),
        ];
        let says = says_of(&disks, "");
        assert_eq!(refusals(&says), [""; 0]);
        assert!(says.makes("sdb"));
    }

    /// The system needs sda, so that one can't be left out; sdc still is.
    #[test]
    fn a_disk_that_must_stay_keeps_no_other_in() {
        // autorewritten
        let disks = [
            device("sda", "null", EMPTY_MBR),
            device("sdc", "null", EMPTY_MBR),
        ];
        let root = r#", "mounts": [{"device": "sda", "target": "/", "fstype": "ext4"}]"#;
        let says = says_of(&disks, root);
        assert!(!says.refuses.is_empty());
        assert!(
            says.refuses.iter().all(|why| !why.contains("sdc")),
            "{says:?}"
        );
    }

    /// As with --accept-empty.
    #[test]
    fn a_mounted_disk_with_nothing_known_on_it_is_no_refusal() {
        let mount = r#", "mounts": [{"device": "sdb", "target": "/x", "fstype": "ext4"}]"#;
        let table = r#", "partition_table": {"type": "gpt"}, "partitions": []"#;
        let says = says_of(&[device("sdb", "null", table)], mount);
        assert_eq!(refusals(&says), [""; 0]);
    }

    #[test]
    fn a_filesystem_bigger_than_its_disk_is_refused() {
        // autorewritten
        let small = format!(
            r#"{{"name": "sdb", "size_bytes": 1048576, "content": {}}}"#,
            ext4("")
        );
        let says = says_of(&[small], "");
        let [why] = refusals(&says)[..] else {
            panic!("{says:?}");
        };
        assert!(why.contains("bigger than sdb itself"), "{why}");
    }

    /// `wholedisk` compares two `Says` by their reasons: with one of its devices
    /// gone it is still the same pool that isn't imported.
    #[test]
    fn a_pool_not_imported_is_one_reason_whatever_its_devices() {
        // autorewritten
        let of = |names: &[&str]| {
            let member = |name: &&str| device(name, r#"{"type": "zfs_member"}"#, "");
            let disks: Vec<String> = names.iter().map(member).collect();
            let pool = format!(
                r#", "zfs": {{"pools_from_labels": [{{"name": "tank", "pool_guid": "77", "member_devices": {names:?}}}]}}"#
            );
            says_of(&disks, &pool).refuses
        };
        let want = BTreeSet::from(["zfs_not_imported tank 77".to_string()]);
        assert_eq!(of(&["sda", "sdb"]), want);
        assert_eq!(of(&["sda"]), want);
    }

    /// The array's step has `<>` for the member, so load can't run it.  (The
    /// refusal's name is empty since the dump has none.)  The step's comment, "md
    /// array md0 (raid1)", isn't in `steps`.
    #[test]
    fn an_array_with_a_member_the_dump_doesnt_name() {
        // autorewritten
        let member = r#"{"type": "linux_raid_member", "uuid": "a:b", "version": "1.2"}"#;
        let array = r#", "md_arrays": [{"name": "md0", "size_bytes": 1000000000, "content": null,
            "md": {"level": "raid1", "raid_disks": 1, "members": [{"state": "in_sync"}]}}]"#;
        let says = says_of(&[device("sdb", member, "")], array);
        assert_eq!(refusals(&says), [" has no device"]);
        let [step] = &says.steps[..] else {
            panic!("{says:?}");
        };
        assert!(step.starts_with("mdadm --create /dev/md/md0 "), "{step}");
    }

    /// Load refuses the whole dump for such a number or passes over it (a raw
    /// volume's): either way it says nothing of what another disk holds.
    #[test]
    fn a_number_no_device_has_counts_only_on_a_disk_itself() {
        // autorewritten
        let odd = ext4(r#", "reserved_blocks": 1152921504606846976"#);
        let with = |own: &str, elsewhere: &str| {
            let parts = format!(
                r#", "partition_table": {{"type": "gpt"}}, "partitions": [{{"name": "sdc1", "number": 1, "size_bytes": 536870912, "content": {elsewhere}}}]"#
            );
            let disks = [device("sdb", own, ""), device("sdc", "null", &parts)];
            let volume = device("dm-0", elsewhere, "");
            says_of(&disks, &format!(r#", "dm_devices": [{volume}]"#))
        };
        assert!(with(&ext4(""), &odd).makes("sdb"));
        let own = with(&odd, "null");
        assert!(!own.makes("sdb"));
        assert_eq!(own.refuses.len(), 1, "{own:?}");
    }

    #[test]
    fn only_impossible_contents_of_partitions_and_volumes_are_taken_out() {
        // autorewritten
        let good = ext4("");
        let odd = ext4(r#", "reserved_blocks": 1152921504606846976"#);
        let storage = |own: &str, others: &str| {
            let parts = format!(
                r#", "partitions": [{}, {}]"#,
                device("p1", others, ""),
                device("p2", &good, "")
            );
            let disk = device("sda", own, &parts);
            let volumes = [device("dm-0", others, &parts), device("dm-1", &good, "")];
            let text = format!(
                r#"{{"disks": [{disk}], "md_arrays": [{}], "dm_devices": [{}]}}"#,
                device("md0", own, ""),
                volumes.join(", ")
            );
            parse(&text).unwrap()
        };
        let mut got = storage(&odd, &odd);
        without_impossible(&mut got);
        assert_eq!(got, storage(&odd, "null"));
    }

    #[test]
    fn a_content_that_load_refuses_alone() {
        // autorewritten
        for (content, want) in [
            (r#"{"type": "swap", "size_bytes": 1048576}"#, false),
            (
                r#"{"type": "ext4", "uuid": "u", "block_size": 4096, "blocks": 268435456}"#,
                false,
            ),
            (r#"{"type": "erofs"}"#, true),
            (r#"{"type": "no such type"}"#, true),
        ] {
            assert_eq!(refuses(&parse(content).unwrap()), want, "{content}");
        }
        // Alone each of these has a number that no device has, so load would refuse
        // it; but not one that is a part of something on several devices.
        let odd = r#""size_bytes": 1152921504606846977"#;
        for (kind, part) in [
            (r#""type": "LVM2_member""#, true),
            (r#""type": "linux_raid_member""#, true),
            (r#""type": "zfs_member""#, true),
            (r#""type": "btrfs", "num_devices": 2"#, true),
            (r#""type": "btrfs""#, true),
            (r#""type": "btrfs", "num_devices": 1"#, false),
            (r#""type": "xfs", "log_internal": false"#, true),
            (r#""type": "xfs", "log_internal": true"#, false),
            (r#""type": "xfs""#, false),
        ] {
            let content = parse(&format!("{{{kind}, {odd}}}")).unwrap();
            assert_eq!(refuses(&content), !part, "{kind}");
        }
    }
}
