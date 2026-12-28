//! Cross-checks against Debian 13's own tools: filesystems, swap, LUKS and
//! partition tables made by mkfs.*, mkswap, cryptsetup, sfdisk and sgdisk in
//! image files, then read both by bko-holt and by blkid, dumpe2fs,
//! `xfs_db`, btrfs, cryptsetup and sfdisk.  None of it needs root.
//!
//! These tests are meant for Debian 13: `runs_on_debian13` fails anywhere
//! else, and a missing tool fails its test (install the packages listed in
//! holt/README.md) unless `BKO_HOLT_ALLOW_MISSING_TOOLS=1`.

#![cfg(target_os = "linux")]

use bko_holt::bytes::FileSource;
use bko_holt::json::{self, Value};
use bko_holt::parttable::{self, Table};
use bko_holt::probe::{self, Content};
use bko_holt::testutil::TempDir;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

#[allow(dead_code, unused_imports)]
mod common;
#[path = "common/skip.rs"]
mod skip;

const PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

fn tool(name: &str) -> Option<PathBuf> {
    PATH.split(':')
        .map(|d| Path::new(d).join(name))
        .find(|p| p.is_file())
}

/// The tool's path; when it's missing, fails the test, or (with
/// `BKO_HOLT_ALLOW_MISSING_TOOLS=1`) returns None so the test skips.
fn need(name: &str) -> Option<PathBuf> {
    match tool(name) {
        Some(p) => Some(p),
        None if std::env::var("BKO_HOLT_ALLOW_MISSING_TOOLS").as_deref() == Ok("1") => {
            skip::skip(&format!("{name} isn't installed"));
            None
        }
        None => panic!("{name} is not installed (BKO_HOLT_ALLOW_MISSING_TOOLS=1 skips)"),
    }
}

fn run(prog: &str, args: &[&str]) -> String {
    let exe = tool(prog).unwrap_or_else(|| panic!("{prog} missing"));
    let out = Command::new(&exe)
        .args(args)
        .env("PATH", PATH)
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{prog} {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn run_stdin(prog: &str, args: &[&str], input: &str) -> String {
    use std::io::Write;
    let exe = tool(prog).unwrap_or_else(|| panic!("{prog} missing"));
    let mut child = Command::new(&exe)
        .args(args)
        .env("PATH", PATH)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{prog} {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

/// A sparse image file of `mib` MiB.
fn image(dir: &TempDir, name: &str, mib: u64) -> PathBuf {
    let p = dir.path().join(name);
    let f = std::fs::File::create(&p).unwrap();
    f.set_len(mib << 20).unwrap();
    p
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// blkid's low-level probe of a file: KEY=VALUE pairs.
fn blkid(p: &Path) -> HashMap<String, String> {
    run("blkid", &["-p", "-o", "export", s(p)])
        .lines()
        .filter_map(|l| {
            l.split_once('=')
                .map(|(k, v)| (k.to_string(), v.to_string()))
        })
        .collect()
}

fn probe_file(p: &Path) -> Vec<Content> {
    probe::probe_all(&FileSource::open(p).unwrap())
}

/// Our first signature agrees with blkid on TYPE, UUID, LABEL (and VERSION
/// where both report one).
fn assert_matches_blkid(p: &Path) -> Content {
    let ours = probe_file(p);
    let b = blkid(p);
    let c = ours
        .first()
        .unwrap_or_else(|| panic!("nothing found in {}; blkid says {b:?}", p.display()))
        .clone();
    assert_eq!(Some(&c.kind), b.get("TYPE"), "TYPE of {}", p.display());
    assert_eq!(
        c.uuid.as_ref().map(|u| u.to_lowercase()),
        b.get("UUID").map(|u| u.to_lowercase()),
        "UUID of {}",
        p.display()
    );
    assert_eq!(c.label.as_ref(), b.get("LABEL"), "LABEL of {}", p.display());
    if let (Some(ours), Some(theirs)) = (&c.version, b.get("VERSION")) {
        assert_eq!(ours, theirs, "VERSION of {}", p.display());
    }
    if let Some(usage) = b.get("USAGE") {
        assert_eq!(c.usage, usage, "USAGE of {}", p.display());
    }
    c
}

fn detail<'a>(c: &'a Content, k: &str) -> &'a Value {
    c.details
        .0
        .iter()
        .find(|(key, _)| key == k)
        .map_or_else(|| panic!("no {k}"), |(_, v)| v)
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_str().unwrap().to_string())
        .collect()
}

#[test]
fn runs_on_debian13() {
    let os = std::fs::read_to_string("/etc/os-release").expect("/etc/os-release");
    let o = bko_holt::osrel::parse(&os);
    assert!(
        o.get("ID") == Some("debian") && o.get("VERSION_ID") == Some("13"),
        "these tests are for Debian 13; this is {:?}",
        o.get("PRETTY_NAME")
    );
}

#[test]
fn ext_family_matches_blkid_and_dumpe2fs() {
    if need("mkfs.ext4").is_none() || need("dumpe2fs").is_none() {
        return;
    }
    let dir = TempDir::new("rt-ext");
    let cases: &[(&str, &[&str])] = &[
        ("ext4", &[]),
        ("ext4", &["-b", "4096", "-I", "128"]),
        ("ext4", &["-O", "^metadata_csum,^orphan_file,^64bit"]),
        ("ext4", &["-O", "casefold", "-E", "encoding=utf8"]),
        ("ext4", &["-O", "bigalloc", "-C", "65536"]),
        (
            "ext4",
            &[
                "-O",
                "inline_data,quota,project,encrypt,large_dir,verity,stable_inodes,fast_commit",
            ],
        ),
        ("ext4", &["-O", "^has_journal"]),
        ("ext4", &["-T", "huge", "-m", "0", "-N", "4096"]),
        ("ext3", &[]),
        ("ext2", &[]),
    ];
    for (i, (kind, opts)) in cases.iter().enumerate() {
        let img = image(&dir, &format!("e{i}"), 64);
        let uuid = format!("0b5f04ed-e731-4ac6-933e-83ff2565{i:04x}");
        let label = format!("lbl{i}");
        let mut args = vec!["-q", "-F", "-t", kind, "-L", &label, "-U", &uuid];
        args.extend_from_slice(opts);
        args.push(s(&img));
        run("mke2fs", &args);
        let c = assert_matches_blkid(&img);
        assert_eq!(c.uuid.as_deref(), Some(uuid.as_str()));
        let d = run("dumpe2fs", &["-h", s(&img)]);
        let field = |name: &str| {
            d.lines()
                .find_map(|l| l.strip_prefix(name))
                .map(|v| v.trim().to_string())
        };
        let features: Vec<String> = field("Filesystem features:")
            .unwrap()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let features = if features == ["(none)"] {
            vec![]
        } else {
            features
        };
        assert_eq!(
            strs(detail(&c, "features")),
            features,
            "features of case {i} {opts:?}"
        );
        assert_eq!(
            detail(&c, "block_size").as_u64().unwrap().to_string(),
            field("Block size:").unwrap(),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "inode_size").as_u64().unwrap().to_string(),
            field("Inode size:").unwrap(),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "blocks").as_u64().unwrap().to_string(),
            field("Block count:").unwrap(),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "inodes").as_u64().unwrap().to_string(),
            field("Inode count:").unwrap(),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "reserved_blocks").as_u64().unwrap().to_string(),
            field("Reserved block count:").unwrap(),
            "case {i}"
        );
        if let Some(fs) = field("Flex block group size:") {
            assert_eq!(
                detail(&c, "flex_bg_size").as_u64().unwrap().to_string(),
                fs,
                "case {i}"
            );
        }
        if let Some(cs) = field("Cluster size:") {
            if c.details.0.iter().any(|(k, _)| k == "cluster_size") {
                assert_eq!(
                    detail(&c, "cluster_size").as_u64().unwrap().to_string(),
                    cs,
                    "case {i}"
                );
            }
        }
    }
}

/// `xfs_db`'s names for our feature words.
fn xfs_db_name(ours: &str) -> &str {
    match ours {
        "sparse" => "SPARSE_INODES",
        "inobtcount" => "INOBTCNT",
        "meta_uuid" => "META_UUID",
        _ => "",
    }
}

#[test]
fn xfs_matches_blkid_and_xfs_db() {
    if need("mkfs.xfs").is_none() || need("xfs_db").is_none() {
        return;
    }
    let dir = TempDir::new("rt-xfs");
    let cases: &[&[&str]] = &[
        &[],
        &["-m", "reflink=0,rmapbt=0"],
        &["-i", "sparse=0", "-m", "finobt=0"],
        &["-b", "size=1024"],
        &["-d", "agcount=8", "-s", "size=4096"],
        &["-i", "size=1024", "-n", "size=16384"],
        &["-d", "su=64k,sw=4"],
        &["-m", "bigtime=0,inobtcount=0", "-i", "nrext64=0"],
    ];
    for (i, opts) in cases.iter().enumerate() {
        // 1 GiB (sparse): 4 KiB sectors need a 64 MiB log.
        let img = image(&dir, &format!("x{i}"), 1024);
        let uuid = format!("a0a1a2a3-a4a5-a6a7-a8a9-aaabacad{i:04x}");
        let label = format!("xl{i}");
        let muuid = format!("uuid={uuid}");
        let mut args = vec!["-q", "-f", "-L", &label, "-m", &muuid];
        args.extend_from_slice(opts);
        args.push(s(&img));
        run("mkfs.xfs", &args);
        let c = assert_matches_blkid(&img);
        let db = run(
            "xfs_db",
            &[
                "-r",
                "-c",
                "version",
                "-c",
                "sb 0",
                "-c",
                "p blocksize agcount sectsize inodesize dblocks agblocks logblocks unit width",
                s(&img),
            ],
        );
        let val = |k: &str| {
            db.lines()
                .find_map(|l| l.strip_prefix(&format!("{k} = ")))
                .map_or_else(|| panic!("{k} not in {db}"), str::trim)
        };
        assert_eq!(
            detail(&c, "block_size").as_u64().unwrap().to_string(),
            val("blocksize"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "ag_count").as_u64().unwrap().to_string(),
            val("agcount"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "sector_size").as_u64().unwrap().to_string(),
            val("sectsize"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "inode_size").as_u64().unwrap().to_string(),
            val("inodesize"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "blocks").as_u64().unwrap().to_string(),
            val("dblocks"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "ag_blocks").as_u64().unwrap().to_string(),
            val("agblocks"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "log_blocks").as_u64().unwrap().to_string(),
            val("logblocks"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "stripe_unit").as_u64().unwrap().to_string(),
            val("unit"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "stripe_width").as_u64().unwrap().to_string(),
            val("width"),
            "case {i}"
        );
        // "versionnum [0xb4a5+0x18a] = V5,NLINK,...": the same flags both ways.
        let names: Vec<String> = db
            .lines()
            .find_map(|l| l.split_once("] = "))
            .unwrap()
            .1
            .trim()
            .split(',')
            .map(str::to_string)
            .collect();
        let mut ours: Vec<String> = strs(detail(&c, "version_flags"))
            .iter()
            .chain(strs(detail(&c, "features")).iter())
            .map(|f| {
                let n = xfs_db_name(f);
                if n.is_empty() {
                    f.to_uppercase()
                } else {
                    n.to_string()
                }
            })
            .collect();
        ours.push(format!("V{}", c.version.as_deref().unwrap()));
        let mut a = ours.clone();
        a.sort();
        a.dedup();
        let mut b = names.clone();
        b.sort();
        assert_eq!(a, b, "case {i} {opts:?}: ours {ours:?}, xfs_db {names:?}");
    }
}

#[test]
fn btrfs_matches_blkid_and_dump_super() {
    if need("mkfs.btrfs").is_none() || need("btrfs").is_none() {
        return;
    }
    let dir = TempDir::new("rt-btrfs");
    let cases: &[&[&str]] = &[
        &[],
        &["--csum", "xxhash"],
        &["--csum", "sha256", "-n", "32768"],
        &["-O", "block-group-tree"],
        &["-O", "^no-holes,^free-space-tree"],
        &["-m", "single", "-d", "single"],
        &["-O", "raid1c34"],
        &["--csum", "blake2"],
    ];
    for (i, opts) in cases.iter().enumerate() {
        let img = image(&dir, &format!("b{i}"), 256);
        let uuid = format!("b0b1b2b3-b4b5-b6b7-b8b9-babbbcbd{i:04x}");
        let label = format!("bl{i}");
        let mut args = vec!["-q", "-f", "-L", &label, "-U", &uuid];
        args.extend_from_slice(opts);
        args.push(s(&img));
        run("mkfs.btrfs", &args);
        let c = assert_matches_blkid(&img);
        assert_eq!(c.uuid.as_deref(), Some(uuid.as_str()));
        let sub = blkid(&img).get("UUID_SUB").cloned();
        assert_eq!(
            c.details
                .0
                .iter()
                .find(|(k, _)| k == "device")
                .and_then(|(_, d)| d.get("uuid"))
                .and_then(Value::as_str),
            sub.as_deref()
        );
        let d = run("btrfs", &["inspect-internal", "dump-super", s(&img)]);
        // Flag names in "( A |\n B )" after each *_flags line.
        let flags = |field: &str| -> Vec<String> {
            let start = d
                .find(&format!("\n{field}"))
                .unwrap_or_else(|| panic!("{field} not in dump"));
            let rest = &d[start + 1..];
            let line_end = rest.find('\n').unwrap();
            let after = &rest[line_end..];
            if !after.trim_start().starts_with('(') {
                return vec![];
            }
            let close = after.find(')').unwrap();
            after[..close]
                .replace(['(', '|'], " ")
                .split_whitespace()
                .map(str::to_lowercase)
                .collect()
        };
        assert_eq!(
            strs(detail(&c, "features")),
            flags("incompat_flags"),
            "case {i} {opts:?}"
        );
        assert_eq!(
            strs(detail(&c, "compat_ro_features")),
            flags("compat_ro_flags"),
            "case {i} {opts:?}"
        );
        let num = |k: &str| {
            d.lines()
                .find_map(|l| l.strip_prefix(k))
                .map(|v| v.split_whitespace().next().unwrap().to_string())
                .unwrap()
        };
        assert_eq!(
            detail(&c, "node_size").as_u64().unwrap().to_string(),
            num("nodesize"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "sector_size").as_u64().unwrap().to_string(),
            num("sectorsize"),
            "case {i}"
        );
        assert_eq!(
            detail(&c, "total_bytes").as_u64().unwrap().to_string(),
            num("total_bytes"),
            "case {i}"
        );
        let csum = d.lines().find_map(|l| l.strip_prefix("csum_type")).unwrap();
        let csum = csum.split('(').nth(1).unwrap().trim_end_matches(')');
        assert_eq!(
            detail(&c, "checksum").as_str().unwrap(),
            csum.replace("blake2", "blake2b")
                .replace("blake2bb", "blake2b"),
            "case {i}"
        );
    }
}

#[test]
fn fat_matches_blkid() {
    if need("mkfs.fat").is_none() {
        return;
    }
    let dir = TempDir::new("rt-fat");
    for (i, (bits, mib, extra)) in [
        ("12", 4u64, vec![]),
        ("16", 64, vec![]),
        ("32", 300, vec![]),
        ("32", 600, vec!["-s", "8"]),
        ("16", 256, vec!["-S", "4096"]),
        ("32", 100, vec!["-S", "4096"]),
    ]
    .into_iter()
    .enumerate()
    {
        let img = image(&dir, &format!("f{i}"), mib);
        let id = format!("{:08x}", 0x1a2b_3c00u32 + i as u32);
        let label = format!("FAT{i}");
        let mut args = vec!["-F", bits, "-n", &label, "-i", &id];
        args.extend(extra.iter().copied());
        args.push(s(&img));
        run("mkfs.fat", &args);
        let c = assert_matches_blkid(&img);
        assert_eq!(
            c.version.as_deref(),
            Some(format!("FAT{bits}").as_str()),
            "case {i}"
        );
        // Relabel: fatlabel rewrites the root directory entry, which wins.
        if tool("fatlabel").is_some() {
            run("fatlabel", &[s(&img), "NEWNAME"]);
            let c = assert_matches_blkid(&img);
            assert_eq!(c.label.as_deref(), Some("NEWNAME"));
        }
    }
    // No label at all.
    let img = image(&dir, "nolabel", 64);
    run("mkfs.fat", &["-F", "32", s(&img)]);
    assert_eq!(assert_matches_blkid(&img).label, None);
}

#[test]
fn exfat_ntfs_jfs_iso_match_blkid() {
    let dir = TempDir::new("rt-misc");
    if need("mkfs.exfat").is_some() {
        let img = image(&dir, "exfat", 64);
        run("mkfs.exfat", &["-L", "EX", s(&img)]);
        let ours = probe_file(&img);
        assert_eq!(ours[0].kind, "exfat");
        assert_eq!(
            ours[0].uuid.as_deref(),
            blkid(&img).get("UUID").map(String::as_str)
        );
    }
    if need("mkntfs").is_some() {
        let img = image(&dir, "ntfs", 64);
        run("mkntfs", &["-q", "-Q", "-F", "-L", "NT", s(&img)]);
        let ours = probe_file(&img);
        assert_eq!(ours[0].kind, "ntfs");
        assert_eq!(
            ours[0].uuid.as_deref(),
            blkid(&img).get("UUID").map(String::as_str)
        );
    }
    if need("mkfs.jfs").is_some() {
        let img = image(&dir, "jfs", 64);
        run("mkfs.jfs", &["-q", "-L", "jfslbl", s(&img)]);
        assert_matches_blkid(&img);
    }
    if need("xorriso").is_some() {
        let src = dir.path().join("isosrc");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("README"), "hello").unwrap();
        let img = dir.path().join("x.iso");
        let out = Command::new(tool("xorriso").unwrap())
            .args([
                "-as",
                "mkisofs",
                "-quiet",
                "-V",
                "BKO_TEST",
                "-o",
                s(&img),
                s(&src),
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_matches_blkid(&img);
    }
}

#[test]
fn swap_matches_blkid() {
    if need("mkswap").is_none() {
        return;
    }
    let dir = TempDir::new("rt-swap");
    for (i, extra) in [
        vec![],
        vec!["--pagesize", "65536"],
        vec!["--pagesize", "16384"],
    ]
    .into_iter()
    .enumerate()
    {
        let img = image(&dir, &format!("s{i}"), 32);
        let uuid = format!("c0c1c2c3-c4c5-c6c7-c8c9-cacbcccd{i:04x}");
        let mut args = vec!["-q", "-L", "swp", "-U", &uuid];
        args.extend(extra.iter().copied());
        args.push(s(&img));
        run("mkswap", &args);
        let c = assert_matches_blkid(&img);
        let ps: u64 = extra.get(1).map_or(4096, |p| p.parse().unwrap());
        assert_eq!(detail(&c, "page_size").as_u64(), Some(ps));
        assert_eq!(
            detail(&c, "size_bytes").as_u64(),
            Some(32 << 20),
            "case {i}"
        );
    }
}

#[test]
fn luks_matches_blkid_and_dump() {
    if need("cryptsetup").is_none() {
        return;
    }
    let dir = TempDir::new("rt-luks");
    let key = dir.path().join("key");
    std::fs::write(&key, "not a secret").unwrap();
    let cases: &[&[&str]] = &[
        &[
            "--type",
            "luks2",
            "--pbkdf",
            "pbkdf2",
            "--pbkdf-force-iterations",
            "1000",
            "--label",
            "cryptroot",
        ],
        &[
            "--type",
            "luks2",
            "--pbkdf",
            "argon2id",
            "--pbkdf-memory",
            "32",
            "--iter-time",
            "10",
            "--sector-size",
            "4096",
            "--subsystem",
            "bko",
        ],
        &[
            "--type",
            "luks2",
            "--pbkdf",
            "pbkdf2",
            "--pbkdf-force-iterations",
            "1000",
            "--cipher",
            "aes-cbc-essiv:sha256",
            "--key-size",
            "256",
            "--luks2-metadata-size",
            "64k",
            "--luks2-keyslots-size",
            "1m",
        ],
        &["--type", "luks1", "--pbkdf-force-iterations", "1000"],
    ];
    for (i, opts) in cases.iter().enumerate() {
        let img = image(&dir, &format!("l{i}"), 32);
        let uuid = format!("6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c{i:04x}");
        let mut args = vec!["luksFormat", "-q", "--key-file", s(&key), "--uuid", &uuid];
        args.extend_from_slice(opts);
        args.push(s(&img));
        run("cryptsetup", &args);
        let c = assert_matches_blkid(&img);
        assert_eq!(c.uuid.as_deref(), Some(uuid.as_str()));
        if c.version.as_deref() == Some("2") {
            let meta = json::parse(&run(
                "cryptsetup",
                &["luksDump", "--dump-json-metadata", s(&img)],
            ))
            .unwrap();
            let d = c.details.clone().build();
            assert_eq!(
                d.at(&["segments", "0", "encryption"]),
                meta.at(&["segments", "0", "encryption"]),
                "case {i}"
            );
            assert_eq!(
                d.at(&["segments", "0", "offset"]),
                meta.at(&["segments", "0", "offset"]),
                "case {i}"
            );
            assert_eq!(
                d.at(&["segments", "0", "sector_size"])
                    .and_then(Value::as_u64),
                meta.at(&["segments", "0", "sector_size"])
                    .and_then(Value::as_u64),
                "case {i}"
            );
            assert_eq!(
                d.at(&["keyslots", "0", "kdf"]),
                meta.at(&["keyslots", "0", "kdf", "type"]),
                "case {i}"
            );
            assert_eq!(
                d.get("json_size"),
                meta.at(&["config", "json_size"]),
                "case {i}"
            );
            assert_eq!(
                d.get("keyslots_size"),
                meta.at(&["config", "keyslots_size"]),
                "case {i}"
            );
            assert_eq!(d.get("secondary_header"), Some(&Value::Bool(true)));
            // The report never carries salts or digests.
            assert!(!d.compact().contains("salt"), "case {i}");
        } else {
            let dump = run("cryptsetup", &["luksDump", s(&img)]);
            let field = |k: &str| {
                dump.lines()
                    .find_map(|l| l.strip_prefix(k))
                    .map(|v| v.trim().to_string())
                    .unwrap()
            };
            let d = c.details.clone().build();
            assert_eq!(
                d.get("cipher").and_then(Value::as_str).unwrap(),
                format!("{}-{}", field("Cipher name:"), field("Cipher mode:"))
            );
            assert_eq!(
                d.get("hash").and_then(Value::as_str).unwrap(),
                field("Hash spec:")
            );
            assert_eq!(
                d.get("data_offset_bytes").and_then(Value::as_u64).unwrap(),
                field("Payload offset:").parse::<u64>().unwrap() * 512
            );
            assert_eq!(d.get("keyslots_active").and_then(Value::as_u64), Some(1));
            // Key Slot 0's "\tIterations: N", the first active slot's.
            let iters = dump
                .lines()
                .find_map(|l| l.trim_start().strip_prefix("Iterations:"))
                .map(|v| v.trim().parse::<u64>().unwrap())
                .unwrap();
            assert_eq!(
                d.get("keyslot_iterations").and_then(Value::as_u64),
                Some(iters),
                "case {i}"
            );
        }
    }
}

/// sfdisk --json for a disk image, parsed.
fn sfdisk_json(p: &Path) -> Value {
    json::parse(&run("sfdisk", &["--json", s(p)])).unwrap()
}

#[test]
fn gpt_matches_sfdisk() {
    if need("sfdisk").is_none() {
        return;
    }
    let dir = TempDir::new("rt-gpt");
    let img = image(&dir, "gpt", 256);
    run_stdin(
        "sfdisk",
        &["-q", s(&img)],
        "label: gpt\nlabel-id: 6F1C2C3D-0000-4000-8000-00000000AAAA\nfirst-lba: 34\n\
         start=34, size=2014, type=21686148-6449-6E6F-744E-656564454649, name=\"bios grub\"\n\
         size=100M, type=uefi, name=\"EFI system partition\", attrs=\"RequiredPartition\"\n\
         size=50M, type=linux, uuid=11112222-3333-4444-5555-666677778888, attrs=\"LegacyBIOSBootable GUID:60,63\"\n\
         size=20M, type=swap\n\
         type=lvm, name=\"Ünïcødé ☃\"\n",
    );
    let theirs = sfdisk_json(&img);
    let pt = theirs.get("partitiontable").unwrap();
    let t = parttable::read_table(&FileSource::open(&img).unwrap(), 512).unwrap();
    let Table::Gpt { gpt, .. } = &t else {
        panic!("not gpt")
    };
    assert!(gpt.primary_ok);
    assert_eq!(gpt.backup, parttable::GptBackup::Ok);
    assert_eq!(
        gpt.disk_guid,
        pt.get("id").unwrap().as_str().unwrap().to_lowercase()
    );
    assert_eq!(
        gpt.first_usable_lba,
        pt.get("firstlba").unwrap().as_u64().unwrap()
    );
    assert_eq!(
        gpt.last_usable_lba,
        pt.get("lastlba").unwrap().as_u64().unwrap()
    );
    let parts = pt.get("partitions").unwrap().as_array().unwrap();
    assert_eq!(gpt.parts.len(), parts.len());
    for (ours, p) in gpt.parts.iter().zip(parts) {
        assert_eq!(ours.first_lba, p.get("start").unwrap().as_u64().unwrap());
        assert_eq!(
            ours.last_lba - ours.first_lba + 1,
            p.get("size").unwrap().as_u64().unwrap()
        );
        assert_eq!(
            ours.type_guid,
            p.get("type").unwrap().as_str().unwrap().to_lowercase()
        );
        assert_eq!(
            ours.uuid,
            p.get("uuid").unwrap().as_str().unwrap().to_lowercase()
        );
        assert_eq!(
            ours.name,
            p.get("name").and_then(Value::as_str).unwrap_or("")
        );
    }
    assert_eq!(gpt.parts[1].attributes, 1);
    assert_eq!(gpt.parts[2].attributes, 4 | (1 << 60) | (1 << 63));
    assert_eq!(gpt.parts[4].name, "Ünïcødé ☃");
    // blkid agrees on the table's id.
    assert_eq!(
        blkid(&img).get("PTUUID").map(String::as_str),
        Some(gpt.disk_guid.as_str())
    );
    assert_eq!(blkid(&img).get("PTTYPE").map(String::as_str), Some("gpt"));
}

#[test]
fn gpt_4k_sectors_match_sfdisk() {
    if need("sfdisk").is_none() {
        return;
    }
    let dir = TempDir::new("rt-gpt4k");
    let img = image(&dir, "gpt4k", 64);
    run_stdin(
        "sfdisk",
        &["-q", "--sector-size", "4096", s(&img)],
        "label: gpt\nsize=8M, type=uefi\ntype=linux\n",
    );
    let out = run("sfdisk", &["--json", "--sector-size", "4096", s(&img)]);
    let theirs = json::parse(&out).unwrap();
    let Some(Table::Gpt { gpt, .. }) =
        parttable::read_table(&FileSource::open(&img).unwrap(), 4096)
    else {
        panic!("not gpt")
    };
    let parts = theirs
        .at(&["partitiontable", "partitions"])
        .unwrap()
        .as_array()
        .unwrap();
    for (ours, p) in gpt.parts.iter().zip(parts) {
        assert_eq!(ours.first_lba, p.get("start").unwrap().as_u64().unwrap());
    }
    assert_eq!(gpt.backup, parttable::GptBackup::Ok);
    assert_eq!(gpt.backup_lba, (64 << 20) / 4096 - 1);
}

#[test]
fn dos_with_logicals_matches_sfdisk() {
    if need("sfdisk").is_none() {
        return;
    }
    let dir = TempDir::new("rt-dos");
    let img = image(&dir, "dos", 256);
    // What Debian's installer makes on a BIOS machine: /boot, then an
    // extended partition with swap and / (and a few more for good measure).
    run_stdin(
        "sfdisk",
        &["-q", s(&img)],
        "label: dos\nlabel-id: 0x5eed0001\nsize=50M, type=83, bootable\nsize=10M, type=ef\ntype=5\nsize=20M, type=82\nsize=30M, type=8e\nsize=10M, type=fd\ntype=83\n",
    );
    let theirs = sfdisk_json(&img);
    let pt = theirs.get("partitiontable").unwrap();
    let Some(Table::Mbr(m)) = parttable::read_table(&FileSource::open(&img).unwrap(), 512) else {
        panic!("not dos")
    };
    assert!(m.problems.is_empty(), "{:?}", m.problems);
    assert_eq!(
        format!("0x{:08x}", m.disk_signature),
        pt.get("id").unwrap().as_str().unwrap()
    );
    let parts = pt.get("partitions").unwrap().as_array().unwrap();
    assert_eq!(m.parts.len(), parts.len());
    for (ours, p) in m.parts.iter().zip(parts) {
        let node = p.get("node").unwrap().as_str().unwrap();
        assert!(
            node.ends_with(&ours.number.to_string()),
            "{node} vs {}",
            ours.number
        );
        assert_eq!(ours.start, p.get("start").unwrap().as_u64().unwrap());
        assert_eq!(ours.sectors, p.get("size").unwrap().as_u64().unwrap());
        assert_eq!(
            format!("{:x}", ours.ptype),
            p.get("type").unwrap().as_str().unwrap()
        );
        assert_eq!(
            ours.boot_flag == 0x80,
            p.get("bootable") == Some(&Value::Bool(true))
        );
    }
    assert_eq!(
        blkid(&img).get("PTUUID").map(String::as_str),
        Some("5eed0001")
    );
}

#[test]
fn hybrid_mbr_from_sgdisk() {
    if need("sgdisk").is_none() {
        return;
    }
    let dir = TempDir::new("rt-hybrid");
    let img = image(&dir, "hy", 64);
    // (sgdisk -q on an image file exits 0 without writing anything.)
    run(
        "sgdisk",
        &[
            "-o",
            "-n",
            "1:2048:+10M",
            "-t",
            "1:ef00",
            "-n",
            "2:0:0",
            "-t",
            "2:8300",
            s(&img),
        ],
    );
    run("sgdisk", &["-h", "1", s(&img)]);
    let t = parttable::read_table(&FileSource::open(&img).unwrap(), 512).unwrap();
    let h = t.header_json(512, (64 << 20) / 512);
    assert_eq!(
        h.at(&["protective_mbr", "hybrid"]),
        Some(&Value::Bool(true))
    );
    let Table::Gpt { gpt, .. } = &t else { panic!() };
    assert_eq!(gpt.parts.len(), 2);
}

/// Audit 2026-12-14 fit-1: a GPT disk with a hybrid MBR (an entry for the FAT
/// ESP beside the 0xEE one).  Load's partition stage, its own commands run on
/// an image from sfdisk on, leaves the source's MBR entries in sector 0
/// (docs/design/layload.md: "Hybrid MBRs: recreated from
/// `protective_mbr.entries`").  The source is the corpus's microos disk,
/// made hybrid by sgdisk and recorded as dump records it.
#[test]
fn partition_stage_keeps_a_hybrid_mbr() {
    use bko_holt::load::commands::Built;
    use bko_holt::load::layout::Layout;
    use bko_holt::load::{Parsed, Stage, parse_args};
    if need("sgdisk").is_none() || need("sfdisk").is_none() {
        return;
    }
    // The object key, or array index, under v.
    fn under<'a>(v: &'a mut Value, k: &str) -> &'a mut Value {
        match v {
            Value::Obj(kv) => &mut kv.iter_mut().find(|(key, _)| key == k).unwrap().1,
            Value::Arr(a) => &mut a[k.parse::<usize>().unwrap()],
            _ => panic!("nothing under {k}"),
        }
    }
    let plan = |v: &Value| -> Built {
        let layout = Layout::from_json(v.clone()).unwrap();
        let Ok(Parsed::Run(o)) = parse_args(&["l.json".to_string()]) else {
            panic!()
        };
        let mut m = bko_holt::load::target::Mapping::default();
        m.pairs = vec![("vda".into(), "bkofit".into())];
        bko_holt::load::commands::build(&layout, &o, &m)
    };
    // The partition stage's commands from sfdisk on, run on IMG.
    let apply = |b: &Built, img: &Path| -> String {
        let here = |x: &str| x.replace("/dev/bkofit", s(img));
        let cmds = b.stage(Stage::Partition);
        let first = cmds
            .iter()
            .position(|c| c.argv.first().is_some_and(|a| a == "sfdisk") && c.stdin.is_some())
            .expect("the sfdisk script");
        let mut ran = String::new();
        for c in &cmds[first..] {
            let Some(prog) = c.argv.first().filter(|p| *p != "udevadm") else {
                continue;
            };
            let args: Vec<String> = c.argv[1..].iter().map(|a| here(a)).collect();
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            match &c.stdin {
                Some(i) => run_stdin(prog, &args, &here(i)),
                None => run(prog, &args),
            };
            ran += &c.shell();
        }
        ran
    };
    let read = |p: &Path| parttable::read_table(&FileSource::open(p).unwrap(), 512).unwrap();
    let extents = |t: &Table| {
        let Table::Gpt { gpt, .. } = t else {
            panic!("not a GPT")
        };
        gpt.parts
            .iter()
            .map(|p| (p.number, p.first_lba, p.last_lba, p.uuid.clone()))
            .collect::<Vec<_>>()
    };

    let mut dump = json::parse(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/corpus/microos/src.json"
        ))
        .unwrap(),
    )
    .unwrap();
    let size = Layout::from_json(dump.clone()).unwrap().disks[0].size_bytes;
    let total = size / 512;
    // The source: the dump's GPT, then a hybrid MBR naming its ESP.
    let dir = TempDir::new("rt-load-hybrid");
    let src = image_bytes(&dir, "src", size);
    apply(&plan(&dump), &src);
    run("sgdisk", &["-h", "2", s(&src)]);
    let t = read(&src);
    let header = t.header_json(512, total);
    assert_eq!(
        header.at(&["protective_mbr", "hybrid"]),
        Some(&Value::Bool(true))
    );
    let mut disk = &mut dump;
    for k in ["storage", "disks", "0", "partition_table", "protective_mbr"] {
        disk = under(disk, k);
    }
    *disk = header.at(&["protective_mbr"]).unwrap().clone();

    // Its restore: planned with nothing said against it.
    let b = plan(&dump);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let out = image_bytes(&dir, "out", size);
    let ran = apply(&b, &out);
    let got = read(&out);
    // The commands ran: the GPT is the source's.
    assert_eq!(extents(&got), extents(&t));
    // And so is the MBR in front of it.
    let entries = |h: &Value| {
        h.at(&["protective_mbr", "entries"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|e| {
                ["type", "start_lba", "sectors", "bootable"]
                    .map(|k| e.get(k).map(Value::compact).unwrap())
                    .join(" ")
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(
        entries(&got.header_json(512, total)),
        entries(&header),
        "the source's hybrid MBR entries (type, start, sectors, active) are gone\nnotes: {:?}\nran:\n{ran}",
        b.notes
    );
    assert_eq!(
        table_area(&out),
        table_area(&src),
        "the MBR's partition table bytes, CHS included\nran:\n{ran}"
    );
}

#[test]
fn partitions_with_filesystems_end_to_end() {
    // A partitioned image whose partitions hold real filesystems: probing
    // each partition's slice agrees with blkid on the same slice.
    if need("sfdisk").is_none()
        || need("mkfs.ext4").is_none()
        || need("mkfs.fat").is_none()
        || need("mkswap").is_none()
    {
        return;
    }
    let dir = TempDir::new("rt-e2e");
    let disk = image(&dir, "disk", 128);
    run_stdin(
        "sfdisk",
        &["-q", s(&disk)],
        "label: gpt\nsize=40M, type=uefi\nsize=16M, type=swap\ntype=linux\n",
    );
    let Some(Table::Gpt { gpt, .. }) =
        parttable::read_table(&FileSource::open(&disk).unwrap(), 512)
    else {
        panic!()
    };
    let mut whole = std::fs::read(&disk).unwrap();
    for (i, p) in gpt.parts.iter().enumerate() {
        let part = dir.path().join(format!("p{i}"));
        let len = (p.last_lba - p.first_lba + 1) * 512;
        std::fs::File::create(&part).unwrap().set_len(len).unwrap();
        match i {
            0 => run("mkfs.fat", &["-F", "32", "-n", "EFI", s(&part)]),
            1 => run("mkswap", &["-q", s(&part)]),
            _ => run("mkfs.ext4", &["-q", "-F", "-L", "root", s(&part)]),
        };
        let data = std::fs::read(&part).unwrap();
        let o = (p.first_lba * 512) as usize;
        whole[o..o + data.len()].copy_from_slice(&data);
        assert_matches_blkid(&part);
    }
    std::fs::write(&disk, &whole).unwrap();
    // The whole disk holds a table, not a filesystem, for both of us.
    let Some(Table::Gpt { gpt: again, .. }) =
        parttable::read_table(&FileSource::open(&disk).unwrap(), 512)
    else {
        panic!()
    };
    assert_eq!(again.parts.len(), 3);
    assert_eq!(blkid(&disk).get("TYPE"), None);
}

// ---- --fit-largest ------------------------------------------------------

/// A sparse image file of exactly `bytes` bytes.
fn image_bytes(dir: &TempDir, name: &str, bytes: u64) -> PathBuf {
    let p = dir.path().join(name);
    let f = std::fs::File::create(&p).unwrap();
    f.set_len(bytes).unwrap();
    p
}

/// A real filesystem filling an image of `sectors` sectors, with the
/// content a dump would record for it.
fn real_fs(dir: &TempDir, name: &str, sectors: u64, kind: &str) -> Value {
    let img = image_bytes(dir, name, sectors * 512);
    let p = s(&img);
    match kind {
        "ext4" | "ext2" => run("mke2fs", &["-q", "-F", "-t", kind, p]),
        "xfs" => run("mkfs.xfs", &["-q", "-f", p]),
        "btrfs" => run("mkfs.btrfs", &["-q", "-f", p]),
        "f2fs" => run("mkfs.f2fs", &["-q", "-f", p]),
        "jfs" => run("mkfs.jfs", &["-q", p]),
        "nilfs2" => run("mkfs.nilfs2", &["-q", "-f", p]),
        other => panic!("{other} isn't one this test makes"),
    };
    probe::content_json(&probe_file(&img))
}

/// The dump of one GPT disk of `total` sectors, with `parts` as (number,
/// start, sectors, content) and the mount figures of its last partition.
fn fit_dump(
    total: u64,
    parts: &[(u32, u64, u64, Value)],
    mount_dev: &str,
    size: u64,
    used: u64,
) -> Value {
    let ps: Vec<String> = parts
        .iter()
        .map(|(n, start, sectors, c)| {
            format!(
                r#"{{"name": "vda{n}", "number": {n}, "start_lba": {start}, "end_lba": {}, "sectors": {sectors},
                     "start_bytes": {}, "size_bytes": {}, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
                     "uuid": "aa000000-0000-4000-8000-00000000000{n}", "partlabel": "", "attributes": "0x0000000000000000",
                     "matches_kernel": true, "content": {}}}"#,
                start + sectors - 1,
                start * 512,
                sectors * 512,
                c.compact()
            )
        })
        .collect();
    let text = format!(
        r#"{{"format": "bko-holt", "schema": 1, "privileged": true, "host": {{"hostname": "t"}},
             "os": {{"id": "debian", "version_id": "13"}}, "firmware": {{"mode": "bios"}},
             "storage": {{
               "disks": [{{"name": "vda", "kind": "disk", "size_bytes": {}, "logical_sector_size": 512,
                 "model": null, "serial": null, "wwid": null,
                 "partition_table": {{"type": "gpt", "sector_size": 512, "disk_guid": "aa000000-0000-4000-8000-0000000000ff",
                   "first_usable_lba": 34, "last_usable_lba": {}, "entry_count": 128, "entry_size": 128, "backup_lba": {}}},
                 "partitions": [{}], "content": null}}],
               "md_arrays": [], "dm_devices": [], "lvm": {{"volume_groups": []}}, "btrfs": [],
               "mounts": [{{"target": "/", "source": "/dev/{mount_dev}", "device": "{mount_dev}", "fstype": "x",
                 "size_bytes": {size}, "used_bytes": {used}, "available_bytes": {}}}],
               "fstab": []}}}}"#,
        total * 512,
        total - 34,
        total - 1,
        ps.join(", "),
        size.saturating_sub(used)
    );
    json::parse(&text).unwrap_or_else(|e| panic!("{} at byte {}: {text}", e.message, e.offset))
}

/// A fit of V onto a target of `bytes`, which must hold: the dump it makes
/// and its one disk.
fn fit_disk(v: &Value, bytes: u64, pct: u64) -> (Value, bko_holt::load::layout::Disk) {
    let t = vec![bko_holt::load::fit::Target {
        disk: "vda".into(),
        path: "/dev/sdz".into(),
        size_bytes: bytes,
    }];
    let f = bko_holt::load::fit::fit(v, &t, pct);
    assert!(
        f.problems.is_empty(),
        "the fit was refused: {:?}",
        f.problems
    );
    let out = f.v.expect("a fitted dump");
    let l = bko_holt::load::layout::Layout::from_json(out.clone()).unwrap();
    (out, l.disks.into_iter().next().unwrap())
}

/// Writes the fitted disk's table onto an image of its size with the script
/// load's partition stage would run, and reads it back with sfdisk.
fn apply_table(dir: &TempDir, d: &bko_holt::load::layout::Disk) -> PathBuf {
    let img = image_bytes(dir, "disk", d.size_bytes);
    let script = bko_holt::load::commands::sfdisk_script(d, "bkofit", Some(d.size_bytes))
        .unwrap()
        .replace("/dev/bkofit", s(&img));
    run_stdin(
        "sfdisk",
        &[
            "-q",
            "--wipe",
            "always",
            "--wipe-partitions",
            "always",
            s(&img),
        ],
        &script,
    );
    let pt = sfdisk_json(&img).get("partitiontable").cloned().unwrap();
    assert_eq!(
        pt.get("lastlba").and_then(Value::as_u64),
        d.table.as_ref().unwrap().last_usable_lba,
        "the last usable LBA sfdisk wrote"
    );
    let parts = pt
        .get("partitions")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert_eq!(parts.len(), d.parts.len());
    for (p, got) in d.parts.iter().zip(&parts) {
        assert_eq!(
            got.get("start").and_then(Value::as_u64),
            Some(p.start_lba),
            "partition {}'s start",
            p.number
        );
        assert_eq!(
            got.get("size").and_then(Value::as_u64),
            Some(p.sectors),
            "partition {}'s size",
            p.number
        );
        assert_eq!(
            got.get("uuid")
                .and_then(Value::as_str)
                .map(str::to_lowercase)
                .as_deref(),
            p.uuid.as_deref(),
            "partition {}'s GUID",
            p.number
        );
    }
    img
}

/// The commands load's format stage would run to make CONTENT on DEV: its
/// mkfs, and the tools that set what mkfs can't.
fn mkfs_cmds(dev: &str, c: &Value) -> Vec<Vec<String>> {
    use bko_holt::load::commands as cmd;
    let ty = c.get("type").and_then(Value::as_str).unwrap_or("");
    let mut out = vec![match ty {
        "ext2" | "ext3" | "ext4" => cmd::mke2fs(dev, c),
        "xfs" => cmd::mkfs_xfs(dev, c, None),
        "btrfs" => cmd::mkfs_btrfs(&[dev.to_string()], c, &Value::Null),
        "f2fs" => cmd::mkfs_f2fs(dev, c),
        "jfs" => cmd::mkfs_jfs(dev, c),
        "nilfs2" => cmd::mkfs_nilfs2(dev, c),
        other => panic!("no mkfs here for {other}"),
    }];
    match ty {
        "jfs" => {
            out.extend(cmd::jfs_tune(dev, c));
            if c.get("version").and_then(Value::as_str) == Some("1") {
                out.push(cmd::jfs_version1(dev));
            }
        }
        "nilfs2" => out.extend(cmd::nilfs_tune(dev, c)),
        _ => {}
    }
    out
}

/// format's read-back against Debian 13's own tools: a filesystem (or swap)
/// made with their defaults is the source, load's mkfs commands make it
/// again, and the read-back finds no difference.  So load's options and
/// the read-back agree with what these tools really make.
#[test]
fn load_remakes_what_the_tools_made_and_reads_it_back() {
    use bko_holt::load::{commands as cmd, readback};
    let dir = TempDir::new("rt-readback");
    let cases: &[(&str, &[&str])] = &[
        ("mkfs.ext4", &["-q", "-F", "-L", "root"]),
        ("mkfs.ext2", &["-q", "-F"]),
        ("mkfs.xfs", &["-q", "-f", "-L", "srv"]),
        ("mkfs.btrfs", &["-q", "-f", "-L", "data"]),
        ("mkfs.f2fs", &["-q", "-f", "-l", "f2"]),
        ("mkfs.nilfs2", &["-q", "-f", "-L", "nil"]),
        ("mkfs.jfs", &["-q", "-L", "jfs"]),
        ("mkfs.fat", &["-F", "32", "-n", "EFI"]),
        ("mkswap", &["-L", "swap0"]),
    ];
    for (i, (tool, opts)) in cases.iter().enumerate() {
        if need(tool).is_none() {
            continue;
        }
        let src = image(&dir, &format!("src{i}"), 512);
        let mut args = opts.to_vec();
        args.push(s(&src));
        run(tool, &args);
        let want = probe_file(&src)
            .first()
            .unwrap_or_else(|| panic!("{tool}: nothing made"))
            .to_json();
        let new = image(&dir, &format!("new{i}"), 512);
        let dev = s(&new);
        let cmds = match want.get("type").and_then(Value::as_str).unwrap_or("") {
            "vfat" => vec![cmd::mkfs_fat(dev, &want)],
            "swap" => vec![cmd::mkswap(dev, &want)],
            _ => mkfs_cmds(dev, &want),
        };
        run_cmds(&cmds);
        let got = probe_file(&new)
            .first()
            .unwrap_or_else(|| panic!("{tool}: load's commands made nothing"))
            .to_json();
        assert_eq!(
            readback::differences(dev, &want, &got),
            Vec::<String>::new(),
            "{tool}: {cmds:?}"
        );
    }
}

/// An ext4 of 1 KiB blocks (first data block 1) small enough that its
/// reserved GDT blocks aren't capped at a block's worth: load's mke2fs
/// reserves exactly as many as the source has (`BackShot2`'s fail-004, where
/// load's -E resize= counted the first data block and got one more).
#[test]
fn load_keeps_a_1k_ext4s_reserved_gdt_blocks() {
    use bko_holt::load::commands as cmd;
    if need("mke2fs").is_none() {
        return;
    }
    let dir = TempDir::new("rt-1k-gdt");
    for (i, (mib, feats)) in [(32, "64bit"), (25, "64bit"), (32, "^64bit"), (24, "^64bit")]
        .iter()
        .enumerate()
    {
        let src = image(&dir, &format!("src{i}"), *mib);
        run(
            "mke2fs",
            &["-q", "-F", "-t", "ext4", "-b", "1024", "-O", feats, s(&src)],
        );
        let want = probe_file(&src).first().unwrap().to_json();
        assert_eq!(
            want.get("first_data_block").and_then(Value::as_u64),
            Some(1)
        );
        let r = want
            .get("reserved_gdt_blocks")
            .and_then(Value::as_u64)
            .unwrap();
        assert!(
            r > 0 && r < 256,
            "{mib} MiB {feats}: {r} reserved GDT blocks, capped or none: not a test of the arithmetic"
        );
        let new = image(&dir, &format!("new{i}"), *mib);
        run_cmds(&[cmd::mke2fs(s(&new), &want)]);
        let got = probe_file(&new).first().unwrap().to_json();
        for k in [
            "reserved_gdt_blocks",
            "blocks",
            "blocks_per_group",
            "inodes",
        ] {
            assert_eq!(got.get(k), want.get(k), "{mib} MiB {feats}: {k}");
        }
    }
}

/// An ext4 with as many inodes as its groups hold (-i 4096: 8 x block size
/// a group) shrunk by a quarter: the inodes go with the groups, as resize2fs
/// would have them, so load's mke2fs keeps the source's blocks and inodes
/// per group (`BackShot2`'s fail-005, where the source's inode count didn't
/// fit the fewer groups and mke2fs cut blocks per group).
#[test]
fn fit_largest_keeps_ext_blocks_and_inodes_per_group() {
    if need("mke2fs").is_none() || need("sfdisk").is_none() {
        return;
    }
    const GIB: u64 = 1 << 30;
    let dir = TempDir::new("rt-fit-ipg");
    let root = 4 * GIB / 512;
    let total = 2048 + root + 34;
    let img = image_bytes(&dir, "src", root * 512);
    run(
        "mke2fs",
        &[
            "-q",
            "-F",
            "-t",
            "ext4",
            "-b",
            "4096",
            "-i",
            "4096",
            s(&img),
        ],
    );
    let c = probe::content_json(&probe_file(&img));
    let ipg = c.get("inodes_per_group").and_then(Value::as_u64).unwrap();
    assert_eq!(ipg, 32768, "the source's inodes per group, 8 x block size");
    let v = fit_dump(
        total,
        &[(1, 2048, root, c.clone())],
        "vda1",
        root * 512,
        64 << 20,
    );
    let (_, d) = fit_disk(&v, (total - GIB / 512) * 512, 30);
    let p = &d.parts[0];
    let blocks = p.content.get("blocks").and_then(Value::as_u64).unwrap();
    let groups = blocks.div_ceil(32768);
    assert_eq!(
        p.content.get("inodes").and_then(Value::as_u64),
        Some(groups * ipg),
        "the fitted inode count"
    );
    let newimg = image_bytes(&dir, "fitted", p.sectors * 512);
    run_cmds(&mkfs_cmds(s(&newimg), &p.content));
    let got = probe::content_json(&probe_file(&newimg));
    for k in [
        "blocks",
        "blocks_per_group",
        "inodes_per_group",
        "inodes",
        "reserved_gdt_blocks",
    ] {
        assert_eq!(
            got.get(k),
            p.content.get(k),
            "{k}: made, and as the fit wrote it down"
        );
    }
    assert_eq!(
        got.get("blocks_per_group"),
        c.get("blocks_per_group"),
        "the source's blocks per group"
    );
}

/// An ext4 grown past 16 TiB (QA 53): without `64bit` mke2fs refuses 2^32
/// blocks, and with `resize_inode` it leaves that feature out, which the
/// read-back refuses.  The fit stops at 2^32 - 1 blocks, which load's mke2fs
/// makes with every feature the source had.
#[test]
fn fit_largest_stops_an_ext4_where_mke2fs_does() {
    use bko_holt::load::readback;
    const TIB: u64 = 1 << 40;
    if need("mke2fs").is_none() {
        return;
    }
    let root = 10 * TIB / 512;
    let total = 2048 + root + 34;
    for feats in ["^64bit", "64bit"] {
        let dir = TempDir::new("rt-fit-16t");
        // Sparse, with no journal and 16 inodes a group: a few hundred MiB
        // of descriptors are all that's written.
        let img = image_bytes(&dir, "src", root * 512);
        let feats = format!("^has_journal,{feats}");
        run(
            "mke2fs",
            &[
                "-q",
                "-F",
                "-t",
                "ext4",
                "-O",
                &feats,
                "-N",
                "1310720",
                s(&img),
            ],
        );
        let c = probe::content_json(&probe_file(&img));
        std::fs::remove_file(&img).unwrap();
        let v = fit_dump(total, &[(1, 2048, root, c)], "vda1", root * 512, TIB);
        let (_, d) = fit_disk(&v, (total + 8 * TIB / 512) * 512, 100);
        let p = &d.parts[0];
        assert_eq!(p.sectors, root + 8 * TIB / 512, "{feats}: vda1's sectors");
        let new = image_bytes(&dir, "new", p.sectors * 512);
        run_cmds(&mkfs_cmds(s(&new), &p.content));
        let got = probe::content_json(&probe_file(&new));
        assert_eq!(
            readback::differences("vda1", &p.content, &got),
            Vec::<String>::new(),
            "{feats}"
        );
        assert_eq!(
            got.get("blocks"),
            Some(&Value::UInt(u64::from(u32::MAX))),
            "{feats}"
        );
        for k in ["blocks", "inodes", "inodes_per_group"] {
            assert_eq!(got.get(k), p.content.get(k), "{feats}: {k}");
        }
    }
}

/// A bigalloc ext4 that grows (QA 53) keeps its inodes, in smaller inode
/// tables: it grows as far as load's mke2fs then makes it with every feature
/// the source had, to the whole of the disk or to the last group that has
/// room for its descriptors.  One group more, and mke2fs doesn't.
#[test]
fn fit_largest_grows_a_bigalloc_ext4_as_far_as_mke2fs_makes_it() {
    use bko_holt::load::readback;
    if need("mke2fs").is_none() {
        return;
    }
    // 1 KiB blocks, 4096 a group.
    let root = 114_755_584 * 2;
    let total = 2048 + root + 34;
    for (inodes, want) in [
        ("28689408", 184_353_792_u64),
        ("49309920", 2701 * 16 * 4096),
    ] {
        let dir = TempDir::new("rt-fit-bigalloc");
        let img = image_bytes(&dir, "src", root * 512);
        run(
            "mke2fs",
            &[
                "-q",
                "-F",
                "-t",
                "ext4",
                "-O",
                "^has_journal,64bit,bigalloc",
                "-b",
                "1024",
                "-C",
                "2048",
                "-g",
                "2048",
                "-I",
                "1024",
                "-N",
                inodes,
                s(&img),
            ],
        );
        let c = probe::content_json(&probe_file(&img));
        std::fs::remove_file(&img).unwrap();
        let v = fit_dump(total, &[(1, 2048, root, c)], "vda1", root * 512, 1 << 30);
        let (_, d) = fit_disk(&v, (total + 69_598_208 * 2) * 512, 100);
        let p = &d.parts[0];
        assert_eq!(p.sectors, 184_353_792 * 2, "{inodes}: vda1's sectors");
        let new = image_bytes(&dir, "new", p.sectors * 512);
        run_cmds(&mkfs_cmds(s(&new), &p.content));
        let got = probe::content_json(&probe_file(&new));
        assert_eq!(
            readback::differences("vda1", &p.content, &got),
            Vec::<String>::new(),
            "{inodes}"
        );
        assert_eq!(p.content.get("blocks"), Some(&Value::UInt(want)));
        if want == p.sectors / 2 {
            continue;
        }
        assert_eq!(got.get("blocks"), Some(&Value::UInt(want)));
        let mut more = p.content.clone();
        more.put("blocks", want + 4096);
        let argv = bko_holt::load::commands::mke2fs(s(&new), &more);
        let out = Command::new(tool("mke2fs").unwrap())
            .args(&argv[1..])
            .output()
            .unwrap();
        assert!(!out.status.success(), "{inodes}: one group more is made");
    }
}

/// Runs them, as the format stage would (an `sh -c` step through a shell).
fn run_cmds(cmds: &[Vec<String>]) {
    for c in cmds {
        let args: Vec<&str> = c[1..].iter().map(String::as_str).collect();
        run(&c[0], &args);
    }
}

/// What the dump records as a filesystem's size, however its kind gives it.
fn recorded_size(c: &Value) -> u64 {
    c.get("size_bytes")
        .and_then(Value::as_u64)
        .or_else(|| Some(c.get("blocks")?.as_u64()? * c.get("block_size")?.as_u64()?))
        .or_else(|| c.get("total_bytes").and_then(Value::as_u64))
        .unwrap_or_else(|| panic!("no size in {}", c.compact()))
}

/// The one line of dumpe2fs or `xfs_db` that gives a field.
fn field(text: &str, name: &str) -> String {
    text.lines().find_map(|l| l.strip_prefix(name)).map_or_else(
        || panic!("no {name} in {text}"),
        |v| v.trim().trim_start_matches('=').trim().to_string(),
    )
}

/// --fit-largest's own numbers, against the tools that make them: a 6 GiB
/// disk fitted onto one a GiB smaller, for each filesystem it resizes.
#[test]
fn fit_largest_table_and_filesystems_match_the_tools() {
    for t in [
        "sfdisk",
        "mke2fs",
        "dumpe2fs",
        "mkfs.xfs",
        "xfs_db",
        "mkfs.btrfs",
        "btrfs",
        "mkfs.f2fs",
        "mkfs.jfs",
        "mkfs.nilfs2",
    ] {
        if need(t).is_none() {
            return;
        }
    }
    const GIB: u64 = 1 << 30;
    let total = 6 * GIB / 512;
    let boot = 64 * (1 << 20) / 512;
    let root_start = 2048 + boot;
    // Every whole MiB the table leaves, as an installer would have it.
    let root = (total - 34 - root_start + 1) / 2048 * 2048;
    for kind in ["ext4", "xfs", "btrfs", "f2fs", "jfs", "nilfs2"] {
        let dir = TempDir::new(&format!("rt-fit-{kind}"));
        let bc = real_fs(&dir, "boot", boot, "ext4");
        let rc = real_fs(&dir, "root", root, kind);
        assert!(
            recorded_size(&rc) <= root * 512,
            "{kind}: the dump's size of a filesystem of {root} sectors"
        );
        let v = fit_dump(
            total,
            &[(1, 2048, boot, bc), (2, root_start, root, rc.clone())],
            "vda2",
            root * 512,
            512 << 20,
        );
        let (_, d) = fit_disk(&v, 5 * GIB, 25);
        // The table sfdisk writes is the fitted one, GUIDs and all.
        apply_table(&dir, &d);
        // /boot keeps its sectors; the root gives up the GiB.
        assert_eq!(d.parts[0].sectors, boot, "{kind}: /boot's size");
        assert_eq!(
            d.parts[1].sectors,
            root - GIB / 512,
            "{kind}: the root's size"
        );
        // The mkfs load would run, on an image of the new partition.
        let p = &d.parts[1];
        let img = image_bytes(&dir, "newroot", p.sectors * 512);
        run_cmds(&mkfs_cmds(s(&img), &p.content));
        // What the dump says the new filesystem is, read back from it.
        let after = probe::content_json(&probe_file(&img));
        assert_eq!(after.get("type"), p.content.get("type"), "{kind}: the type");
        assert_eq!(
            after.get("uuid"),
            p.content.get("uuid"),
            "{kind}: the UUID is still the source's"
        );
        assert_eq!(
            after.get("version"),
            p.content.get("version"),
            "{kind}: the version"
        );
        let (made, wrote) = (recorded_size(&after), recorded_size(&p.content));
        assert!(
            made <= p.sectors * 512,
            "{kind}: {made} doesn't fit the {} of the partition",
            p.sectors * 512
        );
        assert!(
            made <= recorded_size(&rc),
            "{kind}: {made} is bigger than the source's filesystem"
        );
        if kind == "jfs" {
            // mkfs.jfs sizes the log from the device, so what it records
            // isn't the fit's arithmetic to the byte (layload.md).
            assert!(
                made.abs_diff(wrote) < wrote / 100,
                "jfs: it made {made} where the fit wrote {wrote} down"
            );
        } else {
            assert_eq!(made, wrote, "{kind}: the size the fit wrote down");
        }
        // And by the tools' own reckoning.
        match kind {
            "ext4" => {
                let d2 = run("dumpe2fs", &["-h", s(&img)]);
                assert_eq!(
                    field(&d2, "Block count:"),
                    p.content
                        .get("blocks")
                        .and_then(Value::as_u64)
                        .unwrap()
                        .to_string(),
                    "ext4: dumpe2fs's block count"
                );
            }
            "xfs" => {
                let db = run(
                    "xfs_db",
                    &[
                        "-r",
                        "-c",
                        "sb 0",
                        "-c",
                        "p dblocks agblocks agcount",
                        s(&img),
                    ],
                );
                for (k, f) in [
                    ("dblocks", "blocks"),
                    ("agblocks", "ag_blocks"),
                    ("agcount", "ag_count"),
                ] {
                    assert_eq!(
                        field(&db, &format!("{k} =")),
                        p.content
                            .get(f)
                            .and_then(Value::as_u64)
                            .unwrap()
                            .to_string(),
                        "xfs: {k}"
                    );
                }
            }
            "btrfs" => {
                let sup = run("btrfs", &["inspect-internal", "dump-super", s(&img)]);
                let got = field(&sup, "total_bytes")
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .to_string();
                assert_eq!(
                    got,
                    p.content
                        .get("total_bytes")
                        .and_then(Value::as_u64)
                        .unwrap()
                        .to_string(),
                    "btrfs: total_bytes"
                );
            }
            _ => {}
        }
    }
}

/// The XFS whose last allocation group would be a stub: mkfs.xfs leaves it
/// out, so the fit has to leave it out of the dump as well.
#[test]
fn fit_largest_keeps_xfs_allocation_groups_whole() {
    if need("mkfs.xfs").is_none() || need("xfs_db").is_none() || need("sfdisk").is_none() {
        return;
    }
    const GIB: u64 = 1 << 30;
    let dir = TempDir::new("rt-fit-ag");
    // 4 GiB of four whole 1 GiB allocation groups.
    let root = 4 * GIB / 512;
    let total = 2048 + root + 34;
    let img = image_bytes(&dir, "src", root * 512);
    run(
        "mkfs.xfs",
        &["-q", "-f", "-d", "agsize=1073741824", s(&img)],
    );
    let c = probe::content_json(&probe_file(&img));
    assert_eq!(c.get("ag_count").and_then(Value::as_u64), Some(4));
    let v = fit_dump(
        total,
        &[(1, 2048, root, c.clone())],
        "vda1",
        root * 512,
        256 << 20,
    );
    // A GiB less 8 MiB: three whole groups and 8 MiB, which mkfs.xfs won't
    // make, so the fit asks for three groups.
    let (_, d) = fit_disk(&v, (total - 2 * 1024 * 1024 + 16384) * 512, 30);
    let p = &d.parts[0];
    assert_eq!(p.content.get("ag_count").and_then(Value::as_u64), Some(3));
    assert_eq!(
        p.content.get("blocks").and_then(Value::as_u64),
        Some(3 * GIB / 4096)
    );
    let newimg = image_bytes(&dir, "fitted", p.sectors * 512);
    run_cmds(&mkfs_cmds(s(&newimg), &p.content));
    let db = run(
        "xfs_db",
        &[
            "-r",
            "-c",
            "sb 0",
            "-c",
            "p dblocks agblocks agcount",
            s(&newimg),
        ],
    );
    assert_eq!(field(&db, "dblocks ="), (3 * GIB / 4096).to_string());
    assert_eq!(field(&db, "agcount ="), "3");
    // The stub really is one mkfs.xfs drops: asked for the 8 MiB too, it
    // makes the same three groups, and the dump would then be wrong.
    let stub = image_bytes(&dir, "stub", p.sectors * 512);
    let size = 3 * GIB + (8 << 20);
    run(
        "mkfs.xfs",
        &[
            "-q",
            "-f",
            "-b",
            "size=4096",
            "-d",
            &format!("size={size},agsize=1073741824"),
            s(&stub),
        ],
    );
    let db = run(
        "xfs_db",
        &["-r", "-c", "sb 0", "-c", "p dblocks agcount", s(&stub)],
    );
    assert_eq!(field(&db, "dblocks ="), (3 * GIB / 4096).to_string());
}

/// One allocation group bigger than its filesystem, as a superblock whose
/// dblocks was written smaller by hand has it (no tool makes one: mkfs.xfs
/// refuses an AG size past the size, and Linux's growfs won't shrink an XFS
/// to fewer than two groups): mkfs.xfs makes one 400 MiB group behind
/// fstests' variables, and xfs_db writes its dblocks down to 384 MiB.
/// Load's own commands for what our probe reads of it run, and make the
/// source's XFS but for its one group, which is the filesystem's size
/// (commands.rs `xfs_group_past_fs`, the user's decision of 2026-12-23).
#[test]
fn an_xfs_group_bigger_than_its_filesystem_is_remade_its_size() {
    use bko_holt::load::{commands::XFS_TEST_ENV, readback};
    if need("mkfs.xfs").is_none() || need("xfs_db").is_none() {
        return;
    }
    let dir = TempDir::new("rt-xfs-group");
    let src = image(&dir, "src", 400);
    let mut one = XFS_TEST_ENV[1..].to_vec();
    one.extend(["mkfs.xfs", "-q", "-f", "-b", "size=4096", "-d", "agcount=1", "-l", "size=64m", "-L", "one", s(&src)]);
    run("env", &one);
    let blocks: u64 = 384 << 8;
    run(
        "xfs_db",
        &["-x", "-c", "sb 0", "-c", &format!("write dblocks {blocks}"), s(&src)],
    );
    let want = probe_file(&src).first().expect("the XFS").to_json();
    let n = |k: &str| want.get(k).and_then(Value::as_u64);
    assert_eq!(
        (n("ag_count"), n("ag_blocks"), n("blocks"), n("log_blocks")),
        (Some(1), Some(400 << 8), Some(blocks), Some(16384))
    );
    let new = image_bytes(&dir, "new", blocks * 4096);
    let cmds = mkfs_cmds(s(&new), &want);
    let size = format!("size={0},agsize={0}", blocks * 4096);
    assert!(
        cmds.len() == 1 && cmds[0][..4] == XFS_TEST_ENV && cmds[0].contains(&size),
        "{cmds:?}"
    );
    run_cmds(&cmds);
    let db = run(
        "xfs_db",
        &["-r", "-c", "sb 0", "-c", "p dblocks agblocks agcount", s(&new)],
    );
    assert_eq!(
        ["dblocks =", "agblocks =", "agcount ="].map(|f| field(&db, f)),
        [blocks.to_string(), blocks.to_string(), "1".to_string()]
    );
    let got = probe_file(&new).first().expect("load's XFS").to_json();
    assert_eq!(
        readback::differences(s(&new), &want, &got),
        Vec::<String>::new()
    );
}

/// What this system's mkfs.xfs makes of load's command for an XFS, against
/// what load's plan says of it (commands.rs `xfs_log_room`, `xfs_made` and
/// `xfs_group_past_fs`; F1-F3 of the review of a2d4dc7c5):
///
/// - an internal log the most the plan takes, mkfs.xfs makes; a block more,
///   the plan refuses, and mkfs.xfs too ("must be less than" the plan's
///   figure, or failing as it writes the short last group of two);
/// - a last group under 16 MiB mkfs.xfs leaves out; one whole group before
///   it, mkfs.xfs makes behind fstests' variables only, and refuses where
///   load's command has none, as the plan does;
/// - an XFS over 300 MiB that is under it without that last group, mkfs.xfs
///   makes behind the variables, which load's command has, and refuses
///   without (F3 of 904f1d11's review); one still over it needs none;
/// - one group of 1 TiB over a filesystem a block smaller: the agsize load
///   gives mkfs.xfs, that filesystem's, is one it takes (a dry run), and a
///   group a block past 1 TiB the plan refuses.
#[test]
fn xfs_logs_and_groups_load_plans_are_what_mkfs_xfs_makes() {
    use bko_holt::load::sizes;
    if need("mkfs.xfs").is_none() || need("xfs_db").is_none() {
        return;
    }
    let dir = TempDir::new("rt-xfs-room");
    // The dump of an XFS: 4 KiB blocks, sectors and inodes of 512 bytes,
    // crc, finobt, reflink and sparse; BLOCKS in groups of AG, and a log of
    // LOG.
    let xfs = |blocks: u64, ag: u64, log: u64| -> Value {
        json::parse(&format!(
            r#"{{"type": "xfs", "block_size": 4096, "blocks": {blocks}, "size_bytes": {}, "sector_size": 512, "inode_size": 512, "ag_count": {}, "ag_blocks": {ag}, "log_internal": true, "log_blocks": {log}, "stripe_unit": 0, "stripe_width": 0, "features": ["lazysbcount", "attr2", "crc", "finobt", "reflink", "inobtcount", "ftype", "sparse", "bigtime", "nrext64"]}}"#,
            blocks * 4096,
            blocks.div_ceil(ag)
        ))
        .unwrap()
    };
    // What the plan refuses of a dump of C on vda1.
    let refused = |c: &Value| -> Vec<String> {
        let d = json::parse(&format!(
            r#"{{"storage": {{"disks": [{{"name": "vda", "kind": "disk", "content": null, "partitions": [{{"name": "vda1", "number": 1, "start_lba": 2048, "content": {}}}]}}], "md_arrays": [], "dm_devices": []}}}}"#,
            c.compact()
        ))
        .unwrap();
        sizes::problems(&d).into_iter().map(|p| p.text).collect()
    };
    // Load's mkfs.xfs for C (with -N, a dry run, where DRY) on an image of
    // its size: the image, or what mkfs.xfs said as it failed.
    let mut images = 0;
    let mut make = |c: &Value, dry: bool| -> Result<PathBuf, String> {
        images += 1;
        let bytes = c.get("size_bytes").and_then(Value::as_u64).unwrap();
        let img = image_bytes(&dir, &format!("x{images}"), bytes);
        let mut cmds = mkfs_cmds(s(&img), c);
        assert_eq!(cmds.len(), 1, "{cmds:?}");
        if dry {
            let at = cmds[0].iter().position(|w| w == "mkfs.xfs").unwrap();
            cmds[0].insert(at + 1, "-N".into());
        }
        let out = Command::new(tool(&cmds[0][0]).unwrap())
            .args(&cmds[0][1..])
            .env("PATH", PATH)
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        if out.status.success() {
            Ok(img)
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    };
    let geometry = |img: &Path| {
        let db = run("xfs_db", &["-r", "-c", "sb 0", "-c", "p dblocks agblocks agcount logblocks", s(img)]);
        ["dblocks =", "agblocks =", "agcount =", "logblocks ="].map(|f| field(&db, f).parse::<u64>().unwrap())
    };
    // (blocks, group, the most log the plan takes, what mkfs.xfs makes of
    // it: dblocks, agblocks, agcount), and what it says of one more.
    for (blocks, ag, room, made, more) in [
        // One group of 16 MiB: its headers, reserves and root inode chunk.
        (4096, 4096, 4053, [4096, 4096, 1], "must be less than 4053"),
        // Four: the log in group 2, past its headers and reserves.
        (16384, 4096, 4085, [16384, 4096, 4], "must be less than 4085"),
        // Two of 32 MiB, the second 20 MiB: as much as it holds past its
        // headers; mkfs.xfs fails writing it (its AGF) on a block more.
        (13312, 8192, 5114, [13312, 8192, 2], "xfs_agf"),
        // One of 32 MiB and a 10 MiB one left out: one group.
        (10752, 8192, 8149, [8192, 8192, 1], "must be less than 8149"),
    ] {
        let c = xfs(blocks, ag, room);
        assert_eq!(refused(&c), Vec::<String>::new(), "{blocks}/{ag}");
        let img = make(&c, false).unwrap_or_else(|e| panic!("{blocks}/{ag}, log {room}: {e}"));
        assert_eq!(geometry(&img), [made[0], made[1], made[2], room], "{blocks}/{ag}");
        let c = xfs(blocks, ag, room + 1);
        let p = refused(&c);
        assert!(p.len() == 1 && p[0].contains(&format!("log_blocks {}, more than the {room} blocks", room + 1)), "{blocks}/{ag}: {p:?}");
        let e = make(&c, false).expect_err("mkfs.xfs made a log the plan refuses");
        assert!(e.contains(more), "{blocks}/{ag}, log {}: {e}", room + 1);
    }
    // Two groups of 32 MiB and a 10 MiB one: two, 64 MiB.
    let img = make(&xfs(2 * 8192 + 2560, 8192, 5000), false).unwrap();
    assert_eq!(geometry(&img), [16384, 8192, 2, 5000]);
    // One of 1 GiB and a 10 MiB one, its log 64 MiB: load's command sets no
    // fstests' variables, and mkfs.xfs refuses the one group it leaves (a
    // dry run); the plan refuses it first.  A log of 10 MiB sets them, and
    // mkfs.xfs makes the one group.
    let gib: u64 = 1 << 18;
    let c = xfs(gib + 2560, gib, 16384);
    let e = make(&c, true).expect_err("mkfs.xfs made one group without fstests' variables");
    assert!(e.contains("at least 2 superblocks"), "{e}");
    let sectors = (gib + 2560) * 8;
    let b = plan_of(fit_dump(2048 + sectors + 2048, &[(1, 2048, sectors, c)], "vda1", (gib + 2560) * 4096, 1 << 20));
    assert!(
        b.problems.iter().any(|p| p.contains("mkfs.xfs leaves it out, and refuses the one group of 1 GiB (262144 blocks) left")),
        "{:?}",
        b.problems
    );
    let img = make(&xfs(gib + 2560, gib, 2560), false).unwrap();
    assert_eq!(geometry(&img), [gib, gib, 1, 2560]);
    // 305 MiB in groups of 99 MiB, the last 8 MiB: 297 MiB made; 313 MiB in
    // groups of 101 MiB: 303 MiB.  And one group of 296 MiB and 8 MiB.
    let mib: u64 = 256;
    for (blocks, ag, groups, env) in [(305 * mib, 99 * mib, 3, true), (313 * mib, 101 * mib, 3, false), (304 * mib, 296 * mib, 1, true)] {
        let c = xfs(blocks, ag, 16384);
        assert_eq!(refused(&c), Vec::<String>::new(), "{blocks}/{ag}");
        let mut cmd = mkfs_cmds("/dev/x", &c).remove(0);
        assert_eq!(cmd[0] == "env", env, "{cmd:?}");
        let img = make(&c, false).unwrap_or_else(|e| panic!("{blocks}/{ag}: {e}"));
        assert_eq!(geometry(&img), [groups * ag, ag, groups, 16384], "{blocks}/{ag}");
        if env {
            // The same command without the variables.
            let at = cmd.iter().position(|w| w == "mkfs.xfs").unwrap();
            cmd.drain(..=at);
            *cmd.last_mut().unwrap() = s(&img).to_string();
            let out = Command::new(tool("mkfs.xfs").unwrap()).args(&cmd).env("PATH", PATH).env("LC_ALL", "C").output().unwrap();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(!out.status.success() && said.contains("Filesystem must be larger than 300MB."), "{blocks}/{ag}: {said}");
        }
    }
    // One group of 1 TiB over a block less: its agsize is that block less,
    // the most mkfs.xfs takes at 4 KiB, 268435455 blocks.
    let tib: u64 = 1 << 28;
    let c = xfs(tib - 1, tib, 16384);
    assert_eq!(refused(&c), Vec::<String>::new());
    let cmd = mkfs_cmds("/dev/x", &c).remove(0).join(" ");
    assert!(cmd.contains(&format!(" -d size={0},agsize={0} ", (tib - 1) * 4096)), "{cmd}");
    make(&c, true).unwrap_or_else(|e| panic!("1 TiB less a block: {e}"));
    let p = refused(&xfs(tib - 1, tib + 1, 16384));
    assert!(p.len() == 1 && p[0].contains("ag_blocks 268435457, more than its blocks 268435455"), "{p:?}");
}

/// LUKS: the payload keeps its offset, so the filesystem inside loses what
/// the partition lost, and cryptsetup's own header is as the source's.
#[test]
fn fit_largest_keeps_the_luks_payload_offset() {
    if need("cryptsetup").is_none() || need("mke2fs").is_none() || need("dumpe2fs").is_none() {
        return;
    }
    const GIB: u64 = 1 << 30;
    let dir = TempDir::new("rt-fit-luks");
    let root = 4 * GIB / 512;
    let total = 2048 + root + 34;
    let key = dir.path().join("key");
    std::fs::write(&key, "not a secret").unwrap();
    let img = image_bytes(&dir, "src", root * 512);
    run(
        "cryptsetup",
        &[
            "luksFormat",
            "-q",
            "--key-file",
            s(&key),
            "--type",
            "luks2",
            "--pbkdf",
            "pbkdf2",
            "--pbkdf-force-iterations",
            "1000",
            s(&img),
        ],
    );
    let lc = probe::content_json(&probe_file(&img));
    let off = lc
        .at(&["segments", "0", "offset"])
        .and_then(|x| {
            x.as_str()
                .map(|s| s.parse::<u64>().unwrap())
                .or_else(|| x.as_u64())
        })
        .unwrap();
    // The plaintext device, as big as the partition less the header.
    let inner = image_bytes(&dir, "inner", root * 512 - off);
    run("mke2fs", &["-q", "-F", "-t", "ext4", s(&inner)]);
    let ic = probe::content_json(&probe_file(&inner));
    let dm = format!(
        r#"{{"name": "dm-0", "kind": "dm", "size_bytes": {}, "logical_sector_size": 512, "slaves": ["vda1"], "holders": [],
             "partition_table": null, "partitions": [],
             "dm": {{"dm_name": "vda1_crypt", "mapper_path": "/dev/mapper/vda1_crypt", "target": "crypt", "crypt_type": "LUKS2",
                     "luks_uuid": "{}"}}, "content": {}}}"#,
        root * 512 - off,
        lc.get("uuid").and_then(Value::as_str).unwrap(),
        ic.compact()
    );
    let v = fit_dump(
        total,
        &[(1, 2048, root, lc.clone())],
        "dm-0",
        root * 512 - off,
        128 << 20,
    );
    let v = json::parse(
        &v.compact()
            .replace(r#""dm_devices":[]"#, &format!(r#""dm_devices":[{dm}]"#)),
    )
    .unwrap();
    let (out, d) = fit_disk(&v, (total - 2 * 1024 * 1024) * 512, 60);
    assert_eq!(d.parts[0].sectors, root - 2 * 1024 * 1024);
    // The LUKS header is untouched, offset and all.
    assert_eq!(d.parts[0].content, lc);
    // The filesystem inside is a GiB smaller, and mke2fs makes it so.
    let inner_now = out.at(&["storage", "dm_devices", "0"]).unwrap().clone();
    let want = ic.get("blocks").and_then(Value::as_u64).unwrap() - GIB / 4096;
    assert_eq!(
        inner_now.at(&["content", "blocks"]).and_then(Value::as_u64),
        Some(want)
    );
    assert_eq!(
        inner_now.get("size_bytes").and_then(Value::as_u64),
        Some(d.parts[0].sectors * 512 - off)
    );
    let newinner = image_bytes(&dir, "newinner", d.parts[0].sectors * 512 - off);
    run_cmds(&mkfs_cmds(s(&newinner), inner_now.get("content").unwrap()));
    let out = run("dumpe2fs", &["-h", s(&newinner)]);
    assert_eq!(field(&out, "Block count:"), want.to_string());
    assert_eq!(
        field(&out, "Filesystem UUID:"),
        ic.get("uuid").and_then(Value::as_str).unwrap()
    );
}

/// load's plan for the dump V, its disk vda restored onto /dev/vdb.
fn plan_of(v: Value) -> bko_holt::load::commands::Built {
    use bko_holt::load::{self, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let Ok(load::Parsed::Run(o)) = load::parse_args(&["l.json".to_string()]) else {
        panic!("load's options");
    };
    let m = Mapping {
        pairs: vec![("vda".into(), "vdb".into())],
        ..Mapping::default()
    };
    commands::build(&l, &o, &m)
}

/// Makes the filesystem CONTENT as load's format stage would on a partition
/// of MIB MiB: the plan's own steps that name the partition, run on the
/// image NAME in its place.  The image, or the first step that fails.
fn format_as_load(dir: &TempDir, name: &str, mib: u64, content: &Value) -> Result<PathBuf, String> {
    let sectors = (mib << 20) / 512;
    let b = plan_of(fit_dump(
        2048 + sectors + 2048,
        &[(1, 2048, sectors, content.clone())],
        "vda1",
        mib << 20,
        1 << 20,
    ));
    let img = image(dir, name, mib);
    let steps: Vec<Vec<String>> = b
        .stage(bko_holt::load::Stage::Format)
        .iter()
        .filter(|c| c.argv.iter().any(|a| a.contains("/dev/vdb1")))
        .map(|c| {
            c.argv
                .iter()
                .map(|a| a.replace("/dev/vdb1", s(&img)))
                .collect()
        })
        .collect();
    assert!(!steps.is_empty(), "no format steps: {:?}", b.problems);
    for c in steps {
        let exe = tool(&c[0]).unwrap_or_else(|| panic!("{} missing", c[0]));
        let out = Command::new(exe)
            .args(&c[1..])
            .env("PATH", PATH)
            .env("LC_ALL", "C")
            .output()
            .unwrap();
        if !out.status.success() {
            return Err(format!(
                "{}: {}",
                c.join(" "),
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }
    Ok(img)
}

/// A bigalloc ext4 is made again, at its cluster size: under bigalloc
/// `mke2fs -g` takes clusters a group, not blocks, and -C gives the cluster
/// size (layload.md, "Feature sets").
#[test]
fn load_remakes_a_bigalloc_ext4() {
    if need("mke2fs").is_none() || need("tune2fs").is_none() {
        return;
    }
    let dir = TempDir::new("rt-load-bigalloc");
    let mut wrong = Vec::new();
    for cluster in [16384u64, 65536] {
        let src = image(&dir, &format!("src{cluster}"), 512);
        let c = cluster.to_string();
        run(
            "mke2fs",
            &[
                "-q",
                "-F",
                "-t",
                "ext4",
                "-b",
                "4096",
                "-O",
                "bigalloc",
                "-C",
                &c,
                s(&src),
            ],
        );
        let want = probe::content_json(&probe_file(&src));
        assert_eq!(
            want.get("cluster_size").and_then(Value::as_u64),
            Some(cluster)
        );
        match format_as_load(&dir, &format!("new{cluster}"), 512, &want) {
            Err(e) => wrong.push(format!("cluster {cluster}: {e}")),
            Ok(new) => {
                let got = probe::content_json(&probe_file(&new));
                for k in ["cluster_size", "blocks_per_group", "blocks", "reserved_gdt_blocks", "inodes"] {
                    if got.get(k) != want.get(k) {
                        wrong.push(format!(
                            "cluster {cluster}: {k} {:?}, the source's {:?}",
                            got.get(k),
                            want.get(k)
                        ));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An ext4's orphan file is made as big as the source's, by whatever mke2fs is
/// here, and is what the dump's probe reads: with 8 GiB and more too, where
/// mke2fs 1.47.4 makes 2 blocks by itself and the others 512.  One of more
/// than 512 gets 512, and so does one of a dump that doesn't say.
#[test]
fn load_makes_an_ext4s_orphan_file_as_big() {
    use bko_holt::load::readback;
    if need("mke2fs").is_none() || need("tune2fs").is_none() {
        return;
    }
    let dir = TempDir::new("rt-load-orphan");
    let mut wrong = Vec::new();
    for (i, (bs, mib, own, want)) in [
        ("4096", 8192, 512, 512),
        ("4096", 8192, 2, 2),
        ("4096", 8192, 600, 512),
        ("4096", 8192, 0, 512),
        ("4096", 512, 32, 32),
        ("1024", 976, 244, 244),
    ]
    .into_iter()
    .enumerate()
    {
        let what = format!("{mib} MiB of {bs}-byte blocks, {own}");
        let src = image(&dir, &format!("src{i}"), mib);
        let size = format!("orphan_file_size={}", own.max(1));
        let args = [
            "-q",
            "-F",
            "-t",
            "ext4",
            "-b",
            bs,
            "-O",
            "orphan_file",
            "-E",
            &size,
            s(&src),
        ];
        run("mke2fs", &args);
        let mut c = probe::content_json(&probe_file(&src));
        let read = c.get("orphan_file_blocks").and_then(Value::as_u64);
        assert_eq!(read, Some(own.max(1)), "{what}");
        if own == 0 {
            c.put("orphan_file_blocks", Value::Null);
        }
        std::fs::remove_file(&src).unwrap();
        match format_as_load(&dir, &format!("new{i}"), mib, &c) {
            Err(e) => wrong.push(format!("{what}: {e}")),
            Ok(new) => {
                let got = probe::content_json(&probe_file(&new));
                let made = got.get("orphan_file_blocks").and_then(Value::as_u64);
                if made != Some(want) {
                    wrong.push(format!("{what}: {made:?}, not {want}"));
                }
                wrong.extend(readback::differences(&what, &c, &got));
                std::fs::remove_file(&new).unwrap();
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An ext4 with `uninit_bg` and no `metadata_csum` (e2fsprogs 1.42's defaults:
/// RHEL 7, Ubuntu 16.04) keeps it: mke2fs sets it when -O names it.
#[test]
fn load_keeps_an_ext4s_uninit_bg() {
    use bko_holt::load::readback;
    if need("mke2fs").is_none() || need("tune2fs").is_none() {
        return;
    }
    let dir = TempDir::new("rt-load-uninit-bg");
    let src = image(&dir, "src", 256);
    run(
        "mke2fs",
        &[
            "-q",
            "-F",
            "-t",
            "ext4",
            "-O",
            "none,has_journal,ext_attr,resize_inode,dir_index,filetype,extent,64bit,flex_bg,sparse_super,large_file,huge_file,uninit_bg,dir_nlink,extra_isize",
            s(&src),
        ],
    );
    let want = probe::content_json(&probe_file(&src));
    let has = |c: &Value| {
        strs(c.get("features").unwrap())
            .iter()
            .any(|f| f == "uninit_bg")
    };
    assert!(has(&want), "{want:?}");
    let new = format_as_load(&dir, "new", 256, &want).unwrap();
    let got = probe::content_json(&probe_file(&new));
    assert!(
        has(&got),
        "made without uninit_bg, and the read-back reports {:?}: {:?}",
        readback::differences("new", &want, &got),
        got.get("features")
    );
}

/// `tune2fs -e remount-ro` or `-e panic` (in the superblock alone, not in
/// fstab) holds on the restored filesystem.
#[test]
fn load_keeps_an_ext4s_errors_behaviour() {
    if need("mke2fs").is_none() || need("tune2fs").is_none() {
        return;
    }
    let dir = TempDir::new("rt-load-errors");
    let mut wrong = Vec::new();
    for behaviour in ["remount-ro", "panic"] {
        let src = image(&dir, &format!("src-{behaviour}"), 64);
        run("mke2fs", &["-q", "-F", "-t", "ext4", s(&src)]);
        run("tune2fs", &["-e", behaviour, s(&src)]);
        let want = probe::content_json(&probe_file(&src));
        assert_eq!(
            want.get("errors_behavior").and_then(Value::as_str),
            Some(behaviour)
        );
        let new = format_as_load(&dir, &format!("new-{behaviour}"), 64, &want).unwrap();
        let got = probe::content_json(&probe_file(&new));
        let got = got.get("errors_behavior").and_then(Value::as_str);
        if got != Some(behaviour) {
            wrong.push(format!(
                "the source's errors={behaviour} came back as {got:?}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// r2fields-7: a V4 XFS without projid32bit (RHEL 6's mkfs.xfs made them:
/// no crc, 16-bit project IDs), and one with ASCII case-insensitive names,
/// V4 or V5, come back as they were: load's mkfs.xfs makes each, its
/// read-back finds no difference, and xfs_db says the same.
#[test]
fn load_keeps_a_v4_xfs_without_projid32bit_and_ascii_ci() {
    use bko_holt::load::readback;
    if need("mkfs.xfs").is_none() || need("xfs_db").is_none() {
        return;
    }
    let dir = TempDir::new("rt-load-xfs-v4");
    let cases: &[(&[&str], bool, bool)] = &[
        // (mkfs.xfs's options, projid32bit, asciici)
        (&["-m", "crc=0", "-i", "projid32bit=0"], false, false),
        (
            &["-m", "crc=0", "-i", "projid32bit=0", "-n", "version=ci"],
            false,
            true,
        ),
        (&["-n", "version=ci"], true, true),
    ];
    let mut wrong = Vec::new();
    for (i, (opts, projid32bit, ci)) in cases.iter().enumerate() {
        // 512 MiB (sparse): mkfs.xfs makes none under 300.
        let src = image(&dir, &format!("src{i}"), 512);
        let mut args = vec!["-q", "-f"];
        args.extend_from_slice(opts);
        args.push(s(&src));
        run("mkfs.xfs", &args);
        let want = probe::content_json(&probe_file(&src));
        let has = |c: &Value, k: &str, f: &str| {
            c.get(k)
                .map(strs)
                .unwrap_or_default()
                .iter()
                .any(|x| x == f)
        };
        assert_eq!(
            has(&want, "features", "projid32bit"),
            *projid32bit,
            "case {i}: {want:?}"
        );
        assert_eq!(
            has(&want, "version_flags", "asciici"),
            *ci,
            "case {i}: {want:?}"
        );
        let new = match format_as_load(&dir, &format!("new{i}"), 512, &want) {
            Ok(n) => n,
            Err(e) => {
                wrong.push(format!("case {i}: {e}"));
                continue;
            }
        };
        let got = probe::content_json(&probe_file(&new));
        let d = readback::differences("new", &want, &got);
        if !d.is_empty() {
            wrong.push(format!("case {i}: {d:?}"));
        }
        for (k, f, w) in [
            ("features", "projid32bit", *projid32bit),
            ("features", "crc", has(&want, "features", "crc")),
            ("version_flags", "asciici", *ci),
        ] {
            if has(&got, k, f) != w {
                wrong.push(format!("case {i}: {f} came back {}, the source's {w}", !w));
            }
        }
        // xfs_db reads the new superblock as mkfs.xfs made the source's.
        let version = |p: &Path| {
            let out = run("xfs_db", &["-r", "-c", "version", s(p)]);
            let mut v: Vec<String> = out
                .split_once(" = ")
                .map_or("", |(_, v)| v.trim())
                .split(',')
                .map(str::to_string)
                .collect();
            v.sort();
            v
        };
        if version(&src) != version(&new) {
            wrong.push(format!(
                "case {i}: xfs_db's version {:?}, the source's {:?}",
                version(&new),
                version(&src)
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// An MBR's four entries: (boot flag, type, start LBA, sectors).
fn mbr_entries(img: &Path) -> Vec<(u8, u8, u32, u32)> {
    use std::io::Read;
    let mut b = [0u8; 512];
    std::fs::File::open(img)
        .unwrap()
        .read_exact(&mut b)
        .unwrap();
    let le = |a: &[u8]| u32::from_le_bytes(a.try_into().unwrap());
    b[446..510]
        .chunks(16)
        .map(|e| (e[0], e[4], le(&e[8..12]), le(&e[12..16])))
        .collect()
}

/// A GPT disk with a hybrid MBR (`sgdisk -h`; Boot Camp, BIOS-booted Windows
/// on GPT) gets its MBR entries back (layload.md: "Hybrid MBRs: recreated
/// from `protective_mbr.entries`"): the partition stage's own steps, run on
/// an image, leave the source's four.
#[test]
fn load_recreates_a_hybrid_mbr() {
    use std::io::{Seek, SeekFrom, Write};
    if need("sgdisk").is_none() || need("sfdisk").is_none() || need("wipefs").is_none() {
        return;
    }
    const MIB: u64 = 64;
    let dir = TempDir::new("rt-load-hybrid");
    let src = image(&dir, "src", MIB);
    run(
        "sgdisk",
        &[
            "-o",
            "-n",
            "1:2048:+10M",
            "-t",
            "1:0700",
            "-n",
            "2:0:0",
            "-t",
            "2:8300",
            s(&src),
        ],
    );
    run("sgdisk", &["-h", "1", s(&src)]);
    // The hybrid entry active, as BIOS-booted Windows needs it.
    let i = mbr_entries(&src)
        .iter()
        .position(|e| e.1 == 0x07)
        .expect("sgdisk -h made a type 07 entry");
    let mut f = std::fs::OpenOptions::new().write(true).open(&src).unwrap();
    f.seek(SeekFrom::Start(446 + 16 * i as u64)).unwrap();
    f.write_all(&[0x80]).unwrap();
    drop(f);
    let want = mbr_entries(&src);

    // The dump of that disk: its table and partitions, as dump reads them.
    let t = parttable::read_table(&FileSource::open(&src).unwrap(), 512).unwrap();
    let table = t.header_json(512, (MIB << 20) / 512);
    assert_eq!(
        table.at(&["protective_mbr", "hybrid"]),
        Some(&Value::Bool(true))
    );
    let root = json::parse(
        r#"{"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455556666",
            "block_size": 4096, "features": ["has_journal", "extent"]}"#,
    )
    .unwrap();
    let parts: Vec<String> = [(1, Value::Null), (2, root)]
        .into_iter()
        .map(|(n, content)| {
            let mut p = t.partition_json(n, 512).unwrap();
            p.put("name", format!("vda{n}"));
            p.put("content", content);
            p.build().compact()
        })
        .collect();
    let dump = format!(
        r#"{{"format": "bko-holt", "schema": 1, "privileged": true, "host": {{"hostname": "t"}},
             "os": {{"id": "debian", "version_id": "13"}}, "firmware": {{"mode": "bios"}},
             "storage": {{
               "disks": [{{"name": "vda", "kind": "disk", "size_bytes": {}, "logical_sector_size": 512,
                 "model": null, "serial": null, "wwid": null,
                 "partition_table": {}, "partitions": [{}], "content": null,
                 "boot_code": {{"kind": "grub2"}}}}],
               "md_arrays": [], "dm_devices": [], "lvm": {{"volume_groups": []}}, "btrfs": [],
               "mounts": [], "fstab": [{{"spec": "UUID=0b0e2c6e-1111-4222-8333-444455556666",
                 "file": "/", "type": "ext4", "options": "defaults", "freq": 0, "passno": 1,
                 "resolves_to": "vda2"}}]}},
             "boot": {{"loader": {{"name": "grub", "firmware": "bios", "via_shim": false}}, "efi": null,
               "grub": {{"debconf": {{"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}}},
               "kernels": {{"installed": [{{"version": "6.12.48+deb13-amd64", "running": true}}]}}}}}}"#,
        MIB << 20,
        table.compact(),
        parts.join(", ")
    );
    let b = plan_of(json::parse(&dump).unwrap());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let new = image(&dir, "new", MIB);
    for c in b.stage(bko_holt::load::Stage::Partition) {
        // A note runs nothing; udev has nothing to settle, and a new image
        // nothing to zero (dd would cut a file short where it only
        // overwrites a disk).
        if c.argv.first().is_none_or(|p| p == "udevadm")
            || c.argv.iter().any(|a| a.contains("if=/dev/zero"))
        {
            continue;
        }
        let argv: Vec<String> = c
            .argv
            .iter()
            .map(|a| a.replace("/dev/vdb", s(&new)))
            .collect();
        let args: Vec<&str> = argv[1..].iter().map(String::as_str).collect();
        match &c.stdin {
            Some(input) => run_stdin(&argv[0], &args, &input.replace("/dev/vdb", s(&new))),
            None => run(&argv[0], &args),
        };
    }
    // The GPT is back; the MBR in front of it must be the source's too.
    let n = sfdisk_json(&new)
        .at(&["partitiontable", "partitions"])
        .and_then(Value::as_array)
        .map(Vec::len);
    assert_eq!(n, Some(2), "the GPT");
    assert_eq!(
        mbr_entries(&new),
        want,
        "the MBR entries (boot, type, start, sectors), with no plan problem; notes {:?}",
        b.notes
    );
    // Byte for byte, the CHS fields sgdisk wrote included.
    assert_eq!(table_area(&new), table_area(&src), "the MBR's partition table bytes");
}

/// Whether sfdisk makes SCRIPT's table on IMG, run as the partition stage
/// runs it; else what it said.
fn sfdisk_takes(img: &Path, script: &str) -> Result<(), String> {
    use std::io::Write;
    let exe = tool("sfdisk").unwrap_or_else(|| panic!("sfdisk missing"));
    let mut child = Command::new(&exe)
        .args(["--wipe", "always", "--wipe-partitions", "always", s(img)])
        .env("PATH", PATH)
        .env("LC_ALL", "C")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).into_owned())
    }
}

/// og2 review 2026-12-23 (`sizes::past_target`): load refuses at plan time
/// the GPT ends that sfdisk refuses after the wipe, and no other: a
/// partition past the table's last usable LBA (the dump's, kept on a
/// target of the source's size, else sfdisk's own before the backup's
/// entries and header), and a last usable LBA past sfdisk's own.  Each case
/// of the corpus's arm64-grub-shim disk (vda: 131072 sectors, its last
/// usable LBA 131038, vda2 from 73728 to it) is planned (tests/common) onto
/// a target of its size or a bigger one, and the partition stage's sfdisk
/// script for it run on an image of the target's size.
#[test]
fn load_refuses_the_gpt_ends_sfdisk_refuses() {
    use bko_holt::load::commands::sfdisk_script;
    use bko_holt::load::layout::Layout;
    if need("sfdisk").is_none() {
        return;
    }
    let dump = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/arm64-grub-shim/src.json"
    ))
    .unwrap();
    // The dump with vda2 to sector END (its ext4 needs 57304 sectors: to
    // 131031 at the least), its GPT's last usable LBA LAST (null: none
    // given) and ENTRIES entries.
    let edit = |end: u64, last: &str, entries: u64| {
        let sectors = end + 1 - 73_728;
        let mut t = dump.clone();
        for (from, to) in [
            ("\"sectors\": 57311,".to_string(), format!("\"sectors\": {sectors},")),
            ("\"end_lba\": 131038,".to_string(), format!("\"end_lba\": {end},")),
            ("\"size_bytes\": 29343232,".to_string(), format!("\"size_bytes\": {},", sectors * 512)),
            ("\"last_usable_lba\": 131038,".to_string(), format!("\"last_usable_lba\": {last},")),
            ("\"entry_count\": 128,".to_string(), format!("\"entry_count\": {entries},")),
        ] {
            assert_eq!(t.matches(&from).count(), 1, "{from}");
            t = t.replace(&from, &to);
        }
        t
    };
    const MORE: u64 = 1 << 20;
    let dir = TempDir::new("rt-gpt-end");
    // (what, vda2's last sector, the last usable LBA, entries, the target's
    // bytes past the source's, whether sfdisk takes it)
    let cases: &[(&str, u64, &str, u64, u64, bool)] = &[
        ("as dumped", 131_038, "131038", 128, 0, true),
        ("as dumped, on a bigger target", 131_038, "131038", 128, MORE, true),
        ("a sector past the last usable LBA", 131_039, "131038", 128, 0, false),
        ("a sector past it, on a bigger target", 131_039, "131038", 128, MORE, true),
        ("to the source's last sector, on a target a sector bigger", 131_071, "131038", 128, 512, false),
        ("to the source's last sector, on a bigger target", 131_071, "131038", 128, MORE, true),
        ("a longer tail, to its last usable LBA", 131_034, "131034", 128, 0, true),
        ("a longer tail, a sector past it", 131_035, "131034", 128, 0, false),
        ("a longer tail, a sector past it, on a bigger target", 131_035, "131034", 128, MORE, true),
        ("none given, to sfdisk's own", 131_038, "null", 128, 0, true),
        ("none given, a sector past sfdisk's own", 131_039, "null", 128, 0, false),
        ("a last usable LBA past sfdisk's own", 131_038, "131039", 128, 0, false),
        ("a last usable LBA past sfdisk's own, on a bigger target", 131_038, "131039", 128, MORE, true),
        ("4 entries, to their last usable LBA", 131_069, "131069", 4, 0, true),
        ("4 entries, none given, a sector past sfdisk's own", 131_070, "null", 4, 0, false),
    ];
    for &(what, end, last, entries, grow, takes) in cases {
        let text = edit(end, last, entries);
        let p = common::plan_onto(&text, &|_, s| s + grow, &[]).unwrap();
        let refused: Vec<&str> = p
            .out
            .lines()
            .chain(p.err.lines())
            .filter(|l| l.contains("sfdisk makes no such"))
            .collect();
        let l = Layout::from_json(json::parse(&text).unwrap()).unwrap();
        let d = &l.disks[0];
        let script = sfdisk_script(d, "sdq", (grow > 0).then_some(d.size_bytes + grow)).unwrap();
        let made = sfdisk_takes(&image_bytes(&dir, "vda", d.size_bytes + grow), &script);
        assert_eq!(made.is_ok(), takes, "{what}: sfdisk {made:?}\n{script}");
        assert_eq!(refused.is_empty(), takes, "{what}: load said {refused:?}\n{script}");
        assert_eq!(p.code, if takes { 0 } else { 4 }, "{what}:\n{}{}", p.out, p.err);
    }
}

/// Bytes 446..510 of IMG's first sector: its MBR's four entries.
fn table_area(img: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut b = [0u8; 512];
    std::fs::File::open(img)
        .unwrap()
        .read_exact(&mut b)
        .unwrap();
    b[446..510].to_vec()
}
