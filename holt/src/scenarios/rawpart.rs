// ---- raw GPT partitions (crate::rawpart, docs/design/gnome-os.md GN3) ----

use super::{LINUX, MIB, arr, put, run, s, u, unflag_exe};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const RAWPART_USR_A: &str = "a5a50001-0000-4000-8000-0000000000a1";
const RAWPART_VERITY_A: &str = "a5a50002-0000-4000-8000-0000000000a2";
const RAWPART_USR_B: &str = "a5a50003-0000-4000-8000-0000000000b1";

/// A Debian on GPT (ESP, ext4 root) whose disk also holds an A/B /usr of
/// Discoverable Partitions types, as a sysupdate system's: A's usr and
/// usr-verity with content bko-holt doesn't make, and B an empty slot
/// (`_empty`) still holding stale old bytes.  Generic: no system's names.
fn rawpart_tree() -> (Tree, Vec<u8>, Vec<u8>) {
    let usr_t = crate::rawpart::DPS_USR_TYPES[0];
    let verity_t = crate::rawpart::DPS_USR_TYPES[1];
    let t = Tree::new("scn-rawpart");
    t.debian13();
    let mut img = vec![0u8; 128 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "a5a50000-0000-4000-8000-00000000aaaa",
            parts: vec![
                (
                    ESP,
                    "a5a50000-0000-4000-8000-000000000001",
                    2048,
                    73727,
                    0,
                    "esp",
                ),
                (
                    LINUX,
                    "a5a50000-0000-4000-8000-000000000002",
                    73728,
                    204_799,
                    0,
                    "root",
                ),
                (usr_t, RAWPART_USR_A, 204_800, 212_991, 0, "os_usr_1.0"),
                (
                    verity_t,
                    RAWPART_VERITY_A,
                    212_992,
                    215_039,
                    0,
                    "os_usr_v_1.0",
                ),
                (usr_t, RAWPART_USR_B, 215_040, 223_231, 0, "_empty"),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x1234_abcd, ""));
    put(
        &mut img,
        73728,
        &ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, ""),
    );
    // A's bytes (zero runs in them, as an erofs has), B's stale old ones.
    let usr_a: Vec<u8> = (0..8192 * 512usize)
        .map(|i| {
            if (i / 4096) % 3 == 0 {
                0
            } else {
                (i % 241) as u8 + 1
            }
        })
        .collect();
    let verity_a: Vec<u8> = (0..2048 * 512usize).map(|i| (i % 199) as u8).collect();
    put(&mut img, 204_800, &usr_a);
    put(&mut img, 212_992, &verity_a);
    put(&mut img, 215_040, &vec![0x5au8; 8192 * 512]);
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 131_072, &img)
        .partition("vda", "vda3", "254:3", 3, 204_800, 8192, &img)
        .partition("vda", "vda4", "254:4", 4, 212_992, 2048, &img)
        .partition("vda", "vda5", "254:5", 5, 215_040, 8192, &img)
        .file("/sys/block/vda/device/model", "")
        .file("/proc/self/mountinfo", "26 1 254:2 / / rw,relatime shared:1 - ext4 /dev/vda2 rw,errors=remount-ro\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0077\n")
        .file("/etc/fstab", "UUID=10111213-1415-1617-1819-1a1b1c1d1e1f / ext4 errors=remount-ro 0 1\nUUID=1234-ABCD /boot/efi vfat umask=0077 0 1\n")
        .file("/boot/efi/EFI/debian/grubx64.efi", vec![2u8; 400])
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &format!("/sys/firmware/efi/efivars/SecureBoot-{}", crate::efi::GLOBAL),
            crate::efi::real::unhex("06000000 00"),
        )
        .file("/var/lib/dpkg/status", "Package: grub-efi-amd64-bin\nStatus: install ok installed\nArchitecture: amd64\nVersion: 2.12-9\n")
        .file("/usr/sbin/update-initramfs", "");
    (t, usr_a, verity_a)
}

fn rawpart_plan(v: &Value, repo: bool) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a: Vec<String> = vec!["l.json".into()];
    if repo {
        a.extend(["--repo".into(), "/srv/bko-repo".into()]);
    }
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

/// dump: the DPS /usr partitions are raw, each with its exact size and
/// the SHA-256 of its bytes; A's two are backup sources at
/// /.bko-holt/rawpart/<PARTUUID>.img, B (`_empty`) only its GPT entry.
/// load: format leaves them alone, the main restore leaves their images
/// out, the restore stage writes A's (size and SHA-256 checked) and zeros
/// B; a raw partition of another size, or without a SHA-256, is refused.
#[test]
fn raw_gpt_partitions() {
    use crate::load::{Stage, commands::Cmd};
    let (t, usr_a, verity_a) = rawpart_tree();
    let v = run(&t, true, FakeRunner::default());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let parts = arr(&v, &["storage", "disks", "0", "partitions"]);
    let raw = |n: usize| {
        parts[n]
            .get("raw_partition")
            .cloned()
            .unwrap_or(Value::Null)
    };
    assert!(raw(0).is_null() && raw(1).is_null());
    assert_eq!(
        s(&raw(2), &["image"]),
        format!("/.bko-holt/rawpart/{RAWPART_USR_A}.img")
    );
    assert_eq!(u(&raw(2), &["size_bytes"]), 8192 * 512);
    assert_eq!(s(&raw(2), &["sha256"]), crate::bytes::sha256_hex(&usr_a));
    assert_eq!(s(&raw(3), &["sha256"]), crate::bytes::sha256_hex(&verity_a));
    assert_eq!(raw(4).get("empty"), Some(&Value::Bool(true)));
    assert!(raw(4).get("image").is_some_and(Value::is_null));
    assert!(raw(4).get("sha256").is_some_and(Value::is_null));
    let srcs = arr(&v, &["storage", "backup_sources"]);
    let rs: Vec<&Value> = srcs
        .iter()
        .filter(|b| b.get("fstype").and_then(Value::as_str) == Some("raw"))
        .collect();
    assert_eq!(rs.len(), 2);
    assert!(rs.iter().all(|b| b.get("from").is_some_and(Value::is_null)));
    assert_eq!(
        s(rs[0], &["source"]),
        format!("/dev/disk/by-partuuid/{RAWPART_USR_A}")
    );
    // Redacted, the PARTUUID in the image path is the redacted one.
    let (red, _) = crate::redact::redact(&v);
    let ru = s(&red, &["storage", "disks", "0", "partitions", "2", "uuid"]);
    assert_eq!(
        s(
            &red,
            &[
                "storage",
                "disks",
                "0",
                "partitions",
                "2",
                "raw_partition",
                "image"
            ]
        ),
        format!("/.bko-holt/rawpart/{ru}.img")
    );

    let b = rawpart_plan(&v, true);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let fmt: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    for p in ["vdb3", "vdb4", "vdb5"] {
        assert!(!fmt.contains(&format!("/dev/{p}")), "{fmt}");
    }
    let rest: String = b
        .stage(Stage::Restore)
        .iter()
        .map(|c| c.shell() + "\n")
        .collect();
    assert!(rest.contains("!/.bko-holt/rawpart/**"), "{rest}");
    for (u, n, img) in [
        (RAWPART_USR_A, "vdb3", &usr_a),
        (RAWPART_VERITY_A, "vdb4", &verity_a),
    ] {
        assert!(
            rest.contains(&format!(
                "dump latest:/.bko-holt/rawpart/{u}.img; echo $? > {RUN_DIR}/raw-dump.status; }} | {} raw-write --size {} --sha256 {} --chunk 1048576 /dev/{n};",
                unflag_exe(),
                img.len(),
                crate::bytes::sha256_hex(img)
            )),
            "{rest}"
        );
    }
    assert!(
        rest.contains(&format!(
            "raw-write --size 0 --chunk 1048576 /dev/vdb5 < /dev/null"
        )),
        "{rest}"
    );
    // Without --repo, the note says what to do by hand.
    let b = rawpart_plan(&v, false);
    let rest: String = b.stage(Stage::Restore).iter().map(Cmd::shell).collect();
    assert!(
        rest.contains("the 3 raw partitions are written only by the restore stage"),
        "{rest}"
    );

    // Sizes are exact; a SHA-256 is needed.
    let mut edited = v.clone();
    edited
        .at_mut(&["storage", "disks", "0", "partitions", "2"])
        .unwrap()
        .put("size_bytes", 4096 * 512u64);
    edited
        .at_mut(&["storage", "disks", "0", "partitions", "3", "raw_partition"])
        .unwrap()
        .put("sha256", Value::Null);
    let b = rawpart_plan(&edited, true);
    assert!(
        b.problems
            .iter()
            .any(|p| p.contains("vda3 is a raw partition") && p.contains("its size is exact")),
        "{:?}",
        b.problems
    );
    assert!(
        b.problems
            .iter()
            .any(|p| p.contains("vda4 is a raw partition, but the dump has no SHA-256")),
        "{:?}",
        b.problems
    );
}

fn raw_of<'a>(v: &'a Value, n: &str) -> Option<&'a Value> {
    v.at(&["storage", "disks", "0", "partitions", n, "raw_partition"])
}

fn shells(b: &crate::load::commands::Built, st: crate::load::Stage) -> String {
    b.stage(st)
        .iter()
        .map(|c| c.shell() + "\n")
        .collect::<String>()
}

/// GN3's review: a /usr of the DPS type holding an ext4, mounted read-only
/// itself, isn't raw: it is a backup source of files, and load formats it
/// and mounts it, as it did before raw partitions.
#[test]
fn raw_gpt_partitions_not_a_plain_ext4_usr() {
    use crate::load::Stage;
    let (t, _, _) = rawpart_tree();
    let ext4 = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "usr");
    // Another filesystem than the root's, by its UUID.
    let mut ext4 = ext4;
    ext4[1024 + 0x68] ^= 0xff;
    t.file("/dev/vda3", {
        let mut b = ext4.clone();
        b.resize(8192 * 512, 0);
        b
    });
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        format!("{mi}28 26 254:3 / /usr ro,relatime shared:3 - ext4 /dev/vda3 ro\n"),
    );
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        format!("{fstab}PARTUUID={RAWPART_USR_A} /usr ext4 ro 0 2\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(
        s(
            &v,
            &[
                "storage",
                "disks",
                "0",
                "partitions",
                "2",
                "content",
                "type"
            ]
        ),
        "ext4"
    );
    assert!(raw_of(&v, "2").is_none(), "{:?}", raw_of(&v, "2"));
    assert!(raw_of(&v, "3").is_some());
    let src = |p: &str| {
        arr(&v, &["storage", "backup_sources"])
            .iter()
            .filter(|b| b.get("path").and_then(Value::as_str) == Some(p))
            .count()
    };
    assert_eq!(src("/usr"), 1);
    let b = rawpart_plan(&v, true);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let fmt = shells(&b, Stage::Format);
    assert!(
        fmt.lines()
            .any(|l| l.contains("mke2fs") && l.contains("-t ext4") && l.contains("/dev/vdb3")),
        "{fmt}"
    );
    let mount = shells(&b, Stage::Mount);
    assert!(mount.contains("/dev/vdb3 /mnt/bko-target/usr"), "{mount}");
    let rest = shells(&b, Stage::Restore);
    assert!(!rest.contains("/dev/vdb3"), "{rest}");
}

/// GN3's review: a raw partition mounted read-only itself (a filesystem
/// load can't make) comes back as its image: its mount is no layout mount
/// and no backup source, and load's mount stage leaves fstab's line alone,
/// the partition being empty till the restore stage.
#[test]
fn raw_gpt_partitions_mounted_ro_is_its_image_only() {
    use crate::load::Stage;
    let (t, usr_a, _) = rawpart_tree();
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        format!("{mi}28 26 254:3 / /usr ro,relatime shared:3 - erofs /dev/vda3 ro\n"),
    );
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        format!("{fstab}PARTUUID={RAWPART_USR_A} /usr erofs ro 0 0\n"),
    );
    let v = run(&t, true, FakeRunner::default());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    assert!(raw_of(&v, "2").is_some());
    for k in ["mounts", "backup_sources"] {
        assert!(
            !arr(&v, &["storage", k]).iter().any(|m| {
                ["target", "path"]
                    .iter()
                    .any(|f| m.get(f).and_then(Value::as_str) == Some("/usr"))
            }),
            "{k}: {:?}",
            v.at(&["storage", k])
        );
    }
    let b = rawpart_plan(&v, true);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let mount = shells(&b, Stage::Mount);
    assert!(!mount.contains("/dev/vdb3"), "{mount}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("fstab's /usr is on vda3, a raw partition")),
        "{:?}",
        b.notes
    );
    let rest = shells(&b, Stage::Restore);
    assert!(
        rest.contains(&format!(
            "raw-write --size {} --sha256 {} --chunk 1048576 /dev/vdb3;",
            usr_a.len(),
            crate::bytes::sha256_hex(&usr_a)
        )),
        "{rest}"
    );
}

/// GN3's review: rawpart_problems refuses by what the table is made from
/// (`sectors`), a size that is in neither place, a SHA-256 that isn't one,
/// and an image that isn't the PARTUUID's; a raw partition assemble would
/// make a container on; not one of an unmapped ZFS volume.
#[test]
fn raw_gpt_partitions_refusals() {
    let (t, usr_a, _) = rawpart_tree();
    let v = run(&t, true, FakeRunner::default());
    let part = ["storage", "disks", "0", "partitions", "2"];
    let raw = ["storage", "disks", "0", "partitions", "2", "raw_partition"];
    let with = |f: &dyn Fn(&mut Value)| {
        let mut e = v.clone();
        f(&mut e);
        rawpart_plan(&e, true).problems
    };
    let put = |path: &[&str], k: &str, x: Value| {
        let (path, k) = (path.to_vec(), k.to_string());
        with(&move |e: &mut Value| e.at_mut(&path).unwrap().put(&k, x.clone()))
    };
    let has = |ps: &[String], w: &str| {
        ps.iter()
            .any(|p| p.contains("vda3 is a raw partition") && p.contains(w))
    };
    assert!(with(&|_| {}).is_empty());
    // The plan of a redacted dump has no problem of its own.
    let (red, _) = crate::redact::redact(&v);
    assert!(rawpart_plan(&red, true).problems.is_empty());
    for n in [4096u64, 16384] {
        let ps = with(&|e: &mut Value| {
            let p = e.at_mut(&part).unwrap();
            p.put("sectors", Value::from(n));
            p.put("end_lba", Value::from(p.get_u64("start_lba").unwrap() + n - 1));
        });
        assert!(has(&ps, "its size is exact"), "{n}: {ps:?}");
    }
    let ps = with(&|e: &mut Value| {
        for path in [&part[..], &raw[..]] {
            e.at_mut(path).unwrap().put("size_bytes", Value::Null);
        }
    });
    assert!(has(&ps, "its size is exact"), "{ps:?}");
    let sha = crate::bytes::sha256_hex(&usr_a);
    for bad in ["", &sha[..63], "nothex"] {
        let ps = put(&raw, "sha256", Value::from(bad));
        assert!(has(&ps, "SHA-256"), "{bad:?}: {ps:?}");
    }
    let ps = put(&raw, "sha256", Value::from(sha.to_ascii_uppercase()));
    assert!(ps.is_empty(), "{ps:?}");
    for bad in [
        Value::Null,
        Value::from("/etc/shadow"),
        Value::from(format!("/.bko-holt/rawpart/{RAWPART_VERITY_A}.img")),
    ] {
        let ps = put(&raw, "image", bad.clone());
        assert!(has(&ps, "its image"), "{bad:?}: {ps:?}");
    }
    let content = crate::json::parse(r#"{"type": "crypto_LUKS"}"#).unwrap();
    let ps = put(&part, "content", content);
    assert!(has(&ps, "it holds crypto_LUKS"), "{ps:?}");
    // An older dump's raw partition on a ZFS volume, which load makes no
    // table on: nothing to write, no problem.
    let zvol = crate::json::parse(&format!(
        r#"{{"name": "zd0", "kind": "disk", "links": ["/dev/zvol/tank/vm"], "size_bytes": 1048576, "logical_sector_size": 512, "partition_table": {{"type": "gpt"}}, "partitions": [{{"name": "zd0p3", "number": 3, "start_lba": 64, "sectors": 8, "size_bytes": 4096, "type": "{}", "uuid": "a5a50009-0000-4000-8000-000000000009", "content": null, "raw_partition": {{"image": "/.bko-holt/rawpart/a5a50009-0000-4000-8000-000000000009.img", "why": "w", "empty": false, "size_bytes": 4096, "sha256": "{sha}"}}}}]}}"#,
        crate::rawpart::DPS_USR_TYPES[0]
    ))
    .unwrap();
    let mut e = v.clone();
    e.at_mut(&["storage", "disks"])
        .and_then(Value::as_array_mut)
        .unwrap()
        .push(zvol);
    let b = rawpart_plan(&e, true);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let rest = shells(&b, crate::load::Stage::Restore);
    assert!(!rest.contains("a5a50009"), "{rest}");
}

/// GN3's review: neither /.bko-holt nor /.bko-holt/rawpart, the backup
/// tool's staging, is restored into the tree, and the glob file says what
/// it leaves out.
#[test]
fn raw_gpt_partitions_leave_no_staging_directory() {
    let (t, _, _) = rawpart_tree();
    let v = run(&t, true, FakeRunner::default());
    let b = rawpart_plan(&v, true);
    let globs = b.stage(crate::load::Stage::Restore).iter().find(|c| {
        c.write
            .as_deref()
            .is_some_and(|w| w.ends_with("restore.globs"))
    });
    let cmd = globs.expect("the glob file");
    let text = cmd.stdin.as_deref().unwrap_or("");
    for g in [
        "!/.bko-holt",
        "!/.bko-holt/**",
        "!/.bko-holt/rawpart",
        "!/.bko-holt/rawpart/**",
    ] {
        assert!(text.lines().any(|l| l == g), "{g}: {text}");
    }
    let why = cmd.why.as_deref().unwrap_or("");
    assert!(
        why.contains("the raw partitions' images, written to their partitions")
            && !why.contains("LV"),
        "{why}"
    );
}
