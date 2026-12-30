//! Tests of commands/datasets.rs.

use super::{
    at_mut, built_from, corpus_value, freebsd_plan, freebsd_zfs_with, text, words, zfs_corpus_json,
    zfsmirror_built, zfsmirror_json,
};
use crate::json::Value;
use crate::load::codes::ProblemCode;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::names::{Names, s};
use crate::load::commands::{Builder, Built, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// A pool or dataset has a name ZFS gives, a dataset's mount point and a
/// ZFS backup source stay under the target, and a zvol's node under
/// /dev/zvol: anything else is a problem, so nothing is wiped.  Blanks,
/// quotes and other letters in a mount point are the source's and stay.
#[test]
fn zfs_names_and_mount_points_stay_in_their_place() {
    let corpus = |name: &str| {
        std::fs::read_to_string(format!(
            "{}/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    let ours = |b: &Built| -> Vec<String> {
        b.problems
            .iter()
            .filter(|p| {
                p.contains("not a name ZFS")
                    || p.contains("isn't a safe")
                    || p.contains("not a device under /dev/zvol")
            })
            .cloned()
            .collect()
    };
    let ubuntu = corpus("ubuntu26-zfs");
    assert!(ours(&built_from(&ubuntu, &[])).is_empty());
    // Pools and datasets.
    for bad in ["-x", "1pool", "a@b", "a\\nb", "..", "\u{e9}"] {
        let j = ubuntu.replace(r#""name": "rpool""#, &format!(r#""name": "{bad}""#));
        let p = ours(&built_from(&j, &[]));
        assert!(
            p.iter().any(|p| p.starts_with("ZFS pool "))
                && p.iter().any(|p| p.starts_with("ZFS dataset ")),
            "{bad}: {p:?}"
        );
    }
    let var = r#""name": "rpool/ROOT/ubuntu_atq8qv/var""#;
    let ds = |to: &str| ubuntu.replacen(var, &format!(r#""name": "{to}""#), 1);
    assert_eq!(ubuntu.matches(var).count(), 1);
    for (to, n) in [
        ("rpool/my data", 0),
        ("rpool/-x", 0),
        ("rpool/../x", 1),
        ("rpool//x", 1),
        ("rpool/a'b", 1),
    ] {
        let p = ours(&built_from(&ds(to), &[]));
        assert_eq!(p.len(), n, "{to}: {p:?}");
    }
    let bootfs = r#""bootfs": "-""#;
    assert!(ubuntu.contains(bootfs), "the corpus changed");
    for (to, n) in [("rpool/ROOT/a b", 0), ("", 0), ("rpool/../x", 1)] {
        let j = ubuntu.replacen(bootfs, &format!(r#""bootfs": "{to}""#), 1);
        let p = ours(&built_from(&j, &[]));
        assert_eq!(p.len(), n, "{to}: {p:?}");
    }
    // Mount points: the column, and the property the new dataset gets.
    let word = |mp: &str| {
        let mp = Value::Str(mp.into()).compact();
        format!(r#""mountpoint": {{"value": {mp}, "source": "local"}}"#)
    };
    let set = |col: &str, props: &str| {
        let mut v = crate::json::parse(&ubuntu).unwrap();
        let Some(Value::Arr(a)) = v.at_mut(&["storage", "zfs", "tools", "datasets"]) else {
            unreachable!()
        };
        let d = a
            .iter_mut()
            .find(|d| d.get_str("name") == Some("rpool/ROOT/ubuntu_atq8qv/var"))
            .unwrap();
        *d.at_mut(&["mountpoint"]).unwrap() = Value::Str(col.into());
        *d.at_mut(&["properties"]).unwrap() = crate::json::parse(&format!("{{{props}}}")).unwrap();
        ours(&built_from(&v.pretty(), &[]))
    };
    for good in [
        "none",
        "legacy",
        "-",
        "/srv/my data",
        "/srv/it's",
        "/srv/M\u{fc}sik",
        "/srv/a..b/...",
    ] {
        assert_eq!(set(good, &word(good)), Vec::<String>::new(), "{good}");
    }
    let bad = "/srv/../../x";
    for (col, props) in [
        (bad, word("/srv")),
        ("/srv", word(bad)),
        (bad, word(bad)),
        // Whichever way the property comes into `zfs create`'s words.
        ("/srv", format!("{}, {}", word("/srv"), word(bad))),
        ("/srv", format!(r#""mountpoint={bad}": {{"value": ""}}"#)),
    ] {
        let p = set(col, &props);
        assert!(
            p.len() == 1 && p[0].contains("ubuntu_atq8qv/var: its mount point"),
            "{p:?}"
        );
    }
    // A zvol's link, which would be the node mkfs and cryptsetup write to;
    // udev has `+` for a blank there.
    let zvol = corpus("bs1-ubuntu2610-zfsenc");
    let link = r#""/dev/zvol/rpool/keystore""#;
    assert!(zvol.contains(link));
    assert!(ours(&built_from(&zvol, &[])).is_empty());
    let p = ours(&built_from(
        &zvol.replace(link, r#""/dev/zvol/rpool/../../sda""#),
        &[],
    ));
    assert!(
        p.len() == 1 && p[0].contains("not a device under /dev/zvol"),
        "{p:?}"
    );
    let p = ours(&built_from(
        &zvol.replace(link, r#""/dev/zvol/rpool/my+keystore""#),
        &[],
    ));
    assert!(p.is_empty(), "{p:?}");
    // Backup sources: a boot environment's (its dataset's name too) and a
    // legacy dataset's.
    let truenas = corpus("truenas25");
    assert!(ours(&built_from(&truenas, &[])).is_empty());
    let dev = r#""device": "boot-pool/ROOT/25.10.6/usr""#;
    assert_eq!(truenas.matches(dev).count(), 1);
    let p = ours(&built_from(&truenas.replace(dev, r#""device": "-x""#), &[]));
    assert!(
        p.len() == 1 && p[0].starts_with("ZFS dataset \"-x\": "),
        "{p:?}"
    );
    for (from, to) in [
        (
            r#""path": "/run/bko-be/25.10.6/usr""#,
            r#""path": "/run/bko-be/../../x""#,
        ),
        (r#""path": "/boot/grub""#, r#""path": "/../boot/grub""#),
    ] {
        assert_eq!(truenas.matches(from).count(), 1, "{from}");
        let p = ours(&built_from(&truenas.replace(from, to), &[]));
        assert!(
            p.len() == 1 && p[0].starts_with("the backup source "),
            "{from}: {p:?}"
        );
    }
}

#[test]
fn zfs_create_time_properties() {
    let ds = crate::json::parse(r#"{"name": "rpool/home", "type": "filesystem", "normalization": "formD", "utf8only": "on", "casesensitivity": "sensitive",
            "properties": {"mountpoint": {"value": "/home", "source": "local"}}}"#).unwrap();
    let j = sample::bios_mbr().replace(
        r#""zfs": {"pools_from_labels": [], "tools": null}"#,
        r#""zfs": {"pools_from_labels": [], "tools": {"datasets": [{"name": "rpool", "type": "filesystem", "encryption": "aes-256-gcm"}]}}"#,
    );
    assert!(j.contains("aes-256-gcm"));
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let m = Mapping::default();
    let mut b = Builder {
        layout: &l,
        dumped: &l,
        opts: &o,
        names: Names {
            layout: &l,
            mapping: &m,
            made: BTreeMap::new(),
            nowhere: RefCell::default(),
        },
        problems: vec![],
        notes: vec![],
        codes: vec![],
        note_codes: vec![],
        closers: vec![],
        openers: vec![],
        undo: vec![],
        opened: vec![],
        kept: vec![],
        pools: vec![],
        filesystems: vec![],
        datasets: vec![],
        mount_points: vec![],
        mounted_later: vec![],
        fam: None,
        btrfs: BTreeMap::new(),
        not_made: BTreeMap::new(),
        readonly_later: vec![],
        rules_later: vec![],
        zfs_mounted: std::cell::OnceCell::new(),
        be_mounts: vec![],
        be_restored: vec![],
        key_asks: vec![],
        luks_anew: vec![],
        key_files_added: BTreeMap::new(),
        under: BTreeMap::new(),
        accepted: BTreeSet::new(),
        luks_unread: Vec::new(),
        unmade: BTreeSet::new(),
        lost_said: BTreeSet::new(),
        own_first: None,
        unlisted_btrfs_ways: vec![],
        unlisted_globs: vec![],
        grub_efi_written: None,
        zfs_set_aside: vec![],
        zfs_stale: vec![],
        md_left_out: vec![],
        unbacked: vec![],
        closed: vec![],
        unmounted: vec![],
        left_empty_paths: vec![],
        restore_options: vec![],
        hidden: crate::covered::Hidden::default(),
        moved: vec![],
        moved_globs: vec![],
        moved_dirs: vec![],
        last: crate::load::landing::Last::default(),
    };
    let props = b.ds_props(&ds, false);
    assert!(
        props.contains(&("normalization".into(), "formD".into())),
        "{props:?}"
    );
    assert!(
        props.contains(&("utf8only".into(), "on".into())),
        "{props:?}"
    );
    assert!(
        !props.iter().any(|(k, _)| k == "casesensitivity"),
        "{props:?}"
    );
    let root = crate::json::parse(r#"{"name": "rpool", "type": "filesystem", "encryption": "aes-256-gcm", "encryptionroot": "rpool", "keyformat": "raw",
            "keylocation": "file:///run/keystore/rpool/system.key", "properties": {}}"#).unwrap();
    let props = b.ds_props(&root, true);
    assert!(
        props.contains(&("encryption".into(), "aes-256-gcm".into())),
        "{props:?}"
    );
    assert!(
        props.contains(&("keyformat".into(), "raw".into())),
        "{props:?}"
    );
    assert!(
        props.contains(&("keylocation".into(), format!("file://{RUN_DIR}/keys/rpool"))),
        "{props:?}"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let keystore = crate::json::parse(r#"{"name": "rpool/keystore", "type": "volume", "encryption": "off", "volsize": 20971520, "properties": {}}"#).unwrap();
    let props = b.ds_props(&keystore, false);
    assert!(
        props.contains(&("encryption".into(), "off".into())),
        "{props:?}"
    );
}

/// `keystores()` writes a random raw key only into a mount the dump left
/// out of the backup (report.rs `not_backed_up()`: not in fstab, at /run
/// or under it): Ubuntu's /run/keystore/rpool gets rpool's new key.  The
/// same keystore mounted at /keys (a .mount unit) is backed up, so the
/// restore would write the old key over the new one: load asks for
/// --key-file, and given one writes nothing there.
#[test]
fn keystore_only_where_the_backup_leaves_it_out() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/bs1-ubuntu2610-zfsenc/src.json"
    ))
    .unwrap();
    let plan = |json: &str, extra: &[&str]| {
        let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
        let mut a = vec!["l.json".to_string()];
        a.extend(extra.iter().map(ToString::to_string));
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&a) else {
            unreachable!()
        };
        build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("nvme0n1".into(), "sdq".into())],
                ..Mapping::default()
            },
        )
    };
    let need = "ZFS encryption root rpool: give its new key with --key-file rpool=FILE".to_string();
    let b = plan(&j, &[]);
    let fmt = text(b.stage(Stage::Format));
    assert!(
        fmt.contains("mount /dev/mapper/keystore-rpool /run/bko-holt/keystore\n"),
        "{fmt}"
    );
    assert!(
        fmt.contains("install -m 400 /run/bko-holt/keys/rpool /run/bko-holt/keystore/system.key\n"),
        "{fmt}"
    );
    assert!(!b.problems.contains(&need), "{:?}", b.problems);
    let keys = j.replace("/run/keystore/rpool", "/keys");
    let k = plan(&keys, &[]);
    assert!(k.problems.contains(&need), "{:?}", k.problems);
    let kc = k.coded_problems();
    let p = kc.iter().find(|p| p.text == need).unwrap();
    assert_eq!(
        (
            p.code,
            p.str_field("name"),
            p.str_field("group"),
            p.str_field("kind")
        ),
        (
            ProblemCode::KeyNeeded,
            Some("rpool"),
            Some("rpool"),
            Some("zfs")
        )
    );
    assert!(!text(k.stage(Stage::Format)).contains("/run/bko-holt/keystore"));
    let k = plan(&keys, &["--key-file", "rpool=/root/rpool.key"]);
    assert!(!text(k.stage(Stage::Format)).contains("/run/bko-holt/keystore"));
    assert_eq!(k.problems, b.problems);
}

/// ZFS allows spaces in a volume's name; udev's link to it has `+` for
/// each.  The volume is made in assemble, before the LUKS on it, and both
/// that and the open stage wait for that link.
#[test]
fn a_zvol_with_a_space_in_its_name_is_found_by_its_link() {
    let j = zfsmirror_json()
        .replace("/dev/zvol/rpool/keystore", "/dev/zvol/rpool/my+keys")
        .replace("rpool/keystore", "rpool/my keys");
    let b = zfsmirror_built(&j, &[("vda", "sdq"), ("vdb", "sdr")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let node = "/dev/zvol/rpool/my+keys".to_string();
    assert!(b.made.contains(&("zd0".to_string(), node)), "{:?}", b.made);
    let a = text(b.stage(Stage::Assemble));
    let at = |s: &str| a.find(s).unwrap_or_else(|| panic!("no {s} in {a}"));
    let made = at("-o encryption=off 'rpool/my keys'\n");
    let wait = at("[ -b /dev/zvol/rpool/my+keys ]");
    let luks = at("cryptsetup open /dev/zvol/rpool/my+keys ");
    assert!(made < wait && wait < luks, "{a}");
    let o = text(b.stage(Stage::Open));
    assert!(o.contains("[ -b /dev/zvol/rpool/my+keys ]"), "{o}");
}

/// A sparse zvol (`zfs create -s -V`, Proxmox's thin provisioning) has no
/// refreservation set, so the dump records none; `zfs create -V` without -s
/// reserves the whole volume.  It must be made with -s, or with
/// refreservation=none.
#[test]
fn a_sparse_zvol_is_made_sparse() {
    let create = |v: &Value| {
        let b = built_from(&v.compact(), &[]);
        b.stage(Stage::Assemble)
            .iter()
            .chain(b.stage(Stage::Format))
            .find(|c| {
                c.argv
                    .starts_with(&["zfs".to_string(), "create".to_string()])
                    && c.argv
                        .last()
                        .is_some_and(|d| d == "rpool/data/vm-100-disk-0")
            })
            .expect("the zvol's zfs create")
            .argv
            .clone()
    };
    // As dumped, a thick one: its reservation is replayed.
    let mut v = corpus_value("proxmox9");
    let thick = create(&v);
    assert!(
        thick.contains(&"refreservation=70254592".to_string()),
        "{thick:?}"
    );
    // The same volume made sparse: `zfs get -s local,received` lists no
    // refreservation for it.
    let vol = at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|d| d.get("name").and_then(Value::as_str) == Some("rpool/data/vm-100-disk-0"))
        .unwrap();
    let Value::Obj(props) = at_mut(vol, &["properties"]) else {
        panic!("no properties");
    };
    props.retain(|(k, _)| k != "refreservation");
    let sparse = create(&v);
    assert!(
        sparse
            .iter()
            .any(|a| a == "-s" || a == "refreservation=none"),
        "a sparse zvol is made thick (no -s, no refreservation=none): {sparse:?}"
    );
}

/// The one command of B that makes the dataset DS (`zfs create` or `zfs
/// clone`), in whatever stage.
fn making<'a>(b: &'a Built, ds: &str) -> &'a [String] {
    let v: Vec<&Cmd> = b
        .stages
        .iter()
        .flat_map(|(_, c)| c)
        .filter(|c| {
            c.argv.first().is_some_and(|a| a == "zfs")
                && c.argv.get(1).is_some_and(|a| a == "create" || a == "clone")
                && c.argv.last().is_some_and(|a| a == ds)
        })
        .collect();
    assert_eq!(v.len(), 1, "one command makes {ds}: {:?}", b.problems);
    &v[0].argv
}

/// Whether ARGV has `-o PROP`.
fn has_o(argv: &[String], prop: &str) -> bool {
    argv.windows(2).any(|w| w[0] == "-o" && w[1] == prop)
}

/// A dataset of the corpus dump V, to be edited.
fn dataset_mut<'a>(v: &'a mut Value, name: &str) -> &'a mut Value {
    v.at_mut(&["storage", "zfs", "tools", "datasets"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .iter_mut()
        .find(|d| d.get_str("name") == Some(name))
        .unwrap_or_else(|| panic!("no dataset {name}"))
}

/// Adds to V a copy of the dataset LIKE, its fields replaced by EDITS's and
/// its `zfs get -s local` properties by PROPS.
fn add_dataset(v: &mut Value, like: &str, edits: &str, props: &str) {
    let mut d = dataset_mut(v, like).clone();
    for (k, x) in crate::json::parse(edits).unwrap().as_object().unwrap() {
        d.put(k, x.clone());
    }
    d.put("properties", crate::json::parse(props).unwrap());
    v.at_mut(&["storage", "zfs", "tools", "datasets"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .push(d);
}

/// `bectl activate` of a new BE and a dump before the reboot: the pool's
/// bootfs is the new BE (canmount=noauto, mountpoint=/, not mounted), the
/// booted one is default.  The backup holds default's files, so default
/// alone is mounted at the target's / (or the plan is refused).
#[test]
fn audit_zfs1_only_the_booted_be_is_mounted_at_the_root() {
    let new = "zroot/ROOT/14.5-RELEASE_2026-11-06_085140";
    let pairs = [("vtbd0", "vtbd1")];
    // The datasets with mountpoint=/ that the mount stage mounts, in order.
    let at_root = |b: &Built| -> Vec<String> {
        b.stage(Stage::Mount)
            .iter()
            .filter(|c| c.argv.starts_with(&["zfs".into(), "mount".into()]))
            .map(|c| c.argv.last().unwrap().clone())
            .filter(|d| d.starts_with("zroot/ROOT/"))
            .collect()
    };
    let mut v = zfs_corpus_json("freebsd14");
    let before = zfsmirror_built(&v.compact(), &pairs);
    assert!(before.problems.is_empty(), "{:?}", before.problems);
    assert_eq!(at_root(&before), ["zroot/ROOT/default"]);
    v.at_mut(&[
        "storage",
        "zfs",
        "tools",
        "imported_pools",
        "0",
        "properties",
    ])
    .unwrap()
    .put("bootfs", new);
    let b = zfsmirror_built(&v.compact(), &pairs);
    let set: Vec<String> = text(b.stage(Stage::Format))
        .lines()
        .filter(|l| l.starts_with("zpool set bootfs="))
        .map(str::to_string)
        .collect();
    let refused = b.problems.iter().any(|p| p.contains(new));
    // The new BE has no backup source (FreeBSD's have none), so it comes
    // back empty: the bootfs must be the booted one, or the machine
    // doesn't boot.
    assert!(
        refused
            || at_root(&b) == ["zroot/ROOT/default"]
                && set == ["zpool set bootfs=zroot/ROOT/default zroot"],
        "mounted at /, each over the one before: {:?}; then {set:?}; problems {:?}",
        at_root(&b),
        b.problems
    );
}

/// `zfs clone tank/secure@s tank/work` under an unencrypted pool: the clone
/// keeps its origin's key, so its encryptionroot is tank/secure, which is
/// no ancestor of it.  It comes back encrypted (or the plan is refused),
/// never as a plain dataset that the restore writes in clear.
#[test]
fn audit_zfs2_a_clone_of_an_encrypted_dataset() {
    let mut v = zfs_corpus_json("debian13-zfs");
    add_dataset(
        &mut v,
        "rpool/srv",
        r#"{"name": "rpool/secure", "mountpoint": "/secure", "encryption": "aes-256-gcm",
            "encryptionroot": "rpool/secure", "keyformat": "passphrase",
            "keylocation": "prompt", "keystatus": "available"}"#,
        r#"{"mountpoint": {"value": "/secure", "source": "local"},
            "keylocation": {"value": "prompt", "source": "local"}}"#,
    );
    add_dataset(
        &mut v,
        "rpool/srv",
        r#"{"name": "rpool/work", "mountpoint": "/work", "encryption": "aes-256-gcm",
            "encryptionroot": "rpool/secure", "keyformat": "passphrase",
            "keylocation": "none", "keystatus": "available", "origin": "rpool/secure@s"}"#,
        r#"{"mountpoint": {"value": "/work", "source": "local"}}"#,
    );
    let b = built_from(
        &v.compact(),
        &["--key-file", "rpool/secure=/root/secure.key"],
    );
    let secure = making(&b, "rpool/secure");
    assert!(has_o(secure, "encryption=aes-256-gcm"), "{secure:?}");
    let work = making(&b, "rpool/work");
    let encrypted = work[1] == "clone"
        || work
            .windows(2)
            .any(|w| w[0] == "-o" && w[1].starts_with("encryption=") && w[1] != "encryption=off");
    let refused = b.problems.iter().any(|p| p.contains("rpool/work"));
    assert!(
        encrypted || refused,
        "rpool/work is made unencrypted: {work:?}; problems {:?}; notes {:?}",
        b.problems,
        b.notes
    );
}

/// A sparse volume (`zfs create -s`, Proxmox VE's local-zfs) has
/// refreservation at its default, none, so `zfs get -s local` doesn't list
/// it.  It comes back sparse: made with -s or refreservation=none.
#[test]
fn audit_zfs4_a_sparse_zvol_stays_sparse() {
    let zvol = "rpool/data/vm-100-disk-0";
    let mut v = zfs_corpus_json("proxmox9");
    let thick = built_from(&v.compact(), &[]);
    let a = making(&thick, zvol);
    assert!(a.iter().any(|w| w.starts_with("refreservation=")), "{a:?}");
    assert!(!a.iter().any(|w| w == "-s"), "{a:?}");
    dataset_mut(&mut v, zvol).put(
        "properties",
        crate::json::parse(r#"{"volsize": {"value": "214748364800", "source": "local"}}"#).unwrap(),
    );
    dataset_mut(&mut v, zvol).put("volsize", 214_748_364_800_u64);
    let b = built_from(&v.compact(), &[]);
    let a = making(&b, zvol);
    assert!(
        a.iter().any(|w| w == "-s") || has_o(a, "refreservation=none"),
        "a sparse volume is made thick: {a:?}; problems {:?}",
        b.problems
    );
}

/// normalization, utf8only and casesensitivity are inherited from the
/// parent by a new dataset, so a child set back to the default needs them
/// said: `zfs create -o normalization=none -o utf8only=off rpool/legacy`
/// under formD (non-UTF-8 names), and a casesensitive child of a
/// case-insensitive parent.
#[test]
fn audit_zfs7_a_default_under_a_parent_that_differs() {
    let mut v = zfs_corpus_json("debian13-zfs");
    for (name, fields) in [
        (
            "rpool/legacy",
            r#""normalization": "none", "utf8only": "off""#,
        ),
        ("rpool/share", r#""casesensitivity": "insensitive""#),
        ("rpool/share/exact", r#""casesensitivity": "sensitive""#),
    ] {
        let at = name.trim_start_matches("rpool");
        add_dataset(
            &mut v,
            "rpool/srv",
            &format!(r#"{{"name": "{name}", "mountpoint": "{at}", {fields}}}"#),
            &format!(r#"{{"mountpoint": {{"value": "{at}", "source": "local"}}}}"#),
        );
    }
    let b = built_from(&v.compact(), &[]);
    let share = making(&b, "rpool/share");
    assert!(has_o(share, "casesensitivity=insensitive"), "{share:?}");
    let missing: Vec<String> = [
        ("rpool/legacy", "normalization=none"),
        ("rpool/legacy", "utf8only=off"),
        ("rpool/share/exact", "casesensitivity=sensitive"),
    ]
    .iter()
    .filter(|(ds, p)| !has_o(making(&b, ds), p))
    .map(|(ds, p)| format!("{ds} isn't made with {p}: {:?}", making(&b, ds)))
    .collect();
    assert!(missing.is_empty(), "{missing:#?}");
}

/// zfs-7's controls: a child with its parent's values is made as before
/// (formD said, as it isn't the default; the default unsaid under a parent
/// that has it too), and a field the dump has as `-` stays unsaid.
#[test]
fn zfs7_a_child_like_its_parent_is_made_as_before() {
    let mut v = zfs_corpus_json("debian13-zfs");
    for (name, fields) in [
        (
            "rpool/legacy",
            r#""normalization": "none", "utf8only": "off""#,
        ),
        (
            "rpool/legacy/old",
            r#""normalization": "none", "utf8only": "off""#,
        ),
        (
            "rpool/unknown",
            r#""normalization": "-", "utf8only": "-", "casesensitivity": "-""#,
        ),
    ] {
        let at = name.trim_start_matches("rpool");
        add_dataset(
            &mut v,
            "rpool/srv",
            &format!(r#"{{"name": "{name}", "mountpoint": "{at}", {fields}}}"#),
            &format!(r#"{{"mountpoint": {{"value": "{at}", "source": "local"}}}}"#),
        );
    }
    let b = built_from(&v.compact(), &[]);
    let srv = making(&b, "rpool/srv");
    assert!(
        has_o(srv, "normalization=formD") && has_o(srv, "utf8only=on"),
        "{srv:?}"
    );
    let zpl = |ds: &str| -> Vec<String> {
        making(&b, ds)
            .iter()
            .filter(|w| {
                ["normalization=", "utf8only=", "casesensitivity="]
                    .iter()
                    .any(|p| w.starts_with(p))
            })
            .cloned()
            .collect()
    };
    assert_eq!(zpl("rpool/legacy"), ["normalization=none", "utf8only=off"]);
    assert!(
        zpl("rpool/legacy/old").is_empty(),
        "{:?}",
        zpl("rpool/legacy/old")
    );
    assert!(
        zpl("rpool/unknown").is_empty(),
        "{:?}",
        zpl("rpool/unknown")
    );
}

/// void-zbm's dump edited by EDIT: (the datasets the mount stage mounts at
/// the target's `/`, in order; the format stage's `zpool set bootfs=`
/// lines; the build).
fn void_zbm_roots(guest: &str, edit: &dyn Fn(&mut Value)) -> (Vec<String>, Vec<String>, Built) {
    let mut v = zfs_corpus_json(guest);
    edit(&mut v);
    let b = zfsmirror_built(&v.compact(), &[("vda", "vdb")]);
    let roots = b
        .stage(Stage::Mount)
        .iter()
        .filter(|c| c.argv.starts_with(&["zfs".into(), "mount".into()]))
        .map(|c| c.argv.last().unwrap().clone())
        .filter(|d| d.starts_with("zroot/ROOT/"))
        .collect();
    let set = text(b.stage(Stage::Format))
        .lines()
        .filter(|l| l.starts_with("zpool set bootfs="))
        .map(str::to_string)
        .collect();
    (roots, set, b)
}

/// The pool's bootfs set to the BE ZFSBootMenu didn't boot (void-zbm's
/// void-6.18, `zpool set bootfs` or the menu's default).
fn bootfs_is_the_other(v: &mut Value) {
    v.at_mut(&[
        "storage",
        "zfs",
        "tools",
        "imported_pools",
        "0",
        "properties",
    ])
    .unwrap()
    .put("bootfs", "zroot/ROOT/void-6.18");
}

/// The dump's backup source for DS left out (it had none).
fn no_source_for(v: &mut Value, ds: &str) {
    v.at_mut(&["storage", "backup_sources"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .retain(|b| b.get_str("source") != Some(ds));
}

/// Linux (zfs-1): a bootfs BE that the backup has no files for (no backup
/// source: its key wasn't loaded, ZFSBootMenu hides it, an older dump) is
/// neither mounted over the booted root nor left the bootfs, which would be
/// an empty dataset; the booted root is the bootfs, and a note says so.
#[test]
fn an_unbacked_bootfs_be_is_not_mounted_at_the_root() {
    let other = "zroot/ROOT/void-6.18";
    let booted = vec!["zroot/ROOT/void".to_string()];
    let set_booted = vec!["zpool set bootfs=zroot/ROOT/void zroot".to_string()];
    let said = |b: &Built| {
        b.notes.iter().any(|n| {
            n.starts_with(&format!(
                "ZFS pool zroot: its bootfs {other} isn't the booted root (zroot/ROOT/void)"
            ))
        })
    };
    // No source of its own.
    let (roots, set, b) = void_zbm_roots("void-zbm", &|v| {
        bootfs_is_the_other(v);
        no_source_for(v, other);
    });
    assert_eq!((&roots, &set), (&booted, &set_booted));
    assert!(said(&b), "{:?}", b.notes);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // Locked: an encryption root of its own whose key wasn't loaded.
    let (roots, set, b) = void_zbm_roots("void-zbm-enc", &|v| {
        bootfs_is_the_other(v);
        let d = dataset_mut(v, other);
        d.put("keystatus", "unavailable");
        d.put("encryptionroot", other);
        no_source_for(v, other);
    });
    assert_eq!((&roots, &set), (&booted, &set_booted));
    assert!(said(&b), "{:?}", b.notes);
    // ZFSBootMenu's org.zfsbootmenu:active=off: no BE, so no source.
    let (roots, set, b) = void_zbm_roots("void-zbm", &|v| {
        bootfs_is_the_other(v);
        let d = dataset_mut(v, other);
        let mut p = d.get("properties").cloned().unwrap();
        p.put(
            "org.zfsbootmenu:active",
            crate::json::parse(r#"{"value": "off", "source": "local"}"#).unwrap(),
        );
        d.put("properties", p);
        no_source_for(v, other);
    });
    assert_eq!((&roots, &set), (&booted, &set_booted));
    assert!(said(&b), "{:?}", b.notes);
}

/// Linux (zfs-1's second trigger): a BE mounted elsewhere when the dump was
/// made (`mount -t zfs -o zfsutil`) says mounted=yes, so the dump takes it
/// for a booted one and gives it no source.  Only the mount table's `/` is
/// mounted at the target's root, whichever is the bootfs.
#[test]
fn a_be_mounted_elsewhere_at_dump_is_not_mounted_at_the_root() {
    let other = "zroot/ROOT/void-6.18";
    let booted = vec!["zroot/ROOT/void".to_string()];
    let set_booted = vec!["zpool set bootfs=zroot/ROOT/void zroot".to_string()];
    for bootfs_other in [false, true] {
        let (roots, set, b) = void_zbm_roots("void-zbm", &|v| {
            if bootfs_other {
                bootfs_is_the_other(v);
            }
            dataset_mut(v, other).put("mounted", "yes");
            no_source_for(v, other);
        });
        assert_eq!((&roots, &set), (&booted, &set_booted), "{bootfs_other}");
        assert!(
            b.notes.iter().any(|n| n.starts_with(&format!(
                "ZFS: {other} (mountpoint /) isn't mounted for the restore: {other} isn't the booted root (zroot/ROOT/void)"
            ))),
            "{:?}",
            b.notes
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
    }
}

/// zfs-1's descendants: a child of a BE that isn't the booted root, here
/// one mounted elsewhere at dump time (no source), whose mountpoint (/var,
/// canmount=on) is the booted root's child's too, is made but not mounted
/// (mounted, it would cover the booted one's /var and take its files),
/// with a note; the booted root's own child is mounted.
#[test]
fn a_child_of_a_be_that_isnt_booted_is_not_mounted() {
    let other = "zroot/ROOT/void-6.18";
    let (mounted, _, b) = void_zbm_roots("void-zbm", &|v| {
        dataset_mut(v, other).put("mounted", "yes");
        no_source_for(v, other);
        add_dataset(
            v,
            "zroot/home",
            r#"{"name": "zroot/ROOT/void/var", "mountpoint": "/var", "canmount": "on", "mounted": "yes"}"#,
            "{}",
        );
        add_dataset(
            v,
            "zroot/home",
            r#"{"name": "zroot/ROOT/void-6.18/var", "mountpoint": "/var", "canmount": "on", "mounted": "no"}"#,
            "{}",
        );
    });
    assert_eq!(mounted, ["zroot/ROOT/void", "zroot/ROOT/void/var"]);
    making(&b, "zroot/ROOT/void-6.18/var");
    assert!(
        b.notes.iter().any(|n| n.starts_with(&format!(
            "ZFS: {other}/var (mountpoint /var) isn't mounted for the restore: {other} isn't the booted root (zroot/ROOT/void)"
        ))),
        "{:?}",
        b.notes
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// The neighbours zfs-1's fix must not move: a bootfs BE that has its own
/// backup source stays the bootfs, restored where the backup mounted it
/// (not at `/`), with no note; void-zbm as dumped mounts the booted root
/// alone and keeps it the bootfs.
#[test]
fn a_backed_up_bootfs_be_stays_the_bootfs() {
    let (roots, set, b) = void_zbm_roots("void-zbm", &bootfs_is_the_other);
    assert_eq!(roots, ["zroot/ROOT/void"]);
    assert_eq!(set, ["zpool set bootfs=zroot/ROOT/void-6.18 zroot"]);
    assert!(
        text(b.stage(Stage::Mount)).contains(
            "mount -t zfs -o zfsutil zroot/ROOT/void-6.18 /mnt/bko-target/run/bko-be/void-6.18\n"
        ),
        "{}",
        text(b.stage(Stage::Mount))
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("isn't the booted root")),
        "{:?}",
        b.notes
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (roots, set, b) = void_zbm_roots("void-zbm", &|_| {});
    assert_eq!(roots, ["zroot/ROOT/void"]);
    assert_eq!(set, ["zpool set bootfs=zroot/ROOT/void zroot"]);
    assert!(
        !b.notes.iter().any(|n| n.contains("isn't the booted root")),
        "{:?}",
        b.notes
    );
}

/// BSD night Z, 2026-12-28: a `filesystem_limit` set anywhere has zfs keep
/// `filesystem_count` and `snapshot_count` on every dataset, listed as set
/// there: `zfs create` refused them, after the wipe ("'filesystem_count' is
/// readonly").
#[test]
fn zfs_counts_of_a_limit_are_not_set() {
    let v = freebsd_zfs_with(
        &[],
        &[(
            "zroot/lim",
            &[("mountpoint", "/zroot/lim")],
            &[
                ("filesystem_limit", "5"),
                ("filesystem_count", "0"),
                ("snapshot_limit", "7"),
                ("snapshot_count", "2"),
            ],
        )],
    );
    let f = words(&freebsd_plan(&v), Stage::Format);
    let l = f.lines().find(|l| l.ends_with(" zroot/lim")).unwrap();
    assert_eq!(
        l,
        "zfs create -u -o filesystem_limit=5 -o snapshot_limit=7 zroot/lim"
    );
}

/// BSD night Z: a `FreeBSD` dump lists no backup sources, so a legacy dataset
/// was never mounted for the restore: its files went into the directory below
/// it, and the restored system mounted the empty dataset over them.
#[test]
fn a_freebsd_legacy_dataset_is_mounted_where_the_source_had_it() {
    let mut v = freebsd_zfs_with(
        &[
            ("/leg", "zroot/leg"),
            ("/jail/x/data", "zroot/byhand"),
            ("/old", "zroot/leg@old"),
        ],
        &[
            (
                "zroot/leg",
                &[("mountpoint", "legacy")],
                &[("mountpoint", "legacy")],
            ),
            (
                "zroot/byhand",
                &[("mountpoint", "legacy")],
                &[("mountpoint", "legacy")],
            ),
            (
                "zroot/idle",
                &[("mountpoint", "legacy"), ("mounted", "no")],
                &[("mountpoint", "legacy")],
            ),
        ],
    );
    let fstab = at_mut(&mut v, &["storage", "fstab"])
        .as_array_mut()
        .unwrap();
    for (ds, at) in [("zroot/leg", "/leg"), ("zroot/idle", "/idle")] {
        fstab.push(
            crate::json::Obj::new()
                .set("spec", ds)
                .set("file", at)
                .set("type", "zfs")
                .set("options", "rw")
                .set("resolves_to", Value::Null)
                .build(),
        );
    }
    let b = freebsd_plan(&v);
    let m = words(&b, Stage::Mount);
    for l in [
        "mount -t zfs zroot/leg /mnt/bko-target/leg",
        "mount -t zfs zroot/byhand /mnt/bko-target/jail/x/data",
    ] {
        assert_eq!(m.lines().filter(|x| *x == l).count(), 1, "{l}: {m}");
    }
    assert!(!m.contains("leg@old") && !m.contains("zroot/idle"), "{m}");
    let said: Vec<&String> = b
        .notes
        .iter()
        .filter(|n| n.starts_with("fstab's "))
        .collect();
    assert_eq!(
        said,
        [
            "fstab's /idle is the ZFS dataset zroot/idle, which wasn't mounted there when the dump was made; not mounted for the restore"
        ]
    );
}

/// BSD night Z: load says which datasets a `FreeBSD` backup lacks, however
/// little they hold, and that a boot environment among them can't be started
/// (load/zfslost.rs); but not one that the dump knows to be empty.
#[test]
fn a_freebsd_dataset_that_was_not_mounted_is_said() {
    let v = freebsd_zfs_with(
        &[],
        &[
            (
                "zroot/conf",
                &[("mounted", "no"), ("referenced", "106496")],
                &[],
            ),
            (
                "zroot/empty",
                &[("mounted", "no"), ("referenced", "98304")],
                &[],
            ),
            (
                "zroot/ROOT/old",
                &[
                    ("mounted", "no"),
                    ("referenced", "1610612736"),
                    ("canmount", "noauto"),
                    ("mountpoint", "/"),
                ],
                &[],
            ),
        ],
    );
    let said = |v: &Value| -> Vec<String> {
        freebsd_plan(v)
            .notes
            .into_iter()
            .filter(|n| n.starts_with("ZFS "))
            .collect()
    };
    let small = "zroot/ROOT (96 KiB), zroot/usr (96 KiB), zroot/var (96 KiB), zroot/conf (104 KiB), zroot/empty (96 KiB); they are made empty";
    let mut counted = v.clone();
    for d in at_mut(&mut counted, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap()
    {
        if d.get_str("mounted") == Some("no") {
            let n = if matches!(d.get_str("name"), Some("zroot/conf" | "zroot/ROOT/old")) {
                7u64
            } else {
                2
            };
            d.put("objects", n);
        }
    }
    for (v, small) in [
        (&v, small),
        (&counted, " zroot/conf (104 KiB); they are made empty"),
    ] {
        let said = said(v);
        assert_eq!(said.len(), 2, "{said:?}");
        assert!(
            said[0].contains(
                ": zroot/ROOT/old (1.5 GiB); they are made empty, so none of them can be started ("
            ),
            "{said:?}"
        );
        assert!(said[1].contains(small), "{said:?}");
    }
    assert!(!said(&counted)[1].contains("zroot/empty"));
}

/// The count of files alone doesn't make a dataset empty (the review of
/// 2026-12-29): one that refers to gigabytes, or to nobody knows how much, may be
/// the only copy, and the snapshots of one may hold what it doesn't any more.
#[test]
fn a_dataset_counted_empty_that_takes_room_is_said() {
    let idle = |refers: &'static str, used: &'static str| {
        [
            ("mounted", "no"),
            ("objects", "2"),
            ("referenced", refers),
            ("used", used),
        ]
    };
    let (big, limit, snaps, empty) = (
        idle("5368709120", "5368709120"),
        idle("1048576", "1048576"),
        idle("98304", "3221225472"),
        idle("98304", "98304"),
    );
    let (top, below) = (idle("98304", "3221323776"), idle("98304", "3221225472"));
    let mut v = freebsd_zfs_with(
        &[],
        &[
            ("zroot/big", &big, &[]),
            ("zroot/limit", &limit, &[]),
            ("zroot/snaps", &snaps, &[]),
            ("zroot/empty", &empty, &[]),
            // (What is below it isn't its own.)
            ("zroot/top", &top, &[]),
            ("zroot/top/below", &below, &[]),
            ("zroot/unknown", &empty, &[]),
        ],
    );
    for d in at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap()
    {
        if d.get_str("name") == Some("zroot/unknown") {
            d.put("referenced", Value::Null);
        }
    }
    let notes = freebsd_plan(&v).notes;
    let lost = notes
        .iter()
        .find(|n| n.starts_with("ZFS datasets that weren't mounted when the dump was made, so"))
        .unwrap();
    assert!(
        lost.contains(": zroot/big (5 GiB), zroot/unknown; they are made empty ("),
        "{lost}"
    );
    let small = notes
        .iter()
        .find(|n| n.contains("take no more room than an empty one"))
        .unwrap();
    assert!(
        !small.contains("zroot/snaps") && !small.contains("zroot/top"),
        "{small}"
    );
    let snaps = notes
        .iter()
        .find(|n| n.contains("its snapshots hold"))
        .unwrap();
    let held = "(its snapshots hold about 3 GiB, which no backup has)";
    assert!(snaps.contains(&format!("but with snapshots: zroot/snaps {held}, zroot/top/below {held}; they are made empty, without the snapshots, and a restore doesn't ask first")), "{snaps}");
    for ds in ["zroot/limit", "zroot/empty", "zroot/top ("] {
        assert!(
            !notes
                .iter()
                .any(|n| n.starts_with("ZFS ") && n.contains(ds)),
            "{ds}: {notes:?}"
        );
    }
    let l = Layout::from_json(v.clone()).unwrap();
    let accepts = |ds: &str| crate::load::zfslost::accepts(&l, ds);
    assert!(
        accepts("zroot/big")
            && accepts("zroot/unknown")
            && !accepts("zroot/snaps")
            && !accepts("zroot/empty")
    );
    let all = v.arr_at(&["storage", "zfs", "tools", "datasets"]);
    let warned = crate::report::unmounted_data(all, Some("zroot/ROOT/default"));
    assert!(
        warned.iter().any(|w| w.contains("zroot/big (5 GiB)")),
        "{warned:?}"
    );
    assert!(
        !warned
            .iter()
            .any(|w| w.contains("zroot/empty") || w.contains("zroot/limit")),
        "{warned:?}"
    );
}

/// What its snapshots hold is reckoned from `used`, which has other things too: a
/// pool's own dataset ZFS's data, one with a `reservation` below it, or its own
/// `refreservation`, that room.  It makes a note at most, never a refusal (the
/// check of 2026-12-29).
#[test]
fn what_snapshots_hold_is_never_refused() {
    let (kib, mib, gib) = (1u64 << 10, 1u64 << 20, 1u64 << 30);
    let text = |n: u64| n.to_string();
    let idle = |refers: u64, used: u64| {
        [
            ("mounted", "no".to_string()),
            ("objects", "2".into()),
            ("referenced", text(refers)),
            ("used", text(used)),
        ]
    };
    let sets = [
        (
            "zroot/up",
            idle(300 * kib, 5 * gib + 300 * kib),
            ("", String::new()),
        ),
        (
            "zroot/up/kept",
            idle(96 * kib, 96 * kib),
            ("reservation", text(5 * gib)),
        ),
        (
            "zroot/room",
            idle(96 * kib, 2 * gib),
            ("refreservation", text(2 * gib)),
        ),
        (
            "zroot/wide",
            idle(300 * kib, 40 * mib + 300 * kib),
            ("", String::new()),
        ),
    ];
    let fields: Vec<Vec<(&str, &str)>> = sets
        .iter()
        .map(|(_, f, _)| f.iter().map(|(k, x)| (*k, x.as_str())).collect())
        .collect();
    let props: Vec<Vec<(&str, &str)>> = sets
        .iter()
        .map(|(.., (k, x))| {
            if k.is_empty() {
                vec![]
            } else {
                vec![(*k, x.as_str())]
            }
        })
        .collect();
    let all: Vec<_> = (0..sets.len())
        .map(|i| (sets[i].0, fields[i].as_slice(), props[i].as_slice()))
        .collect();
    let v = freebsd_zfs_with(&[], &all);
    let notes: Vec<String> = freebsd_plan(&v)
        .notes
        .into_iter()
        .filter(|n| n.starts_with("ZFS datasets"))
        .collect();
    for ds in ["zroot/up", "zroot/room"] {
        assert!(!notes.iter().any(|n| n.contains(ds)), "{ds}: {notes:?}");
    }
    assert!(
        notes.iter().any(|n| n.contains(
            "snapshots: zroot/wide (its snapshots hold about 40 MiB, which no backup has);"
        )),
        "{notes:?}"
    );
    let l = Layout::from_json(v).unwrap();
    for (ds, ..) in &sets {
        assert!(!crate::load::zfslost::accepts(&l, ds), "{ds}");
    }

    // The pool's own, empty, on a GhostBSD: 1.2 MiB of `used` are ZFS's.
    let mut v = corpus_value("ghostbsd26-zfs");
    for d in at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap()
    {
        if d.get_str("name") == Some("zroot") {
            d.put("objects", 2u64);
        }
    }
    let notes = freebsd_plan(&v).notes;
    assert!(!notes.iter().any(|n| n.contains("zroot (")), "{notes:?}");
    // Its snapshots are said by ZFS's own word for what they hold, not reckoned.
    for (held, said) in [(OWN_SNAPSHOTS, false), (3 * gib, true)] {
        for d in at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
            .as_array_mut()
            .unwrap()
        {
            if d.get_str("name") == Some("zroot") {
                d.put("usedbysnapshots", held);
            }
        }
        let notes = freebsd_plan(&v).notes;
        let its = notes.iter().any(|n| {
            n.contains("snapshots: zroot (its snapshots hold about 3 GiB, which no backup has);")
        });
        assert_eq!(its, said, "{notes:?}");
        assert!(
            !crate::load::zfslost::accepts(&Layout::from_json(v.clone()).unwrap(), "zroot/ROOT"),
            "{held}"
        );
    }
}

/// What a dataset's snapshots may hold and not be named.
const OWN_SNAPSHOTS: u64 = 1 << 20;

/// BSD night Z: `.zfs` of a dataset with snapdir=visible is in a backup of the
/// running system, and stopped the restore after the wipe ("Failed to create
/// the directory `.zfs/snapshot/night`").  Its own, or its parent's; not where
/// a child hides it again.
#[test]
fn a_visible_snapdir_is_left_out_of_the_restore() {
    let v = freebsd_zfs_with(
        &[
            ("/zroot/vis", "zroot/vis"),
            ("/zroot/vis/k[id]", "zroot/vis/kid"),
            ("/hid", "zroot/vis/hid"),
        ],
        &[
            ("zroot/vis", &[], &[("snapdir", "visible")]),
            ("zroot/vis/kid", &[], &[]),
            ("zroot/vis/hid", &[], &[("snapdir", "hidden")]),
        ],
    );
    let r = words(&freebsd_plan(&v), Stage::Restore);
    for g in [
        "--glob !/zroot/vis/.zfs/** --glob !/zroot/vis/.zfs",
        "/.zfs",
    ] {
        assert!(r.contains(g), "{g}: {r}");
    }
    assert!(!r.contains("/hid/.zfs") && !r.contains("!/.zfs"), "{r}");
    assert_eq!(
        r.matches("/.zfs ").count() + usize::from(r.ends_with("/.zfs")),
        2,
        "{r}"
    );
    assert!(!words(&freebsd_plan(&freebsd_zfs_with(&[], &[])), Stage::Restore).contains(".zfs"));
}

/// BSD night Z: a dataset the source had mounted by a jail, by `bectl mount`
/// or by hand is mounted for the restore where the backup has its files, and
/// one it had unmounted isn't mounted at all: `zfs mount` refuses a jailed
/// one ("dataset is exported to a local zone"), after the wipe, and what the
/// backup has of the directory under an unmounted one went into it.
#[test]
fn freebsd_datasets_are_mounted_where_the_source_had_them() {
    let v = freebsd_zfs_with(
        &[
            ("/jails/web/data", "zroot/jdata"),
            ("/by/hand", "zroot/moved"),
            ("/tmp/be_mount.x", "zroot/ROOT/old"),
            ("/plain", "zroot/plain"),
            ("/same", "zroot/same"),
        ],
        &[
            (
                "zroot/jdata",
                &[("mountpoint", "/data")],
                &[("jailed", "on"), ("mountpoint", "/data")],
            ),
            (
                "zroot/idle",
                &[("mountpoint", "/idle"), ("mounted", "no")],
                &[("jailed", "on"), ("mountpoint", "/idle")],
            ),
            (
                "zroot/moved",
                &[("mountpoint", "/right")],
                &[("mountpoint", "/right")],
            ),
            (
                "zroot/ROOT/old",
                &[("mountpoint", "/"), ("canmount", "noauto")],
                &[("canmount", "noauto")],
            ),
            ("zroot/plain", &[("mountpoint", "/plain")], &[]),
            (
                "zroot/same",
                &[("mountpoint", "/same")],
                &[("jailed", "on")],
            ),
        ],
    );
    let m = words(&freebsd_plan(&v), Stage::Mount);
    for l in [
        "mount -t zfs zroot/jdata /mnt/bko-target/jails/web/data",
        "mount -t zfs zroot/moved /mnt/bko-target/by/hand",
        "mount -t zfs zroot/ROOT/old /mnt/bko-target/tmp/be_mount.x",
        "zfs mount zroot/plain",
        "mount -t zfs zroot/same /mnt/bko-target/same",
        "zfs mount zroot/ROOT/default",
    ] {
        assert_eq!(m.lines().filter(|x| *x == l).count(), 1, "{l}: {m}");
    }
    assert!(
        !m.contains("zroot/idle")
            && !m.contains("zfs mount zroot/moved")
            && !m.contains("zfs mount zroot/ROOT/old"),
        "{m}"
    );
}

/// BSD night Z: a quota is set once the files are there (a dataset whose
/// compression was turned off after they were written needs more room than it
/// had: "Disc quota exceeded", half the files gone), and before `readonly=on`.
/// Audit r2fields-3's load half: quotas for users, groups and projects, and
/// what `zfs allow` permits, too.
#[test]
fn zfs_quotas_and_delegations_are_set_after_the_restore() {
    let mut v = freebsd_zfs_with(
        &[("/q", "zroot/q")],
        &[(
            "zroot/q",
            &[("mountpoint", "/q")],
            &[("quota", "67108864"), ("refquota", "0"), ("readonly", "on")],
        )],
    );
    let all = at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap();
    let q = all.last_mut().unwrap();
    q.put("quotas", crate::json::parse(r#"[{"type": "user", "id": 1500, "bytes": 9, "objects": 5}, {"type": "project", "id": 7, "bytes": null, "objects": 8}, {"type": "group", "sid": "S-1-5-2", "bytes": 3}]"#).unwrap());
    q.put("allow", crate::json::parse(r#"[{"scope": "both", "type": "user", "name": "alice", "id": 1500, "permissions": "@ops,mount"}, {"scope": "local", "type": "group", "id": 7, "permissions": "send"},
        {"scope": "descendent", "type": "everyone", "permissions": "rename"}, {"scope": "create", "permissions": "destroy"}, {"scope": "both", "type": "user", "name": "ghost", "permissions": "hold"}, {"scope": "set", "name": "@ops", "permissions": "hold,send"}]"#).unwrap());
    let b = freebsd_plan(&v);
    let f = words(&b, Stage::Format);
    let made = f.lines().find(|l| l.ends_with(" zroot/q")).unwrap();
    assert_eq!(made, "zfs create -u -o refquota=0 zroot/q");
    let boot = words(&b, Stage::Boot);
    let at = boot
        .find("zroot/q quota 64 MiB")
        .unwrap_or_else(|| panic!("{boot}"));
    let rest: Vec<&str> = boot[at..].lines().skip(1).collect();
    assert_eq!(
        rest,
        [
            "zfs set userquota@1500=9 userobjquota@1500=5 projectobjquota@7=8 groupquota@S-1-5-2=3 zroot/q",
            "zfs allow -s @ops hold,send zroot/q",
            "zfs allow -u 1500 @ops,mount zroot/q",
            "zfs allow -l -g 7 send zroot/q",
            "zfs allow -d -e rename zroot/q",
            "zfs allow -c destroy zroot/q",
            "zfs set readonly=on zroot/q",
        ]
    );
}

/// The coordinator's review of BSD night Z: planning took time by the third
/// power of the mounted datasets, 48 s for 100 (a debug build).  With 1,000
/// it is some seconds now, and was hours.
#[test]
fn a_thousand_mounted_datasets_are_planned_in_time() {
    let names: Vec<(String, String)> = (0..1000)
        .map(|i| (format!("/srv/d{i}"), format!("zroot/d{i}")))
        .collect();
    let mounts: Vec<(&str, &str)> = names
        .iter()
        .map(|(at, ds)| (at.as_str(), ds.as_str()))
        .collect();
    let fields: Vec<[(&str, &str); 1]> = names
        .iter()
        .map(|(at, _)| [("mountpoint", at.as_str())])
        .collect();
    let sets: Vec<(&str, &[(&str, &str)], &[(&str, &str)])> = names
        .iter()
        .zip(&fields)
        .map(|((_, ds), f)| (ds.as_str(), &f[..], &[][..]))
        .collect();
    let v = freebsd_zfs_with(&mounts, &sets);
    let began = std::time::Instant::now();
    let b = freebsd_plan(&v);
    let took = began.elapsed();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(
        words(&b, Stage::Mount)
            .lines()
            .filter(|l| l.starts_with("zfs mount zroot/d"))
            .count(),
        1000
    );
    assert!(took.as_secs() < 120, "{took:?}");
}

/// A pool's own dataset is made with its pool: its quotas for users and what
/// `zfs allow` permits on it were left out, unsaid.
#[test]
fn a_pools_own_dataset_gets_its_quotas_and_permissions() {
    let mut v = freebsd_zfs_with(&[], &[]);
    let ds = at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap();
    let d = ds
        .iter_mut()
        .find(|d| d.get_str("name") == Some("zroot"))
        .unwrap();
    d.put(
        "quotas",
        crate::json::parse(r#"[{"type": "user", "id": 1500, "bytes": 9}]"#).unwrap(),
    );
    d.put(
        "allow",
        crate::json::parse(r#"[{"scope": "create", "permissions": "destroy"}]"#).unwrap(),
    );
    d.put(
        "default_quotas",
        crate::json::parse(r#"[{"property": "defaultuserquota", "value": 700}]"#).unwrap(),
    );
    let b = freebsd_plan(&v);
    let w = words(&b, Stage::Boot);
    assert_eq!(
        w.matches("zfs set userquota@1500=9 zroot\n").count(),
        1,
        "{w}"
    );
    // By itself, and no more than a warning where ZFS doesn't know it.
    let c: Vec<_> = b
        .stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.iter().any(|a| a == "defaultuserquota=700"))
        .collect();
    assert!(
        c.len() == 1 && c[0].warns && c[0].argv.iter().any(|a| a.contains("|| printf")),
        "{c:?}"
    );
    assert_eq!(w.matches("zfs allow -c destroy zroot").count(), 1, "{w}");
}

/// BSD night Z's w65: `zpool create -o` takes no user property ("property
/// 'org.x:own' is not a valid pool or vdev property"), after the wipe: set once
/// the pool is there.
#[test]
fn a_pools_user_properties_are_set_once_it_is_made() {
    let mut v = freebsd_zfs_with(&[], &[]);
    let own = at_mut(
        &mut v,
        &[
            "storage",
            "zfs",
            "tools",
            "imported_pools",
            "0",
            "local_properties",
        ],
    );
    own.put("org.x:own", "it's 'one'");
    own.put("comment", "a pool");
    let w = words(&freebsd_plan(&v), Stage::Assemble);
    let create = w.find("zpool create").unwrap();
    let line = w[create..].lines().next().unwrap();
    assert!(
        line.contains("comment=a pool") && !line.contains("org.x:own"),
        "{line}"
    );
    let set = w.find("sh org.x:own=it's 'one' zroot").expect("not set");
    let b = freebsd_plan(&v);
    let c = b
        .stage(Stage::Assemble)
        .iter()
        .find(|c| c.argv.iter().any(|a| a.starts_with("org.x:own")))
        .unwrap();
    assert!(c.warns, "its warning isn't shown");
    assert!(create < set, "{w}");
}

/// BSD night Z's n68: MidnightBSD's OpenZFS 2.1 calls xattr=dir "on", and the
/// rescue system's 2.4 takes "on" for `sa`: the dataset came back so.  But
/// 2.3 (Debian 13, TrueNAS 25) says "on" and means `sa`.
#[test]
fn xattr_on_is_what_the_sources_zfs_meant() {
    // By the newest features of the source's ZFS; 2.2's are the oldest here.
    let since = |features: &[&str]| {
        let mut v = xattr_on();
        let f = at_mut(&mut v, &["storage", "zfs", "tools", "imported_pools", "0"])
            .get_mut("features")
            .unwrap();
        let Value::Obj(f) = f else { panic!("{f:?}") };
        f.retain(|(k, _)| {
            !matches!(
                k.as_str(),
                "raidz_expansion"
                    | "fast_dedup"
                    | "longname"
                    | "large_microzap"
                    | "dynamic_gang_header"
                    | "physical_rewrite"
            )
        });
        f.extend(
            features
                .iter()
                .map(|k| (k.to_string(), Value::from("disabled"))),
        );
        v
    };
    let made = |v: &Value, ds: &str| {
        let f = words(&freebsd_plan(v), Stage::Format);
        let l = f
            .lines()
            .find(|l| l.starts_with("zfs create") && l.ends_with(ds))
            .unwrap_or_else(|| panic!("{ds}: {f}"));
        l.split(' ')
            .find(|w| w.starts_with("xattr="))
            .unwrap()
            .to_string()
    };
    let (v23, v24) = (
        [
            "raidz_expansion",
            "fast_dedup",
            "longname",
            "large_microzap",
        ],
        ["fast_dedup", "longname", "dynamic_gang_header"],
    );
    for (which, v, on) in [
        ("2.2", since(&[]), "xattr=dir"),
        (
            "TrueNAS 24.10's 2.2.99",
            since(&["raidz_expansion", "fast_dedup"]),
            "xattr=dir",
        ),
        ("2.3", since(&v23), "xattr=on"),
        ("2.4", since(&v24), "xattr=on"),
    ] {
        assert_eq!(made(&v, "zroot/on"), on, "{which}");
        for (ds, want) in [
            ("zroot/sa", "xattr=sa"),
            ("zroot/off", "xattr=off"),
            ("zroot/dir", "xattr=dir"),
        ] {
            assert_eq!(made(&v, ds), want, "{which}");
        }
    }
    // 2.1 knew fewer still; and no features listed: not known, so as it is.
    let mut v = since(&[]);
    let pool = at_mut(&mut v, &["storage", "zfs", "tools", "imported_pools", "0"]);
    let Some(Value::Obj(f)) = pool.get_mut("features") else {
        panic!()
    };
    f.retain(|(k, _)| {
        !matches!(
            k.as_str(),
            "block_cloning"
                | "vdev_zaps_v2"
                | "head_errlog"
                | "blake3"
                | "zilsaxattr"
                | "redaction_list_spill"
        )
    });
    assert_eq!(made(&v, "zroot/on"), "xattr=dir");
    for none in [Value::Obj(Vec::new()), Value::Null] {
        at_mut(&mut v, &["storage", "zfs", "tools", "imported_pools", "0"]).put("features", none);
        assert_eq!(made(&v, "zroot/on"), "xattr=on");
    }
}

fn xattr_on() -> Value {
    freebsd_zfs_with(
        &[],
        &[
            ("zroot/on", &[], &[("xattr", "on")]),
            ("zroot/sa", &[], &[("xattr", "sa")]),
            ("zroot/off", &[], &[("xattr", "off")]),
            ("zroot/dir", &[], &[("xattr", "dir")]),
        ],
    )
}

/// BSD night Z's z15: five copies by `cp` share their blocks, the restore wrote
/// each in full, and the pool was full after the disks were erased.
#[test]
fn a_pool_too_small_for_its_shared_files_is_said() {
    let said = |size: u64, more: &[(&str, &str)], props: &[(&str, &str)]| {
        let f: Vec<_> = [("referenced", "30000000000"), ("mounted", "yes")]
            .iter()
            .chain(more)
            .copied()
            .collect();
        let mut v = freebsd_zfs_with(&[("/c", "zroot/c")], &[("zroot/c", &f, props)]);
        at_mut(&mut v, &["storage", "zfs", "tools", "imported_pools", "0"]).put("size", size);
        let b = freebsd_plan(&v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        b.notes
            .iter()
            .filter(|n| n.starts_with("WARNING: ZFS pool zroot: its files may share room"))
            .count()
    };
    assert_eq!(said(20_000_000_000, &[], &[]), 1);
    assert_eq!(said(90_000_000_000, &[], &[]), 0);
    // Comes back empty, or shares again.
    assert_eq!(said(20_000_000_000, &[("mounted", "no")], &[]), 0);
    assert_eq!(said(20_000_000_000, &[], &[("dedup", "on")]), 0);
    // A start environment that `bectl mount` has mounted.
    assert_eq!(
        said(
            20_000_000_000,
            &[("canmount", "noauto"), ("mountpoint", "/")],
            &[]
        ),
        0
    );
    assert_eq!(
        said(
            20_000_000_000,
            &[("canmount", "noauto"), ("mountpoint", "/c")],
            &[]
        ),
        1
    );
}

/// A dataset that only a disk left out hid isn't hidden here: no note says
/// that it comes back empty.
#[test]
fn what_a_disk_left_out_hid_is_not_said_to_be_empty() {
    let mut v = freebsd_zfs_with(
        &[("/d", "zroot/d")],
        &[("zroot/d", &[("mountpoint", "/d")], &[])],
    );
    let over = crate::json::parse(r#"{"target": "/d", "source": "/dev/vtbd9p1", "device": "vtbd9p1", "fstype": "ufs", "options": "rw"}"#).unwrap();
    at_mut(&mut v, &["storage", "mounts"])
        .as_array_mut()
        .unwrap()
        .push(over);
    let b = freebsd_plan(&v);
    assert!(
        !b.notes.iter().any(|n| n.contains("was hidden when")),
        "{:?}",
        b.notes
    );
    assert!(
        words(&b, Stage::Mount).contains("zfs mount zroot/d\n"),
        "{}",
        words(&b, Stage::Mount)
    );
}

/// No mount of the source leads out of the target.
#[test]
fn a_freebsd_mount_with_a_dotdot_is_refused() {
    let dot = "/../../etc";
    let v = freebsd_zfs_with(
        &[(dot, "zroot/x"), ("/a/../../b", "zroot/leg")],
        &[
            ("zroot/x", &[("mountpoint", "/x")], &[]),
            ("zroot/leg", &[("mountpoint", "legacy")], &[]),
        ],
    );
    let b = freebsd_plan(&v);
    for (ds, at) in [("zroot/x", dot), ("zroot/leg", "/a/../../b")] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(&format!(
                "{ds:?} was mounted at {at:?}, which isn't a safe path"
            ))),
            "{:?}",
            b.problems
        );
    }
    assert!(
        !words(&b, Stage::Mount).contains(".."),
        "{}",
        words(&b, Stage::Mount)
    );
}

/// BSD night Z: a UFS on a ZFS volume that fstab mounts. The volume came back
/// empty, and the restored system stopped at its start: "Automatic file
/// system check failed", single-user mode.  It is made again, and mounted for
/// the restore where the source had it; the one that wasn't mounted is made.
#[test]
fn a_ufs_on_a_zfs_volume_is_made_again() {
    let vol: &[(&str, &str)] = &[
        ("type", "volume"),
        ("volsize", "536870912"),
        ("mounted", "-"),
        ("mountpoint", "-"),
    ];
    let mut v = freebsd_zfs_with(
        &[],
        &[
            ("zroot/vol", vol, &[]),
            ("zroot/idle", vol, &[]),
            ("zroot/raw", vol, &[]),
        ],
    );
    for d in at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap()
    {
        if matches!(s(d, "name").as_deref(), Some("zroot/vol" | "zroot/idle")) {
            d.put("ufs", crate::json::parse(r#"{"newfs": "newfs -L volufs -O 2 -U -j -s 1048576 DEVICE", "tunefs": {"-a": "disabled", "-L": "volufs"}}"#).unwrap());
        }
    }
    let line = |ds: &str, at: &str| {
        crate::json::Obj::new()
            .set("spec", format!("/dev/zvol/{ds}"))
            .set("source", format!("/dev/zvol/{ds}"))
            .set("file", at)
            .set("target", at)
            .set("type", "ufs")
            .set("fstype", "ufs")
            .set("options", "rw")
            .build()
    };
    let ms = at_mut(&mut v, &["storage", "mounts"])
        .as_array_mut()
        .unwrap();
    ms.push(line("zroot/vol", "/vol"));
    let fstab = at_mut(&mut v, &["storage", "fstab"])
        .as_array_mut()
        .unwrap();
    fstab.extend([line("zroot/vol", "/vol"), line("zroot/idle", "/idle")]);
    let b = freebsd_plan(&v);
    let f = words(&b, Stage::Format);
    assert_eq!(f.matches(" DEVICE").count(), 0, "{f}");
    for l in [
        "-s 1048576 /dev/zvol/zroot/vol",
        "-s 1048576 /dev/zvol/zroot/idle",
    ] {
        assert!(
            f.lines().any(|x| x.starts_with("newfs ") && x.ends_with(l)),
            "{l}: {f}"
        );
    }
    assert!(!f.contains("/dev/zvol/zroot/raw"), "{f}");
    let m = words(&b, Stage::Mount);
    assert_eq!(m.matches("mount -t ufs /dev/zvol/").count(), 1, "{m}");
    assert!(
        m.contains("mount -t ufs /dev/zvol/zroot/vol /mnt/bko-target/vol"),
        "{m}"
    );
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("isn't on the layout's disks")),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("ZFS volume zroot/raw: made empty")),
        "{:?}",
        b.notes
    );
    for n in [
        "ZFS volume zroot/vol: its UFS is made again on it, and gets its files back",
        "ZFS volume zroot/idle: its UFS is made again on it, but comes back empty: it wasn't mounted",
    ] {
        assert!(
            b.notes.iter().any(|x| x.starts_with(n)),
            "{n}: {:?}",
            b.notes
        );
    }

    // After a cut, the open stage waits for the volume of the pool it has just
    // imported, before it looks at the UFS.
    let has = |c: &Cmd, words: &str| {
        c.argv.iter().any(|a| a.contains(words))
            && c.argv.iter().any(|a| a == "/dev/zvol/zroot/vol")
    };
    let wait = b.open.iter().position(|c| has(c, "didn't appear")).unwrap();
    let fsck = b.open.iter().position(|c| has(c, "fsck_ffs")).unwrap();
    assert!(
        b.open
            .iter()
            .position(|c| c.argv.iter().any(|a| a.contains("zpool import")))
            .unwrap()
            < wait
            && wait < fsck
    );

    // Under a later mount: another file system's, a nullfs (whose files go into it, as
    // load mounts it all the same) or one of itself, which hides nothing.
    for (source, ty, says, times) in [
        (
            "/dev/ufs/other",
            "ufs",
            ", but without its files: another mount hid it when the dump was made, so the backup has none of them (",
            0,
        ),
        (
            "/usr",
            "nullfs",
            ", but without its files: another mount hid it when the dump was made, so the backup has none of them, and what the backup has at /vol, the other mount's files, goes into it instead (",
            1,
        ),
        ("/vol", "nullfs", ", and gets its files back", 1),
    ] {
        let mut v = v.clone();
        let over = crate::json::Obj::new()
            .set("target", "/vol")
            .set("source", source)
            .set("fstype", ty)
            .set("options", "rw")
            .build();
        at_mut(&mut v, &["storage", "mounts"])
            .as_array_mut()
            .unwrap()
            .push(over);
        let b = freebsd_plan(&v);
        let n: Vec<&String> = b.notes.iter().filter(|n| n.contains("zroot/vol")).collect();
        assert!(
            n.len() == 1
                && n[0].starts_with(&format!(
                    "ZFS volume zroot/vol: its UFS is made again on it{says}"
                )),
            "{source}: {n:?}"
        );
        assert_eq!(
            words(&b, Stage::Mount)
                .matches("mount -t ufs /dev/zvol/zroot/vol ")
                .count(),
            times,
            "{source}"
        );
        let l = Layout::from_json(v).unwrap();
        assert_eq!(
            crate::load::zfslost::accepts(&l, "zroot/vol"),
            !says.contains("gets"),
            "{source}"
        );
    }

    // Named by its label, as `newfs -L` gives it.
    let mut named = crate::json::parse(
        &v.compact()
            .replace("/dev/zvol/zroot/vol", "/dev/ufs/volufs"),
    )
    .unwrap();
    for d in at_mut(&mut named, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap()
    {
        if d.get_str("name") == Some("zroot/vol") {
            d.at_mut(&["ufs"])
                .unwrap()
                .put("names", vec!["/dev/ufs/volufs"]);
        }
    }
    let b = freebsd_plan(&named);
    let m = words(&b, Stage::Mount);
    assert!(
        m.contains("mount -t ufs /dev/zvol/zroot/vol /mnt/bko-target/vol"),
        "{m}"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("which the backup has on none of its disks")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("isn't on the layout's disks")),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "ZFS volume zroot/vol: its UFS is made again on it, and gets its files back"
        )),
        "{:?}",
        b.notes
    );
}

/// BSD night Z: a dataset that a file system mounted after it hid (a UFS with
/// `late` in fstab, on a directory above it).  The backup has what hid it at
/// its path; mounted for the restore, the dataset would take those files.
#[test]
fn a_freebsd_mount_that_another_hid_is_said_and_not_filled() {
    let mut v = freebsd_zfs_with(
        &[
            ("/over", "zroot/over"),
            ("/over/ufs/in", "zroot/in"),
            ("/twice", "zroot/first"),
            ("/twice", "zroot/then"),
            ("/overt", "zroot/beside"),
        ],
        &[
            ("zroot/over", &[("mountpoint", "/over")], &[]),
            ("zroot/in", &[("mountpoint", "/over/ufs/in")], &[]),
            ("zroot/first", &[("mountpoint", "/twice")], &[]),
            ("zroot/then", &[("mountpoint", "/twice")], &[]),
            ("zroot/beside", &[("mountpoint", "/overt")], &[]),
        ],
    );
    let ms = at_mut(&mut v, &["storage", "mounts"])
        .as_array_mut()
        .unwrap();
    for (at, source, ty) in [
        ("/over/ufs", "/dev/ufs/extra", "ufs"),
        ("/over", "/usr", "nullfs"),
    ] {
        ms.push(
            crate::json::Obj::new()
                .set("target", at)
                .set("source", source)
                .set("fstype", ty)
                .set("options", "rw")
                .build(),
        );
    }
    let b = freebsd_plan(&v);
    let m = words(&b, Stage::Mount);
    for (ds, times) in [
        ("zroot/over", 1),
        ("zroot/in", 0),
        ("zroot/first", 0),
        ("zroot/then", 1),
        ("zroot/beside", 1),
    ] {
        assert_eq!(
            m.lines()
                .filter(|l| *l == format!("zfs mount {ds}"))
                .count(),
            times,
            "{ds}: {m}"
        );
    }
    // (One note, of all: what a nullfs covered is in no backup either.)
    let said: Vec<&String> = b
        .notes
        .iter()
        .filter(|n| n.contains(" hid ") || n.contains("was hidden when"))
        .collect();
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("ZFS datasets that another mount hid when the dump was made"),
        "{said:?}"
    );
    for ds in ["zroot/over", "zroot/in", "zroot/first"] {
        assert!(said[0].contains(&format!("{ds} (")), "{ds}: {said:?}");
    }
    assert!(
        !said[0].contains("zroot/then") && !said[0].contains("zroot/beside"),
        "{said:?}"
    );
}

/// BSD night Z: a key file on a dataset that isn't encrypted was said to be
/// "inside the encrypted datasets".
#[test]
fn where_the_source_keeps_a_zfs_key_is_said_as_it_is() {
    let mut v = freebsd_zfs_with(&[], &[("zroot/lock", &[("mountpoint", "/lock")], &[])]);
    let ds = at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
        .as_array_mut()
        .unwrap();
    let d = ds
        .iter_mut()
        .find(|d| d.get_str("name") == Some("zroot/lock"))
        .unwrap();
    for (k, x) in [
        ("encryption", "aes-256-gcm"),
        ("encryptionroot", "zroot/lock"),
        ("keyformat", "hex"),
        ("keylocation", "file:///root/hex"),
    ] {
        d.put(k, x);
    }
    let said = |v: &Value| freebsd_plan(v).problems.join("\n");
    assert!(said(&v).contains("(the source keeps its hex key in /root/hex, which is restored after the datasets are made: give that key)"), "{}", said(&v));
}

/// BSD night Z: a dataset made with --key-file's key kept that file as its
/// keylocation on FreeBSD and illumos, where the source asked for its
/// passphrase or had the key in a file of its own.
#[test]
fn a_freebsd_zfs_key_is_looked_for_where_the_source_had_it() {
    for loc in ["prompt", "file:///root/pp"] {
        let mut v = freebsd_zfs_with(&[], &[("zroot/lock", &[("mountpoint", "/lock")], &[])]);
        let ds = at_mut(&mut v, &["storage", "zfs", "tools", "datasets"])
            .as_array_mut()
            .unwrap();
        let d = ds
            .iter_mut()
            .find(|d| d.get_str("name") == Some("zroot/lock"))
            .unwrap();
        for (k, x) in [
            ("encryption", "aes-256-gcm"),
            ("encryptionroot", "zroot/lock"),
            ("keyformat", "passphrase"),
            ("keylocation", loc),
        ] {
            d.put(k, x);
        }
        let a = [
            "l.json",
            "--repo",
            "/r",
            "--password-file",
            "/p",
            "--key-file",
            "zroot/lock=/tmp/k",
        ]
        .map(str::to_string);
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&a) else {
            unreachable!()
        };
        let m = Mapping {
            pairs: vec![("vtbd0".into(), "vtbd4".into())],
            ..Mapping::default()
        };
        let b = build(&Layout::from_json(v).unwrap(), &o, &m);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            words(&b, Stage::Format).contains("keylocation=file:///tmp/k"),
            "{}",
            words(&b, Stage::Format)
        );
        assert!(
            words(&b, Stage::Boot).contains(&format!("zfs set keylocation={loc} zroot/lock")),
            "{}",
            words(&b, Stage::Boot)
        );
    }
}
