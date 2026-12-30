//! Tests of commands/md.rs.

use super::{
    add_disk_like, at_mut, built_pairs, corpus_dump, corpus_value, every_command,
    partition_content, text, told, without_label_hostid, zfsmirror_built,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;

/// A hot spare is one of the devices `mdadm --create` is given, so it must
/// be counted (--spare-devices): mdadm otherwise refuses ("You have listed
/// more devices (5) than are in the array(4)!"), after the partition stage
/// has wiped the disks.
#[test]
fn md_create_counts_a_hot_spare() {
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    at_mut(md, &["slaves"])
        .as_array_mut()
        .unwrap()
        .push("vde2".into());
    at_mut(md, &["md", "members"]).as_array_mut().unwrap().push(
        crate::json::parse(r#"{"device": "vde2", "slot": "none", "state": "spare"}"#).unwrap(),
    );
    let b = zfsmirror_built(
        &v.compact(),
        &[
            ("vda", "vda"),
            ("vdb", "vdb"),
            ("vdc", "vdc"),
            ("vdd", "vdd"),
            ("vde", "vde"),
        ],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let a = &b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| {
            c.argv
                .starts_with(&["mdadm".to_string(), "--create".to_string()])
        })
        .expect("an mdadm --create")
        .argv;
    let count = |k: &str| {
        a.iter()
            .find_map(|x| x.strip_prefix(k))
            .map_or(0, |n| n.parse::<usize>().unwrap())
    };
    let (raid, spare) = (count("--raid-devices="), count("--spare-devices="));
    // After "mdadm --create NODE": the options, then the devices.
    let devices: Vec<&String> = a[3..].iter().filter(|x| !x.starts_with("--")).collect();
    assert!(
        devices.iter().any(|d| *d == "/dev/vde2"),
        "the spare: {a:?}"
    );
    assert_eq!(
        devices.len(),
        raid + spare,
        "mdadm is given {} devices for --raid-devices={raid} and --spare-devices={spare}: {a:?}",
        devices.len()
    );
    assert_eq!((raid, spare), (4, 1), "{a:?}");
}

/// r2fields-2: a RAID1 member the source had write-mostly or failfast
/// (members[].state) gets that flag again, and it alone: mdadm's
/// --write-mostly and --failfast hold for every device named after them.
#[test]
#[ignore = "r2fields-2: md members lose write-mostly and failfast"]
fn audit_r2fields2_md_members_keep_write_mostly_and_failfast() {
    let mut lost = Vec::new();
    for (flag, state) in [
        ("writemostly", "in_sync,write_mostly"),
        ("failfast", "in_sync,failfast"),
    ] {
        let mut v = corpus_dump("fedora44-raid");
        let member = v
            .at_mut(&["storage", "md_arrays", "0", "md", "members", "1"])
            .unwrap();
        assert_eq!(member.get_str("device"), Some("vdb2"), "the corpus changed");
        member.put("state", state);
        let b = built_pairs(&v.compact(), &[("vda", "sdq"), ("vdb", "sdr")]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let steps = every_command(&b);
        let create = steps
            .lines()
            .find(|l| l.starts_with("mdadm --create ") && l.contains("/dev/sdr2"))
            .unwrap_or_else(|| panic!("no array of sdr2: {steps}"));
        let words: Vec<&str> = create.split_whitespace().collect();
        let at = |w: &str| words.iter().position(|x| *x == w);
        let option = if flag == "writemostly" {
            "--write-mostly"
        } else {
            "--failfast"
        };
        // On the create line, between the other member and this one; or
        // written to the member's md state afterwards.
        let on_create = matches!(
            (at("/dev/sdq2"), at(option), at("/dev/sdr2")),
            (Some(other), Some(o), Some(this)) if other < o && o < this
        );
        let afterwards = steps
            .lines()
            .any(|l| !l.starts_with("mdadm --create ") && l.contains(flag) && l.contains("sdr2"));
        let said = told(&b, |m| {
            m.contains(option.trim_start_matches('-'))
                || state.split(',').any(|s| s != "in_sync" && m.contains(s))
        });
        if !(on_create || afterwards || said) {
            lost.push(format!("{state}: {create}; notes {:?}", b.notes));
        }
    }
    assert!(
        lost.is_empty(),
        "the member's flag is dropped, unsaid: {lost:#?}"
    );
}

/// r2fields-5: a RAID5 kept consistent by a partial parity log
/// (--consistency-policy=ppl) or by a write journal is made so again, or
/// load says it can't be.  A journal appended as one more device is neither:
/// mdadm refuses it once the disks are partitioned.
#[test]
#[ignore = "r2fields-5: an md array loses its ppl or write journal"]
fn audit_r2fields5_md_keeps_its_ppl_and_write_journal() {
    let pairs = [("vda", "sdq"), ("vdb", "sdr"), ("vdc", "sds")];
    let raid5 = |b: &Built| {
        every_command(b)
            .lines()
            .find(|l| l.starts_with("mdadm --create ") && l.contains("--level=raid5"))
            .map(str::to_string)
            .unwrap_or_else(|| panic!("no raid5: {}", every_command(b)))
    };
    let mut wrong = Vec::new();

    let mut v = corpus_dump("rocky10-raid5");
    for p in ["vda2", "vdb2", "vdc2"] {
        let c = partition_content(&mut v, p);
        c.put("ppl", true);
        c.put("write_intent_bitmap", false);
    }
    let b = built_pairs(&v.compact(), &pairs);
    let create = raid5(&b);
    let ppl = ["--consistency-policy=ppl", "--consistency-policy ppl"];
    let said = told(&b, |m| {
        m.to_lowercase()
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|w| w == "ppl" || w == "consistency")
    });
    if !ppl.iter().any(|x| create.contains(x)) && !said {
        wrong.push(format!(
            "PPL: the array has no log and no bitmap, unsaid: {create}"
        ));
    }

    let mut v = corpus_dump("rocky10-raid5");
    let md = v.at_mut(&["storage", "md_arrays", "1", "md"]).unwrap();
    assert_eq!(md.get_str("level"), Some("raid5"), "the corpus changed");
    md.put("raid_disks", 2u64);
    let journal = md.at_mut(&["members", "2"]).unwrap();
    assert_eq!(
        journal.get_str("device"),
        Some("vdc2"),
        "the corpus changed"
    );
    journal.put("slot", "journal");
    journal.put("state", "journal");
    let b = built_pairs(&v.compact(), &pairs);
    let create = raid5(&b);
    let journalled = ["--write-journal /dev/sds2", "--write-journal=/dev/sds2"];
    if !journalled.iter().any(|x| create.contains(x))
        && !b
            .problems
            .iter()
            .any(|p| p.to_lowercase().contains("journal"))
    {
        wrong.push(format!(
            "journal: not made a journal, no problem (problems {:?}): {create}",
            b.problems
        ));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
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
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    at_mut(md, &["slaves"])
        .as_array_mut()
        .unwrap()
        .push("vde2".into());
    *at_mut(md, &["md", "members", "0", "state"]) = "in_sync,want_replacement".into();
    at_mut(md, &["md", "members"]).as_array_mut().unwrap().push(
        crate::json::parse(r#"{"device": "vde2", "slot": "0", "state": "spare,replacement"}"#)
            .unwrap(),
    );
    let b = zfsmirror_built(
        &v.compact(),
        &[
            ("vda", "vda"),
            ("vdb", "vdb"),
            ("vdc", "vdc"),
            ("vdd", "vdd"),
            ("vde", "vde"),
        ],
    );
    let create = &b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| {
            c.argv
                .starts_with(&["mdadm".to_string(), "--create".to_string()])
        })
        .expect("an mdadm --create")
        .argv;
    let open = text(b.stage(Stage::Open));
    let left_out: Vec<&str> = ["/dev/vda2", "/dev/vde2"]
        .into_iter()
        .filter(|d| !create.iter().any(|a| a == d))
        .collect();
    assert!(
        open.contains("mdadm --assemble") && left_out.iter().all(|d| open.contains(d)),
        "{open}"
    );
    let said = |d: &str| {
        let n = &d["/dev/".len()..];
        b.problems.iter().chain(&b.notes).any(|p| p.contains(n))
    };
    assert!(
        left_out.iter().all(|d| said(d)),
        "left out of the array, unsaid: {left_out:?}: {create:?}"
    );
}

/// cmds-1, the members md_create_counts_a_hot_spare leaves out: a RAID5
/// write journal (sysfs slot `journal`) is given with --write-journal, not
/// counted as a raid or spare device, and is assembled with the rest; a
/// member the kernel marked faulty and took out of its slot (slot `none`)
/// is left out of both, with a note.
#[test]
fn md_create_gives_a_journal_and_leaves_out_a_faulty_member() {
    let mut v = corpus_value("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    add_disk_like(&mut v, "vdd", "vdf");
    let md = at_mut(&mut v, &["storage", "md_arrays", "0"]);
    let slaves = at_mut(md, &["slaves"]).as_array_mut().unwrap();
    slaves.push("vde2".into());
    slaves.push("vdf2".into());
    *at_mut(md, &["md", "level"]) = "raid5".into();
    *at_mut(md, &["md", "layout"]) = "2".into();
    let members = at_mut(md, &["md", "members"]).as_array_mut().unwrap();
    members.push(
        crate::json::parse(r#"{"device": "vde2", "slot": "journal", "state": "journal"}"#).unwrap(),
    );
    members.push(
        crate::json::parse(r#"{"device": "vdf2", "slot": "none", "state": "faulty"}"#).unwrap(),
    );
    let b = zfsmirror_built(
        &v.compact(),
        &[
            ("vda", "vda"),
            ("vdb", "vdb"),
            ("vdc", "vdc"),
            ("vdd", "vdd"),
            ("vde", "vde"),
            ("vdf", "vdf"),
        ],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let a = &b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| {
            c.argv
                .starts_with(&["mdadm".to_string(), "--create".to_string()])
        })
        .expect("an mdadm --create")
        .argv;
    assert!(a.contains(&"--raid-devices=4".to_string()), "{a:?}");
    assert!(
        a.contains(&"--write-journal=/dev/vde2".to_string()),
        "{a:?}"
    );
    assert!(!a.iter().any(|x| x.starts_with("--spare-devices")), "{a:?}");
    let devices: Vec<&String> = a[3..].iter().filter(|x| !x.starts_with("--")).collect();
    assert_eq!(
        devices,
        ["/dev/vda2", "/dev/vdb2", "/dev/vdc2", "/dev/vdd2"],
        "{a:?}"
    );
    assert!(!a.iter().any(|x| x.contains("vdf2")), "{a:?}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("vdf2") && n.contains("faulty")),
        "{:?}",
        b.notes
    );
    // open assembles the journal with the members, not the faulty one.
    let all = text(b.stage(Stage::Open));
    let assemble = all
        .lines()
        .find(|l| l.contains("mdadm --assemble"))
        .expect("open's mdadm --assemble");
    assert!(assemble.contains("/dev/vde2"), "{assemble}");
    assert!(!assemble.contains("/dev/vdf2"), "{assemble}");
}

/// cmds-2: the single disk after a mirror is a `zpool add -f` right after
/// the create, by the pool's name here; under the source's ashift (the
/// pool's own property 0, the labels' 12) both run inside the one script
/// that sets zfs_vdev_min_auto_ashift, so that the added vdev gets it too.
/// A disk before the mirror needs no add.
#[test]
fn a_disk_after_a_mirror_is_added_after_the_create() {
    let disk = |d: &str| {
        format!(r#""/dev/{d}3": {{"name": "/dev/{d}3", "vdev_type": "disk", "path": "/dev/{d}3"}}"#)
    };
    let mirror = format!(
        r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{}, {}}}}}"#,
        disk("vda"),
        disk("vdb")
    );
    let build_as = |root: String, auto_ashift: bool, hostid: bool| {
        let mut v = corpus_value("proxmox9-mirror");
        if !hostid {
            without_label_hostid(&mut v);
        }
        add_disk_like(&mut v, "vdb", "vdc");
        let pool = at_mut(&mut v, &["storage", "zfs", "tools", "imported_pools", "0"]);
        *at_mut(pool, &["vdevs", "vdevs", "rpool", "vdevs"]) =
            crate::json::parse(&format!("{{{root}}}")).unwrap();
        if auto_ashift {
            if let Value::Obj(o) = at_mut(pool, &["local_properties"]) {
                o.retain(|(k, _)| k != "ashift");
            }
            *at_mut(pool, &["properties", "ashift"]) = "0".into();
        }
        let b = zfsmirror_built(
            &v.compact(),
            &[("vda", "vda"), ("vdb", "vdb"), ("vdc", "vdc")],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        b
    };
    let build = |root: String, auto_ashift: bool| build_as(root, auto_ashift, false);
    // Plain: the create, then the add.
    let b = build(format!("{mirror}, {}", disk("vdc")), false);
    let a = b.stage(Stage::Assemble);
    let create = a
        .iter()
        .position(|c| c.argv.starts_with(&["zpool".to_string(), "create".into()]))
        .expect("zpool create");
    assert!(
        a[create].argv.ends_with(&[
            "rpool".into(),
            "mirror".into(),
            "/dev/vda3".into(),
            "/dev/vdb3".into()
        ]),
        "{:?}",
        a[create].argv
    );
    assert_eq!(
        a[create + 1].argv,
        ["zpool", "add", "-f", "rpool", "/dev/vdc3"]
    );
    // Under the labels' ashift: both in the script.
    let b = build(format!("{mirror}, {}", disk("vdc")), true);
    let script = text(b.stage(Stage::Assemble));
    let line = script
        .lines()
        .find(|l| l.contains("zfs_vdev_min_auto_ashift"))
        .expect("the ashift script");
    assert!(
        line.contains("mirror /dev/vda3 /dev/vdb3 && zpool add -f rpool /dev/vdc3; s=$?"),
        "{line}"
    );
    // Under the labels' hostid too (F6): the create and the add in one
    // group inside `under_hostid`'s script, so that the added vdev's label
    // carries the source's hostid too and neither holds the lock's file
    // open (`9>&-`).
    let b = build_as(format!("{mirror}, {}", disk("vdc")), true, true);
    let script = text(b.stage(Stage::Assemble));
    let line = script
        .lines()
        .find(|l| l.contains("spl_hostid") && l.contains("zpool create"))
        .expect("the hostid script");
    assert!(
        line.contains("mirror /dev/vda3 /dev/vdb3 && zpool add -f rpool /dev/vdc3; } 9>&-; s=$?"),
        "{line}"
    );
    assert!(line.contains("zfs_vdev_min_auto_ashift"), "{line}");
    assert!(
        !b.stage(Stage::Assemble)
            .iter()
            .any(|c| c.argv.starts_with(&["zpool".to_string(), "add".into()])),
        "{script}"
    );
    // The disk first: one create, no add.
    let b = build(format!("{}, {mirror}", disk("vdc")), false);
    assert!(
        !b.stage(Stage::Assemble)
            .iter()
            .any(|c| c.argv.starts_with(&["zpool".to_string(), "add".into()])),
        "{}",
        text(b.stage(Stage::Assemble))
    );
}
