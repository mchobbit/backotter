// ---- what no backup has of an imported ZFS pool ----
//
// The user, 2026-12-28 ("Build it"; load/zfslost.rs): a restore onto the disks of a
// pool with a volume, or a dataset that nothing had mounted, is refused until
// --accept-empty.  Before, a note alone (audit zfs-8).

use super::*;
use crate::load::zfslost;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};

const DISKS: [(&str, &str); 2] = [("sda", "vdc"), ("sdk", "vdd")];
const VM: &str = "volume tank/data/vm-100-disk-0 (64 MiB, 56 KiB of it used)";
const IDLE: &str = "dataset tank/data/old (2 MiB)";

/// A dataset: its NAME, TYPE, whether it was mounted, what it refers to, and has of
/// its own if it is a clone.
fn set(name: &str, ty: &str, up: bool, bytes: u64, cloned: Option<u64>) -> Value {
    let volume = ty == "volume";
    let (mounted, size) = match (volume, up) {
        (true, _) => ("null", "67108864"),
        (false, true) => (r#""yes""#, "null"),
        _ => (r#""no""#, "null"),
    };
    let (origin, used) = match cloned {
        Some(own) => (r#""tank/data@was""#, own),
        None => ("null", bytes),
    };
    let text = format!(
        r#"{{"name": "{name}", "type": "{ty}", "used": {used}, "available": 1000, "referenced": {bytes}, "mountpoint": "/{name}", "canmount": "on", "mounted": {mounted}, "encryption": "off", "encryptionroot": null, "keyformat": "none", "keylocation": "none", "keystatus": null, "origin": {origin}, "volsize": {size}, "properties": {{}}}}"#
    );
    crate::json::parse(&text).unwrap()
}

/// The volume and the unmounted dataset that no backup has, among others.
fn lost() -> Vec<Value> {
    let fs = "filesystem";
    vec![
        set("tank", fs, true, 98304, None),
        set("tank/data", fs, false, 98304, None),
        set("tank/data/old", fs, false, 2 << 20, None),
        set("tank/data/vm-100-disk-0", "volume", false, 57344, None),
        set("tank/be", fs, false, 500 << 20, Some(8192)),
    ]
}

/// The label of a device of the pool tank, with its own GUID.
fn device(guid: u64) -> Vec<u8> {
    let text = pool("tank", 777, 0, "sdk1").compact();
    let text = text.replace(r#""guid":5"#, &format!(r#""guid":{guid}"#));
    zfs::pack::vdev(64 * MIB, &crate::json::parse(&text).unwrap())
}

/// Debian with the pool tank on sdk1, and its dump with SETS in it.
fn with_pool(sets: Vec<Value>) -> (Tree, Value) {
    let t = machine("not-in-backup-zfs-sets", "", "");
    data_disk(&t, "sdk", (8, 160), &mbr_disk(&device(5)));
    let mut v = run(&t, true, imported("tank", 777, "sdk1"));
    set_in(
        &mut v,
        &["storage", "zfs", "tools", "datasets"],
        Value::Arr(sets),
    );
    (t, v)
}

/// The names that P has in `datasets`.
fn named(p: &Problem) -> Vec<&str> {
    let list = p.field("datasets").and_then(Value::as_array).unwrap();
    list.iter().map(|x| x.get_str("name").unwrap()).collect()
}

fn notes(v: &Value, args: &[&str]) -> Vec<String> {
    let mut n = planned_with(v, args).notes;
    n.retain(|n| n.starts_with("ZFS "));
    n
}

#[test]
fn in_place_a_pools_volumes_and_idle_datasets_are_refused_until_accepted() {
    let (t, v) = with_pool(lost());
    let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
    let blank = rescue(&["vdc", "vdd"]);
    let was = problems(&v, &blank, &args, &[]);
    assert!(was.is_empty(), "{was:?}");
    let p = problems(&v, &on, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    let p = &p[0];
    assert_eq!(p.code, ProblemCode::OnlyCopy);
    assert_eq!(
        p.text,
        format!(
            "ZFS pool tank is on /dev/vdd1 right now, as the dump found it, and no backup has its {IDLE}, {VM} (a backup has files, not volumes, and those datasets were mounted nowhere when the dump was made): this is their only copy, and the restore would erase them, with the snapshots; copy off what you need of them (`zfs send`; Proxmox: vzdump), then give --accept-empty tank to restore onto /dev/vdd without them (or the name of a volume or dataset, for that and what is below it)"
        )
    );
    let field = |k: &str| p.str_field(k);
    assert_eq!(
        ["dev", "target", "type", "mount", "pool", "guid"].map(field),
        ["sdk1", "vdd", "zfs", "", "tank", "777"].map(Some)
    );
    assert_eq!(why_and_way(p), ("datasets", None));
    assert!(p.field("undated").is_none() && p.field("unread").is_none());
    assert_eq!(
        p.field("datasets").map(Value::compact).as_deref(),
        Some(
            r#"[{"name":"tank/data/old","kind":"filesystem","bytes":2097152},{"name":"tank/data/vm-100-disk-0","kind":"volume","bytes":57344}]"#
        )
    );

    // The pool, one of its devices, what both are under, or each.
    let old = ["--accept-empty", "tank/data/old"];
    let vm = ["--accept-empty", "tank/data/vm-100-disk-0"];
    for more in [
        &["--accept-empty", "tank"][..],
        &["--accept-empty", "sdk1"],
        &["--accept-empty", "tank/data"],
        &[old, vm].concat(),
    ] {
        assert!(problems(&v, &on, &args, more).is_empty(), "{more:?}");
    }
    // What isn't covered is refused all the same.
    for (more, left) in [(old, vm), (vm, old)] {
        let p = problems(&v, &on, &args, &more);
        assert_eq!(p.len(), 1, "{more:?}: {p:?}");
        assert_eq!(named(&p[0]), [left[1]]);
    }
    let p = problems(&v, &on, &args, &vm);
    assert_eq!(why_and_way(&p[0]), ("datasets", Some("mount it")));
    let says = "(it was mounted nowhere when the dump was made): this is its only copy, and the restore would erase it, with the snapshots; mount it, then dump and back up again (or copy off what is in it), or give --accept-empty tank to restore onto /dev/vdd without it";
    assert!(p[0].text.contains(says), "{}", p[0].text);
    for name in ["tank/dat", "tank/data/vm", "tank/none", "tank/be", "tan"] {
        let p = problems(&v, &on, &args, &["--accept-empty", name]);
        assert!(
            p.iter()
                .any(|p| p.text.starts_with(&format!("--accept-empty {name}: "))),
            "{name}: {p:?}"
        );
    }

    // The whole command: what is restored is what it was.
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (code, text) = load(&v, &on, &args);
    assert_eq!(code, EXIT_PLAN_PROBLEMS, "{text}");
    let steps = |on: &Tree, more: &[&str]| {
        let (code, text) = load(&v, on, &[&args[..], more].concat());
        assert_eq!(code, EXIT_OK, "{text}");
        let steps = text.lines().filter(|l| !l.starts_with('#'));
        steps.map(str::to_string).collect::<Vec<_>>()
    };
    let new = steps(&blank, &[]);
    assert!(new.iter().any(|l| l.contains("zpool create")), "{new:#?}");
    assert_eq!(steps(&on, &["--accept-empty", "tank"]), new);
}

/// By what is on the target: a pool that a restore made since has the GUID, and
/// other ones of its devices; another pool, or a blank disk, has nothing to lose; and
/// one that the disk of another source disk has is wiped too.
#[test]
fn a_pool_is_known_by_its_device_or_may_be_a_restores() {
    let (t, v) = with_pool(lost());
    let args = in_place(&DISKS);
    let with = |img: &[u8]| {
        let t = machine("not-in-backup-zfs-sets", "", "");
        data_disk(&t, "sdk", (8, 160), &mbr_disk(img));
        itself(&t, &DISKS)
    };
    let p = problems(&v, &with(&device(6)), &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)));
    let says = "is on /dev/vdd1 right now (or one that a restore has made there since: it doesn't show which), and no backup has";
    assert!(p[0].text.contains(says), "{}", p[0].text);
    assert!(
        p[0].text.contains("this may be their only copy"),
        "{}",
        p[0].text
    );
    let other = zfs::pack::vdev(64 * MIB, &pool("tank", 778, 0, "sdk1"));
    assert!(problems(&v, &with(&other), &args, &[]).is_empty());

    let unread = with(&[0u8; 512]);
    crate::bytes::fail_read(&unread.p("/dev/vdd1"), 0);
    let p = problems(&v, &unread, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    let why = p[0].str_field("unread").unwrap_or_default();
    assert!(why.starts_with("vdd1 can't be read at byte 0 ("), "{p:?}");
    let says = "so it isn't known whether it is still on /dev/vdd; no backup has its";
    assert!(p[0].text.contains(says), "{}", p[0].text);

    let swapped = itself(&t, &[("sda", "vdd"), ("sdk", "vdc")]);
    let p = problems(&v, &swapped, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].str_field("target"), Some("vdc"));

    // Later stages alone wipe nothing.
    for stage in ["format", "mount"] {
        let p = only_copies(&v, &itself(&t, &DISKS), &args, &["--only", stage]);
        assert!(p.is_empty(), "{stage}: {p:?}");
    }
}

/// A pool on LUKS or LVM goes by what it is in or on.
#[test]
fn a_pool_in_luks_or_on_lvm_goes_by_what_is_under_it() {
    const ID: &str = "0f0e0d0c-1111-4222-8333-444455556666";
    for luks in [true, false] {
        let t = machine("not-in-backup-zfs-under", "", "");
        let (dev, names) = if luks {
            let mut b = crate::probe::luks::sample::luks2(ID, "");
            b[104..168].fill(0x5c);
            data_disk(&t, "sdk", (8, 160), &mbr_disk(&b));
            let uuid = format!("CRYPT-LUKS2-{}-vault", ID.replace('-', ""));
            mapped(&t, 42, ["vault", &uuid, "sdk1"], &device(5)[..48 * MIB]);
            ("mapper/vault", ["dm-42", "vault"])
        } else {
            lvm_disk(&t, &[("share", 16, device(5))]);
            ("mapper/nas-share", ["nas/share", "dm-21"])
        };
        let mut v = run(&t, true, imported("tank", 777, dev));
        let at = ["storage", "zfs", "tools", "datasets"];
        set_in(&mut v, &at, Value::Arr(lost()));
        let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
        let p = only_copies(&v, &on, &args, &[]);
        assert_eq!(p.len(), 1, "{luks}: {p:?}");
        let says = if luks {
            "ZFS pool tank is on /dev/vdd1 right now, in the LUKS container that the dump found, and"
        } else {
            "ZFS pool tank is on /dev/vdd1 right now, on LVM (or one that a restore has made there since"
        };
        assert!(p[0].text.starts_with(says), "{luks}: {}", p[0].text);
        assert_eq!(p[0].str_field("dev"), Some(names[0]), "{luks}");
        assert_eq!(p[0].field("undated").is_some(), !luks);
        for name in names.iter().chain(&["tank"]) {
            let p = only_copies(&v, &on, &args, &["--accept-empty", name]);
            assert!(p.is_empty(), "{luks}: {name}: {p:?}");
        }
    }
}

/// One dataset, or volume, alone: whether it is refused, and what a note says.
#[test]
fn a_dataset_that_is_empty_or_a_clone_or_the_systems_is_not_refused() {
    let fs = "filesystem";
    let small = "ZFS datasets that weren't mounted when the dump was made and take no more room than an empty one, or little more (256 KiB at most): tank/x (";
    let clone = "ZFS clones that weren't mounted when the dump was made, and have as good as nothing of their own (1 MiB at most), like a snapshot: tank/x; ";
    let idle = "ZFS datasets that weren't mounted when the dump was made, so the backup has none of their files: tank/x (";
    let made = "ZFS volume tank/x: made empty; ";
    let kib = |n: u64| n << 10;
    for (what, x, refused, note) in [
        (
            "mounted",
            set("tank/x", fs, true, kib(9000), None),
            false,
            None,
        ),
        (
            "empty",
            set("tank/x", fs, false, kib(96), None),
            false,
            Some(small),
        ),
        (
            "encrypted",
            set("tank/x", fs, false, kib(192), None),
            false,
            Some(small),
        ),
        (
            "the limit",
            set("tank/x", fs, false, kib(256), None),
            false,
            Some(small),
        ),
        (
            "over it",
            set("tank/x", fs, false, kib(256) + 512, None),
            true,
            Some(idle),
        ),
        (
            "a clone",
            set("tank/x", fs, false, kib(9000), Some(kib(1024))),
            false,
            Some(clone),
        ),
        (
            "a used clone",
            set("tank/x", fs, false, kib(9000), Some(kib(1025))),
            true,
            Some(idle),
        ),
        (
            "a volume",
            set("tank/x", "volume", false, kib(56), None),
            true,
            Some(made),
        ),
        (
            "a volume's clone",
            set("tank/x", "volume", false, kib(56), Some(0)),
            false,
            Some(clone),
        ),
        (
            "dump",
            set("tank/dump", "volume", false, kib(56), None),
            true,
            None,
        ),
    ] {
        let (t, v) = with_pool(vec![set("tank", fs, true, kib(96), None), x]);
        let p = only_copies(&v, &itself(&t, &DISKS), &in_place(&DISKS), &[]);
        assert_eq!(p.len(), usize::from(refused), "{what}: {p:?}");
        let n = notes(&v, &[]);
        if let Some(note) = note {
            assert!(n.iter().any(|n| n.starts_with(note)), "{what}: {n:?}");
        } else if !refused {
            assert!(n.is_empty(), "{what}: {n:?}");
        }
    }
    // Swap, by the line that names it, on Linux or illumos.
    let swap = || vec![set("tank/x", "volume", false, kib(56), None)];
    for (at, line) in [
        (
            "fstab",
            r#"[{"spec": "/dev/zvol/tank/x", "file": "none", "type": "swap", "options": "sw"}]"#,
        ),
        (
            "vfstab",
            r#""/dev/zvol/dsk/tank/x\t-\t-\tswap\t-\tno\t-\n""#,
        ),
    ] {
        let (_, mut v) = with_pool(swap());
        let accepts = |v: &Value| zfslost::accepts(&Layout::from_json(v.clone()).unwrap(), "tank");
        assert!(accepts(&v), "{at}");
        if let Some(Value::Obj(kv)) = v.at_mut(&["storage"]) {
            kv.retain(|(k, _)| k != at);
            kv.push((at.to_string(), crate::json::parse(line).unwrap()));
        }
        assert!(!accepts(&v), "{at}");
    }
}

/// A volume counts whole: once the backup lacks one of its partitions.
#[test]
fn a_volume_that_was_mounted_is_not_refused() {
    let zd = |mounted: &[&str]| {
        let part = |n: u32| {
            let dev = format!("zd0p{n}");
            let at = if mounted.contains(&dev.as_str()) {
                r#"["/srv"]"#
            } else {
                "[]"
            };
            format!(r#"{{"name": "{dev}", "content": {{"type": "ext4"}}, "mounted_at": {at}}}"#)
        };
        let disk = format!(
            r#"{{"name": "zd0", "links": ["/dev/zvol/tank/x"], "size_bytes": 67108864, "content": null, "partitions": [{}, {}]}}"#,
            part(1),
            part(2)
        );
        let (_, mut v) = with_pool(vec![set("tank/x", "volume", false, 57344, None)]);
        let mut push = |at: &[&str], x: String| {
            let list = v.at_mut(at).and_then(Value::as_array_mut).unwrap();
            list.push(crate::json::parse(&x).unwrap());
        };
        push(&["storage", "disks"], disk);
        for dev in mounted {
            push(
                &["storage", "mounts"],
                format!(r#"{{"target": "/srv/{dev}", "device": "{dev}", "fstype": "ext4"}}"#),
            );
        }
        zfslost::accepts(&Layout::from_json(v).unwrap(), "tank")
    };
    assert!(zd(&[]) && zd(&["zd0p1"]) && zd(&["zd0p2"]));
    assert!(!zd(&["zd0p1", "zd0p2"]));
}

/// A name that a device or an LV has too answers for that alone.
#[test]
fn a_volumes_name_that_a_device_has_does_not_answer_for_it() {
    let (t, v) = with_pool(vec![set("tank/x", "volume", false, 57344, None)]);
    let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
    let mut l = v.clone();
    let dm = r#"{"name": "dm-9", "dm": {"dm_name": "tank-x", "vg": "tank", "lv": "x", "target": "lvm"}, "content": null, "slaves": []}"#;
    let dms = l
        .at_mut(&["storage", "dm_devices"])
        .and_then(Value::as_array_mut);
    dms.unwrap().push(crate::json::parse(dm).unwrap());
    for (v, answers) in [(&v, true), (&l, false)] {
        let p = only_copies(v, &on, &args, &["--accept-empty", "tank/x"]);
        assert_eq!(p.is_empty(), answers, "{p:?}");
        assert!(only_copies(v, &on, &args, &["--accept-empty", "sdk1"]).is_empty());
    }
}

/// The recorded machines: these three alone are refused on their own disks.  Load's
/// steps are the same once it is accepted.
#[test]
fn of_the_recorded_machines_three_have_something_in_a_pool_that_no_backup_has() {
    let vm = "rpool/data/vm-100-disk-0";
    let known = [
        ("omnios58", "rpool/ROOT/omnios-r151058"),
        ("proxmox9", vm),
        ("proxmox9-mirror", vm),
    ];
    let mut refused = Vec::new();
    for name in recorded() {
        let v = super::super::corpus_dump(&name);
        let layout = Layout::from_json(v.clone()).unwrap();
        let sets = v.arr_at(&["storage", "zfs", "tools", "datasets"]).iter();
        let sets = sets.filter_map(|d| d.get_str("name"));
        // (Each by its own name: not what is above one.)
        let lost: Vec<&str> = sets
            .filter(|n| zfslost::accepts(&layout, n))
            .filter(|n| !known.iter().any(|(_, x)| x.starts_with(&format!("{n}/"))))
            .collect();
        for x in lost {
            refused.push((name.clone(), x.to_string()));
            let steps = |args: &[&str]| commands(&planned_with(&v, args));
            assert_eq!(steps(&["--accept-empty", "rpool"]), steps(&[]), "{name}");
        }
    }
    let known: Vec<_> = known
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    assert_eq!(refused, known);
}
