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

/// The whole command, word for word.
#[test]
fn md_create_is_told_all_that_the_superblock_says() {
    let b = plan_onto_itself(&with_members(&[]));
    let create = step_of(&b, Stage::Assemble, &["mdadm", "--create"]);
    assert_eq!(
        create.argv.join(" "),
        "mdadm --create /dev/md/0 --run --assume-clean --metadata=1.2 --level=raid10 --raid-devices=4 --chunk=512K --layout=n2 --uuid=bc000000:00004000:80000000:00000004 --homehost=ubuntu-server --name=0 --data-offset=9216K --bitmap=none /dev/vda2 /dev/vdb2 /dev/vdc2 /dev/vdd2"
    );
}

/// mdadm makes an array of one device only with --force.
#[test]
fn a_mirror_of_one_disk_is_made_with_force() {
    // autorewritten
    let mut v = corpus("ubuntu26-raid");
    let array = at_mut(&mut v, "storage.md_arrays.0");
    for one in ["slaves", "md.members"] {
        at_mut(array, one).as_array_mut().unwrap().truncate(1);
    }
    set(array, "md.level", "raid1");
    set(array, "md.raid_disks", 1u64);
    set(
        partition_content(&mut v, "vda2"),
        "write_intent_bitmap",
        true,
    );
    let b = plan_onto_itself(&v);
    let create = step_of(&b, Stage::Assemble, &["mdadm", "--create"]);
    assert_eq!(
        create.argv.join(" "),
        "mdadm --create /dev/md/0 --run --assume-clean --metadata=1.2 --level=raid1 --force --raid-devices=1 --uuid=bc000000:00004000:80000000:00000004 --homehost=ubuntu-server --name=0 --data-offset=9216K --bitmap=internal /dev/vda2"
    );
}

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

/// The plan of V, a rocky10-raid5, and the options that its RAID5 is made with.
fn made_raid5(v: &Value) -> (Built, String) {
    // autorewritten
    let targets = [("vda", "sdq"), ("vdb", "sdr"), ("vdc", "sds")];
    let b = built_on(v, &targets, &[]);
    let commands = every_command(&b);
    let is_raid5 = |l: &&str| l.starts_with("mdadm --create ") && l.contains("--level=raid5");
    let create = commands.lines().find(is_raid5).unwrap().to_string();
    (b, create)
}

/// r2fields-5: a RAID5 kept consistent by a partial parity log
/// (--consistency-policy=ppl) is made so again, or load says it can't be.
#[test]
#[ignore = "r2fields-5: an md array loses its ppl"]
fn audit_r2fields5_md_keeps_its_ppl() {
    // autorewritten
    let mut v = corpus("rocky10-raid5");
    for partition in ["vda2", "vdb2", "vdc2"] {
        let content = partition_content(&mut v, partition);
        content.put("ppl", true);
        content.put("write_intent_bitmap", false);
    }
    let (b, create) = made_raid5(&v);
    let said = told(&b, |m| {
        let m = m.to_lowercase();
        let mut words = m.split(|c: char| !c.is_ascii_alphanumeric());
        words.any(|w| w == "ppl" || w == "consistency")
    });
    let has_ppl = create
        .replace('=', " ")
        .contains("--consistency-policy ppl");
    assert!(
        has_ppl || said,
        "the array has no log and no bitmap, unsaid: {create}"
    );
}

/// r2fields-5: a RAID5 with a write journal is made so again.  Appended as one
/// more device it is none: mdadm refuses it once the disks are partitioned.
#[test]
fn audit_r2fields5_md_keeps_its_write_journal() {
    // autorewritten
    let mut v = corpus("rocky10-raid5");
    let md = at_mut(&mut v, "storage.md_arrays.1.md");
    assert_eq!(md.get_str("level"), Some("raid5"));
    md.put("raid_disks", 2u64);
    let journal = at_mut(md, "members.2");
    assert_eq!(journal.get_str("device"), Some("vdc2"));
    journal.put("slot", "journal");
    journal.put("state", "journal");
    let (b, create) = made_raid5(&v);
    assert_empty!(b.problems);
    assert_has!(create, " --write-journal=/dev/sds2 ");
    assert!(create.ends_with(" /dev/sdq2 /dev/sdr2"), "{create}");
}

#[test]
fn md_layouts_have_mdadms_names() {
    // autorewritten
    for (level, layout, name) in [
        ("raid5", 0, Some("left-asymmetric")),
        ("raid5", 1, Some("right-asymmetric")),
        ("raid5", 2, Some("left-symmetric")),
        ("raid5", 3, Some("right-symmetric")),
        ("raid4", 4, Some("parity-first")),
        ("raid4", 5, Some("parity-last")),
        ("raid10", 0x102, Some("n2")),
        ("raid10", 0x201, Some("f2")),
        ("raid10", 0x10201, Some("o2")),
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

/// The partition stage leaves what is between the ends of the members, so an
/// array with parity is made with a resync due, which goes on after a restart,
/// and the plan says so.  Without --force mdadm makes a RAID4 or RAID5 with a
/// spare, and with it, it makes no RAID6 with one member missing: of that it
/// rebuilds a member.  With as many missing as there is parity, there is none to
/// compute, and the array is made as clean.
#[test]
fn parity_is_computed_anew() {
    let more = ["vde2", "vdf2", "vdg2"];
    for (level, disks, missing, clean, force, said) in [
        ("raid4", 5usize, 0, false, true, true),
        ("raid5", 4, 0, false, true, true),
        ("raid5", 5, 0, false, true, true),
        ("raid4", 5, 1, true, false, false),
        ("raid5", 5, 1, true, false, false),
        ("raid6", 7, 0, false, false, true),
        ("raid6", 7, 1, false, false, true),
        ("raid6", 7, 2, true, false, false),
        ("raid10", 5, 0, true, false, false),
        ("raid1", 5, 0, true, false, false),
        ("raid0", 5, 0, true, false, false),
    ] {
        let case = format!("{level} of {disks}, {missing} missing");
        let there = disks - missing;
        let slots: Vec<String> = (4..there).map(|i| i.to_string()).collect();
        let members = more.iter().zip(&slots);
        let members: Vec<_> = members.map(|(m, i)| (*m, i.as_str(), "in_sync")).collect();
        let mut v = with_members(&members);
        let md = at_mut(&mut v, "storage.md_arrays.0.md");
        set(md, "level", level);
        set(md, "layout", if level == "raid10" { "258" } else { "0" });
        set(md, "raid_disks", disks as u64);
        let b = plan_onto_itself(&v);
        assert_empty!(b.problems, "{case}");
        let (options, devices) = create_of(&b);
        let has = |option: &str| options.contains(&option);
        assert_eq!(has("--assume-clean"), clean, "{case}: {options:?}");
        assert_eq!(has("--force"), force, "{case}: {options:?}");
        assert_eq!(devices.len(), disks, "{case}");
        let is_missing = devices.iter().filter(|d| **d == "missing").count();
        assert_eq!(is_missing, missing, "{case}");
        let does = if missing == 0 {
            "its disks may hold old data, so md computes its parity anew in the background, during the restore and after a restart; until that is done (see /proc/mdstat), a disk that fails can cost data"
        } else {
            "one of its members is missing, and its disks may hold old data, so md rebuilds another member from the rest in the background, during the restore and after a restart; until that is done (see /proc/mdstat), the array can't lose a disk"
        };
        let note = format!("md array md0 ({level}): {does}");
        let notes = b.notes.iter().filter(|n| n.contains("/proc/mdstat"));
        assert_eq!(
            notes.collect::<Vec<_>>(),
            Vec::from_iter(said.then_some(&note)),
            "{case}"
        );
        // mdadm: "layout not meaningful for raid4 arrays".
        let has_layout = options.iter().any(|o| o.starts_with("--layout="));
        let takes_one = matches!(level, "raid5" | "raid6" | "raid10");
        assert_eq!(has_layout, takes_one, "{case}: {options:?}");
    }
}

/// mdadm counts a write journal as a device before the slots, and so overlooks
/// that the last one is missing: an array with no parity to compute is said to
/// be clean, and a RAID6 with one missing there is refused before the wipe.
#[test]
fn a_write_journal_and_a_missing_member() {
    for (level, disks, missing, clean, refused) in [
        ("raid5", 4usize, None, false, false),
        ("raid5", 5, Some(4), true, false),
        ("raid5", 4, Some(1), true, false),
        ("raid6", 6, Some(4), true, false), // and the last
        ("raid6", 5, Some(4), false, true),
        ("raid6", 4, Some(1), false, false),
        ("raid6", 4, None, false, false),
    ] {
        let case = format!("{level} of {disks}, {missing:?} missing");
        let mut v = with_members(&[("vdj2", "journal", "journal")]);
        let md = at_mut(&mut v, "storage.md_arrays.0.md");
        set(md, "level", level);
        set(md, "layout", "2");
        set(md, "raid_disks", disks as u64);
        if let Some(slot) = missing.filter(|slot| *slot < 4) {
            // (As one that is out of the array, and left out.)
            set(md, &format!("members.{slot}.slot"), "none");
            set(md, &format!("members.{slot}.state"), "faulty");
        }
        let b = plan_onto_itself(&v);
        let (options, devices) = create_of(&b);
        assert!(options.contains(&"--write-journal=/dev/vdj2"), "{case}");
        let has = options.contains(&"--assume-clean");
        assert_eq!(has, clean, "{case}: {options:?}");
        assert_eq!(devices.contains(&"missing"), missing.is_some(), "{case}");
        let why = format!(
            "md array md0: it is a RAID6 with a write journal, and the member in its last slot ({}) is missing: mdadm can't make such an array; on the source, add a disk in its place and let md rebuild it, then dump and back up again",
            disks - 1
        );
        let want = Vec::from_iter(refused.then_some(why));
        assert_eq!(b.problems, want, "{case}");
    }
}
