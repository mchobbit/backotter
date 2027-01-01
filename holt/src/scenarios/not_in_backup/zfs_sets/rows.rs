//! What the whole scenarios beside this don't tell apart, as tables: a line for each case,
//! its fields between bars.

use super::*;

fn json(text: &str) -> Value {
    crate::json::parse(text).unwrap_or_else(|e| panic!("{e:?}: {text}"))
}

/// Dataset tank/NAME that nothing had mounted, by TEXT, "NAME KIB fields", or a volume of
/// 56 KiB, "NAME v fields": the fields as in JSON.
fn idle(text: &str) -> Value {
    let mut text = text.splitn(3, ' ');
    let mut next = || text.next().unwrap_or_default();
    let (name, size) = (format!("tank/{}", next()), next());
    let (ty, kib) = match size {
        "v" => ("volume", 56),
        kib => ("filesystem", kib.parse().unwrap()),
    };
    let mut d = set(&name, ty, false, kib << 10, None);
    for (k, x) in json(&format!("{{{}}}", next())).as_object().unwrap() {
        d.put(k, x.clone());
    }
    d
}

/// What the tables have in short.
const SHORT: &str = r#"
    BE; | ROOT/a 800 "mounted": "yes", "mountpoint": "/";
    AT  | mounts: {"source": "tank/ROOT/a", "fstype": "zfs", "target":
    HID | mounts: {"source": "tank/x", "fstype": "zfs", "target": "/x"
    UFS | mounts: {"fstype": "ufs", "source":
    NFS | {"target": "/x", "source": "n:/", "fstype": "nfs", "seen": "nothing"}
    DM8 | dm_devices: {"name": "dm-1", "slaves": ["zd0"]}, {"name": "dm-2", "slaves": ["dm-1"]}, {"name": "dm-3", "slaves": ["dm-2"]}, {"name": "dm-4", "slaves": ["dm-3"]}, {"name": "dm-5", "slaves": ["dm-4"]}, {"name": "dm-6", "slaves": ["dm-5"]}, {"name": "dm-7", "slaves": ["dm-6"]}, {"name": "dm-8", "slaves": ["dm-7"]}
    ZD  | disks: {"name": "zd0", "links": ["/dev/zvol/tank/x"], "size_bytes": 67108864,
    STICK | pools: {"name": "rpool", "properties": {"altroot": "/mnt/bko-src"}, "vdevs": {}}
"#;

/// V with SETS (`idle`'s, a semicolon between them) in its pool tank, and MORE, "list of
/// storage: entries; ...": those of a list come after the ones it has.  (`family` is the
/// system's; `snapshot_root` says that bko-backup or the stick made it, and STICK that the
/// stick did, which opened another pool.)
fn dump_with(v: &Value, sets: &str, more: &str) -> Value {
    let whole = |x: &str| rows(SHORT).fold(x.to_string(), |x, [a, b]| x.replace(a, b));
    let mut v = v.clone();
    let tools = ["storage", "zfs", "tools"];
    let sets: Vec<Value> = whole(sets).split("; ").map(idle).collect();
    set_in(&mut v, &[&tools[..], &["datasets"]].concat(), sets.into());
    for item in whole(more).split("; ").filter(|x| !x.is_empty()) {
        let (key, x) = item.split_once(": ").unwrap();
        let mut new = json(&format!("[{x}]")).as_array().unwrap().clone();
        let at = match key {
            "family" => vec!["os", key],
            "snapshot_root" | "boot" => vec![key],
            "pools" => [&tools[..], &["imported_pools"]].concat(),
            _ => vec!["storage", key],
        };
        let x = match key {
            "family" | "snapshot_root" | "boot" | "vfstab" | "left_out" => new.remove(0),
            _ => [v.arr_at(&at), &new].concat().into(),
        };
        set_in(&mut v, &at, x);
    }
    v
}

fn accepts(v: &Value, name: &str) -> bool {
    zfslost::accepts(&Layout::from_json(v.clone()).unwrap(), name)
}

/// The lines of TABLE, each as its N fields.
fn rows<const N: usize>(table: &str) -> impl Iterator<Item = [&str; N]> {
    let lines = table.lines().map(str::trim).filter(|l| !l.is_empty());
    lines.map(|l| {
        let fields: Vec<&str> = l.split('|').map(str::trim).collect();
        fields.try_into().unwrap_or_else(|_| panic!("{l}"))
    })
}

/// What WORDS names: for `idle`; the mount that a later one hides; in a problem's text, and
/// in its field.
const NAMED: &str = r#"
    idle | idle 2048 "volsize": 1 |  | dataset tank/idle (2 MiB) | {"name":"tank/idle","kind":"filesystem","bytes":2097152}
    idle2 | idle2 2048 |  | dataset tank/idle2 (2 MiB) | {"name":"tank/idle2","kind":"filesystem","bytes":2097152}
    hid | hid 2048 | {"target": "/m/hid", "source": "tank/hid", "fstype": "zfs"}, | dataset tank/hid (2 MiB, hidden) | {"name":"tank/hid","kind":"filesystem","bytes":2097152,"hidden":true}
    hid2 | hid2 2048 | {"target": "/m/hid2", "source": "tank/hid2", "fstype": "zfs"}, | dataset tank/hid2 (2 MiB, hidden) | {"name":"tank/hid2","kind":"filesystem","bytes":2097152,"hidden":true}
    vm | vm v |  | volume tank/vm (64 MiB, 56 KiB of it used) | {"name":"tank/vm","kind":"volume","bytes":57344}
    ufs | ufs v "ufs": {} |  | volume tank/ufs (64 MiB, 56 KiB of it used) | {"name":"tank/ufs","kind":"volume","bytes":57344}
    hidufs | hidufs v "ufs": {"names": ["/dev/ufs/hidufs"]} | {"target": "/m/hidufs", "source": "/dev/ufs/hidufs", "fstype": "ufs"}, | volume tank/hidufs (64 MiB, 56 KiB of it used, hidden) | {"name":"tank/hidufs","kind":"volume","bytes":57344,"hidden":true}
"#;

/// Names of NAMED; what else the dump has; why no backup has them (@: "when the dump was made";
/// #: RAW; %: BESIDE); the way, or after a `-` (`vm` is a raw volume) what to mount first.
const WORDS: &str = "
    idle       | | it was mounted nowhere @ | mount it
    idle idle2 | | they were mounted nowhere @ | mount them
    hid        | | another mount hid it @ | unmount what hides it
    hid hid2   | | other mounts hid them @ | unmount what hides them
    idle hid   | | those datasets were mounted nowhere, or hidden by another mount, @ | mount them, with nothing over them
    ufs        | | it was mounted nowhere @ | mount it
    ufs hidufs | | the volumes with a UFS were mounted nowhere, or hidden by another mount, @ | mount them, with nothing over them
    ufs hid    | | those datasets, and the volumes with a UFS, were mounted nowhere, or hidden by another mount, @ | mount them, with nothing over them
    vm         | | # | -
    vm ufs     | | #, and the volumes with a UFS were mounted nowhere @ | -tank/ufs
    vm ufs hidufs | | #, and the volumes with a UFS were mounted nowhere, or hidden by another mount, @ | -tank/ufs, tank/hidufs, with nothing over it
    vm ufs idle | | #, and those datasets, and the volumes with a UFS, were mounted nowhere @ | -tank/ufs
    hid idle   | STICK | % | export the pool on the rescue stick (`zpool export tank`)
    ufs        | STICK | it was mounted nowhere @ | mount it
    vm hidufs hid | | #, and another mount hid those datasets, and the volumes with a UFS @ | -tank/hidufs, with nothing over it
    vm idle ufs | STICK | #, and % | -
";

/// The refusal: SETS, what may be lost; WHY; THEIR, THEM, or its, it; DO, what to do first.
const REFUSED: &str = "ZFS pool tank is on /dev/vdd1 right now, as the dump found it, and no backup has its SETS (WHY): this is THEIR only copy, and the restore would erase THEM, with the snapshots; DO give --accept-empty tank to restore onto /dev/vdd without THEM (or the name of a volume or dataset, for that and what is below it)";
const RAW: &str = "a backup has files, not volumes";
const BESIDE: &str = "the rescue stick didn't open this pool, which was imported already, so it read none of its datasets";

/// The whole text of a refusal, and its fields, for each mix of what a pool may lose.
#[test]
fn a_refusal_says_why_and_what_to_do_for_each_mix() {
    const COPY: &str = "copy off what you need of THEM (`zfs send`; Proxmox: vzdump), then";
    let (t, v) = with_pool(Vec::new());
    let (on, args) = (itself(&t, &DISKS), in_place(&DISKS));
    for [names, more, why, way] in rows(WORDS) {
        let stick = !more.is_empty();
        let named = |n| rows::<5>(NAMED).find(|x| x[0] == n).unwrap();
        let all: Vec<_> = names.split(' ').map(named).collect();
        let joined = |i: usize, by: &str| {
            let all: Vec<&str> = all.iter().map(|x| x[i]).collect();
            // (Of a pool that the stick didn't open, that is reason enough.)
            let hid = [", hidden", r#","hidden":true"#].map(|x| if stick { x } else { "\n" });
            all.join(by).replace(hid[0], "").replace(hid[1], "")
        };
        let bsd = r#"family: "freebsd"; mounts: "#;
        let nfs = r#"{"target": "/m", "source": "n:/", "fstype": "nfs"}"#;
        let more = format!("{bsd}{}{nfs}; {more}", joined(2, ""));
        let p = off_linux(&dump_with(&v, &joined(1, "; "), &more), &on, &args);
        assert_eq!(p.len(), 1, "{names}: {p:?}");
        let todo = match way.strip_prefix('-') {
            None => format!("{way}, then dump and back up again (or copy off what is in THEM), or"),
            Some("") => COPY.to_string(),
            Some(ufs) => format!(
                "mount the UFS on {ufs}, then dump and back up again, and {}",
                COPY.replace("THEM", "the others")
            ),
        };
        let why = why.replace('#', RAW).replace('%', BESIDE);
        let text = REFUSED
            .replace("SETS", &joined(3, ", "))
            .replace("WHY", &why.replace('@', "when the dump was made"))
            .replace("DO", &todo)
            .replace("THEIR", if all.len() == 1 { "its" } else { "their" })
            .replace("THEM", if all.len() == 1 { "it" } else { "them" });
        assert_eq!(p[0].text, text, "{names}");
        let way = Some(way).filter(|w| !w.starts_with('-'));
        assert_eq!(why_and_way(&p[0]), ("datasets", way), "{names}");
        assert_eq!(p[0].field("beside").is_some(), why.contains(BESIDE));
        let list = p[0].field("datasets").unwrap().compact();
        assert_eq!(list, format!("[{}]", joined(4, ",")));
    }

    // Sizes that aren't known; and a pool with a device's name goes by its own device.
    let dm = r#"dm_devices: {"name": "dm-9", "dm": {"dm_name": "tank"}, "slaves": []}"#;
    let sets = r#"x 0 "referenced": null, "ufs": {}; v v "volsize": null, "ufs": null"#;
    let v = dump_with(&v, sets, dm);
    let p = &off_linux(&v, &on, &args)[0];
    let has = "dataset tank/x, volume tank/v (56 KiB) (a backup has files, not volumes, and those";
    let copy = "; copy off what you need of them";
    let mut says = vec![has, copy, "--accept-empty sdk1 to"];
    assert!(says.iter().all(|x| p.text.contains(x)), "{p:?}");
    let fields: Vec<&str> = p.fields.iter().map(|(k, _)| &**k).collect();
    assert_eq!(
        fields.join(" "),
        "dev target type mount why way pool guid datasets names"
    );
    // A target that can't be read.
    crate::bytes::fail_read(&on.p("/dev/vdd1"), 0);
    says[1] = ", so it isn't known whether it is still on /dev/vdd; no backup has its ";
    says.push("this may be their only copy, and the restore would erase them, with the snapshots; copy off what can still be read of /dev/vdd, or restore onto another disk, or give --accept-empty");
    let p = &off_linux(&v, &on, &args)[0];
    assert!(says.iter().all(|x| p.text.contains(x)), "{p:?}");
}

/// What it is; volumes and datasets (`idle`'s); what else the dump has; which of them may be lost.
const LOST: &str = r#"
    swap on all of it | x v | ZD "content": {"type": "swap"}} |
    swap and a mount, on its partitions | x v | ZD "partitions": [{"name": "zd0p1", "content": {"type": "swap"}}, {"name": "zd0p2"}]}; mounts: {"device": "zd0p2"} |
    md on it, mounted | x v | ZD "content": null}; md_arrays: {"name": "md7", "md": {"members": [{"device": "zd0"}]}}; mounts: {"device": "md7"} |
    LVM, one of two read | x v | ZD "content": null}; dm_devices: {"name": "dm-7", "slaves": ["zd0"]}, {"name": "dm-8", "slaves": ["zd0"]}; mounts: {"device": "dm-7"} | x
    a device on itself | x v | ZD "content": null}; dm_devices: {"name": "dm-7", "slaves": ["zd0", "dm-7"]} | x
    mounted, but hidden | x v | ZD "content": null}; mounts: {"device": "zd0", "target": "/x", "fstype": "ext4", "covered_by": NFS} | x
    a stack of seven, mounted | x v | ZD "content": null}; DM8; mounts: {"device": "dm-7"} |
    a stack of eight, mounted | x v | ZD "content": null}; DM8; mounts: {"device": "dm-8"} | x
    one of two mounted | x v; xy v | ZD "content": null}; mounts: {"device": "zd0"} | xy
    another volume's device | x v | disks: {"name": "zd1", "links": ["/dev/zvol/tank/xy"]}; mounts: {"device": "zd1"} | x
    its partition hidden | x v | ZD "partitions": [{"name": "zd0p1"}]}; mounts: {"device": "zd0p1", "target": "/x", "fstype": "ext4", "covered_by": NFS} | x
    mounted, not by the stick | x v | STICK; ZD "content": null}; mounts: {"device": "zd0"} | x
    Linux, by its path alone | x v | UFS "/dev/zvol/tank/x"} | x
    FreeBSD, by path, in GELI, by label | x v; y v; xy v; l v "ufs": {"names": ["", "/dev/ufs/l"]}; m v; dump v | family: "freebsd"; UFS "/dev/zvol/tank/x"}; UFS "/dev/zvol/tank/y.eli"}; UFS "/dev/ufs/l"}; UFS "/dev/ufs/m"} | xy m dump
    FreeBSD, beside the stick's pool | x v | family: "freebsd"; STICK; UFS "/dev/zvol/tank/x"} |
    FreeBSD, its UFS hidden | l v "ufs": {"names": ["/dev/ufs/l"]}; x v | family: "freebsd"; UFS "/dev/ufs/l", "target": "/x"}, NFS | l x
    illumos, by path, or for dumps | x v; dump v; a/dump v | family: "illumos"; UFS "/dev/zvol/dsk/tank/x"} | a/dump
    fstab, for swap alone | x v; y v; dump v | fstab: {"spec": "/dev/zvol/tank/x", "type": "ufs"}, {"spec": "/dev/zvol/tank/y", "type": "swap"} | x dump
    in use as swap, by its path | x v; y v | swaps: {"file": "/dev/zvol/tank/y"}, {"file": "tank/x"}, {"file": "/dev/zvol/a/tank/x"}, {"file": "/dev/zvol/rdsk/tank/x"} | x
    vfstab, for swap alone | x v; y v; z v | vfstab: "/dev/zvol/dsk/tank/x - swap ufs - no -\n\nswap\n/dev/zvol/dsk/tank/y - - swap - no -\n- /dev/zvol/dsk/tank/z - swap" | x z
    a source of the backup | x v; y v | backup_sources: {"path": "/x", "source": "tank/x"} | y
    by a dataset's own fields | s 800 "type": "snapshot"; o 800 "origin": "-", "used": 0; e 800 "origin": "", "used": 0; c 800 "origin": "tank@a", "used": null; m 800 "objects": 2; n 800 "objects": 3; w 96 "used": 5242880; u 800 "mounted": null; t 800 "name": "tankard/x" | | o e c n
    the pool's own dataset | x 800 "name": "tank" | | tank
    the stick's, idle in either pool | x 800; y 800 "name": "rpool/y"; z 800 "objects": 2 | STICK | x rpool/y
    a backup of its own tree | x 800 | boot: {"sysupdate": {"kdelinux": {}}} |
    hidden, but small | x 96 "mounted": "yes" | family: "freebsd"; HID}, NFS |
    bko-backup's, by what it reads | x 800; a 800 "canmount": null; b 800 "canmount": "noauto"; c 800 "mountpoint": "legacy"; d 800 "mountpoint": null; e 800 "keystatus": "available"; f 800 "keystatus": "unavailable"; r 800 "mountpoint": "/" | snapshot_root: null | b c d f
    not the stick's root | x 800 | snapshot_root: 1; pools: {"name": "r", "properties": {"altroot": "/mnt/bko-src2"}} |
    the stick opened two pools | x 800 | snapshot_root: 1; STICK; STICK | x
    the stick's, by its list | x 1025 | STICK; left_out: [] |
    an empty list | x 800; b 1024 "canmount": "off"; c 1025 "canmount": "off" | left_out: [] | b
    a list of something else | x 800; a 800 "canmount": "off"; b 1024 "canmount": "off"; c 1025 "canmount": "off"; d 800 "canmount": "off", "referenced": null | left_out: ["/dev/sdq1"] | a b
    listed, or below one that is | x 800 "canmount": "off"; x/y 800 "canmount": "off"; xy 800 "canmount": "off" | left_out: ["ZFS volume tank/a", "ZFS dataset tank/x (/tank/x)"] | xy
    listed by no line of its own | x 800 "canmount": "off" | left_out: ["ZFS dataset tank/x/y", "ZFS dataset ta", "tank/x", "ZFS dataset tank/x y", "a ZFS dataset tank/x"] | x
    sources, by each name | a 800; b 800; c 800; d 800 | backup_sources: {"path": "/a", "source": "tank/a"}, {"path": "/b", "source": "b", "mount": {"device": "tank/b"}}, {"path": "/run/bko-be/c", "source": "tank/c"} | d
    the stick's sources | a 800; b 800; c 800; d 800 "mounted": "yes" | STICK; backup_sources: {"path": "/a", "source": "tank/a"}, {"path": "/run/bko-be2", "source": "tank/b"}, {"path": "/run/bko-be/c/usr", "source": "tank/c"} | c d
    in a pool that the stick opened | x 800 "mounted": "yes", "name": "tankard/x" | STICK; pools: {"name": "tankard", "properties": {"altroot": "/mnt/bko-src"}} |
"#;

/// Whether the backup has a volume, or load makes what was on it: by what is on it, by its
/// mount off Linux, or as swap; and a dataset, by who made the dump and what that lists.
/// (A stack is followed so far, and no further.  KDE Linux's backup is its own tree.)
#[test]
fn what_the_backup_has_is_not_asked_about() {
    let (_, v) = with_pool(Vec::new());
    for [what, sets, more, is] in rows(LOST) {
        let v = dump_with(&v, sets, more);
        let names = sets.split("; ").map(idle);
        let names = names.filter_map(|d| d.get_str("name").map(str::to_string));
        let names: Vec<_> = names.filter(|n| accepts(&v, n)).collect();
        let lost = names.join(" ").replace("tank/", "");
        assert_eq!(lost, is, "{what}: {sets} {more}");
    }
}

/// By each name of its device; and nothing in a raw volume, which has an image.
#[test]
fn a_pool_on_an_lv_goes_by_its_names() {
    let t = machine("not-in-backup-zfs-raw", "", "");
    lvm_disk(&t, &[("share", 16, device(5))]);
    let v = run(&t, true, imported("tank", 777, "mapper/nas-share"));
    let mut v = dump_with(&v, "x 800", "");
    let given = "tank nas/share dm-21 tank/x dm-22 nas tan tank/x/y".split(' ');
    let taken: Vec<&str> = given.filter(|n| accepts(&v, n)).collect();
    assert_eq!(taken, ["tank", "nas/share", "dm-21", "tank/x"]);
    let dms = v.at_mut(&["storage", "dm_devices"]);
    for d in dms.and_then(Value::as_array_mut).unwrap() {
        d.put("raw_volume", json(r#"{"file": "x"}"#));
    }
    assert!(!accepts(&v, "tank"));
}

/// Datasets (`idle`'s); what else the dump has; the notes, each as its sort and its list (after
/// `!`: which of them can't be started).
const NOTES: &str = r#"
    x 800; n 800 "referenced": null; y 256; z 257; o 800 "name": "other/x" | | lost: tank/x (800 KiB), tank/n, tank/z (257 KiB) & small: tank/y (256 KiB)
    a 1024 "objects": 2; b 1025 "objects": 2; c 96 "objects": 2; d 800 "objects": 2, "used": 1867776; e 800 "objects": 2, "used": 2916352 | | lost: tank/b (1 MiB) & snapshots: tank/e=2 MiB~
    a 800 "origin": "tank@a", "used": 1048576; b 800 "origin": "tank@a", "used": 1048577; c v "origin": "tank@a", "used": 0; d v | | lost: tank/b (800 KiB) & clones: tank/a, tank/c
    a 96 "used": 1146880; b 96 "used": 1146881; c 800 "used": 9999999 | | lost: tank/c (800 KiB) & small: tank/a (96 KiB) & snapshots: tank/b=1 MiB~
    a 96 "used": 5368709120, "properties": {"refreservation": {"value": "5368709120"}}; b 96 "used": 3145728, "properties": {"refreservation": {"value": "1048576"}}; c 96 "used": 5242880, "properties": {"reservation": {"value": "5242880"}} | | small: tank/a (96 KiB) & snapshots: tank/b=2 MiB~, tank/c=4.9 MiB~
    x 96 "used": 7438336; x/y 96 "mounted": "yes", "used": 2097152; x/z 96 "mounted": "yes", "used": 1048576, "properties": {"reservation": {"value": "3145728"}}; xy/z 96 "mounted": "yes", "used": 999999999 | | snapshots: tank/x=2 MiB~
    x 96 "used": 5242880; x/y 96 "mounted": "yes", "used": 18446744073709551615; x/z 96 "mounted": "yes", "used": 1 | | small: tank/x (96 KiB)
    x 96 "name": "tank", "used": 5242880 | | small: tank (96 KiB)
    x 96 "name": "tank", "used": 5242880, "usedbysnapshots": 2097152 | | snapshots: tank=2 MiB~
    BE; ROOT/b 800 | AT "/"} | lost: tank/ROOT/b (800 KiB) ! none
    BE; ROOT/b 800; x 800 | AT "/"} | lost: tank/ROOT/b (800 KiB), tank/x (800 KiB) ! some
    BE; ROOT/a/x 800 | AT "/"} | lost: tank/ROOT/a/x (800 KiB)
    BE; ROOT/b 800 "origin": "tank@a", "used": 0 | AT "/"} | clones: tank/ROOT/b ! none
    ROOT/b 800 | family: "illumos"; AT "/"} | lost: tank/ROOT/b (800 KiB) ! none
    x 96 "mounted": "yes"; y 0 | family: "illumos"; HID}, NFS | hidden: tank/x (96 KiB) & small: tank/y (0 B)
    x 800 "mounted": "yes", "objects": 2 | family: "freebsd"; HID}, NFS | hidden: tank/x (800 KiB)
    x 800 "mounted": "yes" | HID, "covered_by": NFS} |
    x 800; y v; z 96; w 96 "used": 5242880 | STICK | beside: tank/x (800 KiB), tank/z (96 KiB), tank/w (96 KiB)
    c 9 "origin": "tank@a", "used": 0; s 96 "used": 2195456; z 96; x 800 "mounted": "yes"; l 800; h v "ufs": {"names": ["/dev/ufs/h"]} | family: "freebsd"; HID}, {"source": "/dev/ufs/h", "fstype": "ufs", "target": "/x"}, NFS | lost: tank/l (800 KiB) & hidden: tank/x (800 KiB) & small: tank/z (96 KiB) & snapshots: tank/s=2 MiB~ & clones: tank/c
"#;

/// The notes by their sort, whole: @, "that weren't mounted when the dump was made"; #, what to
/// do then; LIST; END, what it says of starting them.
const TEXTS: &str = "
    lost | ZFS datasets @, so the backup has none of their files: LIST; they are made emptyEND (mount them, or load their keys, and dump and back up again to have them)
    hidden | ZFS datasets that another mount hid when the dump was made, so the backup has none of their files: LIST; they are made empty (unmount what hides them, # to have them)
    beside | ZFS datasets of a pool that was imported before the rescue stick opened the system, so the backup has none of their files: LIST; they are made empty (export the pool, # to have them)
    small | ZFS datasets @ and take no more room than an empty one, or little more (256 KiB at most): LIST; they are made empty, and a restore doesn't ask first, though a few small files may be in one: if so, mount it, #
    snapshots | ZFS datasets @, with as good as nothing in them now but with snapshots: LIST; they are made empty, without the snapshots, and a restore doesn't ask first: to keep what they hold, copy it off first (`zfs send`)
    clones | ZFS clones @, and have as good as nothing of their own (1 MiB at most), like a snapshot: LIST; the backup has none of their filesEND, and a restore doesn't ask first: to keep one, mount it, #
";

/// The note of WANT, a sort and its list in NOTES.
fn note(want: &str) -> String {
    let (sort, list) = want.split_once(": ").unwrap();
    let (list, end) = list.split_once(" ! ").unwrap_or((list, ""));
    let end = match end {
        "none" => ", so none of them can be started",
        "some" => ", so the boot environments among them can't be started",
        _ => "",
    };
    let [_, text] = rows(TEXTS).find(|[s, _]| *s == sort).unwrap();
    text.replace('@', "that weren't mounted when the dump was made")
        .replace('#', "then dump and back up again")
        .replace("LIST", list)
        .replace('=', " (its snapshots hold about ")
        .replace('~', ", which no backup has)")
        .replace("END", end)
}

/// The notes on what a restore makes empty: which, in what order, on which datasets.
#[test]
fn the_notes_name_each_dataset_by_its_sort() {
    let (_, v) = with_pool(Vec::new());
    let found = |sets: &str, more: &str| {
        let mut n = notes(&dump_with(&v, sets, more), &[]);
        n.retain(|n| n.starts_with("ZFS datasets ") || n.starts_with("ZFS clones "));
        n
    };
    for [sets, more, want] in rows(NOTES) {
        let want = want.split(" & ").filter(|x| !x.is_empty()).map(note);
        assert_eq!(found(sets, more), want.collect::<Vec<_>>(), "{sets} {more}");
    }
    // Ten at most by name.
    let sets: Vec<String> = (10..21).map(|i| format!("d{i} 800")).collect();
    let ten = sets[..10].join(" (800 KiB), tank/").replace(" 800", "");
    let want = format!("lost: tank/{ten} (800 KiB)");
    assert_eq!(found(&sets[..10].join("; "), ""), [note(&want)]);
    assert_eq!(found(&sets.join("; "), ""), [note(&(want + " and 1 more"))]);
}
