//! Tests of commands/md.rs.

use super::{
    Dump, add_disk_like, at_mut, built_on, corpus, every_command, json, partition_content, set,
    step_of, text, told,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;
use crate::load::commands::md::md_layout_name;

/// ubuntu26-raid's array, of vda2, vdb2, vdc2 and vdd2, with further members on
/// disks like vdd: each its device, slot and state.
fn with_members(members: &[(&str, &str, &str)]) -> Value {
    // autorewritten
    let mut v = corpus("ubuntu26-raid");
    for (device, slot, state) in members {
        add_disk_like(&mut v, "vdd", device.trim_end_matches('2'));
        let array = at_mut(&mut v, "storage.md_arrays.0");
        let slaves = at_mut(array, "slaves").as_array_mut().unwrap();
        slaves.push((*device).into());
        let member = json(&format!(
            r#"{{"device": "{device}", "slot": "{slot}", "state": "{state}"}}"#
        ));
        let members = at_mut(array, "md.members").as_array_mut().unwrap();
        members.push(member);
    }
    v
}

/// The plan for V, each disk onto one of its own name.
fn plan_onto_itself(v: &Value) -> Built {
    let layout = v.layout();
    let names = layout.disks.iter().map(|d| d.name.as_str());
    built_on(v, &names.map(|n| (n, n)).collect::<Vec<_>>(), &[])
}

/// B's `mdadm --create NODE`: its options, and then its devices.
#[track_caller]
fn create_of(b: &Built) -> (Vec<&str>, Vec<&str>) {
    let step = step_of(b, Stage::Assemble, &["mdadm", "--create"]);
    let words = step.argv[3..].iter().map(String::as_str);
    words.partition(|w| w.starts_with("--"))
}

const FOUR: [&str; 4] = ["/dev/vda2", "/dev/vdb2", "/dev/vdc2", "/dev/vdd2"];

/// A hot spare is one of the devices `mdadm --create` is given, so it must
/// be counted (--spare-devices): mdadm otherwise refuses ("You have listed
/// more devices (5) than are in the array(4)!"), after the partition stage
/// has wiped the disks.
#[test]
fn md_create_counts_a_hot_spare() {
    let b = plan_onto_itself(&with_members(&[("vde2", "none", "spare")]));
    assert_empty!(b.problems);
    let (options, devices) = create_of(&b);
    assert_one_is!(options, "--raid-devices=4");
    assert_one_is!(options, "--spare-devices=1");
    assert_eq!(devices[..4], FOUR);
    assert_eq!(devices[4..], ["/dev/vde2"]);
}

/// cmds-1, the members `md_create_counts_a_hot_spare` leaves out: a RAID5
/// write journal (sysfs slot `journal`) is given with --write-journal, not
/// counted as a raid or spare device, and is assembled with the rest; a
/// member the kernel marked faulty and took out of its slot (slot `none`)
/// is left out of both, with a note.
#[test]
fn md_create_gives_a_journal_and_leaves_out_a_faulty_member() {
    // autorewritten
    let mut v = with_members(&[("vde2", "journal", "journal"), ("vdf2", "none", "faulty")]);
    set(&mut v, "storage.md_arrays.0.md.level", "raid5");
    set(&mut v, "storage.md_arrays.0.md.layout", "2");
    let b = plan_onto_itself(&v);
    assert_empty!(b.problems);
    let (options, devices) = create_of(&b);
    assert_one_is!(options, "--raid-devices=4");
    assert_one_is!(options, "--write-journal=/dev/vde2");
    assert_lacks!(options, "--spare-devices");
    assert_lacks!(options, "vdf2");
    assert_eq!(devices, FOUR);
    let mut notes = b.notes.iter();
    let noted = notes.any(|n| n.contains("vdf2") && n.contains("faulty"));
    assert!(noted, "{:?}", b.notes);

    // open assembles the journal with the members, not the faulty one.
    let open = text(b.stage(Stage::Open));
    let assembles = |l: &&str| l.contains("mdadm --assemble");
    let assemble = open.lines().find(assembles).unwrap();
    assert_has!(assemble, "/dev/vde2");
    assert_lacks!(assemble, "/dev/vdf2");
}

/// Audit lead-3: during `mdadm --replace` sysfs gives the member being
/// replaced and its replacement the same slot.  `md` puts both there, the
/// later one over the earlier: one is not in `mdadm --create`, with no
/// problem or note, though the open stage still assembles the array from all
/// of them and requires each to be in it, and close's status looks for its
/// superblock.
#[test]
#[ignore = "lead-3: an md member being replaced is left out of mdadm --create unsaid"]
fn md_create_leaves_no_member_out_unsaid() {
    // autorewritten
    let mut v = with_members(&[("vde2", "0", "spare,replacement")]);
    let state = "storage.md_arrays.0.md.members.0.state";
    set(&mut v, state, "in_sync,want_replacement");
    let b = plan_onto_itself(&v);
    let create = &step_of(&b, Stage::Assemble, &["mdadm", "--create"]).argv;
    let open = text(b.stage(Stage::Open));
    assert_has!(open, "mdadm --assemble");
    for name in ["vda2", "vde2"] {
        let device = format!("/dev/{name}");
        if !create.contains(&device) {
            assert_has!(open, device);
            let said = told(&b, |m| m.contains(name));
            assert!(said, "{name}: left out of the array, unsaid: {create:?}");
        }
    }
}

/// r2fields-2: a RAID1 member the source had write-mostly or failfast
/// (members[].state) gets that flag again, and it alone: mdadm's
/// --write-mostly and --failfast hold for every device named after them.
#[test]
#[ignore = "r2fields-2: md members lose write-mostly and failfast"]
fn audit_r2fields2_md_members_keep_write_mostly_and_failfast() {
    // autorewritten
    let mut lost = Vec::new();
    for (flag, state, option) in [
        ("writemostly", "write_mostly", "--write-mostly"),
        ("failfast", "failfast", "--failfast"),
    ] {
        let mut v = corpus("fedora44-raid");
        let member = at_mut(&mut v, "storage.md_arrays.0.md.members.1");
        assert_eq!(member.get_str("device"), Some("vdb2"));
        member.put("state", format!("in_sync,{state}"));
        let b = built_on(&v, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
        assert_empty!(b.problems);
        let commands = every_command(&b);
        let is_create = |l: &&str| l.starts_with("mdadm --create ");
        let mut creates = commands.lines().filter(is_create);
        let create = creates.find(|l| l.contains("/dev/sdr2")).unwrap();
        // On the create line, between the other member and this one; or
        // written to the member's md state afterwards.
        let at = |word: &str| create.split_whitespace().position(|w| w == word);
        let on_create =
            at(option).is_some_and(|i| at("/dev/sdq2") < Some(i) && Some(i) < at("/dev/sdr2"));
        let mut others = commands.lines().filter(|l| !is_create(l));
        let afterwards = others.any(|l| l.contains(flag) && l.contains("sdr2"));
        let said = told(&b, |m| m.contains(&option[2..]) || m.contains(state));
        if !(on_create || afterwards || said) {
            lost.push(format!("{state}: {create}; notes {:?}", b.notes));
        }
    }
    assert_empty!(lost, "the member's flag is dropped, unsaid");
}

/// r2fields-5: a RAID5 kept consistent by a partial parity log
/// (--consistency-policy=ppl) or by a write journal is made so again, or
/// load says it can't be.  A journal appended as one more device is neither:
/// mdadm refuses it once the disks are partitioned.
#[test]
#[ignore = "r2fields-5: an md array loses its ppl or write journal"]
fn audit_r2fields5_md_keeps_its_ppl_and_write_journal() {
    // autorewritten
    let plan = |v: &Value| {
        let targets = [("vda", "sdq"), ("vdb", "sdr"), ("vdc", "sds")];
        let b = built_on(v, &targets, &[]);
        let commands = every_command(&b);
        let is_raid5 = |l: &&str| l.starts_with("mdadm --create ") && l.contains("--level=raid5");
        let create = commands.lines().find(is_raid5).unwrap().to_string();
        (b, create)
    };
    let mut wrong = Vec::new();

    let mut v = corpus("rocky10-raid5");
    for partition in ["vda2", "vdb2", "vdc2"] {
        let content = partition_content(&mut v, partition);
        content.put("ppl", true);
        content.put("write_intent_bitmap", false);
    }
    let (b, create) = plan(&v);
    let said = told(&b, |m| {
        let m = m.to_lowercase();
        let mut words = m.split(|c: char| !c.is_ascii_alphanumeric());
        words.any(|w| w == "ppl" || w == "consistency")
    });
    let has_ppl = create
        .replace('=', " ")
        .contains("--consistency-policy ppl");
    if !has_ppl && !said {
        wrong.push(format!(
            "PPL: the array has no log and no bitmap, unsaid: {create}"
        ));
    }

    let mut v = corpus("rocky10-raid5");
    let md = at_mut(&mut v, "storage.md_arrays.1.md");
    assert_eq!(md.get_str("level"), Some("raid5"));
    md.put("raid_disks", 2u64);
    let journal = at_mut(md, "members.2");
    assert_eq!(journal.get_str("device"), Some("vdc2"));
    journal.put("slot", "journal");
    journal.put("state", "journal");
    let (b, create) = plan(&v);
    let has_journal = create
        .replace('=', " ")
        .contains("--write-journal /dev/sds2");
    let mut problems = b.problems.iter();
    if !has_journal && !problems.any(|p| p.to_lowercase().contains("journal")) {
        wrong.push(format!(
            "journal: not made a journal, no problem (problems {:?}): {create}",
            b.problems
        ));
    }
    assert_empty!(wrong);
}

#[test]
fn md_layouts_have_mdadms_names() {
    // autorewritten
    for (level, layout, name) in [
        ("raid5", 2, Some("left-symmetric")),
        ("raid10", 0x102, Some("n2")),
        ("raid10", 0x201, Some("f2")),
        ("raid1", 0, None),
    ] {
        let is = md_layout_name(level, layout);
        assert_eq!(is.as_deref(), name, "{level} {layout:#x}");
    }
}

#[test]
fn a_firmwares_raid_is_refused() {
    // autorewritten
    let mut v = corpus("ubuntu26-raid");
    set(
        &mut v,
        "storage.md_arrays.0.md.metadata_version",
        "external:imsm",
    );
    let b = plan_onto_itself(&v);
    let refused = "md array md0: firmware RAID (metadata external:imsm: Intel Matrix Storage/IMSM or DDF, which the machine's firmware sets up), not a native md array: bko-holt load can't make it, so it can't restore this layout";
    assert_one_is!(b.problems, refused);
}

#[test]
fn a_second_write_journal_is_refused() {
    let v = with_members(&[
        ("vdj2", "journal", "journal"),
        ("vdk2", "journal", "journal"),
    ]);
    let refused =
        "md array md0: the dump gives it 2 write journals (/dev/vdj2, /dev/vdk2); md takes one";
    assert_one_is!(plan_onto_itself(&v).problems, refused);
}
