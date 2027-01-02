//! Which members an array runs without, and what is said of each.

use super::*;
use crate::json::parse;

const UUID: &str = "30313233:34353637:38393a3b:3c3d3e3f";

/// An array of LEVEL with ALL places and md's LAYOUT, whose members s0, s1 ...
/// are in SLOTS.
fn array(level: &str, all: u64, layout: Option<u64>, slots: &[&str]) -> Value {
    let members: Vec<String> = (slots.iter().enumerate())
        .map(|(i, slot)| format!(r#"{{"device": "s{i}", "slot": "{slot}", "state": "x"}}"#))
        .collect();
    // (As sysfs has it: a number in a string.)
    let layout = layout.map_or("null".to_string(), |n| format!("\"{n}\""));
    parse(&format!(
        r#"{{"name": "md127", "md": {{"level": "{level}", "raid_disks": {all}, "layout": {layout}, "name": "host:data", "uuid": "{UUID}", "members": [{}]}}}}"#,
        members.join(", ")
    ))
    .unwrap()
}

/// What is said with the members at GONE not there, and those at MOVED, each
/// with the place that it has now.
fn missing(a: &Value, gone: &[usize], moved: &[(usize, usize)]) -> Option<Vec<Missing>> {
    let mut blank = vec![("other".to_string(), "/dev/other".to_string())];
    blank.extend(gone.iter().map(|i| (format!("s{i}"), format!("/dev/t{i}"))));
    let moved: Vec<(String, usize)> = moved.iter().map(|(i, n)| (format!("s{i}"), *n)).collect();
    runs_without(a, &[], &blank, &moved)
}

/// The nodes that are named, where the array runs.
fn named(a: &Value, gone: &[usize]) -> Option<Vec<String>> {
    let said = missing(a, gone, &[])?.into_iter();
    Some(said.filter_map(|(node, said)| said.map(|_| node)).collect())
}

fn nodes(at: &[usize]) -> Vec<String> {
    at.iter().map(|i| format!("/dev/t{i}")).collect()
}

/// With how many members an array of a level is taken to have failed: the
/// places empty at the dump count too, and a spare or a journal doesn't.
#[test]
fn what_an_array_runs_without() {
    let whole = ["0", "1", "2", "3"];
    for (level, all, slots, gone, runs) in [
        ("raid1", 4, &whole[..], &[0, 1, 2][..], true),
        ("raid1", 4, &whole, &[0, 1, 2, 3], false),
        ("raid4", 4, &whole, &[1], true),
        ("raid4", 4, &whole, &[1, 2], false),
        ("raid5", 4, &whole, &[1], true),
        ("raid5", 4, &whole, &[1, 2], false),
        ("raid6", 4, &whole, &[1, 2], true),
        ("raid6", 4, &whole, &[1, 2, 3], false),
        ("raid0", 4, &whole, &[1], false),
        // Lacking one already, or two.
        ("raid1", 4, &whole[1..], &[0, 1], true),
        ("raid5", 4, &whole[1..], &[1], false),
        ("raid6", 4, &whole[1..], &[1], true),
        ("raid6", 4, &whole[1..], &[1, 2], false),
        ("raid6", 4, &whole[2..], &[1], false),
        // A spare fills no place: a mirror of two without both is gone.
        ("raid1", 2, &["0", "1", "none"], &[0, 1], false),
        ("raid1", 2, &["0", "1", "none"], &[1, 2], true),
        // Nor does a lost one leave a place empty.
        ("raid4", 3, &["0", "1", "2", "none"], &[1, 3], true),
        ("raid5", 3, &["0", "1", "2", "none"], &[1, 3], true),
        ("raid5", 3, &["0", "1", "2", "none", "none"], &[3, 4], true),
        ("raid5", 3, &["0", "1", "2", "none"], &[0, 1, 3], false),
        ("raid5", 3, &["0", "1", "2", "journal"], &[1, 3], true),
        ("raid5", 4, &["1", "2", "3", "none"], &[3], true),
        ("raid6", 4, &["0", "1", "2", "3", "none"], &[0, 1, 4], true),
        ("raid6", 4, &["0", "1", "2", "3", "none"], &[0, 1, 2], false),
        // No place was read: the members count.
        ("raid1", 2, &["", ""], &[0], true),
        ("raid1", 2, &["", ""], &[0, 1], false),
        // Nothing is missing, whatever it lacked.
        ("raid0", 4, &whole, &[], true),
        ("raid5", 4, &whole[2..], &[], true),
    ] {
        let want = runs.then(|| nodes(gone));
        let a = array(level, all, None, slots);
        assert_eq!(named(&a, gone), want, "{level} {all} {slots:?} {gone:?}");
    }
}

/// RAID 10 runs by which places are left, not by how many: LAYOUT says which
/// hold the same.
#[test]
fn raid10_runs_while_each_copy_has_a_place() {
    const NEAR_2: u64 = 0x102;
    const NEAR_3: u64 = 0x103;
    const FAR_2: u64 = 0x201;
    const OFFSET_2: u64 = 0x1_0201;
    for (layout, all, empty, gone, runs) in [
        // Lacking one at the dump: its pair must stay, another may go.
        (NEAR_2, 4, &[0][..], &[1][..], false),
        (NEAR_2, 4, &[0], &[2], true),
        (NEAR_2, 4, &[0], &[3], true),
        (NEAR_2, 4, &[0], &[2, 3], false),
        (NEAR_2, 6, &[0], &[2, 4], true),
        (NEAR_2, 3, &[0], &[1], false),
        (FAR_2, 4, &[0], &[1], false),
        (FAR_2, 4, &[0], &[3], false),
        (FAR_2, 4, &[0], &[2], true),
        (OFFSET_2, 4, &[0], &[1], false),
        (OFFSET_2, 4, &[0], &[2], true),
        (NEAR_3, 6, &[0], &[1], true),
        (NEAR_3, 6, &[0], &[1, 2], false),
        // Whole at the dump.
        (NEAR_2, 4, &[], &[1], true),
        (NEAR_2, 4, &[], &[0, 2], true),
        (NEAR_2, 4, &[], &[0, 1], false),
        // A layout that can't be read, or that md doesn't know: one of
        // those it had, as before.
        (0, 4, &[0], &[1], true),
        (0, 4, &[], &[1], true),
        (0, 4, &[], &[0, 2], false),
        (0x101, 4, &[0], &[1], true),
        (0x10_0102, 4, &[0], &[1], true),
    ] {
        // Each member has the number of its place: s0 in 0, and so on.
        let slots: Vec<String> = (0..all)
            .map(|n| {
                if empty.contains(&n) {
                    "gone".into()
                } else {
                    n.to_string()
                }
            })
            .collect();
        let slots: Vec<&str> = slots.iter().map(String::as_str).collect();
        let mut a = array("raid10", all, Some(layout), &slots);
        let members = a.at_mut(&["md", "members"]).unwrap();
        let members = members.as_array_mut().unwrap();
        members.retain(|m| m.get_str("slot") != Some("gone"));
        let want = runs.then(|| nodes(gone));
        assert_eq!(
            named(&a, gone),
            want,
            "{layout:#x} {all} {empty:?} {gone:?}"
        );
    }
    let a = array("raid10", 4, None, &["1", "2", "3"]);
    assert_eq!(named(&a, &[0]), Some(nodes(&[0])), "no layout");
}

/// Two members have the same place where `mdadm --replace` ran during the
/// dump: load makes the array with the later one, so the other is never there
/// and isn't missing.
#[test]
fn a_member_being_replaced_is_not_missing() {
    for (level, all, slots) in [
        ("raid5", 3, &["0", "1", "2", "0"][..]),
        ("raid1", 2, &["0", "1", "1", "0"]),
        ("raid10", 2, &["0", "1", "1", "0"]),
    ] {
        let a = array(level, all, Some(0x102), slots);
        assert_eq!(named(&a, &[0]), Some(vec![]), "{level}");
        // Its node is in the list all the same: it isn't "not made".
        assert_eq!(missing(&a, &[0], &[]), Some(vec![("/dev/t0".into(), None)]));
        // The one that has its place is gone too: that one is named.
        assert_eq!(named(&a, &[0, 3]), Some(nodes(&[3])), "{level}");
    }
    // Places count, not members: three of three are there, then two, then one.
    let a = array("raid5", 3, None, &["0", "1", "2", "0"]);
    let said = missing(&a, &[0, 1], &[]).unwrap();
    assert_eq!(said[0].1, None);
    let said = said[1].1.as_ref().unwrap();
    assert!(said.contains("with 2 of its 3 devices, but"), "{said}");
    assert_eq!(missing(&a, &[0, 1, 2], &[]), None);
}

/// A spare that md has put in an empty place by the end of the restore.
#[test]
fn a_spare_that_took_a_place_fills_it() {
    let mirror = array("raid1", 2, None, &["0", "1", "none"]);
    assert_eq!(missing(&mirror, &[0, 1], &[]), None);
    let said = missing(&mirror, &[0, 1], &[(2, 0)]).unwrap();
    let text = |i: usize| said[i].1.clone().unwrap();
    assert!(text(0).contains("A spare has taken its place, so md127 (raid1) has one spare fewer"));
    assert!(text(1).contains("with 1 of its 2 devices, but if one more of its disks fails, all"));
    // Lacking one at the dump, and the spare rebuilt since.
    let raid5 = array("raid5", 3, None, &["1", "2", "none"]);
    assert_eq!(missing(&raid5, &[0], &[]), None);
    assert!(missing(&raid5, &[0], &[(2, 0)]).is_some());
    // Only a spare's place now is asked for: what a member had it has.
    assert_eq!(missing(&raid5, &[0], &[(1, 0)]), None);
}

/// What the next failure would do.
#[test]
fn says_when_one_more_failure_loses_the_array() {
    const LESS: &str = "devices, but is less protected if a disk fails.";
    const LOST: &str = "devices, but if one more of its disks fails, all that is on it is lost.";
    const MAY: &str = "devices, but if one more of its disks fails, all that is on it may be lost: that depends on which disk.";
    for (level, layout, all, gone, want) in [
        ("raid1", None, 2, &[0][..], LOST),
        ("raid1", None, 3, &[0], LESS),
        ("raid1", None, 3, &[0, 1], LOST),
        ("raid4", None, 3, &[0], LOST),
        ("raid5", None, 3, &[0], LOST),
        ("raid6", None, 4, &[0], LESS),
        ("raid6", None, 4, &[0, 1], LOST),
        ("raid10", Some(0x102), 2, &[0], LOST),
        ("raid10", Some(0x102), 4, &[0], MAY),
        ("raid10", Some(0x102), 4, &[0, 2], LOST),
        ("raid10", Some(0x103), 6, &[0], LESS),
        ("raid10", None, 4, &[0], MAY),
    ] {
        let slots = ["0", "1", "2", "3", "4", "5"];
        let a = array(level, all as u64, layout, &slots[..all]);
        for (_, said) in missing(&a, gone, &[]).unwrap() {
            let said = said.unwrap();
            assert!(said.contains(want), "{level} {all} {gone:?}: {said}");
        }
    }
}

/// The whole words.  The array goes by its UUID, as the kernel may number it
/// another way on the restored system.
#[test]
fn names_the_array_by_what_stays_the_same() {
    let a = array("raid5", 3, None, &["0", "1", "2", "none", "journal"]);
    for (i, want) in [
        (
            1,
            "/dev/t1 is missing from the md array md127 (host:data, UUID 30313233:34353637:38393a3b:3c3d3e3f): s1 was a member of it when the dump was made, but /dev/t1 doesn't show as one now. md127 (raid5) can run without it, with 2 of its 3 devices, but if one more of its disks fails, all that is on it is lost. A spare of it is still there, and takes an empty place by itself as soon as the array runs on the restored system. To put it back, run mdadm \"$(readlink -f /dev/disk/by-id/md-uuid-30313233:34353637:38393a3b:3c3d3e3f)\" --add DEVICE on the restored system, with the name that /dev/t1 has there for DEVICE; that overwrites what is on it",
        ),
        (
            3,
            "/dev/t3 is missing from the md array md127 (host:data, UUID 30313233:34353637:38393a3b:3c3d3e3f): s3 was a spare of it when the dump was made, but /dev/t3 doesn't show as one now. md127 (raid5) can run without it, but has one spare fewer if a disk fails. To put it back, run mdadm \"$(readlink -f /dev/disk/by-id/md-uuid-30313233:34353637:38393a3b:3c3d3e3f)\" --add DEVICE on the restored system, with the name that /dev/t3 has there for DEVICE; that overwrites what is on it",
        ),
        (
            4,
            "/dev/t4 is missing from the md array md127 (host:data, UUID 30313233:34353637:38393a3b:3c3d3e3f): s4 was its write journal when the dump was made, but /dev/t4 doesn't show as one now. md127 (raid5) may not start by itself without it, or only read-only. To give it a journal again, run on the restored system: (1) mdadm --stop /dev/mdN (2) mdadm --assemble --force /dev/mdN --uuid=30313233:34353637:38393a3b:3c3d3e3f (3) mdadm /dev/mdN --add-journal DEVICE. If the array already runs there, read-only, run only (3). If that system doesn't start, run them on the rescue system, then restart. For /dev/mdN take the array's name there, from /proc/mdstat, the one for which mdadm --detail shows that UUID; if it isn't in that list, leave (1) out and take a name that is free. For DEVICE take the name that /dev/t4 has there; (3) overwrites what is on it",
        ),
    ] {
        let said = missing(&a, &[i], &[]).unwrap();
        assert_eq!(said, [(format!("/dev/t{i}"), Some(want.to_string()))]);
    }

    // No UUID in the dump: no command has the kernel's name for it.
    let bare = a.compact().replace(&format!(r#""{UUID}""#), "null");
    let bare = parse(&bare.replace(r#""host:data""#, "null")).unwrap();
    for (i, want) in [
        (
            1,
            "run mdadm /dev/mdN --add DEVICE on the restored system, with the array's own name there for /dev/mdN (it may not be md127) and the name that /dev/t1 has there for DEVICE;",
        ),
        (
            4,
            "(2) mdadm --assemble --force /dev/mdN MEMBERS (3) mdadm /dev/mdN --add-journal DEVICE.",
        ),
    ] {
        let said = missing(&bare, &[i], &[]).unwrap().remove(0).1.unwrap();
        assert!(said.contains(want), "{said}");
        assert!(
            said.contains("is missing from the md array md127: "),
            "{said}"
        );
    }
}

/// What mdadm is given is the array's own node: 4.4 refuses the by-id link's
/// name ("cannot be set as devname.  Reason: Too long or empty").
#[test]
fn the_command_gives_mdadm_the_node_that_the_link_is_of() {
    let a = array("raid5", 3, None, &["0", "1", "2", "none"]);
    let tools = "readlink() { [ \"$*\" = \"-f $LINK\" ] && echo /dev/md126; }; mdadm() { printf '%s\\n' \"$@\"; }; ";
    for i in [1, 3] {
        let said = missing(&a, &[i], &[]).unwrap().remove(0).1.unwrap();
        let (_, rest) = said.split_once(", run ").unwrap();
        let (command, _) = rest.split_once(" on the restored system").unwrap();
        let sh = std::process::Command::new("sh")
            .args(["-c", &format!("{tools}{command}")])
            .env("LINK", format!("/dev/disk/by-id/md-uuid-{UUID}"))
            .output()
            .unwrap();
        let args = String::from_utf8(sh.stdout).unwrap();
        assert_eq!(args, "/dev/md126\n--add\nDEVICE\n", "{command}");
    }
}

/// One that the kernel had marked faulty, and load left out, isn't missing.
#[test]
fn a_member_left_out_is_not_missing() {
    let a = r#"{"name": "md0", "md": {"level": "raid1", "raid_disks": 2, "members": [
        {"device": "a", "slot": "0", "state": "in_sync"},
        {"device": "b", "slot": "none", "state": "faulty"}]}}"#;
    let a = parse(a).unwrap();
    let out = ["b".to_string()];
    let blank = |dev: &str| [(dev.to_string(), format!("/dev/{dev}"))];
    assert_eq!(runs_without(&a, &out, &blank("b"), &[]), Some(vec![]));
    assert_eq!(runs_without(&a, &out, &blank("a"), &[]), None);
}

/// Without its write journal an array takes no member, so the journal goes back first.
#[test]
fn a_lost_journal_goes_back_before_the_others() {
    const FIRST: &str = ", first give the array a journal again, as said of /dev/t4: without one it takes no other device. Then run mdadm ";
    let a = array("raid5", 3, None, &["0", "1", "2", "none", "journal"]);
    let said = |gone: &[usize], moved: &[(usize, usize)]| -> Vec<String> {
        let all = missing(&a, gone, moved).unwrap().into_iter();
        all.map(|(_, said)| said.unwrap()).collect()
    };
    for (gone, moved) in [(&[1, 3, 4][..], &[][..]), (&[1, 4], &[(3, 1)])] {
        let all = said(gone, moved);
        let (journal, others) = all.split_last().unwrap();
        assert!(
            !others.is_empty() && others.iter().all(|x| x.contains(FIRST)),
            "{all:#?}"
        );
        // The journal's own text is as it is alone.
        assert_eq!(journal, &said(&[4], &[])[0]);
    }
    // It is there, or the array has none: nothing is said of it.
    assert!(!said(&[1, 3], &[]).iter().any(|x| x.contains("journal")));
}

/// A spare that is there takes the place by itself.
#[test]
fn a_spare_that_is_there_takes_the_place() {
    const ONE: &str = " A spare of it is still there, and takes an empty place by itself as soon as the array runs on the restored system. To put it back, ";
    const TWO: &str = " 2 spares of it are still there, and take the empty places by themselves as soon as the array runs on the restored system. To put it back, ";
    let slots = ["0", "1", "2", "3", "none", "none", "journal"];
    let a = array("raid6", 4, None, &slots);
    // The text of the first at GONE.
    let said = |gone: &[usize], moved: &[(usize, usize)]| {
        let said = missing(&a, gone, moved).unwrap().remove(0);
        said.1.unwrap()
    };
    assert!(said(&[1], &[]).contains(TWO));
    assert!(said(&[1, 4], &[]).contains(ONE));
    // One is in a place already, and the other isn't.
    assert!(said(&[1, 2], &[(4, 2)]).contains(ONE));
    // None is there, or the array has lost no place.  The journal is no spare.
    for (gone, moved) in [
        (&[1, 4, 5][..], &[][..]),
        (&[4], &[]),
        (&[1, 2], &[(4, 1), (5, 2)]),
    ] {
        let text = said(gone, moved);
        assert!(!text.contains("still there"), "{text}");
    }
    // The array can't be written to without its journal, so md doesn't use a spare either.
    let text = said(&[1, 4, 6], &[]);
    let want = "takes an empty place by itself once the array has a journal again. To put it back, first give";
    assert!(text.contains(want), "{text}");
}
