//! Tests of commands/vdevs.rs: what `zpool create` is told to make a pool of.

use super::{
    Dump, add_disk_like, at_mut, built_on, corpus, corpus_json, disk_mut, freebsd_plan, json, leaf,
    leaf3, line_of, notes_of, renamed_all, set, text, unset, vdev, without_label_hostid, words,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::vdevs::{guid_text, vdev_refusals};
use crate::other::freebsd::layout_dev;

/// A pool's ID in the layout goes into zpool's argv: one that isn't a
/// number is none, so the pool gets a new one, said in a note.
#[test]
fn a_pool_id_that_is_no_number_is_none() {
    // autorewritten
    for (id, text) in [
        (r#""18446744073709551615""#, Some("18446744073709551615")),
        ("777", Some("777")),
        (r#""""#, None),
        (r#""-""#, None),
        (r#""-x""#, None),
        (r#""77a""#, None),
        (r#"" 7""#, None),
        ("null", None),
        ("-7", None),
    ] {
        assert_eq!(guid_text(Some(&json(id))).as_deref(), text, "{id}");
    }
}

/// proxmox9-mirror with its rpool of VDEVS (`zpool status -j`'s, `leaf` and
/// `vdev`) and SPARES, and disks vdc and vdd, copies of vdb, where VDEVS names
/// them.
fn mirror_with(vdevs: &[String], spares: &[&str]) -> Value {
    // autorewritten
    let vdevs = vdevs.join(", ");
    let mut v = corpus("proxmox9-mirror");
    for disk in ["vdc", "vdd"] {
        if vdevs.contains(disk) {
            add_disk_like(&mut v, "vdb", disk);
        }
    }
    let pool = at_mut(&mut v, "storage.zfs.tools.imported_pools.0.vdevs");
    set(pool, "vdevs.rpool.vdevs", json(&format!("{{{vdevs}}}")));
    if !spares.is_empty() {
        set(pool, "spares", json(&format!("{{{}}}", spares.join(", "))));
    }
    v
}

/// The plan for V, each disk onto one of its own name.
fn plan_onto_itself(v: &Value) -> Built {
    let layout = v.layout();
    let names = layout.disks.iter().map(|d| d.name.as_str());
    built_on(v, &names.map(|n| (n, n)).collect::<Vec<_>>(), &[])
}

/// The plan for `mirror_with` with no hostid, so that its `zpool`s are plain
/// commands.
fn pool_plan(vdevs: &[String], spares: &[&str]) -> Built {
    let mut v = mirror_with(vdevs, spares);
    without_label_hostid(&mut v);
    plan_onto_itself(&v)
}

/// What `pool_plan` makes, which has no problem.
#[track_caller]
fn made_of(vdevs: &[String], spares: &[&str]) -> Vec<String> {
    let b = pool_plan(vdevs, spares);
    assert_empty!(b.problems);
    vdev_words(&b)
}

/// The vdevs that B's `zpool create` is given, and those of each `zpool add`
/// after it.
fn vdev_words(b: &Built) -> Vec<String> {
    // autorewritten
    let of_pool = |c: &Cmd| {
        let words = c.argv.join(" ");
        let made = words.starts_with("zpool create ") || words.starts_with("zpool add -f ");
        let vdevs = words
            .split_once(" rpool ")
            .map(|(_, vdevs)| vdevs.to_string());
        made.then(|| vdevs.expect("the pool's name"))
    };
    b.stage(Stage::Assemble)
        .iter()
        .filter_map(of_pool)
        .collect()
}

/// `zpool create tank mirror a b; zpool add -f tank c` is a mirror and a
/// stripe.  A bare path after `mirror a b` is a third member of the mirror,
/// so a single disk after a group (in zpool status's order) can't just be
/// appended to the create's words: likewise after raidz, and in logs.
#[test]
fn a_single_disk_beside_a_group_stays_its_own_vdev() {
    // autorewritten
    let [a, b, c, d] = ["vda", "vdb", "vdc", "vdd"].map(leaf3);
    assert_eq!(
        made_of(&[vdev("mirror", &[&a, &b]), c.clone()], &[]),
        ["mirror /dev/vda3 /dev/vdb3", "/dev/vdc3"]
    );
    // The disk first: one create.
    assert_eq!(
        made_of(&[c.clone(), vdev("mirror", &[&a, &b])], &[]),
        ["/dev/vdc3 mirror /dev/vda3 /dev/vdb3"]
    );
    assert_eq!(
        made_of(&[vdev("raidz1", &[&a, &b, &c]), d.clone()], &[]),
        ["raidz1 /dev/vda3 /dev/vdb3 /dev/vdc3", "/dev/vdd3"]
    );
    // Named without its parity.
    assert_eq!(
        made_of(&[vdev("raidz", &[&a, &b, &c])], &[]),
        ["raidz1 /dev/vda3 /dev/vdb3 /dev/vdc3"]
    );

    let mut v = mirror_with(&[a, b.clone(), c.clone(), d.clone()], &[]);
    without_label_hostid(&mut v);
    let pool = at_mut(&mut v, "storage.zfs.tools.imported_pools.0.vdevs");
    set(
        pool,
        "vdevs.rpool.vdevs",
        json(&format!("{{{}}}", leaf3("vda"))),
    );
    let logs = [vdev("mirror", &[&b, &c]), d].join(", ");
    set(pool, "logs", json(&format!("{{{logs}}}")));
    let plan = plan_onto_itself(&v);
    assert_empty!(plan.problems);
    assert_eq!(
        vdev_words(&plan),
        ["/dev/vda3 log mirror /dev/vdb3 /dev/vdc3", "log /dev/vdd3"]
    );
}

/// cmds-2: the single disk after a mirror is a `zpool add -f` right after
/// the create, by the pool's name here; under the source's ashift (the
/// pool's own property 0, the labels' 12) both run inside the one script
/// that sets `zfs_vdev_min_auto_ashift`, so that the added vdev gets it too.
#[test]
fn a_disk_after_a_mirror_is_added_after_the_create() {
    // autorewritten
    let mirror = vdev("mirror", &[&leaf3("vda"), &leaf3("vdb")]);
    let mut v = mirror_with(&[mirror, leaf3("vdc")], &[]);
    let with_hostid = v.clone();
    without_label_hostid(&mut v);
    let b = plan_onto_itself(&v);
    let assemble = b.stage(Stage::Assemble);
    let is_create = |c: &Cmd| c.argv.starts_with(&["zpool".into(), "create".into()]);
    let create = assemble.iter().position(is_create).unwrap();
    assert_eq!(
        assemble[create + 1].argv,
        ["zpool", "add", "-f", "rpool", "/dev/vdc3"]
    );

    // Under the labels' hostid too (F6): the create and the add in one
    // group inside `under_hostid`'s script, so that the added vdev's label
    // carries the source's hostid too and neither holds the lock's file
    // open (`9>&-`).
    for (mut v, ends) in [(v, "; s=$?"), (with_hostid, "; } 9>&-; s=$?")] {
        let pool = at_mut(&mut v, "storage.zfs.tools.imported_pools.0");
        unset(pool, "local_properties.ashift");
        set(pool, "properties.ashift", "0");
        let b = plan_onto_itself(&v);
        assert_empty!(b.problems);
        let assemble = text(b.stage(Stage::Assemble));
        let script = line_of(&assemble, "zfs_vdev_min_auto_ashift");
        let both = "mirror /dev/vda3 /dev/vdb3 && zpool add -f rpool /dev/vdc3";
        assert_has!(script, format!("{both}{ends}"));
        assert_eq!(script.contains("spl_hostid"), ends.contains("9>&-"));
        assert_lacks!(assemble, "\nzpool add");
    }
}

/// Audit r2bsd-1: a pool whose vdev `zpool status -P` names by a GPT label,
/// gptid, diskid or glabel (/dev/gpt/*, /dev/gptid/*, /dev/diskid/*,
/// /dev/label/*) is on a partition of the layout as much as one it names by
/// the partition: load makes the pool, and doesn't refuse the dump.
#[test]
fn audit_r2bsd_1_a_freebsd_vdev_by_label_or_id_is_a_device_of_the_layout() {
    // autorewritten
    let dump = corpus_json("freebsd14");
    assert_has!(dump, r#""zfs0""#);
    // The partition's own name, then each other name GEOM gives vtbd0p3, from
    // what the dump records: its GPT name, its GUID, the disk's ident and its
    // glabel.
    for node in [
        "/dev/vtbd0p3",
        "/dev/gpt/zfs0",
        "/dev/gptid/bc000000-0000-4000-8000-000000000004",
        "/dev/diskid/DISK-BKOIDENT1p3",
        "/dev/label/zdisk",
        "/dev/vtbd0p3.nop",
    ] {
        let mut v = json(&renamed_all(&dump, &[("/dev/vtbd0p3", node)]));
        set(&mut v, "storage.disks.0.serial", "BKOIDENT1");
        if node.starts_with("/dev/label/") {
            set(&mut v, "storage.disks.0.partitions.2.glabel", "zdisk");
        }
        let b = built_on(&v, &[("vtbd0", "vtbd4")], &[]);
        assert_empty!(b.problems, "{node}");
        assert_has!(text(b.stage(Stage::Assemble)), "zpool create", "{node}");
    }
}

// Audit lead-2: a pool dumped during `zpool replace`, or with a hot spare in
// use, has a replacing-N or spare-N vdev.  Passed on to `zpool create`, their
// kinds are refused: "cannot open 'replacing': no such device in /dev",
// "'spare' can be specified only once" (zpool 2.4.5, `create -n`) - at
// assemble, the target's disks already partitioned.  They are made as what
// they end as, said in a note, and the device left out is kept for status's
// close check (`Built::zfs_set_aside`).

#[test]
fn a_plain_mirror_has_nothing_set_aside() {
    let b = pool_plan(&[vdev("mirror", &[&leaf3("vda"), &leaf3("vdb")])], &[]);
    assert_empty!(b.problems);
    assert_eq!(vdev_words(&b), ["mirror /dev/vda3 /dev/vdb3"]);
    assert_empty!(b.zfs_set_aside);
    assert_lacks!(b.notes, "ZFS pool rpool:");
}

/// The new device; the old one is set aside.
#[test]
fn a_replace_in_progress_is_made_with_the_new_device() {
    let b = pool_plan(&[vdev("replacing", &[&leaf3("vda"), &leaf3("vdb")])], &[]);
    assert_empty!(b.problems);
    assert_eq!(vdev_words(&b), ["/dev/vdb3"]);
    assert_eq!(b.zfs_set_aside, ["vda3"]);
    assert_eq!(
        notes_of(&b, "ZFS pool rpool:"),
        [
            "ZFS pool rpool: replacing-0 was a replace in progress when the dump was made; the pool is made with vdb3 in its place, as it is once the replace is done, and nothing is made on vda3"
        ]
    );
}

/// The old device gone (a failed disk replaced): the new one, and nothing set
/// aside.
#[test]
fn a_replace_of_a_gone_device_sets_nothing_aside() {
    // autorewritten
    let replacing = vdev("replacing", &[&leaf3("sdz"), &leaf3("vdb")]);
    let b = pool_plan(&[replacing, leaf3("vda")], &[]);
    assert_empty!(b.problems);
    assert_eq!(vdev_words(&b), ["/dev/vdb3 /dev/vda3"]);
    assert_empty!(b.zfs_set_aside);
    assert_eq!(
        notes_of(&b, "ZFS pool rpool:"),
        [
            "ZFS pool rpool: replacing-0 was a replace in progress when the dump was made; the pool is made with vdb3 in its place, as it is once the replace is done"
        ]
    );
}

/// In a mirror, which was refused before.
#[test]
fn a_replace_in_a_mirror_is_made_with_the_new_device() {
    // autorewritten
    let replacing = vdev("replacing", &[&leaf3("vdb"), &leaf3("vdc")]);
    let b = pool_plan(&[vdev("mirror", &[&leaf3("vda"), &replacing])], &[]);
    assert_empty!(b.problems);
    assert_eq!(vdev_words(&b), ["mirror /dev/vda3 /dev/vdc3"]);
    assert_eq!(b.zfs_set_aside, ["vdb3"]);
    assert_eq!(
        notes_of(&b, "ZFS pool rpool:"),
        [
            "ZFS pool rpool: replacing-0 was a replace in progress when the dump was made; the pool is made with vdc3 in its place, as it is once the replace is done, and nothing is made on vdb3"
        ]
    );
}

/// Added after the create, as any single disk there (audit cmds-2).
#[test]
fn a_replace_after_a_mirror_is_a_vdev_of_its_own() {
    let mirror = vdev("mirror", &[&leaf3("vda"), &leaf3("vdb")]);
    let replacing = vdev("replacing", &[&leaf3("sdz"), &leaf3("vdc")]);
    assert_eq!(
        made_of(&[mirror, replacing], &[]),
        ["mirror /dev/vda3 /dev/vdb3", "/dev/vdc3"]
    );
}

/// The device it stands in for; the spare a spare again.
#[test]
fn a_hot_spare_in_use_is_a_spare_again() {
    // autorewritten
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    let plan = pool_plan(&[vdev("spare", &[&a, &b])], &[&b]);
    assert_empty!(plan.problems);
    assert_eq!(vdev_words(&plan), ["/dev/vda3 spare /dev/vdb3"]);
    assert_eq!(plan.zfs_set_aside, ["vdb3"]);
    assert_starts!(
        plan.notes,
        "ZFS pool rpool: hot spare vdb3 stood in for vda3 (spare-0)"
    );
}

// Audit b3 lead-2-spare-gone: a hot spare in use because the device it stands
// in for is gone (pulled, dead; the pool DEGRADED but working).

/// `zpool status -j`'s leaf GUID for a gone device, once NODE.
fn gone(guid: &str, node: &str) -> String {
    format!(
        r#""{guid}": {{"name": "{guid}", "vdev_type": "disk", "path": "{node}", "state": "CANT_OPEN", "not_present": 1, "was": "{node}"}}"#
    )
}

/// The one of a gone device that has only its GUID, as the text form (`zpool
/// status` without -j) names it.
fn gone_by_guid() -> String {
    leaf("9802388687636346198")
}

/// The spare is made in its place and is no longer a spare: the pool
/// restores, where it was refused (old path unknown).
#[test]
fn a_spare_in_use_for_a_gone_device_takes_its_place() {
    // autorewritten
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    // The gone device's old path is unknown here (vdf1 on the source).
    let was_vdz = gone("9802388687636346198", "/dev/vdz3");
    let plan = pool_plan(&[vdev("spare", &[&was_vdz, &b]), a.clone()], &[&b]);
    assert_empty!(plan.problems);
    assert_eq!(vdev_words(&plan), ["/dev/vdb3 /dev/vda3"]);
    assert_empty!(plan.zfs_set_aside);
    let note = notes_of(
        &plan,
        "ZFS pool rpool: hot spare vdb3 stood in for /dev/vdz3 (spare-0), which was gone when the dump was made; the pool is made with vdb3 in its place",
    );
    assert_has!(note, "vdb3 is no longer a spare");

    assert_eq!(
        made_of(&[vdev("spare", &[&gone_by_guid(), &b]), a], &[&b]),
        ["/dev/vdb3 /dev/vda3"]
    );
}

/// `zpool status -j` keeps the gone device with `not_present` and its old
/// path, which may be the spare's own name now (the disks renamed at boot,
/// z5g): it failed after the wipe ("one or more vdevs refer to the same
/// device").
#[test]
fn a_gone_devices_name_may_be_its_spares_now() {
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    let was_vda = gone("17342617285318675244", "/dev/vda3");
    let plan = pool_plan(&[vdev("spare", &[&was_vda, &a]), b], &[&a]);
    assert_empty!(plan.problems);
    assert_eq!(vdev_words(&plan), ["/dev/vda3 /dev/vdb3"]);
    assert_empty!(plan.zfs_set_aside);
}

#[test]
fn a_spare_in_use_in_a_mirror_takes_the_gone_devices_place() {
    let (a, c) = (leaf3("vda"), leaf3("vdc"));
    let spare = vdev("spare", &[&gone("1234567890123", "/dev/vdb3"), &c]);
    assert_eq!(
        made_of(&[vdev("mirror", &[&a, &spare])], &[&c]),
        ["mirror /dev/vda3 /dev/vdc3"]
    );
}

/// A vdev tree that names one device twice (here a spare-N whose first
/// device's old name is the spare's, with no `not_present` to say it was gone)
/// gets a `zpool create` that zpool refuses at assemble, after the wipe: it is
/// a plan problem instead.
#[test]
fn a_pool_naming_a_device_twice_is_refused() {
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    let again = r#""17342617285318675244": {"name": "17342617285318675244", "vdev_type": "disk", "path": "/dev/vda3"}"#;
    let refused = "ZFS pool rpool: its vdev tree names vda3 more than once";
    let spare = pool_plan(&[vdev("spare", &[again, &a]), b], &[&a]);
    assert_starts!(spare.problems, refused);
    let mirror = pool_plan(&[vdev("mirror", &[&a, again])], &[]);
    assert_starts!(mirror.problems, refused);
}

// BSD night Z: a cache device or hot spare that died, or that was wiped,
// refused the whole restore, though a pool is whole without them; and so did
// the dead disk of a mirror.

#[test]
fn a_gone_hot_spare_is_left_out() {
    // autorewritten
    let (a, b, gone) = (leaf3("vda"), leaf3("vdb"), gone_by_guid());
    let plan = pool_plan(std::slice::from_ref(&a), &[&gone, &b]);
    assert_empty!(plan.problems);
    assert_eq!(vdev_words(&plan), ["/dev/vda3 spare /dev/vdb3"]);
    assert_starts!(
        plan.notes,
        "ZFS pool rpool: its hot spare 9802388687636346198 was gone or empty when the dump was made"
    );
    assert_eq!(made_of(&[a], &[&gone]), ["/dev/vda3"]);
}

#[test]
fn a_gone_disk_of_a_mirror_is_left_out() {
    // autorewritten
    let (a, b, gone) = (leaf3("vda"), leaf3("vdb"), gone_by_guid());
    let one_left = pool_plan(&[vdev("mirror", &[&gone, &b])], &[]);
    assert_empty!(one_left.problems);
    assert_eq!(vdev_words(&one_left), ["/dev/vdb3"]);
    assert_has!(
        one_left.notes,
        "a restore makes mirror-0 without it, one disk, not a mirror.  To add a disk to it after a restore: zpool attach rpool /dev/vdb3 DEVICE"
    );
    let two_left = pool_plan(&[vdev("mirror", &[&a, &gone, &b])], &[]);
    assert_empty!(two_left.problems);
    assert_eq!(vdev_words(&two_left), ["mirror /dev/vda3 /dev/vdb3"]);
    assert_has!(two_left.notes, "a mirror of those left");
}

/// A mirror with nothing left, and a raidz.
#[test]
fn a_pool_that_a_gone_disk_leaves_in_pieces_is_refused() {
    let (a, b, gone) = (leaf3("vda"), leaf3("vdb"), gone_by_guid());
    for vdev in [vdev("mirror", &[&gone]), vdev("raidz1", &[&a, &gone, &b])] {
        let problems = pool_plan(&[vdev], &[]).problems;
        assert_has!(problems, "ZFS vdev 9802388687636346198 ");
    }
}

/// A dead disk's name may be another partition's now: the pool is never made
/// on that one (vda2 has another file system; vda1, a BIOS boot partition,
/// nothing that the dump knows), whatever says that the disk is gone.
#[test]
fn a_gone_disks_name_is_not_taken_for_another_partition() {
    // autorewritten
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    for state in [
        r#""not_present": 1"#,
        r#""state": "OFFLINE""#,
        r#""state": "REMOVED""#,
        r#""state": "UNAVAIL""#,
        r#""state": "FAULTED""#,
    ] {
        for node in ["/dev/vda2", "/dev/vda1"] {
            let gone = leaf(node).replace('}', &format!(", {state}}}"));
            let raidz = pool_plan(&[vdev("raidz1", &[&a, &gone, &b])], &[]);
            let why = format!("ZFS vdev {node} was gone or empty when the dump was made");
            assert_has!(raidz.problems, why, "{state}");
            let mirror = pool_plan(&[vdev("mirror", &[&a, &gone, &b])], &[]);
            let left = vdev_words(&mirror);
            assert_eq!(left, ["mirror /dev/vda3 /dev/vdb3"], "{node} {state}");
        }
    }
}

/// One taken offline that is still the pool's own.
#[test]
fn an_offline_disk_of_the_pool_is_made() {
    let offline = leaf3("vdb").replace('}', r#", "state": "OFFLINE"}"#);
    assert_eq!(
        made_of(&[vdev("mirror", &[&leaf3("vda"), &offline])], &[]),
        ["mirror /dev/vda3 /dev/vdb3"]
    );
}

/// BSD night Z's w70: a disk that a `zpool replace` or `zpool detach` took out
/// of a pool keeps its label, and close looked for the pool there: "the disks
/// don't show it done: not done (not made: /dev/vtbd3)", with all restored.
#[test]
fn a_disk_that_left_its_pool_is_not_looked_for() {
    let b = pool_plan(&[leaf3("vda")], &[]);
    assert_eq!(b.zfs_set_aside, ["vdb3"]);
    assert_starts!(
        b.notes,
        "ZFS pool rpool: vdb3 still had its label, but was no longer in it"
    );
}

// FreeBSD: freebsd15's zroot, and a second disk, vtbd1, with nothing on it.

const ZROOT: &str = "storage.zfs.tools.imported_pools.0.vdevs";
const ZROOT_TOPS: &str = "storage.zfs.tools.imported_pools.0.vdevs.vdevs.zroot.vdevs";

fn with_an_empty_disk() -> Value {
    let mut v = corpus("freebsd15");
    add_disk_like(&mut v, "vtbd0", "vtbd1");
    let empty = disk_mut(&mut v, "vtbd1");
    empty.put("partition_table", Value::Null);
    empty.put("content", Value::Null);
    empty.put("partitions", Vec::<Value>::new());
    v
}

/// `zpool status -j`'s leaf for vtbd1 in STATE.
fn vtbd1(state: &str) -> String {
    leaf("/dev/vtbd1").replace('}', &format!(r#", "state": "{state}"}}"#))
}

/// `with_an_empty_disk` with vtbd1, offline, and zroot's own device in one
/// vdev of KIND.
fn zroot_in_a(kind: &str) -> Value {
    let mut v = with_an_empty_disk();
    let own = at_mut(&mut v, ZROOT_TOPS).compact();
    let own = own.strip_prefix('{').unwrap().strip_suffix('}').unwrap();
    let both = vdev(kind, &[&vtbd1("OFFLINE"), own]);
    set(&mut v, ZROOT_TOPS, json(&format!("{{{both}}}")));
    v
}

/// Offline, or wiped under a pool that still says ONLINE.
#[test]
fn a_cache_on_a_disk_that_holds_nothing_is_left_out() {
    // autorewritten
    for state in ["OFFLINE", "ONLINE"] {
        let mut v = with_an_empty_disk();
        let cache = json(&format!("{{{}}}", vtbd1(state)));
        set(&mut v, &format!("{ZROOT}.l2cache"), cache);
        let b = freebsd_plan(&v);
        assert_empty!(b.problems, "{state}");
        assert_lacks!(words(&b, Stage::Assemble), " cache ", "{state}");
        assert_starts!(
            b.notes,
            "ZFS pool zroot: its cache device /dev/vtbd1 was gone or empty",
            "{state}"
        );
    }
}

/// The spare is made in its place.
#[test]
fn a_spare_stands_in_for_a_disk_that_holds_nothing() {
    let b = freebsd_plan(&zroot_in_a("spare"));
    assert_empty!(b.problems);
    assert_has!(words(&b, Stage::Assemble), " zroot /dev/vtbd4p");
}

/// Refused, and the dump can say so.
#[test]
fn a_raidz_with_a_disk_that_holds_nothing_is_refused() {
    // autorewritten
    let empty = zroot_in_a("raidz1");
    // Offline, and an empty table on it since (n52): as gone.
    let mut with_table = empty.clone();
    let table = json(r#"{"type": "gpt", "sector_size": 512}"#);
    disk_mut(&mut with_table, "vtbd1").put("partition_table", table);
    for v in [empty, with_table] {
        let pool = &v.arr_at(&["storage", "zfs", "tools", "imported_pools"])[0];
        assert_eq!(
            vdev_refusals(&v.layout(), pool),
            [
                "ZFS vdev /dev/vtbd1 was gone or empty when the dump was made, and the pool can't be made without it"
            ]
        );
    }
}

/// BSD night Z: a pool on a disk with a glabel, no table on it.
#[test]
fn a_glabel_on_a_whole_disk_is_that_disk() {
    let mut v = corpus("freebsd15");
    assert_eq!(layout_dev(&v.layout(), "label/tank0"), None);
    set(&mut v, "storage.disks.0.glabel", "tank0");
    let device = layout_dev(&v.layout(), "label/tank0");
    assert_eq!(device.as_deref(), Some("vtbd0"));
}

/// BSD night Z: a pool on a glabel. `glabel label` on its partition once the
/// pool had it was refused, after the wipe ("Can't store metadata on
/// /dev/vtbd4p1: Operation not permitted"): the label is made first, and the
/// pool on it.  Others are the format stage's.
#[test]
fn a_pool_on_a_glabel_is_made_on_the_label() {
    // autorewritten
    let mut v = corpus("freebsd15");
    let partitions = at_mut(&mut v, "storage.disks.0.partitions").as_array_mut();
    let (mut pools, mut others) = (Vec::new(), 0);
    for partition in partitions.unwrap() {
        match partition.str_at(&["content", "type"]) {
            Some("zfs_member") => {
                pools.push(partition.get_str("name").unwrap().replace("vtbd0", "vtbd4"));
                partition.put("glabel", "tank 0");
            }
            Some(_) => (),
            None => {
                partition.put("glabel", "plain");
                others += 1;
            }
        }
    }
    let [pool] = &pools[..] else {
        panic!("{pools:?}")
    };
    let b = freebsd_plan(&v);
    assert_empty!(b.problems);

    let assemble = words(&b, Stage::Assemble);
    let label = format!("glabel label tank 0 /dev/{pool}");
    let order = [&*label, "zpool create", "/dev/label/tank%200"];
    assert_order!(assemble, order);
    let create = &assemble[assemble.find("zpool create").unwrap()..];
    assert_lacks!(create, format!("/dev/{pool}"));

    let format = words(&b, Stage::Format);
    assert_lacks!(format, "glabel label tank 0");
    assert_eq!(format.matches("glabel label plain").count(), others);
}
