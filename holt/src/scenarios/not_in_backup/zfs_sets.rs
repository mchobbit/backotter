// ---- what no backup has of an imported ZFS pool ----
//
// The user, 2026-12-28 ("Build it"; load/zfslost.rs): a restore onto the disks of a
// pool with a volume, or a dataset that nothing had mounted, is refused until
// --accept-empty.  Before, a note alone (audit zfs-8).

use super::*;
use crate::load::{EXIT_OK, EXIT_PLAN_PROBLEMS};
use crate::load::{unbacked, zfslost};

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

/// What came into a pool in LUKS or on md since an earlier restore is asked about too:
/// the container has the source's UUID, and says that it was made at another time.
#[test]
fn a_restores_pool_in_luks_or_on_md_is_asked_about_again() {
    const ID: &str = "0f0e0d0c-1111-4222-8333-444455556666";
    let header = |salt: u8| {
        let mut b = crate::probe::luks::sample::luks2(ID, "");
        b[104..168].fill(salt);
        b
    };
    let member = |made: u64| {
        let mut b = crate::probe::md::sample::v1(64 * MIB, 4096, "old:9", 1, 0, 0);
        b[4096 + 64..4096 + 72].copy_from_slice(&made.to_le_bytes());
        b
    };
    for luks in [true, false] {
        let (was, now) = if luks {
            (header(0x5c), header(0x5d))
        } else {
            (member(1_700_000_000), member(1_800_000_000))
        };
        let t = machine("not-in-backup-zfs-again", "", "");
        data_disk(&t, "sdk", (8, 160), &mbr_disk(&was));
        let dev = if luks {
            let uuid = format!("CRYPT-LUKS2-{}-vault", ID.replace('-', ""));
            mapped(&t, 42, ["vault", &uuid, "sdk1"], &device(5)[..48 * MIB]);
            "mapper/vault"
        } else {
            t.disk("md9", "9:9", &device(5)[..48 * MIB], 512);
            stacked(&t, "sdk1", "md9");
            for (f, is) in [
                ("level", "raid1"),
                ("raid_disks", "1"),
                ("metadata_version", "1.2"),
                ("array_state", "clean"),
                ("dev-sdk1/slot", "0"),
            ] {
                t.file(&format!("/sys/block/md9/md/{f}"), format!("{is}\n"));
            }
            "md9"
        };
        let mut v = run(&t, true, imported("tank", 777, dev));
        let at = ["storage", "zfs", "tools", "datasets"];
        set_in(&mut v, &at, Value::Arr(lost()));
        let args = in_place(&DISKS);
        for (img, sure) in [(&was, true), (&now, false)] {
            let t = machine("not-in-backup-zfs-again-on", "", "");
            data_disk(&t, "sdk", (8, 160), &mbr_disk(img));
            let p = only_copies(&v, &itself(&t, &DISKS), &args, &[]);
            assert_eq!(p.len(), 1, "{luks} {sure}: {p:?}");
            assert_eq!(p[0].field("undated").is_none(), sure, "{luks}: {p:?}");
        }
        let blank = rescue(&["vdc", "vdd"]);
        assert!(only_copies(&v, &blank, &args, &[]).is_empty());
    }
}

/// V with device DEV as the only one of its pool tank, and what `f` does to sdk.
fn on_device(v: &Value, dev: &str, f: impl Fn(&mut Value)) -> Value {
    let text = v.compact().replace("/dev/sdk1", dev);
    let mut v = crate::json::parse(&text).unwrap();
    let disks = v.at_mut(&["storage", "disks"]);
    let disks = disks.and_then(Value::as_array_mut).unwrap().iter_mut();
    disks
        .filter(|d| d.get_str("name") == Some("sdk"))
        .for_each(f);
    v
}

/// A pool in GELI (`FreeBSD`'s encrypted install): by what metadata has beside an ID,
/// which it hasn't.
#[test]
fn a_pool_in_geli_is_looked_for_on_its_partition() {
    let geli = |size: u64| {
        let mut b = vec![0u8; 64 * MIB];
        let meta =
            crate::probe::geli::sample::sector(7, 0x282, 22, 256, 0, size, 4096, 1, 3000, 0xa5);
        b[64 * MIB - 512..].copy_from_slice(&meta);
        b
    };
    let (_, v) = with_pool(lost());
    let img = geli(64 << 20);
    let c = crate::probe::geli::probe(&crate::bytes::MemSource(img.clone())).unwrap();
    let v = on_device(&v, "/dev/sdk1.eli", |d| {
        let part = d.at_mut(&["partitions", "0"]).unwrap();
        let was = part.get("content").cloned().unwrap();
        part.put("content", c.to_json());
        let mut geli = c.to_json();
        geli.put("provider", "sdk1.eli");
        geli.put("content", was);
        part.put("geli", geli);
    });
    let args = in_place(&DISKS);
    let with = |img: &[u8]| {
        let t = machine("not-in-backup-zfs-geli", "", "");
        data_disk(&t, "sdk", (8, 160), &mbr_disk(img));
        only_copies(&v, &itself(&t, &DISKS), &args, &[])
    };
    let p = with(&img);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].field("undated"), Some(&Value::Bool(true)));
    let says = "ZFS pool tank is on /dev/vdd1 right now, in GELI (or one that a restore has made";
    assert!(p[0].text.starts_with(says), "{}", p[0].text);
    assert!(with(&geli(32 << 20)).is_empty());
    assert!(with(&vec![0u8; 64 * MIB]).is_empty());
    let blank = rescue(&["vdc", "vdd"]);
    assert!(only_copies(&v, &blank, &args, &[]).is_empty());
}

/// illumos names a pool's whole disk without the slice that ZFS is on; and where the
/// dump doesn't say what a device of the pool holds, the plan asks, and never passes
/// it over.
#[test]
fn a_pools_disk_is_looked_for_by_its_slice_or_asked_about() {
    let (t, v) = with_pool(lost());
    let args = in_place(&DISKS);
    let slice = on_device(&v, "/dev/sdk", |_| ());
    let p = only_copies(&slice, &itself(&t, &DISKS), &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    let says = "ZFS pool tank is on /dev/vdd1 right now, as the dump found it,";
    assert!(p[0].text.starts_with(says), "{}", p[0].text);

    let unknown = on_device(&v, "/dev/sdk1", |d| {
        let part = d.at_mut(&["partitions", "0"]).unwrap();
        part.put("content", Value::Null);
    });
    let p = only_copies(&unknown, &itself(&t, &DISKS), &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    let why = "the dump doesn't say how to find what is on sdk1";
    assert_eq!(p[0].str_field("unread"), Some(why));
    assert_eq!(p[0].str_field("target"), Some("vdd"));
    let p = only_copies(
        &unknown,
        &itself(&t, &DISKS),
        &args,
        &["--accept-empty", "tank"],
    );
    assert!(p.is_empty(), "{p:?}");
    // Not on a blank disk, nor on one that is known to be another.
    let blank = rescue(&["vdc", "vdd"]);
    let mut other = unknown.clone();
    let disks = other.at_mut(&["storage", "disks"]);
    for d in disks.and_then(Value::as_array_mut).unwrap() {
        d.put("serial", "SOURCE-1");
    }
    let on = itself(&t, &DISKS);
    on.file("/run/udev/data/b253:32", "E:ID_SERIAL_SHORT=ANOTHER-1\n");
    for v in [&slice, &unknown] {
        assert!(only_copies(v, &blank, &args, &[]).is_empty());
    }
    assert!(only_copies(&other, &on, &args, &[]).is_empty());
}

/// Who made the layout: the rescue stick and bko-backup both keep the root's metadata
/// in it, but only bko-backup reads what nothing had mounted, and lists what it hasn't.
#[test]
fn the_sticks_and_bko_backups_layouts_are_told_apart() {
    let fs = "filesystem";
    let sized = |name: &str, kib: u64| set(name, fs, false, kib << 10, None);
    let mut keys = sized("tank/keys", 800);
    keys.put("canmount", "off");
    let sets = [
        sized("tank/read", 9000),
        keys,
        set("tank/vm", "volume", false, 57344, None),
    ];
    let (t, mut v) = with_pool(sets.to_vec());
    let args = in_place(&DISKS);
    let of = |v: &Value| {
        let p = only_copies(v, &itself(&t, &DISKS), &args, &[]);
        let mut p = p.iter().filter(|p| p.str_field("pool").is_some());
        let names = p.next().map_or(Vec::new(), named);
        names.iter().map(ToString::to_string).collect::<Vec<_>>()
    };
    assert_eq!(of(&v), ["tank/read", "tank/keys", "tank/vm"]);
    let root = r#"{"schema": 1, "mode": 493}"#;
    v.put("snapshot_root", crate::json::parse(root).unwrap());
    // bko-backup's before 2026-12-29: the dataset is in the backup, the others aren't.
    assert_eq!(of(&v), ["tank/keys", "tank/vm"]);
    // Its list is the question's (left_out.rs), but for what older ones passed over.
    let with = |list: &[&str]| {
        let mut v = v.clone();
        v.at_mut(&["storage"])
            .unwrap()
            .put("left_out", list.to_vec());
        v
    };
    assert_eq!(of(&with(&["ZFS dataset tank/vm"])), ["tank/keys"]);
    let none: [&str; 0] = [];
    assert_eq!(
        of(&with(&["ZFS dataset tank/vm", "ZFS dataset tank/keys"])),
        none
    );
    assert_eq!(of(&with(&["ZFS dataset tank (/tank)"])), none);
    // The stick's: it has what the system mounts, and each pool under its own root.
    // (TrueNAS has its data pools under /mnt when it runs, too.)
    let under = |root: &str| {
        let mut v = v.clone();
        let pools = v.at_mut(&["storage", "zfs", "tools", "imported_pools"]);
        for p in pools.and_then(Value::as_array_mut).unwrap() {
            p.at_mut(&["properties"]).unwrap().put("altroot", root);
        }
        of(&v)
    };
    assert_eq!(under("/mnt/bko-src"), ["tank/read", "tank/keys", "tank/vm"]);
    assert_eq!(under("/mnt"), ["tank/keys", "tank/vm"]);
    // What is too small to ask about is named, whoever made it.
    let (_, mut v) = with_pool(vec![sized("tank/x", 96)]);
    v.at_mut(&["storage"])
        .unwrap()
        .put("left_out", none.to_vec());
    v.at_mut(&["storage", "zfs", "tools", "datasets", "0"])
        .unwrap()
        .put("canmount", "off");
    let n = notes(&v, &[]);
    assert!(n.iter().any(|n| n.contains("tank/x (96 KiB)")), "{n:?}");
}

/// A dataset that another mount hid is in no backup, as an ext4 is; and a volume whose
/// filesystem was hidden.
#[test]
fn a_hidden_dataset_is_refused_as_any_filesystem_is() {
    let (t, mut v) = with_pool(vec![
        set("tank", "filesystem", true, 98304, None),
        set("tank/srv", "filesystem", true, 40 << 20, None),
    ]);
    let mut entry = |by: &str| {
        let e = format!(
            r#"{{"target": "/srv", "source": "tank/srv", "fstype": "zfs", "options": "rw", "root": "/", "device": null{by}}}"#
        );
        let e = crate::json::parse(&e).unwrap();
        let list = v.at_mut(&["storage", "mounts"]);
        let list = list.and_then(Value::as_array_mut).unwrap();
        list.retain(|m| m.get_str("source") != Some("tank/srv"));
        list.push(e);
        v.clone()
    };
    let seen = entry("");
    let hid = entry(
        r#", "covered_by": {"target": "/srv", "fstype": "nfs4", "source": "nas:/x", "seen": "nothing"}"#,
    );
    let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
    assert!(only_copies(&seen, &on, &args, &[]).is_empty());
    let p = only_copies(&hid, &on, &args, &[]);
    assert_eq!(p.len(), 1, "{p:?}");
    let says = "no backup has its dataset tank/srv (40 MiB, hidden) (another mount hid it when the dump was made): this is its only copy";
    assert!(p[0].text.contains(says), "{}", p[0].text);
    assert_eq!(
        why_and_way(&p[0]),
        ("datasets", Some("unmount what hides it"))
    );
    let list = p[0].field("datasets").map(Value::compact);
    assert!(list.unwrap().contains(r#""hidden":true"#));
    let p = only_copies(&hid, &on, &args, &["--accept-empty", "tank/srv"]);
    assert!(p.is_empty(), "{p:?}");
    let blank = rescue(&["vdc", "vdd"]);
    assert!(only_copies(&hid, &blank, &args, &[]).is_empty());
}

/// Each device of the pool answers for it, and the problem says so; a name with a
/// space can't be given, and the text says what can.
#[test]
fn what_answers_for_a_pool_is_said() {
    let odd = set("tank/old stuff", "filesystem", false, 2 << 20, None);
    let (t, v) = with_pool(vec![odd]);
    let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
    let p = only_copies(&v, &on, &args, &[]);
    assert_eq!(
        p[0].field("names").map(Value::compact).as_deref(),
        Some(r#"["sdk1"]"#)
    );
    let says =
        "for that and what is below it; one that has a space in its name goes by what it is below)";
    assert!(p[0].text.ends_with(says), "{}", p[0].text);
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
    // Swap, by the line that names it or as it is in use, on Linux, illumos or FreeBSD.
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
        (
            "fstab",
            r#"[{"spec": "/dev/zvol/tank/x.eli", "file": "none", "type": "swap", "options": "sw"}]"#,
        ),
        (
            "swaps",
            r#"[{"file": "/dev/zvol/tank/x", "size_bytes": 67108864, "device": null}]"#,
        ),
        (
            "swaps",
            r#"[{"file": "/dev/zvol/tank/x.eli", "size_bytes": 67108864, "device": null}]"#,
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

/// Each device of each recorded pool can be looked for on a target: none is asked
/// about because the dump doesn't say how.
#[test]
fn of_the_recorded_pools_every_device_can_be_looked_for() {
    let mut seen = 0;
    for name in recorded() {
        let layout = Layout::from_json(super::super::corpus_dump(&name)).unwrap();
        for p in layout.arr(&["storage", "zfs", "tools", "imported_pools"]) {
            let (on, _) = crate::load::commands::pool_devices(&layout, p);
            let on = on.iter().flat_map(|d| unbacked::places(&layout, d));
            for n in on {
                let c = layout.content(&n);
                let ty = c.and_then(|c| c.get_str("type")).unwrap_or("nothing");
                let uuid = c.is_some_and(|c| c.get_str("uuid").is_some());
                assert!(uuid || ty == "geli", "{name}: {n} holds {ty}");
                seen += 1;
            }
        }
    }
    assert!(seen > 20, "{seen}");
}
