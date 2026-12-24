//! What load makes with no mkfs isn't judged as if it did (sizes.rs
//! `unmade`): a guest's filesystem in a raw volume, whose image is written
//! back as it was, what a ZFS volume holds, a leftover under an MBR table and
//! the rest.  An XFS mkfs.xfs makes none like and numbers no device has are
//! planned as any other content there, to the last word, and nothing computes
//! with them.  Only a filesystem bigger than its device is refused there, as
//! on any other device: the dump is inconsistent.  Not even that on a thin
//! pool's own devices: what they show is a thin LV's, which may be bigger than
//! the pool.

mod common;

use bko_holt::json::{self, Value};
use std::collections::BTreeMap;

fn stored(file: &str) -> Value {
    let at = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(file);
    json::parse(&std::fs::read_to_string(at).unwrap()).unwrap()
}

/// The entry of LIST in V's storage that IS, by its index.
fn index(v: &Value, list: &str, is: &dyn Fn(&Value) -> bool) -> String {
    let i = v.arr_at(&["storage", list]).iter().position(is);
    i.unwrap_or_else(|| panic!("no such one in {list}"))
        .to_string()
}

fn put(v: &mut Value, at: &[&str], key: &str, x: Value) {
    v.at_mut(at).unwrap().put(key, x);
}

/// A stored layout, and the path of a device in it.
type Place = (Value, Vec<String>);

/// A device of each kind that load makes nothing on, in a stored layout
/// (the last, the ESP kept as bytes, only of a FAT).
fn places() -> Vec<(&'static str, Place)> {
    let corpus = |g: &str| stored(&format!("corpus/{g}/src.json"));
    let path = |p: &[&str]| p.iter().map(ToString::to_string).collect::<Vec<_>>();
    let mut out = Vec::new();
    let set = |x: &Value, k: &str| x.get(k).is_some_and(|r| !r.is_null());

    // (That older dump took fstab's /srv for the raw volume.)
    let mut v = stored("fixtures/thin-btrfs-older.json");
    if let Some(Value::Arr(lines)) = v.at_mut(&["storage", "fstab"]) {
        lines.retain(|e| e.get_str("file") != Some("/srv"));
    }
    let i = index(&v, "dm_devices", &|d| set(d, "raw_volume"));
    out.push(("a raw volume", (v, path(&["storage", "dm_devices", &i]))));

    let v = corpus("gnomeos51");
    let raw =
        |p: &Value| set(p, "raw_partition") && p.str_at(&["content", "type"]) == Some("erofs");
    let i = v
        .arr_at(&["storage", "disks", "0", "partitions"])
        .iter()
        .position(raw)
        .unwrap()
        .to_string();
    out.push((
        "a raw partition",
        (
            v.clone(),
            path(&["storage", "disks", "0", "partitions", &i]),
        ),
    ));
    let i = index(&v, "dm_devices", &|d| {
        d.str_at(&["dm", "target"]) == Some("verity")
    });
    out.push(("GNOME OS's /usr", (v, path(&["storage", "dm_devices", &i]))));

    let mut v = corpus("proxmox9");
    let i = index(&v, "disks", &|d| d.get_str("name") == Some("zd0"));
    let zd0 = ["storage", "disks", &i];
    out.push(("a ZFS volume", (v.clone(), path(&zd0))));
    let p = json::parse(
        r#"[{"name": "zd0p1", "number": 1, "type": "0x83", "start_lba": 2048, "sectors": 262144, "size_bytes": 134217728}]"#,
    );
    put(&mut v, &zd0, "partitions", p.unwrap());
    out.push((
        "a ZFS volume's partition",
        (v, path(&["storage", "disks", &i, "partitions", "0"])),
    ));

    let v = corpus("bs1-ubuntu2610-zfsenc");
    let i = index(&v, "dm_devices", &|d| {
        d.str_at(&["dm", "crypt_type"]) == Some("PLAIN")
    });
    out.push(("crypttab's own", (v, path(&["storage", "dm_devices", &i]))));

    let v = corpus("vanilla3");
    let i = index(&v, "dm_devices", &|d| {
        d.str_at(&["dm", "lv_layer"]) == Some("tdata")
    });
    out.push((
        "a thin pool's data",
        (v, path(&["storage", "dm_devices", &i])),
    ));

    let v = corpus("debian12");
    let dos = |d: &Value| {
        d.str_at(&["partition_table", "type"])
            .is_some_and(|t| t != "gpt")
    };
    let i = index(&v, "disks", &dos);
    out.push(("a leftover", (v, path(&["storage", "disks", &i]))));

    let v = corpus("alpinebsd");
    let i = v
        .arr_at(&["storage", "disks", "0", "partitions"])
        .iter()
        .position(|p| p.get("esp_image").is_some());
    out.push((
        "an imaged ESP",
        (
            v,
            path(&[
                "storage",
                "disks",
                "0",
                "partitions",
                &i.unwrap().to_string(),
            ]),
        ),
    ));
    out
}

fn with(place: &Place, content: &Value) -> String {
    let (mut v, at) = place.clone();
    let at: Vec<&str> = at.iter().map(String::as_str).collect();
    put(&mut v, &at, "content", content.clone());
    v.pretty()
}

/// The plan of LAYOUT: its exit status and its text.
fn plan(layout: &str, pct: u64, extra: &[&str]) -> (u8, String) {
    let extra: Vec<String> = extra.iter().map(ToString::to_string).collect();
    let size = |_: &str, n: u64| {
        if pct == 100 {
            n
        } else {
            n / 100 * pct / 4096 * 4096
        }
    };
    let p = common::plan_onto(layout, &size, &extra).unwrap();
    (p.code, p.out + &p.err)
}

/// The problems of the plan TEXT.
fn problems(text: &str) -> Vec<&str> {
    text.lines()
        .skip_while(|l| !l.starts_with("# Problems"))
        .skip(1)
        .take_while(|l| l.trim_end() != "#")
        .filter_map(|l| l.strip_prefix("#   - "))
        .collect()
}

/// An XFS of 64 MiB with an internal log of LOG blocks, and MORE.
fn xfs(log: u64, more: &str) -> Value {
    json::parse(&format!(
        r#"{{"type": "xfs", "uuid": "0b0b0b0b-0000-4000-8000-000000000001", "block_size": 4096, "blocks": 16384, "size_bytes": 67108864, "sector_size": 512, "inode_size": 512, "ag_count": 4, "ag_blocks": 4096, "log_blocks": {log}, "log_internal": true, "features": ["crc", "finobt", "reflink", "sparse"]{more}}}"#
    ))
    .unwrap()
}

/// Content C, but of N bytes, by each size of it that load holds to its
/// device.
fn sized(c: &Value, n: u64) -> Value {
    let mut c = c.clone();
    c.put("size_bytes", n);
    if let Some(d) = c.at_mut(&["device"]) {
        d.put("total_bytes", n);
    }
    c
}

#[test]
fn what_load_doesnt_make_is_held_to_its_devices_size_alone() {
    // One mkfs.xfs has no room for the log of, and one with a number no
    // device has: each fits its device.
    let past = r#", "reserved_blocks": 1152921504606846976"#;
    let xfs_odd = [xfs(4090, ""), xfs(1024, past)];
    for (what, place) in places() {
        let fat = |more: &str| {
            json::parse(&format!(
                r#"{{"type": "vfat", "size_bytes": 1048576{more}}}"#
            ))
        };
        let (fits, odd) = if what == "an imaged ESP" {
            (fat("").unwrap(), vec![fat(past).unwrap()])
        } else {
            (xfs(1024, ""), xfs_odd.to_vec())
        };
        let (code, plain) = plan(&with(&place, &fits), 100, &[]);
        assert_eq!(code, 0, "{what}: {plain}");
        for c in &odd {
            let (code, text) = plan(&with(&place, c), 100, &[]);
            assert!(
                (code, &text) == (0, &plain),
                "{what}: {}: {code}\n{text}",
                c.compact()
            );
        }
        // Bigger than any disk of these, and than any there is: refused, for
        // that alone, whatever else is wrong with it; also with a fit.  But on
        // a thin pool's data, planned as what fits.
        let pool = what == "a thin pool's data";
        for c in odd.iter().chain([&fits]) {
            for (n, says) in [
                (1 << 44, "is 16 TiB (17592186044416 bytes), bigger than "),
                (1 << 60, "(1152921504606846976 bytes), bigger than "),
            ] {
                let big = with(&place, &sized(c, n));
                for extra in [&[][..], &["--fit-largest", "50"]] {
                    let (code, text) = plan(&big, 100, extra);
                    if pool {
                        let same = plan(&with(&place, &fits), 100, extra);
                        assert_eq!((code, text), same, "{} of {n} {extra:?}", c.compact());
                        continue;
                    }
                    let p = problems(&text);
                    assert!(
                        code == 4 && p.len() == 1 && p[0].contains(says),
                        "{what}: {} of {n} {extra:?}: {code} {p:?}",
                        c.compact()
                    );
                }
            }
        }
    }
    // The same on a partition load makes one on.
    let v = stored("corpus/debian12/src.json");
    let ext = |p: &Value| p.str_at(&["content", "type"]) == Some("ext4");
    let i = v
        .arr_at(&["storage", "disks", "0", "partitions"])
        .iter()
        .position(ext)
        .unwrap()
        .to_string();
    let place = (
        v,
        ["storage", "disks", "0", "partitions", &i]
            .map(String::from)
            .to_vec(),
    );
    for (c, code, says) in [
        (
            &xfs_odd[0],
            4,
            "has an internal log of log_blocks 4090, more than the ",
        ),
        (&xfs_odd[1], 3, "more than any "),
        (&sized(&xfs(1024, ""), 1 << 44), 4, "bigger than "),
    ] {
        let (got, text) = plan(&with(&place, c), 100, &[]);
        assert!(got == code && text.contains(says), "{got}\n{text}");
    }
}

/// A stored dump of a rig: thin LV rawvg/thin and its snapshot rawvg/snap in
/// a pool of 600 MiB, both LVs here of 2 GiB, with what is on the first of
/// them as big.  It was the first write into the pool, whose own devices (its
/// _tdata, its -tpool and the pool LV) show it.
fn over_provisioned(file: &str) -> Value {
    const SIZE: u64 = 2 << 30;
    let mut v = stored(file);
    for i in 0..v.arr_at(&["storage", "dm_devices"]).len() {
        let i = i.to_string();
        let at = ["storage", "dm_devices", &i];
        let d = v.at(&at).unwrap().clone();
        let thin = ["thin", "snap"]
            .iter()
            .any(|n| d.str_at(&["dm", "lv"]) == Some(n));
        if thin {
            put(&mut v, &at, "size_bytes", SIZE.into());
        }
        let mut c = d.get("content").cloned().unwrap_or(Value::Null);
        match c.get_str("type") {
            Some("btrfs") => {
                c.put("total_bytes", SIZE);
                put(&mut c, &["device"], "total_bytes", SIZE.into());
            }
            Some("crypto_LUKS") => {
                let payload = (SIZE - (16 << 20)).to_string();
                put(&mut c, &["segments", "0"], "size", payload.as_str().into());
            }
            _ => continue,
        }
        put(&mut v, &at, "content", c);
    }
    let vgs = ["storage", "lvm", "volume_groups"];
    let g = v
        .arr_at(&vgs)
        .iter()
        .position(|g| g.get_str("name") == Some("rawvg"));
    let g = g.unwrap().to_string();
    let lvs = [&vgs[..], &[&g, "logical_volumes"]].concat();
    for (i, lv) in v.arr_at(&lvs).to_vec().iter().enumerate() {
        if ["thin", "snap"].contains(&lv.get_str("name").unwrap()) {
            let i = i.to_string();
            let at = [&lvs[..], &[&i]].concat();
            put(&mut v, &at, "size_bytes", SIZE.into());
            let segment = [&at[..], &["segments", "0"]].concat();
            put(&mut v, &segment, "extent_count", (SIZE >> 22).into());
        }
    }
    v
}

/// A pool that promises more than it has, its first thin LV bigger than the
/// pool is: the pool is made with its own size and that LV with its own, and
/// what was on the LV goes on the LV: files, a LUKS container, or its bytes.
/// What the pool's devices show changes no word of the plan.  An LV smaller
/// than what is on it is refused as ever.
#[test]
fn a_thin_lv_bigger_than_its_pool_is_planned() {
    // (That older dump took fstab's /srv for the snapshot.)
    let mut files = over_provisioned("fixtures/thin-btrfs-older.json");
    let srv = index(&files, "fstab", &|e| e.get_str("file") == Some("/srv"));
    put(
        &mut files,
        &["storage", "fstab", &srv],
        "resolves_to",
        "dm-5".into(),
    );
    // (And this one the LV for a raw volume, under the open container.)
    let mut raw = over_provisioned("fixtures/thin-luks-older.json");
    let thin = index(&raw, "dm_devices", &|d| d.get_str("name") == Some("dm-5"));
    let thin = ["storage", "dm_devices", &thin];
    let mut luks = raw.clone();
    put(&mut luks, &thin, "raw_volume", Value::Null);
    // The same machine with the container closed.
    put(&mut raw, &thin, "holders", Value::Arr(Vec::new()));
    for (list, key, gone) in [
        ("dm_devices", "name", "dm-6"),
        ("mounts", "target", "/data"),
        ("fstab", "file", "/data"),
        ("crypttab", "name", "data"),
        ("backup_sources", "path", "/data"),
    ] {
        let Some(Value::Arr(l)) = raw.at_mut(&["storage", list]) else {
            panic!("no {list}")
        };
        let n = l.len();
        l.retain(|x| x.get_str(key) != Some(gone));
        assert_eq!(l.len() + 1, n, "{list}");
    }
    let (lv, inside) = ("/dev/mapper/rawvg-thin", "/dev/mapper/data");
    for (what, v, on_lv) in [
        (
            "files",
            files,
            vec![
                ("mkfs.btrfs ", lv),
                ("mount -t btrfs ", " /mnt/bko-target/srv"),
            ],
        ),
        (
            "LUKS",
            luks,
            vec![
                ("cryptsetup ", lv),
                ("mke2fs ", inside),
                ("mount -t ext4 ", " /mnt/bko-target/data"),
            ],
        ),
        (
            "raw",
            raw,
            vec![(
                "sh -c ",
                "raw-write --size 2147483648 --chunk 65536 /dev/mapper/rawvg-thin;",
            )],
        ),
    ] {
        let own = |d: &Value| {
            matches!(
                d.str_at(&["dm", "lv_layer"]),
                Some("tdata" | "tpool" | "pool")
            )
        };
        let mut bare = v.clone();
        let mut shown = 0;
        if let Some(Value::Arr(dms)) = bare.at_mut(&["storage", "dm_devices"]) {
            for d in dms.iter_mut().filter(|d| own(d)) {
                assert_eq!(d.get("size_bytes").and_then(Value::as_u64), Some(600 << 20));
                shown += usize::from(d.get("content").is_some_and(|c| !c.is_null()));
                d.put("content", Value::Null);
            }
        }
        assert_eq!(shown, 3, "{what}");
        for (pct, extra) in [(100, &[][..]), (150, &["--fit-largest", "50"])] {
            let (code, text) = plan(&v.pretty(), pct, extra);
            assert_eq!(code, 0, "{what} {extra:?}: {text}");
            assert_eq!(text, plan(&bare.pretty(), pct, extra).1, "{what} {extra:?}");
            let has = |start: &str, part: &str| {
                text.lines()
                    .any(|l| l.starts_with(start) && l.contains(part))
            };
            for (start, part) in [
                (
                    "lvcreate ",
                    " --type thin-pool -n pool -L 600m --poolmetadatasize 4m ",
                ),
                (
                    "lvcreate ",
                    " --type thin -V 2048m -n thin --thinpool pool rawvg",
                ),
            ]
            .iter()
            .chain(&on_lv)
            {
                assert!(
                    has(start, part),
                    "{what} {extra:?}: no {start}{part} in\n{text}"
                );
            }
            // (The harness's own lines, comments, name every node there is.)
            let mut steps = text.lines().filter(|l| !l.starts_with('#'));
            assert!(
                !steps.any(|l| l.contains("/dev/mapper/rawvg-pool")),
                "{what} {extra:?}: {text}"
            );
        }
        // The thin LV cut short.
        let mut short = v.clone();
        let i = index(&v, "dm_devices", &|d| d.get_str("name") == Some("dm-5"));
        put(
            &mut short,
            &["storage", "dm_devices", &i],
            "size_bytes",
            (1u64 << 30).into(),
        );
        let (code, text) = plan(&short.pretty(), 100, &[]);
        let p = problems(&text);
        assert!(
            code == 4 && p.len() == 1 && p[0].starts_with("dm-5 (rawvg-thin): the dump's "),
            "{what}: {code} {p:?}"
        );
    }
}

/// Every content of the stored layouts, once a type, with every number of it
/// one no device has: on each of these devices nothing is computed with them
/// (a debug build panics where a sum or a product wraps), and the layout isn't
/// refused for them, but for a size of the content that is one.
#[test]
fn nothing_is_computed_with_what_load_doesnt_make() {
    fn contents(v: &Value, out: &mut BTreeMap<String, Value>) {
        match v {
            Value::Arr(a) => a.iter().for_each(|x| contents(x, out)),
            Value::Obj(kv) => {
                for (k, x) in kv {
                    if let Some(t) = x.get_str("type").filter(|_| k == "content") {
                        out.entry(t.to_string()).or_insert_with(|| x.clone());
                    }
                    contents(x, out);
                }
            }
            _ => {}
        }
    }
    /// V with each number made X.
    fn numbers(v: &mut Value, x: u64) {
        match v {
            Value::Int(_) | Value::UInt(_) => *v = Value::UInt(x),
            Value::Arr(a) => a.iter_mut().for_each(|v| numbers(v, x)),
            Value::Obj(kv) => kv.iter_mut().for_each(|(_, v)| numbers(v, x)),
            _ => {}
        }
    }
    let mut all = BTreeMap::new();
    let corpus = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    for g in std::fs::read_dir(corpus)
        .unwrap()
        .map(|e| e.unwrap().path().join("src.json"))
    {
        if g.is_file() {
            contents(
                &json::parse(&std::fs::read_to_string(g).unwrap()).unwrap(),
                &mut all,
            );
        }
    }
    // (Those assemble makes are judged on a ZFS volume and on a disk.)
    let assembled = [
        "linux_raid_member",
        "crypto_LUKS",
        "LVM2_member",
        "zfs_member",
        "xfs_external_log",
        "geli",
    ];
    all.retain(|t, _| !assembled.contains(&t.as_str()));
    all.insert("xfs".into(), xfs(1024, ""));
    let mut odd = Vec::new();
    for c in all.values() {
        for x in [1 << 62, u64::MAX] {
            let mut c = c.clone();
            numbers(&mut c, x);
            odd.push(c);
        }
    }
    assert!(all.len() > 5, "{}", all.len());
    let places = places();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get().min(8)) {
            s.spawn(|| {
                while let Some(c) = odd.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let fat = matches!(c.get_str("type"), Some("vfat" | "msdos"));
                    for (what, place) in places.iter().filter(|(w, _)| fat || *w != "an imaged ESP")
                    {
                        let (code, out) = plan(&with(place, &sized(c, 4096)), 100, &[]);
                        assert_eq!(code, 0, "{what}: {}\n{out}", c.compact());
                        let text = with(place, c);
                        let (code, out) = plan(&text, 100, &[]);
                        let p = problems(&out);
                        assert!(
                            code == if p.is_empty() { 0 } else { 4 }
                                && p.iter().all(|p| p.contains(", bigger than ")),
                            "{what}: {}: {code} {p:?}",
                            c.compact()
                        );
                        // (--fit-largest may refuse the layout, for its own reasons.)
                        plan(&text, 130, &["--fit-largest", "50", "--json"]);
                    }
                }
            });
        }
    });
}
