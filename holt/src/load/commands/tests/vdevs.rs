//! Tests of commands/vdevs.rs.

use super::{
    add_disk_like, at_mut, corpus_json, corpus_value, freebsd_plan, freebsd_zfs_with, leaf3, text,
    without_label_hostid, words, zfsmirror_built,
};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::vdevs::{guid_text, vdev_refusals};
use crate::load::commands::{Built, build};
use crate::load::layout::Layout;
use crate::load::target::Mapping;

/// A pool's ID in the layout goes into zpool's argv: one that isn't a
/// number is none, so the pool gets a new one, said in a note.
#[test]
fn a_pool_id_that_is_no_number_is_none() {
    let v = |t: &str| crate::json::parse(t).unwrap();
    assert_eq!(
        guid_text(Some(&v(r#""18446744073709551615""#))).as_deref(),
        Some("18446744073709551615")
    );
    assert_eq!(guid_text(Some(&v("777"))).as_deref(), Some("777"));
    for none in [
        r#""""#, r#""-""#, r#""-x""#, r#""77a""#, r#"" 7""#, "null", "-7",
    ] {
        assert_eq!(guid_text(Some(&v(none))), None, "{none}");
    }
}

/// The vdevs that `zpool create`, and any `zpool add` after it, make of
/// POOL, as zpool(8) reads their words: every device after `mirror` or
/// `raidzN` is that group's until the next keyword.  Each (class, kind,
/// devices), sorted.
fn pool_topology(cmds: &[Cmd], pool: &str) -> Vec<(String, String, Vec<String>)> {
    let mut out: Vec<(String, String, Vec<String>)> = Vec::new();
    for c in cmds {
        let a: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        if !matches!(a.as_slice(), ["zpool", "create" | "add", ..]) {
            continue;
        }
        let mut i = 2;
        while a[i].starts_with('-') {
            i += if matches!(a[i], "-o" | "-O" | "-t" | "-R" | "-m") {
                2
            } else {
                1
            };
        }
        assert_eq!(a[i], pool, "{a:?}");
        let (mut class, mut group) = ("data", false);
        for &w in &a[i + 1..] {
            match w {
                "log" | "cache" | "spare" => (class, group) = (w, false),
                "mirror" | "raidz1" | "raidz2" | "raidz3" => {
                    out.push((class.into(), w.into(), Vec::new()));
                    group = true;
                }
                dev if group => out.last_mut().unwrap().2.push(dev.into()),
                dev => out.push((class.into(), "disk".into(), vec![dev.into()])),
            }
        }
    }
    out.iter_mut().for_each(|v| v.2.sort());
    out.sort();
    out
}

/// `zpool create tank mirror a b; zpool add -f tank c` is a mirror and a
/// stripe.  A bare path after `mirror a b` is a third member of the mirror,
/// so a single disk after a group (in zpool status's order) can't just be
/// appended to the create's words: likewise after raidz, and in logs.
#[test]
fn a_single_disk_beside_a_group_stays_its_own_vdev() {
    let disk = |d: &str| {
        format!(r#""/dev/{d}3": {{"name": "/dev/{d}3", "vdev_type": "disk", "path": "/dev/{d}3"}}"#)
    };
    let group = |name: &str, ty: &str, disks: &[&str]| {
        let kids: Vec<String> = disks.iter().map(|d| disk(d)).collect();
        format!(
            r#""{name}": {{"name": "{name}", "vdev_type": "{ty}", "vdevs": {{{}}}}}"#,
            kids.join(", ")
        )
    };
    let vdev = |class: &str, kind: &str, disks: &[&str]| {
        (
            class.to_string(),
            kind.to_string(),
            disks
                .iter()
                .map(|d| format!("/dev/{d}3"))
                .collect::<Vec<_>>(),
        )
    };
    // (the shape, the root's vdevs, the logs, what the source has)
    let shapes = [
        (
            "mirror + disk",
            format!(
                "{}, {}",
                group("mirror-0", "mirror", &["vda", "vdb"]),
                disk("vdc")
            ),
            None,
            vec![
                vdev("data", "disk", &["vdc"]),
                vdev("data", "mirror", &["vda", "vdb"]),
            ],
        ),
        (
            "raidz1 + disk",
            format!(
                "{}, {}",
                group("raidz1-0", "raidz", &["vda", "vdb", "vdc"]),
                disk("vdd")
            ),
            None,
            vec![
                vdev("data", "disk", &["vdd"]),
                vdev("data", "raidz1", &["vda", "vdb", "vdc"]),
            ],
        ),
        (
            "disk, log mirror + log disk",
            disk("vda"),
            Some(format!(
                "{}, {}",
                group("mirror-1", "mirror", &["vdb", "vdc"]),
                disk("vdd")
            )),
            vec![
                vdev("data", "disk", &["vda"]),
                vdev("log", "disk", &["vdd"]),
                vdev("log", "mirror", &["vdb", "vdc"]),
            ],
        ),
    ];
    let mut wrong = Vec::new();
    for (what, root, logs, want) in shapes {
        let mut v = corpus_value("proxmox9-mirror");
        without_label_hostid(&mut v);
        add_disk_like(&mut v, "vdb", "vdc");
        add_disk_like(&mut v, "vdb", "vdd");
        let pool = at_mut(
            &mut v,
            &["storage", "zfs", "tools", "imported_pools", "0", "vdevs"],
        );
        *at_mut(pool, &["vdevs", "rpool", "vdevs"]) =
            crate::json::parse(&format!("{{{root}}}")).unwrap();
        if let Some(l) = logs {
            *at_mut(pool, &["logs"]) = crate::json::parse(&format!("{{{l}}}")).unwrap();
        }
        let b = zfsmirror_built(
            &v.compact(),
            &[
                ("vda", "vda"),
                ("vdb", "vdb"),
                ("vdc", "vdc"),
                ("vdd", "vdd"),
            ],
        );
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        let got = pool_topology(b.stage(Stage::Assemble), "rpool");
        if got != want {
            wrong.push(format!("{what}: made as {got:?}, the source has {want:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Audit r2bsd-1: a pool whose vdev `zpool status -P` names by a GPT label,
/// gptid, diskid or glabel (/dev/gpt/*, /dev/gptid/*, /dev/diskid/*,
/// /dev/label/*) is on a partition of the layout as much as one it names by
/// the partition: load makes the pool, and doesn't refuse the dump.
#[test]
fn audit_r2bsd_1_a_freebsd_vdev_by_label_or_id_is_a_device_of_the_layout() {
    let j = corpus_json("freebsd14");
    assert!(
        j.contains(r#""/dev/vtbd0p3""#) && j.contains(r#""zfs0""#),
        "the corpus changed"
    );
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let mut refused = Vec::new();
    // The partition's own name first (it passes), then each other name GEOM
    // gives vtbd0p3, from what the dump records: its GPT name, its GUID, the
    // disk's ident and its glabel.
    for path in [
        "/dev/vtbd0p3",
        "/dev/gpt/zfs0",
        "/dev/gptid/bc000000-0000-4000-8000-000000000004",
        "/dev/diskid/DISK-BKOIDENT1p3",
        "/dev/label/zdisk",
        "/dev/vtbd0p3.nop",
    ] {
        let mut v = crate::json::parse(&j.replace("/dev/vtbd0p3", path)).unwrap();
        at_mut(&mut v, &["storage", "disks", "0"]).put("serial", "BKOIDENT1");
        if path.starts_with("/dev/label/") {
            at_mut(&mut v, &["storage", "disks", "0", "partitions", "2"]).put("glabel", "zdisk");
        }
        let b = build(
            &Layout::from_json(v).unwrap(),
            &o,
            &Mapping {
                pairs: vec![("vtbd0".into(), "vtbd4".into())],
                ..Mapping::default()
            },
        );
        let made = text(b.stage(Stage::Assemble)).contains("zpool create");
        if !b.problems.is_empty() || !made {
            refused.push(format!(
                "vdev {path}: zpool create planned: {made}, problems {:?}",
                b.problems
            ));
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

/// Audit lead-2: a pool dumped during `zpool replace`, or with a hot spare
/// in use, has a replacing-N or spare-N vdev.  At the top level (no mirror
/// or raidz around it) `vdev_words` passes its kind on to `zpool create`,
/// which refuses it: "cannot open 'replacing': no such device in /dev",
/// "'spare' can be specified only once" (zpool 2.4.5, `create -n`) - at
/// assemble, the target's disks already partitioned.
#[test]
fn a_pool_mid_replace_gives_zpool_no_word_it_refuses() {
    let disk = |d: &str| {
        format!(r#""/dev/{d}3": {{"name": "/dev/{d}3", "vdev_type": "disk", "path": "/dev/{d}3"}}"#)
    };
    let mut wrong = Vec::new();
    for (ty, spares) in [("replacing", None), ("spare", Some(disk("vdb")))] {
        let mut v = corpus_value("proxmox9-mirror");
        let pool = at_mut(
            &mut v,
            &["storage", "zfs", "tools", "imported_pools", "0", "vdevs"],
        );
        *at_mut(pool, &["vdevs", "rpool", "vdevs"]) = crate::json::parse(&format!(
            r#"{{"{ty}-0": {{"name": "{ty}-0", "vdev_type": "{ty}", "vdevs": {{{}, {}}}}}}}"#,
            disk("vda"),
            disk("vdb")
        ))
        .unwrap();
        if let Some(sp) = spares {
            *at_mut(pool, &["spares"]) = crate::json::parse(&format!("{{{sp}}}")).unwrap();
        }
        let b = zfsmirror_built(&v.compact(), &[("vda", "vda"), ("vdb", "vdb")]);
        if !b.problems.is_empty() {
            continue; // refused before anything is written
        }
        for c in b.stage(Stage::Assemble) {
            if !c
                .argv
                .starts_with(&["zpool".to_string(), "create".to_string()])
            {
                continue;
            }
            let count = |w: &str| c.argv.iter().filter(|a| *a == w).count();
            if count("replacing") > 0 || count("spare") > 1 {
                wrong.push(format!("{ty}-0: {}", c.argv.join(" ")));
            }
        }
    }
    assert!(wrong.is_empty(), "zpool refuses these: {wrong:#?}");
}

/// proxmox9-mirror with its root vdev tree ROOT (the members of
/// `zpool status -j`'s root) and its spares SPARES, planned onto its own
/// disks (and vdc, a copy of vdb, where ROOT names it).
fn pool_with_vdevs(root: &str, spares: Option<&str>) -> Built {
    let mut v = corpus_value("proxmox9-mirror");
    without_label_hostid(&mut v);
    let three = root.contains("vdc");
    if three {
        add_disk_like(&mut v, "vdb", "vdc");
    }
    let pool = at_mut(
        &mut v,
        &["storage", "zfs", "tools", "imported_pools", "0", "vdevs"],
    );
    *at_mut(pool, &["vdevs", "rpool", "vdevs"]) =
        crate::json::parse(&format!("{{{root}}}")).unwrap();
    if let Some(sp) = spares {
        *at_mut(pool, &["spares"]) = crate::json::parse(&format!("{{{sp}}}")).unwrap();
    }
    let mut pairs = vec![("vda", "vda"), ("vdb", "vdb")];
    if three {
        pairs.push(("vdc", "vdc"));
    }
    zfsmirror_built(&v.compact(), &pairs)
}

/// rpool's `zpool create`, from its pool name on (the vdev words).
fn create_words(b: &Built) -> String {
    let c = b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| {
            c.argv
                .starts_with(&["zpool".to_string(), "create".to_string()])
        })
        .unwrap_or_else(|| panic!("no zpool create; problems {:?}", b.problems));
    let at = c.argv.iter().position(|a| a == "rpool").unwrap();
    c.argv[at..].join(" ")
}

/// Audit lead-2: what is made of a replace in progress (the new device; the
/// old one is set aside) and of a hot spare in use (the device it stands
/// in for; the spare a spare again), said in a note each, and kept for
/// status's close check (`Built::zfs_set_aside`); in a mirror too, which
/// was refused before.  A plain mirror is as it was.
#[test]
fn a_replace_or_a_spare_in_use_is_made_as_its_end() {
    let (a, b, c) = (leaf3("vda"), leaf3("vdb"), leaf3("vdc"));
    let plain = pool_with_vdevs(
        &format!(
            r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, {b}}}}}"#
        ),
        None,
    );
    assert!(plain.problems.is_empty(), "{:?}", plain.problems);
    assert_eq!(create_words(&plain), "rpool mirror /dev/vda3 /dev/vdb3");
    assert!(plain.zfs_set_aside.is_empty());
    assert!(
        !plain.notes.iter().any(|n| n.contains("ZFS pool rpool:")),
        "{:?}",
        plain.notes
    );

    let replacing = pool_with_vdevs(
        &format!(
            r#""replacing-0": {{"name": "replacing-0", "vdev_type": "replacing", "vdevs": {{{a}, {b}}}}}"#
        ),
        None,
    );
    assert!(replacing.problems.is_empty(), "{:?}", replacing.problems);
    assert_eq!(create_words(&replacing), "rpool /dev/vdb3");
    assert_eq!(replacing.zfs_set_aside, ["vda3"]);
    assert!(
        replacing.notes.iter().any(|n| n
            .starts_with("ZFS pool rpool: replacing-0 was a replace in progress")
            && n.contains("made with vdb3")
            && n.ends_with("nothing is made on vda3")),
        "{:?}",
        replacing.notes
    );

    // The old device gone (a failed disk replaced): the new one, and
    // nothing set aside.
    let gone = r#""/dev/sdz3": {"name": "/dev/sdz3", "vdev_type": "disk", "path": "/dev/sdz3"}"#;
    let b2 = pool_with_vdevs(
        &format!(
            r#""replacing-0": {{"name": "replacing-0", "vdev_type": "replacing", "vdevs": {{{gone}, {b}}}}}, {a}"#
        ),
        None,
    );
    assert!(b2.problems.is_empty(), "{:?}", b2.problems);
    assert_eq!(create_words(&b2), "rpool /dev/vdb3 /dev/vda3");
    assert!(b2.zfs_set_aside.is_empty());

    let spare = pool_with_vdevs(
        &format!(
            r#""spare-0": {{"name": "spare-0", "vdev_type": "spare", "vdevs": {{{a}, {b}}}}}"#
        ),
        Some(&b),
    );
    assert!(spare.problems.is_empty(), "{:?}", spare.problems);
    assert_eq!(create_words(&spare), "rpool /dev/vda3 spare /dev/vdb3");
    assert_eq!(spare.zfs_set_aside, ["vdb3"]);
    assert!(
        spare
            .notes
            .iter()
            .any(|n| n.starts_with("ZFS pool rpool: hot spare vdb3 stood in for vda3 (spare-0)")),
        "{:?}",
        spare.notes
    );

    // In a mirror: mirror-0 {vda3, replacing-1 {vdb3, vdc3}}.
    let in_mirror = pool_with_vdevs(
        &format!(
            r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, "replacing-1": {{"name": "replacing-1", "vdev_type": "replacing", "vdevs": {{{b}, {c}}}}}}}}}"#
        ),
        None,
    );
    assert!(in_mirror.problems.is_empty(), "{:?}", in_mirror.problems);
    assert_eq!(create_words(&in_mirror), "rpool mirror /dev/vda3 /dev/vdc3");
    assert_eq!(in_mirror.zfs_set_aside, ["vdb3"]);

    // A single disk in replace after a mirror is added after the create, as
    // any single disk there (audit cmds-2).
    let after = pool_with_vdevs(
        &format!(
            r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, {b}}}}}, "replacing-1": {{"name": "replacing-1", "vdev_type": "replacing", "vdevs": {{"/dev/sdz3": {{"name": "/dev/sdz3", "vdev_type": "disk", "path": "/dev/sdz3"}}, {c}}}}}"#
        ),
        None,
    );
    assert!(after.problems.is_empty(), "{:?}", after.problems);
    assert_eq!(create_words(&after), "rpool mirror /dev/vda3 /dev/vdb3");
    assert!(
        after.stage(Stage::Assemble).iter().any(|c| c.argv.join(" ")
            == "zpool add -f rpool /dev/vdc3"
            || c.argv
                .iter()
                .any(|w| w.contains("zpool add -f rpool /dev/vdc3"))),
        "{:#?}",
        after
            .stage(Stage::Assemble)
            .iter()
            .map(Cmd::shell)
            .collect::<Vec<_>>()
    );
}

/// Audit b3 lead-2-spare-gone: a hot spare in use because the device it
/// stands in for is gone (pulled, dead; the pool DEGRADED but working).
/// `zpool status -j` keeps the gone device with `not_present` and its old
/// path, which may be the spare's own name now (the disks renamed at boot).
/// The spare is made in its place and is no longer a spare: the pool
/// restores, where it was refused (old path unknown) or failed after the
/// wipe ("one or more vdevs refer to the same device").  The text form
/// (`zpool status` without -j) names the gone device by its GUID.
#[test]
fn a_spare_in_use_for_a_gone_device_takes_its_place() {
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    let gone = |key: &str, path: &str| {
        format!(
            r#""{key}": {{"name": "{key}", "vdev_type": "disk", "path": "{path}", "state": "CANT_OPEN", "not_present": 1, "was": "{path}"}}"#
        )
    };
    let spare_of = |child0: &str, spare: &str| {
        format!(
            r#""spare-0": {{"name": "spare-0", "vdev_type": "spare", "vdevs": {{{child0}, {spare}}}}}"#
        )
    };
    // The gone device's old path unknown here (vdf1 on the source).
    let unknown = pool_with_vdevs(
        &format!(
            "{}, {a}",
            spare_of(&gone("9802388687636346198", "/dev/vdz3"), &b)
        ),
        Some(&b),
    );
    assert!(unknown.problems.is_empty(), "{:?}", unknown.problems);
    assert_eq!(create_words(&unknown), "rpool /dev/vdb3 /dev/vda3");
    assert!(
        unknown.zfs_set_aside.is_empty(),
        "{:?}",
        unknown.zfs_set_aside
    );
    assert!(
        unknown.notes.iter().any(|n| n.starts_with(
            "ZFS pool rpool: hot spare vdb3 stood in for /dev/vdz3 (spare-0), which was gone when the dump was made; the pool is made with vdb3 in its place"
        ) && n.contains("vdb3 is no longer a spare")),
        "{:?}",
        unknown.notes
    );

    // Renamed: the gone device's old name is the spare's now (z5g).
    let renamed = pool_with_vdevs(
        &format!(
            "{}, {b}",
            spare_of(&gone("17342617285318675244", "/dev/vda3"), &a)
        ),
        Some(&a),
    );
    assert!(renamed.problems.is_empty(), "{:?}", renamed.problems);
    assert_eq!(create_words(&renamed), "rpool /dev/vda3 /dev/vdb3");
    assert!(
        renamed.zfs_set_aside.is_empty(),
        "{:?}",
        renamed.zfs_set_aside
    );

    // The text form: a bare GUID, no state, no not_present.
    let guid = r#""9802388687636346198": {"name": "9802388687636346198", "vdev_type": "disk", "path": "9802388687636346198"}"#;
    let text = pool_with_vdevs(&format!("{}, {a}", spare_of(guid, &b)), Some(&b));
    assert!(text.problems.is_empty(), "{:?}", text.problems);
    assert_eq!(create_words(&text), "rpool /dev/vdb3 /dev/vda3");

    // In a mirror too: mirror-0 {vda3, spare-1 {gone, vdc3}}, spare vdc3.
    let c = leaf3("vdc");
    let in_mirror = pool_with_vdevs(
        &format!(
            r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, "spare-1": {{"name": "spare-1", "vdev_type": "spare", "vdevs": {{{}, {c}}}}}}}}}"#,
            gone("1234567890123", "/dev/vdb3")
        ),
        Some(&c),
    );
    assert!(in_mirror.problems.is_empty(), "{:?}", in_mirror.problems);
    assert_eq!(create_words(&in_mirror), "rpool mirror /dev/vda3 /dev/vdc3");

    // Control: the device present, the spare a spare again (as before).
    let present = pool_with_vdevs(&spare_of(&a, &b), Some(&b));
    assert_eq!(create_words(&present), "rpool /dev/vda3 spare /dev/vdb3");
    assert_eq!(present.zfs_set_aside, ["vdb3"]);
}

/// Audit b3 lead-2-spare-gone: a vdev tree that names one device twice
/// (here a spare-N whose first device's old name is the spare's, with no
/// `not_present` to say it was gone) gets a `zpool create` that zpool
/// refuses at assemble, after the wipe: it is a plan problem instead.
#[test]
fn a_pool_naming_a_device_twice_is_refused() {
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    let stale = r#""17342617285318675244": {"name": "17342617285318675244", "vdev_type": "disk", "path": "/dev/vda3"}"#;
    let built = pool_with_vdevs(
        &format!(
            r#""spare-0": {{"name": "spare-0", "vdev_type": "spare", "vdevs": {{{stale}, {a}}}}}, {b}"#
        ),
        Some(&a),
    );
    assert!(
        built
            .problems
            .iter()
            .any(|p| p.starts_with("ZFS pool rpool: its vdev tree names vda3 more than once")),
        "{:?}",
        built.problems
    );
    // A mirror naming one device twice.
    let dup = r#""x": {"name": "x", "vdev_type": "disk", "path": "/dev/vda3"}"#;
    let built = pool_with_vdevs(
        &format!(
            r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{a}, {dup}}}}}"#
        ),
        None,
    );
    assert!(
        built
            .problems
            .iter()
            .any(|p| p.contains("names vda3 more than once")),
        "{:?}",
        built.problems
    );
}

/// BSD night Z: a cache device or hot spare that died, or that was wiped,
/// refused the whole restore, though a pool is whole without them; and so did
/// the dead disk of a mirror.
#[test]
fn a_gone_cache_device_spare_or_mirror_half_is_left_out() {
    let (a, b) = (leaf3("vda"), leaf3("vdb"));
    let gone = r#""5990407340329938835": {"name": "5990407340329938835", "vdev_type": "disk", "path": "5990407340329938835"}"#;
    let says =
        |l: &Built, t: &str| assert!(l.notes.iter().any(|n| n.contains(t)), "{t}: {:?}", l.notes);
    let l = pool_with_vdevs(&a, Some(&format!("{gone}, {b}")));
    assert!(l.problems.is_empty(), "{:?}", l.problems);
    assert_eq!(create_words(&l), "rpool /dev/vda3 spare /dev/vdb3");
    says(
        &l,
        "ZFS pool rpool: its hot spare 5990407340329938835 was gone or empty when the dump was made",
    );
    assert_eq!(
        create_words(&pool_with_vdevs(&a, Some(gone))),
        "rpool /dev/vda3"
    );

    let mirror = |kids: &str| {
        format!(r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{kids}}}}}"#)
    };
    let l = pool_with_vdevs(&mirror(&format!("{gone}, {b}")), None);
    assert!(l.problems.is_empty(), "{:?}", l.problems);
    assert_eq!(create_words(&l), "rpool /dev/vdb3");
    says(
        &l,
        "a restore makes mirror-0 without it, one disk, not a mirror.  To add a disk to it after a restore: zpool attach rpool /dev/vdb3 DEVICE",
    );
    let l = pool_with_vdevs(&mirror(&format!("{a}, {gone}, {b}")), None);
    assert_eq!(create_words(&l), "rpool mirror /dev/vda3 /dev/vdb3");
    says(&l, "a mirror of those left");
    // Controls: a mirror with nothing left, and a raidz, are refused.
    assert!(!pool_with_vdevs(&mirror(gone), None).problems.is_empty());
    let raidz = mirror(&format!("{a}, {gone}, {b}")).replace("mirror", "raidz1");
    let raidz = raidz.replace(r#""vdev_type": "raidz1""#, r#""vdev_type": "raidz""#);
    let l = pool_with_vdevs(&raidz, None);
    assert!(
        l.problems.iter().any(|p| p.contains("5990407340329938835")),
        "{:?}",
        l.problems
    );

    // A raidz whose dead disk's name another partition has now: never made
    // on that (another file system, or nothing that is known), whatever says that it's gone.
    // vda1 has nothing that the dump knows (a BIOS boot partition).
    let states = [
        r#""not_present": 1"#,
        r#""state": "OFFLINE""#,
        r#""state": "REMOVED""#,
        r#""state": "UNAVAIL""#,
        r#""state": "FAULTED""#,
    ];
    for (say, at) in states
        .iter()
        .flat_map(|s| [(s, "/dev/vda2"), (s, "/dev/vda1")])
    {
        let other =
            format!(r#""{at}": {{"name": "{at}", "vdev_type": "disk", "path": "{at}", {say}}}"#);
        let raidz = format!(
            r#""raidz1-0": {{"name": "raidz1-0", "vdev_type": "raidz", "vdevs": {{{a}, {other}, {b}}}}}"#
        );
        let l = pool_with_vdevs(&raidz, None);
        assert!(
            l.problems.iter().any(|p| p.contains(&format!(
                "ZFS vdev {at} was gone or empty when the dump was made"
            ))),
            "{say}: {:?}",
            l.problems
        );
        // And one of a mirror's is left out.
        let l = pool_with_vdevs(&mirror(&format!("{a}, {other}, {b}")), None);
        assert_eq!(
            create_words(&l),
            "rpool mirror /dev/vda3 /dev/vdb3",
            "{say}"
        );
    }
    // One taken offline that is still the pool's own is made.
    let own = b.replace(r#""vdev_type""#, r#""state": "OFFLINE", "vdev_type""#);
    let l = pool_with_vdevs(&mirror(&format!("{a}, {own}")), None);
    assert_eq!(create_words(&l), "rpool mirror /dev/vda3 /dev/vdb3");

    // A cache on a disk that holds nothing now.
    let mut v = corpus_value("freebsd15");
    add_disk_like(&mut v, "vtbd0", "vtbd1");
    let d = at_mut(&mut v, &["storage", "disks"])
        .as_array_mut()
        .unwrap()
        .last_mut()
        .unwrap();
    for k in ["partition_table", "content"] {
        d.put(k, Value::Null);
    }
    d.put("partitions", Vec::<Value>::new());
    let c = crate::json::parse(r#"{"/dev/vtbd1": {"name": "/dev/vtbd1", "vdev_type": "disk", "path": "/dev/vtbd1", "state": "OFFLINE"}}"#).unwrap();
    at_mut(
        &mut v,
        &["storage", "zfs", "tools", "imported_pools", "0", "vdevs"],
    )
    .put("l2cache", c);
    let l = freebsd_plan(&v);
    assert!(l.problems.is_empty(), "{:?}", l.problems);
    assert!(
        !words(&l, Stage::Assemble).contains(" cache "),
        "{}",
        words(&l, Stage::Assemble)
    );
    says(
        &l,
        "ZFS pool zroot: its cache device /dev/vtbd1 was gone or empty",
    );
    // So too one wiped under a pool that still says ONLINE.
    let mut on = v.clone();
    at_mut(
        &mut on,
        &[
            "storage",
            "zfs",
            "tools",
            "imported_pools",
            "0",
            "vdevs",
            "l2cache",
            "/dev/vtbd1",
        ],
    )
    .put("state", "ONLINE");
    let l = freebsd_plan(&on);
    assert!(l.problems.is_empty(), "{:?}", l.problems);
    says(
        &l,
        "ZFS pool zroot: its cache device /dev/vtbd1 was gone or empty",
    );

    // One that a hot spare stands in for: the spare is made in its place.
    let tops = at_mut(
        &mut v,
        &[
            "storage",
            "zfs",
            "tools",
            "imported_pools",
            "0",
            "vdevs",
            "vdevs",
            "zroot",
        ],
    )
    .get_mut("vdevs")
    .unwrap();
    let mut kids = crate::json::parse(r#"{"/dev/vtbd1": {"name": "/dev/vtbd1", "vdev_type": "disk", "path": "/dev/vtbd1", "state": "OFFLINE"}}"#).unwrap();
    for (n, k) in tops.as_object().unwrap().to_vec() {
        kids.put(&n, k);
    }
    let pair = crate::json::Obj::new()
        .set("name", "spare-0")
        .set("vdev_type", "spare")
        .set("vdevs", kids)
        .build();
    *tops = crate::json::Obj::new().set("spare-0", pair).build();
    let l = freebsd_plan(&v);
    assert!(l.problems.is_empty(), "{:?}", l.problems);
    assert!(
        words(&l, Stage::Assemble).contains(" zroot /dev/vtbd4p"),
        "{}",
        words(&l, Stage::Assemble)
    );

    // In a raidz: refused, and the dump can say so.
    let tops = at_mut(
        &mut v,
        &[
            "storage",
            "zfs",
            "tools",
            "imported_pools",
            "0",
            "vdevs",
            "vdevs",
            "zroot",
        ],
    )
    .get_mut("vdevs")
    .unwrap();
    at_mut(tops, &["spare-0"]).put("vdev_type", "raidz");
    let said = vdev_refusals(
        &Layout::from_json(v.clone()).unwrap(),
        &v.arr_at(&["storage", "zfs", "tools", "imported_pools"])[0],
    );
    let want = [
        "ZFS vdev /dev/vtbd1 was gone or empty when the dump was made, and the pool can't be made without it",
    ];
    assert_eq!(said, want);

    // Offline, and an empty table on it since (n52): as gone.
    let tops = at_mut(
        &mut v,
        &[
            "storage",
            "zfs",
            "tools",
            "imported_pools",
            "0",
            "vdevs",
            "vdevs",
            "zroot",
        ],
    )
    .get_mut("vdevs")
    .unwrap();
    at_mut(tops, &["spare-0", "vdevs", "/dev/vtbd1"]).put("state", "OFFLINE");
    at_mut(&mut v, &["storage", "disks", "1"]).put(
        "partition_table",
        crate::json::parse(r#"{"type": "gpt", "sector_size": 512}"#).unwrap(),
    );
    let said = vdev_refusals(
        &Layout::from_json(v.clone()).unwrap(),
        &v.arr_at(&["storage", "zfs", "tools", "imported_pools"])[0],
    );
    assert_eq!(said, want);
}

/// BSD night Z's w70: a disk that a `zpool replace` or `zpool detach` took out
/// of a pool keeps its label, and close looked for the pool there: "the disks
/// don't show it done: not done (not made: /dev/vtbd3)", with all restored.
#[test]
fn a_disk_that_left_its_pool_is_not_looked_for() {
    let b = pool_with_vdevs(&leaf3("vda"), None);
    assert_eq!(b.zfs_set_aside, ["vdb3"]);
    assert!(
        b.notes
            .iter()
            .any(|n| n
                .starts_with("ZFS pool rpool: vdb3 still had its label, but was no longer in it")),
        "{:?}",
        b.notes
    );
    let both = format!(
        r#""mirror-0": {{"name": "mirror-0", "vdev_type": "mirror", "vdevs": {{{}, {}}}}}"#,
        leaf3("vda"),
        leaf3("vdb")
    );
    let b = pool_with_vdevs(&both, None);
    assert!(
        b.zfs_set_aside.is_empty() && !b.notes.iter().any(|n| n.contains("still had its label")),
        "{:?}",
        b.notes
    );
}

/// BSD night Z: a pool on a disk with a glabel, no table on it.
#[test]
fn a_glabel_on_a_whole_disk_is_that_disk() {
    let mut v = freebsd_zfs_with(&[], &[]);
    let of = |v: &Value| {
        crate::other::freebsd::layout_dev(&Layout::from_json(v.clone()).unwrap(), "label/tank0")
    };
    assert_eq!(of(&v), None);
    at_mut(&mut v, &["storage", "disks", "0"]).put("glabel", "tank0");
    assert_eq!(of(&v).as_deref(), Some("vtbd0"));
}

/// BSD night Z: a pool on a glabel. `glabel label` on its partition once the
/// pool had it was refused, after the wipe ("Can't store metadata on
/// /dev/vtbd4p1: Operation not permitted"): the label is made first, and the
/// pool on it.
#[test]
fn a_pool_on_a_glabel_is_made_on_the_label() {
    let mut v = freebsd_zfs_with(&[], &[]);
    let parts = at_mut(&mut v, &["storage", "disks", "0", "partitions"])
        .as_array_mut()
        .unwrap();
    let (mut nodes, mut other) = (String::new(), 0);
    for p in parts.iter_mut() {
        if p.at(&["content", "type"]).and_then(Value::as_str) == Some("zfs_member") {
            p.put("glabel", "tank 0");
            nodes = p.get_str("name").unwrap().replace("vtbd0", "/dev/vtbd4");
        } else if p.at(&["content", "type"]).and_then(Value::as_str).is_none() {
            p.put("glabel", "plain");
            other += 1;
        }
    }
    let b = freebsd_plan(&v);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m = words(&b, Stage::Assemble);
    let label = m
        .find(&format!("glabel label tank 0 {nodes}"))
        .expect("no label");
    let create = m.find("zpool create").unwrap();
    assert!(label < create, "{m}");
    assert!(
        m[create..].contains("/dev/label/tank%200") && !m[create..].contains(&nodes),
        "{m}"
    );
    let f = words(&b, Stage::Format);
    assert!(!f.contains("glabel label tank 0"), "{f}");
    assert_eq!(f.matches("glabel label plain").count(), other, "{f}");
}
