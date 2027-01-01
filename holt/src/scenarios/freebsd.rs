//! `FreeBSD`'s dumps on load: no Linux ZFS boot environments, the --pools glob file.

use super::{corpus_dump, member};
use crate::json::Value;
use crate::load::RUN_DIR;

/// Off Linux nothing of `crate::zfs_be` applies: FreeBSD's inactive bectl
/// BE (freebsd14's) gets no backup source at dump, and load, even given
/// one, mounts nothing under run/bko-be and leaves no /run behind.
#[test]
fn freebsd_bes_stay_empty() {
    use crate::load::{Stage, commands::Cmd};
    let mut v = corpus_dump("freebsd14");
    let tools = v.at(&["storage", "zfs", "tools"]).unwrap().clone();
    let (bes, src, w) = crate::zfs_be::dump_sources(Some(crate::other::Family::FreeBsd), &tools, &Value::Null);
    assert!(bes.is_empty() && src.is_empty() && w.is_empty());
    // (On Linux the same pool would have one: the gate is what keeps it out.)
    let (_, src, _) = crate::zfs_be::dump_sources(None, &tools, &Value::Null);
    assert_eq!(src.len(), 1);
    assert_eq!(src[0].path, "/run/bko-be/14.5-RELEASE_2026-11-06_085140");
    let hinted = src[0].to_json();
    let Value::Obj(st) = member(&mut v, "storage") else {
        unreachable!()
    };
    st.retain(|(k, _)| k != "backup_sources");
    st.push(("backup_sources".into(), Value::Arr(vec![hinted])));
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vtbd0".into(), "vtbd0".into())],
            ..Default::default()
        },
    );
    let all: String = b
        .stages
        .iter()
        .flat_map(|(_, c)| c.iter().map(Cmd::shell))
        .collect();
    assert!(!all.contains("bko-be"), "{all}");
    assert!(
        b.stage(Stage::Mount)
            .iter()
            .all(|c| !c.argv.iter().any(|a| a.contains("14.5-RELEASE")))
    );
}

/// --pools on a family other than Linux: the glob file the restore names
/// is written there too.
#[test]
fn freebsd_pools_glob_file() {
    use crate::load::{Stage, commands::Cmd};
    let mut v = corpus_dump("freebsd14");
    let z = member(member(&mut v, "storage"), "zfs");
    let Value::Obj(o) = z else { unreachable!() };
    o.push((
        "left_out_paths".into(),
        Value::Arr(vec![Value::from("/data")]),
    ));
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) =
        crate::load::parse_args(&["l.json".to_string(), "--repo".into(), "/r".into()])
    else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vtbd0".into(), "vtbd0".into())],
            ..Default::default()
        },
    );
    let rs = b.stage(Stage::Restore);
    let want_globs = format!("{RUN_DIR}/restore.globs");
    let w = rs
        .iter()
        .position(|c| c.write.as_deref() == Some(want_globs.as_str()))
        .expect("the glob file is written");
    // The pools' paths, then the backup tool's own files (open question
    // 15), the kept headers' copies too though this layout kept none.
    assert_eq!(
        rs[w].stdin.as_deref(),
        Some(
            "!/data/**\n!/.bko-holt/luks-headers/**\n!/.bko-holt/luks-headers\n!/.bko-holt/system.json\n!/.bko-holt/source-open.json\n!/.bko-holt/**\n!/.bko-holt\n"
        )
    );
    let r = rs
        .iter()
        .position(|c| c.argv.iter().any(|a| a.ends_with("restore.globs")) && c.write.is_none())
        .expect("the restore names it");
    assert!(w < r, "{}", rs.iter().map(Cmd::shell).collect::<String>());
}

/// A dataset with ZFS's own encryption, its raw key in a file on the root's
/// dataset (the X13, 2026-12-28): made with the key where the rescue system
/// has it, it stays locked on the restored system if the file there is another.
#[test]
fn a_zfs_key_file_that_differs_is_said() {
    use crate::load::{Stage, commands::Cmd};
    let build = |loc: &str, extra: &[&str]| {
        let mut v = corpus_dump("freebsd14");
        let tools = member(member(member(&mut v, "storage"), "zfs"), "tools");
        let Value::Arr(ds) = member(tools, "datasets") else {
            unreachable!()
        };
        for d in ds.iter_mut() {
            d.put("encryption", "off");
        }
        ds.push(crate::json::parse(&format!(r#"{{"name": "zroot/secret", "type": "filesystem", "mountpoint": "/secret", "canmount": "on", "mounted": "yes", "encryption": "aes-256-gcm", "encryptionroot": "zroot/secret", "keyformat": "raw", "keylocation": "{loc}", "keystatus": "available", "properties": {{}}}}"#)).unwrap());
        let l = crate::load::layout::Layout::from_json(v).unwrap();
        let mut args = vec!["l.json".to_string()];
        args.extend(extra.iter().map(ToString::to_string));
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&args) else {
            unreachable!()
        };
        crate::load::commands::build(
            &l,
            &o,
            &crate::load::target::Mapping {
                pairs: vec![("vtbd0".into(), "vtbd0".into())],
                ..Default::default()
            },
        )
    };
    let key = ["--key-file", "zroot/secret=/tmp/k"];
    let b = build("file:///root/zfs.key", &key);
    let cmds: Vec<String> = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    // Said, not a stop.
    let what = "warning: ZFS encryption root zroot/secret: the restored /root/zfs.key";
    let check = cmds.iter().find(|c| c.contains(what)).expect("checked");
    assert!(check.contains(") || :"), "{check}");
    let b = build("prompt", &key);
    assert!(b.stage(Stage::Boot).iter().all(|c| !c.shell().contains("the restored /")));
}

/// A UFS's own journal isn't restored over the new one's (the X13,
/// 2026-12-28: 343 of 120,000 files with wrong contents where the source's
/// was the smaller).  One without a journal keeps its file of that name.
#[test]
fn a_ufs_journal_is_left_out_of_the_restore() {
    use crate::load::{Stage, commands::Cmd};
    let restore = |journal: bool, more: &str| {
        let text = corpus_dump("ghostbsd26").pretty();
        let with = text.replacen("newfs -O 2 ", "newfs -O 2 -j ", 1);
        assert_ne!(text, with, "the corpus has a UFS without a journal");
        let mut v = crate::json::parse(if journal { &with } else { &text }).unwrap();
        if !more.is_empty() {
            let Value::Arr(m) = member(member(&mut v, "storage"), "mounts") else {
                unreachable!()
            };
            m.push(crate::json::parse(more).unwrap());
        }
        crate::other::freebsd::journal_paths(&v)
    };
    let var = r#"{"target": "/var/a b", "source": "/dev/ada1p1.eli", "fstype": "ufs", "options": "rw", "device": null}"#;
    assert!(restore(false, var).is_empty());
    assert_eq!(restore(true, ""), ["/.sujournal"]);
    assert_eq!(restore(true, var), ["/.sujournal", "/var/a b/.sujournal"]);
    // The restore's own command says it.
    let mut v = crate::json::parse(&corpus_dump("ghostbsd26").pretty().replacen(
        "newfs -O 2 ",
        "newfs -O 2 -j ",
        1,
    ))
    .unwrap();
    let disk = v.at(&["storage", "disks", "0", "name"]);
    let disk = disk.and_then(Value::as_str).unwrap().to_string();
    v.put("left_out_paths", Value::Arr(Vec::new()));
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) =
        crate::load::parse_args(&["l.json".to_string(), "--repo".into(), "/r".into()])
    else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![(disk.clone(), disk)],
            ..Default::default()
        },
    );
    let said: String = b.stage(Stage::Restore).iter().map(Cmd::shell).collect();
    assert!(said.contains("!/.sujournal"), "{said}");
}

/// Without --repo, the restore stage's notes name each journal to leave out, its
/// path as it is; none where the UFS has no journal.
#[test]
fn by_hand_leaves_out_a_ufs_journal() {
    use crate::load::{Stage, commands::Cmd};
    let said = |newfs: &str| -> String {
        let text = corpus_dump("ghostbsd26").pretty();
        let mut v = crate::json::parse(&text.replacen("newfs -O 2 ", newfs, 1)).unwrap();
        let Value::Arr(m) = member(member(&mut v, "storage"), "mounts") else {
            unreachable!()
        };
        m.push(crate::json::parse(r#"{"target": "/var/a [b]", "source": "/dev/ada1p1.eli", "fstype": "ufs", "options": "rw", "device": null}"#).unwrap());
        let disk = v.at(&["storage", "disks", "0", "name"]);
        let disk = disk.and_then(Value::as_str).unwrap().to_string();
        let l = crate::load::layout::Layout::from_json(v).unwrap();
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()])
        else {
            unreachable!()
        };
        let m = crate::load::target::Mapping {
            pairs: vec![(disk.clone(), disk)],
            ..Default::default()
        };
        let b = crate::load::commands::build(&l, &o, &m);
        b.stage(Stage::Restore).iter().map(Cmd::shell).collect()
    };
    let with = said("newfs -O 2 -j ");
    for path in ["/.sujournal", "/var/a [b]/.sujournal"] {
        assert!(with.contains(&format!("leave out {path} too (")), "{with}");
    }
    let without = said("newfs -O 2 ");
    assert!(!without.contains("sujournal"), "{without}");
}
