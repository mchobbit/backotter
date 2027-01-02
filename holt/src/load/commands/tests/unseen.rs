//! Tests of load/unseen.rs: volume groups that no device of the dump shows,
//! and those that LVM won't make or activate.  And of the containers that load
//! makes nothing on (load/rawvol.rs `closed_leaf_note`).

use super::{
    add_disk_like, at_mut, built_from, built_on, corpus, data_luks, every_command, json, lv_mut,
    partition_content, set, swapped, unset,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;
use crate::load::layout::sample;
use crate::probe::lvm::sample::thin_vg;

/// `sample::second_group`'s two LVs, for --accept-empty.
const DEBVG_EMPTY: &[&str] = &[
    "--accept-empty",
    "debvg/swap",
    "--accept-empty",
    "debvg/boot",
];
const SWAP: &str = "/dev/mapper/debvg-swap";
const BOOT: &str = "/dev/mapper/debvg-boot";

/// What PLAN's assemble makes: each `SOURCE NODE`, sorted.
fn made(plan: &Built) -> Vec<String> {
    let all = plan.made.iter().map(|(src, node)| format!("{src} {node}"));
    let mut all: Vec<String> = all.collect();
    all.sort();
    all
}

/// The words of its assemble stage, and what each writes.
fn assemble(plan: &Built) -> Vec<(Vec<String>, Option<String>)> {
    let steps = plan.stage(Stage::Assemble).iter();
    steps.map(|c| (c.argv.clone(), c.stdin.clone())).collect()
}

/// `sample::second_group`, none of its LVs active, to change.
fn inactive() -> Value {
    json(&sample::second_group(false))
}

const DEBVG: &str = "storage.lvm.volume_groups.0";

/// `inactive` with no volume in the group.
fn bare() -> Value {
    let mut v = inactive();
    set(&mut v, &format!("{DEBVG}.logical_volumes"), json("[]"));
    v
}

/// The same commands as of the group active, and then the clearing that the
/// plan promises, by the new group's nodes.
#[test]
fn a_group_with_no_volume_active_at_the_dump_is_made() {
    let off = built_from(&inactive(), DEBVG_EMPTY);
    assert_empty!(off.problems);
    assert_eq!(
        made(&off),
        [format!("debvg/boot {BOOT}"), format!("debvg/swap {SWAP}")]
    );
    let on = built_from(&sample::second_group(true), &[]);
    assert_eq!(made(&on), [format!("dm-0 {SWAP}"), format!("dm-1 {BOOT}")]);
    for plan in [&on, &off] {
        let mut undone: Vec<&String> = plan.undo.iter().flat_map(|u| &u.nodes).collect();
        undone.sort();
        assert_eq!(undone, [BOOT, SWAP]);
    }

    let (on, off) = (assemble(&on), assemble(&off));
    let (same, clearing) = off.split_at(on.len());
    assert_eq!(on, same);
    assert_eq!(same.last().unwrap().0[0], "vgchange");
    let words = clearing.iter().flat_map(|(argv, _)| argv);
    let nodes = words.flat_map(|w| w.split([' ', '=', ')']));
    let nodes = nodes.filter(|w| w.starts_with("/dev/") && *w != "/dev/zero");
    let nodes: std::collections::BTreeSet<&str> = nodes.collect();
    assert_eq!(nodes.into_iter().collect::<Vec<_>>(), [BOOT, SWAP]);
}

#[test]
fn inactive_volumes_are_still_refused_without_accept_empty() {
    let problems = built_from(&inactive(), &[]).problems;
    for lv in ["debvg/swap", "debvg/boot"] {
        let of = |p: &&String| p.contains(lv) && p.contains("--accept-empty");
        assert_eq!(problems.iter().filter(of).count(), 1, "{problems:#?}");
    }
}

/// One volume with a device shows that assemble has the group to make, as it
/// did before: nothing is added.
#[test]
fn a_partly_active_group_shows_by_its_active_volumes() {
    let mut v = json(&sample::second_group(true));
    let devices = at_mut(&mut v, "storage.dm_devices").as_array_mut();
    devices
        .unwrap()
        .retain(|d| d.get_str("name") == Some("dm-0"));
    let plan = built_from(&v, &["--accept-empty", "debvg/boot"]);
    assert_empty!(plan.problems);
    assert_eq!(made(&plan), [format!("dm-0 {SWAP}")]);
    assert_empty!(plan.bare_groups);
}

/// Each thin LV, but no snapshot that the restore stage makes; the pool where
/// it has none; never the pool's hidden parts.
#[test]
fn a_thin_pool_with_no_volume_active_at_the_dump_is_made() {
    let nodes = |vg: &Value, args: &[&str]| -> Vec<String> {
        let mut v = inactive();
        set(&mut v, DEBVG, vg.clone());
        let mut nodes: Vec<String> = built_from(&v, args)
            .made
            .into_iter()
            .map(|(_, node)| node)
            .collect();
        nodes.sort();
        nodes
    };
    let of = |lvs: &[&str]| -> Vec<String> {
        let lvs = lvs.iter();
        lvs.map(|lv| format!("/dev/mapper/vos--root-{lv}"))
            .collect()
    };
    let mut vg = thin_vg();
    set(&mut vg, "physical_volumes.0.device", "vda2");
    assert_eq!(nodes(&vg, &[]), of(&["init", "root--a", "root--b"]));

    let mut snapshot = vg.clone();
    set(
        lv_mut(&mut snapshot, "root-b"),
        "segments.0.origin",
        "root-a",
    );
    assert_eq!(nodes(&snapshot, &[]), of(&["init", "root--a"]));
    let empty = ["--accept-empty", "vos-root/root-b"];
    assert_eq!(
        nodes(&snapshot, &empty),
        of(&["init", "root--a", "root--b"])
    );

    let lvs = at_mut(&mut vg, "logical_volumes").as_array_mut().unwrap();
    lvs.retain(|lv| !matches!(lv.get_str("name"), Some("root-a" | "root-b")));
    assert_eq!(nodes(&vg, &[]), of(&["init", "root"]));
}

/// LVM lists an unused cache pool as visible, and gives it no node.
#[test]
fn an_unused_cache_pool_isnt_looked_for() {
    let mut v = inactive();
    let boot = lv_mut(at_mut(&mut v, DEBVG), "boot");
    set(boot, "segments.0.type", "cache-pool");
    assert_eq!(
        made(&built_from(&v, DEBVG_EMPTY)),
        [format!("debvg/swap {SWAP}")]
    );
}

/// On vda1 and vda2: one pvcreate for each, then one vgcfgrestore.
#[test]
fn an_inactive_group_on_two_physical_volumes_is_made() {
    let mut v = inactive();
    let fstab = at_mut(&mut v, "storage.fstab").as_array_mut().unwrap();
    fstab.retain(|line| line.get_str("file") != Some("/boot"));
    let first = json(
        r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000021"}"#,
    );
    *partition_content(&mut v, "vda1") = first;
    let pv = json(
        r#"{"name": "pv1", "id": "bkoLVM-0000-0000-0000-0000-0000-000021", "device_hint": "/dev/vda1",
            "dev_size_bytes": 1000341504, "pe_start_bytes": 1048576, "pe_count": 238, "status": ["ALLOCATABLE"], "device": "vda1"}"#,
    );
    let pvs = at_mut(&mut v, &format!("{DEBVG}.physical_volumes"));
    pvs.as_array_mut().unwrap().push(pv);
    let plan = built_from(&v, DEBVG_EMPTY);
    assert_empty!(plan.problems);
    assert_eq!(made(&plan).len(), 2);
    let steps: Vec<String> = assemble(&plan).iter().map(|(a, _)| a.join(" ")).collect();
    assert_eq!(
        steps.iter().filter(|c| c.starts_with("pvcreate ")).count(),
        2
    );
    let both = "vgcfgrestore --devicesfile  --devices /dev/vdb2,/dev/vdb1 ";
    assert_has!(steps, both);

    // The same with no volume: both are looked at.
    set(&mut v, &format!("{DEBVG}.logical_volumes"), json("[]"));
    let plan = built_from(&v, &[]);
    let shown = format!("{:?}", plan.bare_groups_alone());
    assert_has!(shown, "/dev/vdb1");
    assert_has!(shown, "/dev/vdb2");
}

/// The group is made in the container once that is open.
#[test]
fn an_inactive_group_inside_luks_is_made() {
    let fstab = r#",
      {"spec": "/dev/mapper/data", "file": "/srv", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": "dm-0"}"#;
    let mut v = json(&swapped(&data_luks("", None, &["luks"]), fstab, ""));
    let mut group = at_mut(&mut inactive(), DEBVG).clone();
    set(&mut group, "physical_volumes.0.device", "dm-0");
    set(&mut group, "physical_volumes.0.pe_count", 472u64);
    set(&mut v, "storage.lvm.volume_groups", Value::Arr(vec![group]));
    let pv = json(
        r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000011"}"#,
    );
    set(&mut v, "storage.dm_devices.0.content", pv);
    let plan = built_from(&v, DEBVG_EMPTY);
    assert_empty!(plan.problems);
    let want = [
        format!("debvg/boot {BOOT}"),
        format!("debvg/swap {SWAP}"),
        "dm-0 /dev/mapper/data".to_string(),
    ];
    assert_eq!(made(&plan), want);
    assert_order!(
        every_command(&plan),
        ["cryptsetup open", "pvcreate ", "vgcfgrestore ", "vgchange "]
    );
    // (The container's own node shows that assemble ran.)
    set(
        &mut v,
        "storage.lvm.volume_groups.0.logical_volumes",
        json("[]"),
    );
    let plan = built_from(&v, &[]);
    assert_eq!(plan.bare_groups.len(), 1);
    assert_empty!(plan.bare_groups_alone());
}

#[test]
fn a_group_with_no_volume_at_all_is_made() {
    let plan = built_from(&bare(), &[]);
    assert_empty!(plan.problems);
    assert_empty!(plan.made);
    let alone = plan.bare_groups_alone();
    assert_eq!(alone.len(), 1);
    assert_eq!(alone[0].name, "debvg");
    let steps = every_command(&plan);
    assert_order!(steps, ["pvcreate ", "vgcfgrestore ", "vgchange "]);
}

// The groups that LVM won't make or activate.

/// vda2 with its size, which the sample lacks.
fn sized(v: &mut Value) {
    set(
        v,
        "storage.disks.0.partitions.1.size_bytes",
        1_999_634_432u64,
    );
}

fn exported(v: &mut Value) {
    let status = vec!["EXPORTED", "RESIZEABLE", "READ", "WRITE"];
    set(v, &format!("{DEBVG}.status"), status);
}

fn twice(v: &mut Value) {
    let groups = at_mut(v, "storage.lvm.volume_groups");
    let groups = groups.as_array_mut().unwrap();
    let mut other = groups[0].clone();
    set(&mut other, "id", "bkoLVM-0000-0000-0000-0000-0000-000022");
    groups.push(other);
}

/// vda2 smaller than what its physical volume says.
fn past_the_end(v: &mut Value) {
    sized(v);
    set(v, &format!("{DEBVG}.physical_volumes.0.pe_count"), 477u64);
}

const EXPORTED: &str = "volume group debvg was exported (vgexport) when the dump was made, and LVM activates no volume of such a group: the restore would stop there with the disks wiped; import it on the source (vgimport debvg, then vgchange --activate y debvg), then dump and back up again";
const TWICE: &str = "the source has 2 volume groups named debvg (UUID bkoLVM-0000-0000-0000-0000-0000-000012 on vda2; UUID bkoLVM-0000-0000-0000-0000-0000-000022 on vda2), and LVM won't make one while another of its name is active: the restore would stop there with the disks wiped; on the source, rename one of them (vgrename UUID NEWNAME), not the one that the system starts from, then dump and back up again";
const PAST_THE_END: &str = "volume group debvg: its physical volume on vda2 takes 1.9 GiB (2001731584 bytes), and vda2 has 1.9 GiB (1999634432 bytes), so LVM won't make it again: the restore would stop there with the disks wiped; on the source, make the physical volume fit (pvresize) or vda2 bigger, then dump and back up again";

/// PLAN's problems, without the way on that --leave-out-vg is (`leftvg`'s
/// tests have that).
fn refusals(plan: &Built) -> Vec<&str> {
    let all = plan.problems.iter();
    all.filter_map(|p| p.split("; or, if the source is gone, ").next())
        .collect()
}

type Change = fn(&mut Value);

/// One refusal, with or without an active volume, and with --accept-empty or
/// not: nothing makes such a group come back.
#[test]
fn a_group_that_lvm_wont_make_is_refused() {
    let cases: [(Change, &str); 3] = [
        (exported, EXPORTED),
        (twice, TWICE),
        (past_the_end, PAST_THE_END),
    ];
    for (change, why) in cases {
        for active in [false, true] {
            let mut v = json(&sample::second_group(active));
            change(&mut v);
            for args in [&[], DEBVG_EMPTY] {
                if active && !args.is_empty() {
                    continue;
                }
                let plan = built_from(&v, args);
                assert_eq!(refusals(&plan), [why], "active: {active}, {args:?}");
                let problem = plan.coded_problems().into_iter().next().unwrap();
                assert_eq!(problem.code.as_str(), "unsupported");
                assert_eq!(problem.str_field("vg"), Some("debvg"));
            }
        }
        let mut v = bare();
        change(&mut v);
        assert_eq!(refusals(&built_from(&v, &[])), [why], "no volume");
    }
}

/// Exactly as big as its partition; or not known to be bigger.
#[test]
fn a_group_that_fits_isnt_refused() {
    let mut v = inactive();
    sized(&mut v);
    let pv = format!("{DEBVG}.physical_volumes.0");
    set(
        &mut v,
        &format!("{pv}.pe_start_bytes"),
        1_999_634_432u64 - 476 * 4_194_304,
    );
    assert_empty!(built_from(&v, DEBVG_EMPTY).problems);
    unset(&mut v, &format!("{pv}.pe_start_bytes"));
    past_the_end(&mut v);
    assert_lacks!(
        built_from(&v, DEBVG_EMPTY).problems,
        "LVM won't make it again"
    );
}

/// What a stage after assemble does needs no such group made.
#[test]
fn only_a_run_that_makes_the_group_refuses_it() {
    let mut v = inactive();
    exported(&mut v);
    for (stage, refuses) in [("partition", true), ("assemble", true), ("close", false)] {
        let args = [DEBVG_EMPTY, &["--only", stage]].concat();
        let plan = built_from(&v, &args);
        assert_eq!(refusals(&plan).contains(&EXPORTED), refuses, "{stage}");
    }
}

/// The dump's warnings of V about its groups.
fn dump_warnings(v: &Value) -> Vec<(String, Option<&'static str>)> {
    let all = crate::load::unrecognised::dump_warnings(v).into_iter();
    all.filter(|(text, _)| text.contains("volume group"))
        .collect()
}

/// The dump says of each what load does, word for word but for what comes of
/// it: why, what to do on the source, and the ways without the group.
#[test]
fn the_dump_warns_of_each_group_that_load_refuses() {
    let cases: [(Change, &str); 3] = [
        (exported, ""),
        (twice, ""),
        (
            past_the_end,
            ", unless vda2 gets that much room where it is restored",
        ),
    ];
    for (change, unless) in cases {
        for active in [false, true] {
            let mut v = json(&sample::second_group(active));
            change(&mut v);
            let plan = built_from(&v, &[]);
            let [problem] = plan.problems.as_slice() else {
                panic!("{:#?}", plan.problems);
            };
            let dumps = problem.replace(
                "the restore would stop there with the disks wiped",
                &format!("bko-holt load refuses this layout{unless}"),
            );
            assert_eq!(dump_warnings(&v), [(dumps, Some("--leave-out-vg"))]);
            assert_has!(
                problem,
                "; or, if the source is gone, give load --leave-out-vg "
            );
            // (bko-backup asks for the same again of what it keeps of a dump.)
            let again = crate::load::refusals_warned(&v);
            assert!(again.contains(&dump_warnings(&v)[0].0), "{again:?}");

            // Load goes by the groups, not by what the dump said of them.
            set(&mut v, "warnings", json("[]"));
            assert_eq!(built_from(&v, &[]).problems, plan.problems);
        }
    }
}

/// Each on its own: a group that load makes, one in a virtual machine's disk,
/// which comes back as it is, and every dump of a real system there is here.
#[test]
fn the_dump_has_nothing_against_a_healthy_group() {
    for active in [false, true] {
        let mut v = json(&sample::second_group(active));
        sized(&mut v);
        assert_empty!(dump_warnings(&v));
    }
    let mut guests = json(&sample::second_group(true));
    for change in [exported, twice] {
        change(&mut guests);
    }
    set(
        &mut guests,
        "storage.dm_devices.0.raw_volume",
        json(r#"{"image": "/.bko-holt/raw/debvg/swap.img", "why": "x"}"#),
    );
    for i in 0..2 {
        let on = format!("storage.lvm.volume_groups.{i}.physical_volumes.0.device");
        set(&mut guests, &on, "dm-0");
    }
    assert_empty!(dump_warnings(&guests));

    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    let mut with_groups = 0;
    for dir in std::fs::read_dir(corpus).unwrap() {
        let file = dir.unwrap().path().join("src.json");
        let Ok(text) = std::fs::read_to_string(&file) else {
            continue;
        };
        let v = json(&text);
        let groups = v.arr_at(&["storage", "lvm", "volume_groups"]);
        with_groups += usize::from(!groups.is_empty());
        let refused = crate::load::unseen::names_refused(v.get("storage").unwrap().clone());
        assert!(refused.is_empty(), "{}: {refused:?}", file.display());
    }
    assert!(with_groups >= 15, "{with_groups}");
}

// The containers that load makes nothing on.

/// The member of an array that no device of the dump is.
const STOPPED: &str = r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "3aaa0122:29827cfa:5331ad66:ca767371", "label": "deb13:0", "version": "1.2"}"#;
const LONE_PV: &str =
    r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000011"}"#;

#[test]
fn a_container_that_load_makes_nothing_on_is_noted_and_listed() {
    for (content, ty, said) in [
        (
            STOPPED,
            "linux_raid_member",
            "vda2: it is a member of an md array \"deb13:0\"",
        ),
        (
            LONE_PV,
            "LVM2_member",
            "vda2: it holds an LVM physical volume of no volume group in the dump, so no backup has anything of it: load makes vda2 anew with nothing on it, not even the physical volume's label; if it was in no group, nothing is lost, and pvcreate makes it again; if it was in one, make that readable (vgs, vgck), then dump and back up again, or back it up another way",
        ),
    ] {
        let plan = built_from(&sample::with_vda2(content), &[]);
        assert_eq!(plan.left_blank, [("vda2".to_string(), ty.to_string())]);
        assert_starts!(plan.notes, said);
    }
    // A physical volume of a group is load's to make.
    let plan = built_from(&bare(), &[]);
    assert_empty!(plan.left_blank);
    assert_lacks!(plan.notes, "of no volume group");
}

/// `ubuntu26-raid`, a mirror on partition 2 of each of four disks, with a
/// fifth disk like them, vde, that the array had before and has no more.
fn with_old_member() -> Value {
    let mut v = corpus("ubuntu26-raid");
    add_disk_like(&mut v, "vdd", "vde");
    v
}

const FIVE: [(&str, &str); 5] = [
    ("vda", "vda"),
    ("vdb", "vdb"),
    ("vdc", "vdc"),
    ("vdd", "vdd"),
    ("vde", "vde"),
];

/// Load makes the array of its own members and nothing of the old one, and
/// says so; whether all of its places are filled or not.
#[test]
fn an_old_member_of_a_running_array_is_noted_and_listed() {
    let why = "vde2: it holds an old member of the md array md0 (UUID ";
    let mut v = with_old_member();
    let plan = built_on(&v, &FIVE, &[]);
    assert_empty!(plan.problems);
    assert_eq!(
        plan.left_blank,
        [("vde2".to_string(), "linux_raid_member".to_string())]
    );
    let note = |plan: &Built| -> String {
        let mut of = plan.notes.iter().filter(|n| n.contains("vde2"));
        let note = of.next().unwrap().clone();
        assert!(of.next().is_none(), "{:#?}", plan.notes);
        note
    };
    assert_starts!([note(&plan)], why);
    assert_lacks!(note(&plan), "as it was");
    let create = every_command(&plan);
    let create = create.lines().find(|c| c.contains("mdadm --create"));
    assert_lacks!(create.unwrap(), "/dev/vde2");

    // Degraded: vdd2 was pulled out too, and isn't there.
    let members = at_mut(&mut v, "storage.md_arrays.0.md.members");
    members.as_array_mut().unwrap().pop();
    let disks = at_mut(&mut v, "storage.disks").as_array_mut().unwrap();
    disks.retain(|d| d.get_str("name") != Some("vdd"));
    let four = [FIVE[0], FIVE[1], FIVE[2], FIVE[4]];
    let plan = built_on(&v, &four, &[]);
    assert_has!(
        note(&plan),
        "; the array comes back with 3 of its 4 devices, as it was; "
    );
}

/// Two members in one place, as one of them was being replaced, fill one place.
#[test]
fn an_arrays_places_are_counted_once() {
    let mut v = with_old_member();
    set(&mut v, "storage.md_arrays.0.md.members.3.slot", "1");
    let plan = built_on(&v, &FIVE, &[]);
    assert_has!(
        plan.notes,
        "; the array comes back with 3 of its 4 devices, as it was; "
    );
}

/// One that the array has, in a place, as a spare or as faulty, is none.
#[test]
fn a_member_that_the_array_has_is_no_old_one() {
    for (slot, state) in [
        ("4", "in_sync"),
        ("none", "spare"),
        ("none", "faulty"),
        ("3", "faulty"),
    ] {
        let mut v = with_old_member();
        let array = "storage.md_arrays.0";
        let members = at_mut(&mut v, &format!("{array}.md.members"));
        members.as_array_mut().unwrap().push(json(&format!(
            r#"{{"device": "vde2", "slot": "{slot}", "state": "{state}"}}"#
        )));
        let raid = at_mut(&mut v, &format!("{array}.md"));
        if slot == "4" {
            raid.put("raid_disks", 5u64);
        }
        let plan = built_on(&v, &FIVE, &[]);
        assert_empty!(plan.left_blank, "{slot} {state}");
        assert_lacks!(plan.notes, "old member", "{slot} {state}");
    }
}
