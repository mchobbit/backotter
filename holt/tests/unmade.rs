//! What load makes with no mkfs isn't judged as if it did (sizes.rs
//! `unmade`): a guest's filesystem in a raw volume, whose image is written
//! back as it was, what a ZFS volume holds, a leftover under an MBR table and
//! the rest.  An XFS mkfs.xfs makes none like, a filesystem bigger than its
//! device and numbers no device has are planned as any other content there,
//! to the last word, and nothing computes with them.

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

/// An XFS of BLOCKS blocks in 4 groups of GROUP, with an internal log of LOG.
fn xfs(blocks: u64, group: u64, log: u64) -> Value {
    json::parse(&format!(
        r#"{{"type": "xfs", "uuid": "0b0b0b0b-0000-4000-8000-000000000001", "block_size": 4096, "blocks": {blocks}, "size_bytes": {}, "sector_size": 512, "inode_size": 512, "ag_count": 4, "ag_blocks": {group}, "log_blocks": {log}, "log_internal": true, "features": ["crc", "finobt", "reflink", "sparse"]}}"#,
        blocks.saturating_mul(4096)
    ))
    .unwrap()
}

#[test]
fn what_load_doesnt_make_isnt_judged() {
    // One mkfs.xfs has no room for the log of; ones bigger than any disk of
    // these, and than any there is.
    let odd = [
        xfs(262_144, 65_536, 65_530),
        xfs(1 << 34, 1 << 32, 2560),
        xfs(1 << 60, 1 << 58, 2560),
    ];
    for (what, place) in places() {
        let fat =
            |n: u64| json::parse(&format!(r#"{{"type": "vfat", "size_bytes": {n}}}"#)).unwrap();
        let esp = what == "an imaged ESP";
        let (fits, odd) = if esp {
            (fat(1 << 20), vec![fat(1 << 40), fat(1 << 60)])
        } else {
            (xfs(16_384, 4096, 1024), odd.to_vec())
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
            &odd[0],
            4,
            "has an internal log of log_blocks 65530, more than the ",
        ),
        (&odd[1], 4, "bigger than "),
        (&odd[2], 3, "more than any "),
    ] {
        let (got, text) = plan(&with(&place, c), 100, &[]);
        assert!(got == code && text.contains(says), "{got}\n{text}");
    }
}

/// Every content of the stored layouts, once a type, with every number of it
/// one no device has: on each of these devices nothing is computed with them
/// (a debug build panics where a sum or a product wraps), and the layout isn't
/// refused for them.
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
    all.insert("xfs".into(), xfs(262_144, 65_536, 2560));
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
                        let text = with(place, c);
                        let (code, out) = plan(&text, 100, &[]);
                        assert_eq!(code, 0, "{what}: {}\n{out}", c.compact());
                        // (--fit-largest may refuse the layout, for its own reasons.)
                        plan(&text, 130, &["--fit-largest", "50", "--json"]);
                    }
                }
            });
        }
    });
}
