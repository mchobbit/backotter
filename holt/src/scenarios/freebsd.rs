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
    let (bes, src, w) = crate::zfs_be::dump_sources(Some(crate::other::Family::FreeBsd), &tools);
    assert!(bes.is_empty() && src.is_empty() && w.is_empty());
    // (On Linux the same pool would have one: the gate is what keeps it out.)
    let (_, src, _) = crate::zfs_be::dump_sources(None, &tools);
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
/// has it, it must name the source's place again, or it stays locked.
#[test]
fn a_zfs_keys_place_is_the_sources_again() {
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
    let at = |what: &str| cmds.iter().position(|c| c.contains(what));
    let set = at("zfs set keylocation=file:///root/zfs.key zroot/secret").expect("set back");
    // Another key than the restored file's is said, not a stop.
    let check = at("warning: ZFS encryption root zroot/secret: the restored /root/zfs.key").unwrap();
    assert!(check < set && cmds[check].contains(") || :"), "{cmds:?}");
    let b = build("prompt", &key);
    assert!(b.stage(Stage::Boot).iter().any(|c| c.shell().contains("zfs set keylocation=prompt zroot/secret")));
    // Without the key: where it is, and that the backup has it.
    let b = build("file:///root/zfs.key", &[]);
    assert!(
        b.problems.iter().any(|p| p == "ZFS encryption root zroot/secret: give its new key with --key-file zroot/secret=FILE (the source keeps its raw key in /root/zfs.key, which isn't encrypted: restore that file from the backup first, and give it)"),
        "{:?}",
        b.problems
    );
}
