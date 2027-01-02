//! Tests of load/leftvg.rs: `--leave-out-vg`.

use super::plans::{boot_text, every_command, mapping, options};
use super::{Dump, at_mut, json, partition_content, set};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::{Built, build};
use crate::load::layout::sample;
use crate::load::leftvg::{self, LeftOut, Line, with_nofail};

const DEBVG: &str = "storage.lvm.volume_groups.0";
const DEBVG_ID: &str = "bkoLVM-0000-0000-0000-0000-0000-000012";
const TWIN_ID: &str = "bkoLVM-0000-0000-0000-0000-0000-000022";

/// One more in the list LIST of V.
fn add(v: &mut Value, list: &str, x: &str) {
    at_mut(v, list).as_array_mut().unwrap().push(json(x));
}

/// `sample::second_group`: a file system at /srv on debvg/boot, and debvg/swap
/// in use.
fn data(active: bool) -> Value {
    let mut v = json(&sample::second_group(active));
    set(
        &mut v,
        "storage.disks.0.partitions.1.size_bytes",
        1_999_634_432u64,
    );
    let on = |dev: &str| {
        if active {
            format!("\"{dev}\"")
        } else {
            "null".to_string()
        }
    };
    for (spec, file, ty, options, dev) in [
        ("/dev/mapper/debvg-boot", "/srv", "ext4", "defaults", "dm-1"),
        ("/dev/debvg/swap", "none", "swap", "sw", "dm-0"),
    ] {
        let line = format!(
            r#"{{"spec": "{spec}", "file": "{file}", "type": "{ty}", "options": "{options}", "freq": 0, "passno": 0, "resolves_to": {}}}"#,
            on(dev)
        );
        add(&mut v, "storage.fstab", &line);
    }
    let sources = r#"[{"path": "/", "device": "vda3", "fstype": "btrfs"}, {"path": "/boot", "device": "vda1", "fstype": "ext4"}]"#;
    set(&mut v, "storage.backup_sources", json(sources));
    for (target, device, fstype) in [("/", "vda3", "btrfs"), ("/boot", "vda1", "ext4")] {
        let mount = format!(
            r#"{{"target": "{target}", "source": "/dev/{device}", "device": "{device}", "fstype": "{fstype}"}}"#
        );
        add(&mut v, "storage.mounts", &mount);
    }
    if active {
        let content = r#"{"type": "ext4", "usage": "filesystem", "uuid": "dadadada-0000-4000-8000-000000000001", "label": null, "block_size": 4096, "inode_size": 256, "blocks": 179200, "features": ["has_journal", "extent"]}"#;
        set(&mut v, "storage.dm_devices.1.content", json(content));
        add(
            &mut v,
            "storage.mounts",
            r#"{"target": "/srv", "source": "/dev/mapper/debvg-boot", "device": "dm-1", "fstype": "ext4"}"#,
        );
        add(
            &mut v,
            "storage.backup_sources",
            r#"{"path": "/srv", "device": "dm-1", "fstype": "ext4"}"#,
        );
    }
    v
}

fn exported() -> Value {
    let mut v = data(false);
    let status = vec!["EXPORTED", "RESIZEABLE", "READ", "WRITE"];
    set(&mut v, &format!("{DEBVG}.status"), status);
    v
}

/// vda2 is smaller than what its physical volume says.
fn too_big() -> Value {
    let mut v = data(true);
    set(
        &mut v,
        &format!("{DEBVG}.physical_volumes.0.pe_count"),
        477u64,
    );
    v
}

/// Another group debvg on vda1, in place of /boot: none of its volumes was
/// active.
fn twins() -> Value {
    let mut v = data(true);
    let mut other = at_mut(&mut v, DEBVG).clone();
    set(&mut other, "id", TWIN_ID);
    set(&mut other, "physical_volumes.0.device", "vda1");
    set(
        &mut other,
        "physical_volumes.0.id",
        "bkoLVM-0000-0000-0000-0000-0000-000021",
    );
    set(&mut other, "physical_volumes.0.pe_count", 200u64);
    let groups = at_mut(&mut v, "storage.lvm.volume_groups");
    groups.as_array_mut().unwrap().push(other);
    *partition_content(&mut v, "vda1") = json(
        r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000021"}"#,
    );
    for list in ["storage.fstab", "storage.mounts", "storage.backup_sources"] {
        let all = at_mut(&mut v, list).as_array_mut().unwrap();
        let is_boot = |e: &Value| {
            let at = [e.get_str("file"), e.get_str("target"), e.get_str("path")];
            at.contains(&Some("/boot"))
        };
        all.retain(|e| !is_boot(e));
    }
    v
}

/// What --leave-out-vg of ARGS makes of V, and the plan of that.
fn plan_of(v: &Value, args: &[&str]) -> (LeftOut, Built) {
    let options = options(args);
    let left = v.layout().leave_out_vgs(&options.leave_out_vgs);
    let plan = build(&left.layout, &options, &mapping(&[("vda", "vdb")]));
    (left, plan)
}

const OUT: &[&str] = &["--leave-out-vg", "debvg"];
const WAY: &str = "; or, if the source is gone, give load --leave-out-vg debvg to restore everything but that group";

/// The plan of V with OUT, which nothing is wrong with.
#[track_caller]
fn without(v: &Value) -> (LeftOut, Built) {
    let (left, plan) = plan_of(v, OUT);
    assert_eq!(texts(&left), [""; 0]);
    assert_empty!(plan.problems);
    (left, plan)
}

fn texts(left: &LeftOut) -> Vec<&str> {
    left.problems.iter().map(|p| p.text.as_str()).collect()
}

fn notes(left: &LeftOut) -> Vec<&str> {
    left.notes.iter().map(|n| n.text.as_str()).collect()
}

/// Why OUT is refused for V.
#[track_caller]
fn refusal(v: &Value) -> String {
    let (left, _) = plan_of(v, OUT);
    let all = texts(&left);
    assert_eq!(all.len(), 1, "{all:#?}");
    assert_empty!(leftvg::of(&left.layout));
    let why = all[0].strip_prefix("--leave-out-vg debvg: ");
    why.unwrap().to_string()
}

#[test]
fn the_refusal_names_the_option() {
    for v in [exported(), too_big()] {
        let problems = super::built_from(&v, &[]).problems;
        assert_eq!(problems.len(), 1, "{problems:#?}");
        assert!(problems[0].ends_with(WAY), "{problems:#?}");
    }
    let problems = super::built_from(&twins(), &[]).problems;
    let way = format!(
        "give load --leave-out-vg {TWIN_ID} (the one on vda1) or --leave-out-vg {DEBVG_ID} (the one on vda2) to restore everything but that group"
    );
    assert_has!(problems, &way);
}

/// The fields of V's only refusal, as --json has them.
#[track_caller]
fn refusal_fields(v: &Value) -> Value {
    let plan = super::built_from(v, &[]);
    let all = plan.coded_problems();
    let [p] = &all[..] else {
        panic!("{all:#?}");
    };
    assert_eq!(p.code.as_str(), "unsupported");
    Value::Obj(p.fields.clone())
}

/// What a menu needs to offer the option: why, each way with the words that the
/// option takes, and what is missing then, as the plan says it afterwards.
#[test]
fn the_refusal_has_the_ways_as_fields() {
    for (v, why) in [(exported(), "exported"), (too_big(), "pv_too_big")] {
        let p = refusal_fields(&v);
        assert_eq!(p.get_str("vg"), Some("debvg"));
        assert_eq!(p.get_str("why"), Some(why));
        let says = p.get_str("says").unwrap();
        let text = &super::built_from(&v, &[]).problems[0];
        assert!(text.starts_with(&format!("{says}: ")), "{says}\n{text}");
        assert_eq!(p.arr_at(&["needed"]).len(), 0);
        let [way] = p.arr_at(&["leave_out_vg"]) else {
            panic!("{p:#?}");
        };
        assert_eq!(way.get("vgs"), Some(&json(r#"["debvg"]"#)));
        let group = format!(r#"[{{"name": "debvg", "uuid": "{DEBVG_ID}", "on": ["vda2"]}}]"#);
        assert_eq!(way.get("groups"), Some(&json(&group)));
        let volumes = json(r#"["debvg/swap", "debvg/boot"]"#);
        assert_eq!(way.get("volumes"), Some(&volumes));
        assert_eq!(way.get("mounts"), Some(&json(r#"["/srv"]"#)));

        // The plan with the option has the same of it, in its note.
        let (left, _) = without(&v);
        let [note] = left.notes.as_slice() else {
            panic!("{:#?}", left.notes);
        };
        assert_eq!(note.code.as_str(), "vg_left_out");
        for key in ["volumes", "mounts", "missing"] {
            assert_eq!(note.field(key), way.get(key), "{key}");
        }
        assert_eq!(note.str_field("name"), Some("debvg"));
        assert_eq!(note.str_field("uuid"), Some(DEBVG_ID));
        let clauses = way.arr_at(&["missing"]).iter();
        let clauses: Vec<&str> = clauses.filter_map(Value::as_str).collect();
        assert!(clauses.len() > 3, "{clauses:?}");
        let said = format!("--leave-out-vg: WARNING: {}", clauses.join("; "));
        assert_eq!(note.text, said);
    }
}

/// Of two with one name each that can go is a way, by its UUID, and one that
/// the system needs is none: the fields say why.
#[test]
fn the_refusals_fields_tell_two_groups_of_one_name_apart() {
    let vgs = |p: &Value| -> Vec<Value> {
        let ways = p.arr_at(&["leave_out_vg"]).iter();
        ways.filter_map(|w| w.get("vgs").cloned()).collect()
    };
    let one = |id: &str| json(&format!(r#"["{id}"]"#));
    let p = refusal_fields(&twins());
    assert_eq!(p.get_str("why"), Some("same_name"));
    assert_eq!(vgs(&p), [one(TWIN_ID), one(DEBVG_ID)]);
    assert_eq!(
        p.str_at(&["leave_out_vg", "0", "groups", "0", "on", "0"]),
        Some("vda1")
    );

    let mut v = twins();
    set(&mut v, "storage.fstab.1.file", "/usr");
    let p = refusal_fields(&v);
    assert_eq!(vgs(&p), [one(TWIN_ID)]);
    let needed = format!(
        r#"[{{"name": "debvg", "uuid": "{DEBVG_ID}", "on": ["vda2"], "why": "the system's /usr is on it"}}]"#
    );
    assert_eq!(p.get("needed"), Some(&json(&needed)));

    // Alone, and needed: no way.
    let mut v = exported();
    set(&mut v, "storage.fstab.2.file", "/usr");
    let p = refusal_fields(&v);
    assert_eq!(vgs(&p), [Value::Null; 0]);
    assert_eq!(p.get("needed"), Some(&json(&needed)));

    // Neither comes back, as both were exported: both go, or neither does.
    let mut v = twins();
    for i in [0, 1] {
        let status = vec!["EXPORTED", "RESIZEABLE", "READ", "WRITE"];
        set(
            &mut v,
            &format!("storage.lvm.volume_groups.{i}.status"),
            status,
        );
    }
    let p = refusal_fields(&v);
    let both = json(&format!(r#"["{DEBVG_ID}", "{TWIN_ID}"]"#));
    assert_eq!(vgs(&p), [both]);
    assert_eq!(p.arr_at(&["leave_out_vg", "0", "groups"]).len(), 2);
}

/// Where the option would be refused, the refusal says why in its place.
#[test]
fn the_refusal_names_no_option_that_would_be_refused() {
    let mut v = exported();
    set(&mut v, "storage.fstab.2.file", "/usr");
    let problems = super::built_from(&v, &[]).problems;
    assert_eq!(problems.len(), 1, "{problems:#?}");
    assert!(
        problems[0].ends_with("; the group can't be left out, as the system's /usr is on it"),
        "{problems:#?}"
    );
    // Of two, the system's own: the other is named alone.
    let mut v = twins();
    set(&mut v, "storage.fstab.1.file", "/usr");
    let problems = super::built_from(&v, &[]).problems;
    assert_has!(
        problems,
        &format!("give load --leave-out-vg {TWIN_ID} (the one on vda1) to restore")
    );
}

/// Nothing of the group is made, its partition is, and every other command is
/// as without the group's volumes.
#[test]
fn the_group_is_left_out_and_everything_else_restored() {
    for v in [exported(), too_big()] {
        let (_, plan) = without(&v);
        let commands = every_command(&plan);
        for word in ["pvcreate", "vgcfgrestore", "vgchange"] {
            assert_lacks!(commands, word);
        }
        assert_has!(commands, "/dev/vdb2 : start=1955840, size=3905536");
        assert_has!(commands, "mke2fs ");
        assert_has!(commands, "mkfs.btrfs ");
        assert_empty!(plan.made);
        assert_empty!(plan.stage(Stage::Assemble));
        assert_eq!(
            plan.left_blank,
            [("vda2".to_string(), "LVM2_member".to_string())]
        );
        assert_lacks!(plan.notes, "of no volume group");

        // The same with the group gone from the dump, and a partition of no
        // type that load knows in its place: but for the lines' `nofail`.
        let mut bare = v.clone();
        set(&mut bare, "storage.lvm.volume_groups", json("[]"));
        set(&mut bare, "storage.dm_devices", json("[]"));
        let bare = super::built_from(&bare, &[]);
        let others = |plan: &Built| -> Vec<String> {
            let all = every_command(plan);
            let others = all.lines().filter(|l| !l.contains(" --nofail "));
            others.map(str::to_string).collect()
        };
        assert_eq!(others(&plan), others(&bare));
        assert_lacks!(others(&plan), "debvg");
    }
}

#[test]
fn the_plan_says_what_is_missing() {
    let (left, _) = without(&too_big());
    assert_eq!(
        notes(&left),
        [format!(
            "--leave-out-vg: WARNING: volume group debvg (UUID {DEBVG_ID}, on vda2) isn't made, so these are missing: its volumes debvg/swap and debvg/boot, what was mounted at /srv; vda2 is made and left blank; the backup has files of /srv: they are restored into the filesystem above, which needs the room for it; the restored system's lines for /srv and swap get nofail, so that it starts without them"
        )]
    );
    let (left, _) = without(&exported());
    let note = notes(&left)[0];
    assert_has!(
        note,
        "; the backup has no files of /srv; the backup has nothing of debvg/boot; "
    );

    let mut v = too_big();
    set(&mut v, "storage.mounts.2.used_bytes", 3u64 << 30);
    assert_has!(
        notes(&without(&v).0),
        "which needs the room for it (3 GiB on the source); "
    );

    // A volume with an image in the backup, and a group with no volume.
    let mut v = too_big();
    set(
        &mut v,
        "storage.dm_devices.1.raw_volume",
        json(r#"{"image": "/i/boot"}"#),
    );
    let (left, plan) = without(&v);
    assert_has!(
        notes(&left),
        "; the backup's image of debvg/boot isn't written, and stays in the backup"
    );
    assert_lacks!(notes(&left), "nothing of");
    assert_lacks!(every_command(&plan), "raw-write");
    let mut v = exported();
    set(&mut v, &format!("{DEBVG}.logical_volumes"), json("[]"));
    at_mut(&mut v, "storage.fstab")
        .as_array_mut()
        .unwrap()
        .truncate(2);
    let (left, plan) = without(&v);
    assert_eq!(
        notes(&left),
        [format!(
            "--leave-out-vg: WARNING: volume group debvg (UUID {DEBVG_ID}, on vda2) isn't made; vda2 is made and left blank"
        )]
    );
    assert_lacks!(boot_text(&plan), "--nofail");
}

/// Close says the same once more, but for what was done.
#[test]
fn close_says_what_is_missing() {
    let (left, _) = without(&too_big());
    let gone: Vec<String> = leftvg::gone(&left.layout).collect();
    assert_eq!(
        gone,
        [format!(
            "volume group debvg (UUID {DEBVG_ID}, on vda2) was left out, as --leave-out-vg asked, so these are missing: its volumes debvg/swap and debvg/boot, what was mounted at /srv; the backup has files of /srv: they are restored into the filesystem above, which needs the room for it"
        )]
    );
}

#[test]
fn a_group_that_load_can_make_is_not_left_out() {
    for active in [false, true] {
        let why = refusal(&data(active));
        assert!(
            why.starts_with("load can make that group again, so leave this option out"),
            "{why}"
        );
    }
    // Too big on the source, and not here: the option is refused then too.
    let v = too_big();
    let options = options(OUT);
    let left = v.layout().leave_out_vgs(&options.leave_out_vgs);
    let mut here = left.layout.clone();
    let size = ["storage", "disks", "0", "partitions", "1"];
    here.v
        .at_mut(&size)
        .unwrap()
        .put("size_bytes", 3_000_000_000u64);
    let plan = build(&here, &options, &mapping(&[("vda", "vdb")]));
    assert_has!(
        plan.problems,
        "--leave-out-vg debvg: load can make that group again"
    );
    let all = plan.coded_problems();
    let p = all.iter().find(|p| p.str_field("vg") == Some("debvg"));
    assert_eq!(p.unwrap().str_field("uuid"), Some(DEBVG_ID));
}

#[test]
fn a_group_is_named_by_its_name_or_uuid() {
    let (left, _) = plan_of(&exported(), &["--leave-out-vg", DEBVG_ID]);
    assert_empty!(texts(&left));
    assert_eq!(leftvg::of(&left.layout).len(), 1);
    // Both at once are one group.
    let both = ["--leave-out-vg", DEBVG_ID, "--leave-out-vg", "debvg"];
    let (left, _) = plan_of(&exported(), &both);
    assert_empty!(texts(&left));
    assert_eq!(left.notes.len(), 1);

    let (left, _) = plan_of(&exported(), &["--leave-out-vg", "other"]);
    assert_eq!(
        texts(&left),
        [
            "--leave-out-vg other: the layout has no volume group of that name or UUID (it has debvg)"
        ]
    );
}

/// A virtual machine's own group NAME, exported, on debvg/boot, which is a raw volume.
fn with_guest(v: &mut Value, name: &str) {
    let boot = "storage.dm_devices.1";
    let image = json(r#"{"image": "/i/boot"}"#);
    set(v, &format!("{boot}.raw_volume"), image);
    let mut guest = at_mut(v, DEBVG).clone();
    set(&mut guest, "name", name);
    set(&mut guest, "id", GUEST_ID);
    set(&mut guest, "status", vec!["EXPORTED", "READ", "WRITE"]);
    set(&mut guest, "physical_volumes.0.device", "dm-1");
    let groups = at_mut(v, "storage.lvm.volume_groups");
    groups.as_array_mut().unwrap().push(guest);
}

const GUEST_ID: &str = "bkoLVM-0000-0000-0000-0000-0000-000033";

/// The name that the refusal gives is one that the option takes, though a virtual
/// machine's group in a raw volume has the same.
#[test]
fn a_guests_group_of_the_same_name_changes_nothing() {
    let mut v = too_big();
    with_guest(&mut v, "debvg");
    // (fstab's line by its name alone: it is the left-out group's all the same.)
    set(&mut v, "storage.fstab.3.resolves_to", Value::Null);
    let offered = refusal_fields(&v);
    let vgs = offered.at(&["leave_out_vg", "0", "vgs"]).unwrap();
    assert_eq!(vgs.compact(), r#"["debvg"]"#);
    let (left, plan) = without(&v);
    assert_eq!(leftvg::of(&left.layout).len(), 1);
    assert_has!(boot_text(&plan), "--nofail fstab /dev/debvg/swap none");

    // Nor is a healthy group of the host left out for it.
    let mut v = data(true);
    with_guest(&mut v, "debvg");
    for name in ["debvg", DEBVG_ID] {
        let (left, _) = plan_of(&v, &["--leave-out-vg", name]);
        assert_has!(texts(&left), "load can make that group again");
        assert_empty!(leftvg::of(&left.layout));
    }
}

/// A virtual machine's group comes back with the raw volume: it can't be left out.
#[test]
fn a_guests_group_is_not_left_out() {
    let mut v = data(true);
    with_guest(&mut v, "guestvg");
    for name in ["guestvg", GUEST_ID] {
        let (left, _) = plan_of(&v, &["--leave-out-vg", name]);
        assert_eq!(
            texts(&left),
            [format!(
                "--leave-out-vg {name}: that group is inside a raw volume (a virtual machine's own, say), and comes back with the volume's image: there is nothing to leave out"
            )]
        );
        assert_empty!(leftvg::of(&left.layout));
    }
    let (left, _) = plan_of(&v, &["--leave-out-vg", "other"]);
    assert_has!(texts(&left), "(it has debvg)");
}

/// Only the one given is left out, and the other made.
#[test]
fn of_two_groups_of_one_name_one_is_left_out() {
    let v = twins();
    let why = refusal(&v);
    let want = format!(
        "the source has 2 volume groups of that name: give the UUID of the one to leave out ({DEBVG_ID} on vda2; {TWIN_ID} on vda1)"
    );
    assert_eq!(why, want);

    let (left, plan) = plan_of(&v, &["--leave-out-vg", TWIN_ID]);
    assert_empty!(texts(&left));
    assert_empty!(plan.problems);
    let commands = every_command(&plan);
    assert_has!(commands, "--uuid bkoLVM-0000-0000-0000-0000-0000-000011 ");
    assert_has!(
        commands,
        "mke2fs -F -q -t ext4 -O none,has_journal,extent -U dadadada-0000-4000-8000-000000000001 "
    );
    assert_lacks!(commands, "000021");
    assert_lacks!(commands, "--nofail");
    assert_has!(notes(&left), "on vda1) isn't made");
    assert_lacks!(notes(&left), "/srv");

    let (left, plan) = plan_of(
        &v,
        &[
            "--leave-out-vg",
            DEBVG_ID,
            "--accept-empty",
            "debvg/swap",
            "--accept-empty",
            "debvg/boot",
        ],
    );
    assert_empty!(texts(&left));
    assert_empty!(plan.problems);
    let commands = every_command(&plan);
    assert_has!(commands, "--uuid bkoLVM-0000-0000-0000-0000-0000-000021 ");
    assert_lacks!(commands, "000011");
    assert_lacks!(commands, "dadadada");
    assert_has!(notes(&left), "on vda2) isn't made");

    // Not both, where either alone is enough.
    let (left, _) = plan_of(&v, &["--leave-out-vg", DEBVG_ID, "--leave-out-vg", TWIN_ID]);
    let all = texts(&left);
    assert!(
        all.len() == 2
            && all
                .iter()
                .all(|p| p.contains("load can make that group again")),
        "{all:#?}"
    );
}

/// What the system needs of the group, by what the dump says, and then only
/// may need.
#[test]
fn a_group_that_the_system_needs_is_not_left_out() {
    for at in [
        "/usr",
        "/boot",
        "/var",
        "/etc",
        "/efi",
        "/boot/efi",
        "/usr/local",
    ] {
        for v in [exported(), too_big()] {
            let mut v = v;
            set(&mut v, "storage.fstab.2.file", at);
            assert_eq!(
                refusal(&v),
                format!("the system's {at} is on it, so it can't be left out")
            );
        }
    }
    // Mounted there by something other than fstab.
    let mut v = too_big();
    set(&mut v, "storage.mounts.2.target", "/usr");
    assert_has!(refusal(&v), "the system's /usr is on it");

    let mut v = exported();
    set(&mut v, "storage.fstab.2.options", "defaults,x-initrd.mount");
    assert_has!(refusal(&v), "/srv is on it, which the initramfs mounts");

    // By a UUID that the dump has nowhere: it may be on a volume that it
    // couldn't look into.  Where it saw them all, it isn't.
    for (v, refuses) in [(exported(), true), (too_big(), false)] {
        let mut v = v;
        add(
            &mut v,
            "storage.fstab",
            r#"{"spec": "UUID=77777777-0000-4000-8000-000000000007", "file": "/usr", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": null}"#,
        );
        let (left, _) = plan_of(&v, OUT);
        assert_eq!(!left.problems.is_empty(), refuses, "{:#?}", texts(&left));
        if refuses {
            assert_has!(
                texts(&left),
                "the system's /usr may be on it (UUID=77777777-0000-4000-8000-000000000007, which the dump has on no device)"
            );
        }
    }
}

/// The initramfs waits for what the kernel's command line names.
#[test]
fn a_group_that_the_command_line_names_is_not_left_out() {
    for word in [
        "rd.lvm.lv=debvg/swap",
        "rd.lvm.vg=debvg",
        "root=/dev/mapper/debvg-boot",
        "root=UUID=dadadada-0000-4000-8000-000000000001",
    ] {
        let mut v = too_big();
        set(
            &mut v,
            "boot.cmdline",
            json(&format!(r#"{{"words": ["quiet", "{word}"]}}"#)),
        );
        assert_has!(
            refusal(&v),
            &format!("the kernel's command line names it ({word})")
        );
    }
    // Another group's, and another's with the same name.
    let mut v = too_big();
    set(
        &mut v,
        "boot.cmdline",
        json(r#"{"words": ["rd.lvm.lv=debvg2/swap", "rd.lvm.vg=vg"]}"#),
    );
    without(&v);
    let mut v = twins();
    set(
        &mut v,
        "boot.cmdline",
        json(r#"{"words": ["rd.lvm.lv=debvg/boot"]}"#),
    );
    assert_empty!(texts(&plan_of(&v, &["--leave-out-vg", TWIN_ID]).0));
    // A start goes on without the saved state.
    let mut v = too_big();
    set(
        &mut v,
        "boot.cmdline",
        json(r#"{"words": ["resume=UUID=5e5e5e5e-0000-4000-8000-000000000009"]}"#),
    );
    let (left, _) = without(&v);
    assert_has!(
        notes(&left),
        "the kernel's command line has resume=UUID=5e5e5e5e-0000-4000-8000-000000000009, which is on it: each start may wait for that"
    );
}

/// Something else that is restored is on a volume of it in part; what is on
/// the group alone goes with it.
#[test]
fn what_else_is_on_the_group() {
    let array = |members: &str| {
        format!(
            r#"{{"name": "md0", "size_bytes": 734003200, "content": null, "md": {{"level": "raid1", "raid_devices": 2, "uuid": "3aaa0122:29827cfa:5331ad66:ca767371", "metadata": "1.2", "members": {members}}}}}"#
        )
    };
    let mut v = too_big();
    add(
        &mut v,
        "storage.md_arrays",
        &array(r#"[{"device": "dm-1"}, {"device": "vda1"}]"#),
    );
    assert_eq!(
        refusal(&v),
        "the md array md0, which is restored, is partly on a volume of it, so it can't be left out"
    );
    let mut v = too_big();
    add(
        &mut v,
        "storage.md_arrays",
        &array(r#"[{"device": "dm-0"}, {"device": "dm-1"}]"#),
    );
    let (left, plan) = without(&v);
    assert_has!(notes(&left), "the md array md0 on it");
    assert_lacks!(every_command(&plan), "mdadm --create");

    let mut v = too_big();
    set(&mut v, "storage.btrfs.0.devices", vec!["vda3", "dm-1"]);
    assert_has!(
        refusal(&v),
        "the btrfs filesystem b7b7b7b7-0000-4000-8000-000000000003, which is restored, is partly on"
    );
    let mut v = too_big();
    add(
        &mut v,
        "storage.xfs_external_logs",
        r#"{"device": "vda1", "log_device": "dm-0"}"#,
    );
    assert_has!(
        refusal(&v),
        "the log of another filesystem is on a volume of it"
    );

    // Another group: on a volume of this and on a disk; or there alone.
    for (pvs, spans) in [(vec!["dm-1", "vda1"], true), (vec!["dm-1"], false)] {
        let mut v = too_big();
        let mut inner = at_mut(&mut v, DEBVG).clone();
        set(&mut inner, "name", "inner");
        set(&mut inner, "id", TWIN_ID);
        set(&mut inner, "logical_volumes", json("[]"));
        let all = pvs
            .iter()
            .map(|d| json(&format!(r#"{{"name": "pv", "id": "x", "device": "{d}"}}"#)));
        set(&mut inner, "physical_volumes", Value::Arr(all.collect()));
        at_mut(&mut v, "storage.lvm.volume_groups")
            .as_array_mut()
            .unwrap()
            .push(inner);
        if spans {
            assert_has!(
                refusal(&v),
                "the volume group inner, which is restored, is partly on"
            );
        } else {
            let (left, plan) = without(&v);
            assert_has!(notes(&left), "the volume group inner on it");
            assert_lacks!(every_command(&plan), "vgcfgrestore");
        }
    }
}

/// On an md array made again in place, the old label would be there still.
#[test]
fn what_assemble_makes_for_the_group_gets_no_old_label() {
    let mut v = too_big();
    *partition_content(&mut v, "vda2") = json(
        r#"{"type": "linux_raid_member", "usage": "raid", "uuid": "3aaa0122:29827cfa:5331ad66:ca767371", "label": "deb13:0", "version": "1.2"}"#,
    );
    add(
        &mut v,
        "storage.md_arrays",
        r#"{"name": "md0", "size_bytes": 1998585856, "content": {"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000011"},
            "md": {"level": "raid1", "raid_devices": 1, "uuid": "3aaa0122:29827cfa:5331ad66:ca767371", "metadata": "1.2", "name": "deb13:0", "members": [{"device": "vda2", "role": "0", "slot": 0}]}}"#,
    );
    set(&mut v, &format!("{DEBVG}.physical_volumes.0.device"), "md0");
    for dm in ["0", "1"] {
        set(
            &mut v,
            &format!("storage.dm_devices.{dm}.slaves"),
            vec!["md0"],
        );
    }
    let (left, plan) = plan_of(&v, OUT);
    assert_empty!(texts(&left));
    let assemble: Vec<String> = plan
        .stage(Stage::Assemble)
        .iter()
        .map(|c| c.argv.join(" "))
        .collect();
    let last = assemble.last().unwrap();
    assert_has!(last, "wipefs --all --types LVM2_member /dev/md");
    assert_has!(assemble, "mdadm --create");
    assert_has!(notes(&left), "md0 is made and left blank");
}

/// The restored system's lines for what was on the group get `nofail`, before
/// the initramfs is made from them; no other's do.
#[test]
fn the_restored_system_starts_without_the_group() {
    for v in [exported(), too_big()] {
        let (_, plan) = without(&v);
        let boot = boot_text(&plan);
        assert_order!(
            boot,
            [
                " rewrite l.json /mnt/bko-target --nofail fstab /dev/mapper/debvg-boot /srv --nofail fstab /dev/debvg/swap none",
                "update-initramfs"
            ]
        );
        assert_lacks!(boot, "--nofail fstab UUID=");
    }
    // A bind mount from there, a container, and a line that says so itself.
    let mut v = too_big();
    set(&mut v, "storage.fstab.2.options", "defaults,nofail");
    add(
        &mut v,
        "storage.fstab",
        r#"{"spec": "/srv/www", "file": "/www", "type": "none", "options": "bind", "freq": 0, "passno": 0, "resolves_to": null}"#,
    );
    let crypttab = r#"[{"name": "safe", "device": "/dev/debvg/boot", "key_file": null, "options": ["luks"], "resolves_to": "dm-1"},
        {"name": "late", "device": "/dev/debvg/boot", "key_file": null, "options": ["luks", "noauto"], "resolves_to": "dm-1"},
        {"name": "other", "device": "/dev/vda9", "key_file": null, "options": ["luks"], "resolves_to": null}]"#;
    set(&mut v, "storage.crypttab", json(crypttab));
    let (left, plan) = without(&v);
    assert_has!(
        boot_text(&plan),
        "--nofail fstab /dev/debvg/swap none --nofail fstab /srv/www /www --nofail crypttab safe /dev/debvg/boot\n"
    );
    assert_has!(
        notes(&left),
        "lines for swap, /www and safe (crypttab) get nofail"
    );

    // By an identifier that may be on a volume the dump couldn't look into.
    let mut v = exported();
    add(
        &mut v,
        "storage.fstab",
        r#"{"spec": "LABEL=films", "file": "/films", "type": "ext4", "options": "defaults", "freq": 0, "passno": 2, "resolves_to": null}"#,
    );
    let (left, plan) = without(&v);
    assert_has!(boot_text(&plan), "--nofail fstab LABEL=films /films");
    assert_has!(
        notes(&left),
        "the restored system's line for /films, which may be on it too, gets nofail"
    );

    // Mounted by something else.
    let mut v = too_big();
    at_mut(&mut v, "storage.fstab")
        .as_array_mut()
        .unwrap()
        .remove(2);
    let (left, _) = without(&v);
    assert_has!(
        notes(&left),
        "; something other than /etc/fstab mounted /srv: load leaves that as it is"
    );
}

/// Where load doesn't edit the system's own files, lines it would wait for
/// keep the group from being left out.
#[test]
fn a_system_whose_lines_load_cant_change_keeps_the_group() {
    let mut v = exported();
    set(&mut v, "os.id", "nixos");
    set(&mut v, "os.version_id", "26.05");
    let why = "nixos would wait for /srv and swap at each start, and load can't change that in its /etc, so it can't be left out";
    assert_eq!(refusal(&v), why);
    for line in ["2", "3"] {
        set(&mut v, &format!("storage.fstab.{line}.options"), "nofail");
    }
    assert_empty!(texts(&plan_of(&v, OUT).0));
}

#[test]
fn nofail_goes_into_the_named_lines_alone() {
    let fstab = |spec: &str, file: &str| Line::of_words(["fstab", spec, file]).unwrap();
    let lines = [
        fstab("/dev/vg/a", "/a"),
        fstab("/dev/vg/b", "/b c"),
        fstab("/dev/vg/s", "none"),
    ];
    let same = |t: &str| t.to_string();
    let text = "# /dev/vg/a /a\n/dev/vg/a\t/a  ext4\tdefaults,noatime\t0 2 \n/dev/vg/b /b\\040c ext4\n/dev/vg/s none swap sw\n/dev/vg/a /other ext4 defaults 0 2\nUUID=1 / ext4 defaults 0 1";
    let want = "# /dev/vg/a /a\n/dev/vg/a\t/a  ext4\tdefaults,noatime,nofail\t0 2 \n/dev/vg/b /b\\040c ext4 defaults,nofail\n/dev/vg/s none swap sw,nofail\n/dev/vg/a /other ext4 defaults 0 2\nUUID=1 / ext4 defaults 0 1";
    let dumped = mounts_file(text);
    assert_eq!(dumped, ["/a", "/b c", "none", "/other", "/"]);
    let once = with_nofail(text, "fstab", &lines, same);
    assert_eq!(once, want);
    assert_eq!(with_nofail(&once, "fstab", &lines, same), want);
    assert_eq!(with_nofail(text, "crypttab", &lines, same), text);

    let line = |name: &str| Line::of_words(["crypttab", name, "/dev/vg/c"]).unwrap();
    let lines = ["a", "b", "c", "d"].map(line);
    let text = "a /dev/vg/c\nb /dev/vg/c none\nc /dev/vg/c /key luks\nd /dev/vg/c - noauto\ne /dev/vg/c - luks\n";
    let want = "a /dev/vg/c none nofail\nb /dev/vg/c none nofail\nc /dev/vg/c /key luks,nofail\nd /dev/vg/c - noauto\ne /dev/vg/c - luks\n";
    assert_eq!(with_nofail(text, "crypttab", &lines, same), want);
}

/// The mount points of fstab's TEXT, as the dump has them.
fn mounts_file(text: &str) -> Vec<String> {
    let all = crate::mounts::parse_fstab(text).into_iter();
    all.map(|e| e.file).collect()
}
