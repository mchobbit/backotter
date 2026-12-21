//! The boot stage's GELI setkey step and ZFS key file check
//! (docs/design/geli-zfs-key-link.md) as the corpus's golden plans have
//! them (freebsd15-geli-ufs, void-zbm-enc), run by sh against a restored
//! tree with this build's own `bko-holt key-path` (`BKO_HOLT`, as exec gives
//! a key step): a key file behind a link is read inside the tree, as the
//! restored system reads it, never through the rescue system's root; one
//! `key-path` refuses fails the step before setkey (or the compare), saying
//! so.  geli is a fake that logs its words.

use bko_holt::json::Value;
use bko_holt::testutil::TempDir;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;

const T: &str = "/mnt/bko-target";

/// GUEST's golden plan.json: the boot stage's command whose `sh -c`
/// script has NEEDLE.
fn boot_script(guest: &str, needle: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/corpus")
        .join(guest)
        .join("plan.json");
    let v = bko_holt::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
    let stages = v.get("stages").and_then(Value::as_array).unwrap();
    let boot = stages
        .iter()
        .find(|s| s.get("name").and_then(Value::as_str) == Some("boot"))
        .unwrap();
    boot.get("commands")
        .and_then(Value::as_array)
        .unwrap()
        .iter()
        .filter_map(|c| c.get("argv").and_then(Value::as_array))
        .filter_map(|a| a.get(2).and_then(Value::as_str))
        .find(|s| s.contains(needle))
        .unwrap_or_else(|| panic!("{guest}: no boot step with {needle}"))
        .to_string()
}

struct Run {
    code: Option<i32>,
    err: String,
    geli: String,
}

/// SCRIPT run by sh with T read as TREE, BKO_HOLT as HOLT, the fake geli
/// first on PATH (logging to LOG).
fn run(script: &str, tree: &Path, holt: &str, bin: &Path, log: &Path) -> Run {
    let _ = std::fs::remove_file(log);
    let o = Command::new("/bin/sh")
        .args(["-c", &script.replace(T, &tree.display().to_string())])
        .env("BKO_HOLT", holt)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .unwrap();
    Run {
        code: o.status.code(),
        err: String::from_utf8_lossy(&o.stderr).into_owned(),
        geli: std::fs::read_to_string(log).unwrap_or_default(),
    }
}

fn file(tree: &Path, rel: &str, data: &str) -> PathBuf {
    let p = tree.join(rel.trim_start_matches('/'));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(&p, data).unwrap();
    p
}

fn link(tree: &Path, rel: &str, to: &str) {
    let p = tree.join(rel.trim_start_matches('/'));
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&p);
    symlink(to, p).unwrap();
}

/// A fresh restored tree, its /dev and /run empty directories as the
/// restore leaves them before they are bound.
fn tree(d: &TempDir, name: &str) -> PathBuf {
    let t = d.path().join(name);
    for x in ["dev", "run", "etc"] {
        std::fs::create_dir_all(t.join(x)).unwrap();
    }
    t
}

fn holt() -> String {
    std::env::var("BKO_HOLT_BIN").unwrap_or_else(|_| env!("CARGO_BIN_EXE_bko-holt").to_string())
}

#[test]
fn geli_setkey_reads_key_files_inside_the_target() {
    let d = TempDir::new("key-path-geli");
    let bin = d.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = d.path().join("geli.log");
    std::fs::write(bin.join("geli"), format!("#!/bin/sh\necho \"geli $*\" >> {}\n", log.display())).unwrap();
    std::fs::set_permissions(bin.join("geli"), std::fs::Permissions::from_mode(0o755)).unwrap();
    let script = boot_script("freebsd15-geli-ufs", "geli setkey");
    let k = "/etc/geli/keyfile1.key";
    let holt = holt();
    let ok = |t: &Path, at: &str| {
        let r = run(&script, t, &holt, &bin, &log);
        assert_eq!(r.code, Some(0), "{}", r.err);
        assert_eq!(
            r.geli,
            format!("geli setkey -n 0 -K {}{at} -P /dev/sdqp4\n", t.display())
        );
    };
    // A plain key file: itself, as before.
    let t = tree(&d, "plain");
    file(&t, k, "k");
    ok(&t, k);
    // bsdinstall's relative /etc/geli -> boot pool (the /boot ->
    // bootpool/boot shape): followed inside the target.
    let t = tree(&d, "relative");
    file(&t, "/bootpool/geli/keyfile1.key", "k");
    link(&t, "/etc/geli", "../bootpool/geli");
    ok(&t, "/bootpool/geli/keyfile1.key");
    // An absolute link: from the target's root, not the rescue system's.
    let t = tree(&d, "absolute");
    file(&t, "/root/k", "k");
    link(&t, k, "/root/k");
    ok(&t, "/root/k");
    // `..` past /: stays at the target's root.
    let t = tree(&d, "dotdot");
    file(&t, "/root/k", "k");
    link(&t, k, "../../../../../../root/k");
    ok(&t, "/root/k");
    // Refused: no setkey, the step fails saying so; 3 with no link, 4 with.
    let refused = |t: &Path, code: i32, go_on: &str| {
        let r = run(&script, t, &holt, &bin, &log);
        assert_eq!((r.code, r.geli.as_str()), (Some(code), ""), "{}", r.err);
        assert!(
            r.err.contains("vtbd0p4: GELI key slot 0 not set: bko-holt key-path refused the restored key file /etc/geli/keyfile1.key (above). Nothing was changed")
                && r.err.contains(go_on),
            "{}",
            r.err
        );
    };
    let t = tree(&d, "missing");
    refused(&t, 3, "To go on, put /etc/geli/keyfile1.key back");
    let link_go_on = "or start again from the format stage with --key-file vtbd0p4=FILE";
    refused(&t, 3, link_go_on);
    let t = tree(&d, "dev");
    link(&t, k, "/dev/da1");
    refused(&t, 4, link_go_on);
    let t = tree(&d, "run");
    file(&t, "/run/k", "a /run the restored boot's won't have");
    link(&t, k, "/run/k");
    refused(&t, 4, link_go_on);
    let t = tree(&d, "loop");
    link(&t, k, "keyfile1.key");
    refused(&t, 4, link_go_on);
    let t = tree(&d, "dangling");
    link(&t, k, "/root/gone");
    refused(&t, 4, link_go_on);
    // No bko-holt: that, with its status, and no setkey.
    let t = tree(&d, "nobin");
    file(&t, k, "k");
    let r = run(&script, &t, "/nonexistent/bko-holt", &bin, &log);
    assert_eq!((r.code, r.geli.as_str()), (Some(127), ""), "{}", r.err);
    assert!(r.err.contains("could not be run, so GELI key slot 0 was not set and nothing was changed; exit status 127"), "{}", r.err);
}

#[test]
fn zfs_key_file_check_reads_the_key_file_inside_the_target() {
    let d = TempDir::new("key-path-zfs");
    let bin = d.path().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let log = d.path().join("unused.log");
    let given = file(d.path(), "/given/zroot", "SomeKeyphrase\n");
    let script = boot_script("void-zbm-enc", "key-path").replace(
        "/srv/bko-keys/zroot",
        &given.display().to_string(),
    );
    let k = "/etc/zfs/keyfile1.key";
    let holt = holt();
    let check = |t: &Path| run(&script, t, &holt, &bin, &log);
    // Plain, and behind an absolute link and a `..` past /: the same key
    // inside the target passes, the rescue system's root never read.
    let t = tree(&d, "plain");
    file(&t, k, "SomeKeyphrase");
    let r = check(&t);
    assert_eq!(r.code, Some(0), "{}", r.err);
    for (name, to) in [("absolute", "/root/zroot.key"), ("dotdot", "../../../../root/zroot.key")] {
        let t = tree(&d, name);
        file(&t, "/root/zroot.key", "SomeKeyphrase");
        link(&t, k, to);
        let r = check(&t);
        assert_eq!(r.code, Some(0), "{name}: {}", r.err);
        // A different key where the link leads: the compare fails.
        file(&t, "/root/zroot.key", "OtherKeyphrase");
        let r = check(&t);
        assert_eq!(r.code, Some(1), "{name}: {}", r.err);
        assert!(r.err.contains("is not the key --key-file zroot="), "{}", r.err);
    }
    // Refused: the step fails before the compare, saying so.
    for (name, to, code) in [("dev", Some("/dev/zkey"), 4), ("loop", Some("keyfile1.key"), 4), ("missing", None, 3)] {
        let t = tree(&d, name);
        if let Some(to) = to {
            link(&t, k, to);
        }
        let r = check(&t);
        assert_eq!(r.code, Some(code), "{name}: {}", r.err);
        assert!(
            r.err.contains("ZFS encryption root zroot: bko-holt key-path refused the restored key file /etc/zfs/keyfile1.key (above)")
                && !r.err.contains("is not the key"),
            "{name}: {}",
            r.err
        );
    }
    let t = tree(&d, "nobin");
    file(&t, k, "SomeKeyphrase");
    let r = run(&script, &t, "/nonexistent/bko-holt", &bin, &log);
    assert_eq!(r.code, Some(127), "{}", r.err);
    assert!(r.err.contains("could not be run, so the restored key file /etc/zfs/keyfile1.key was not checked; exit status 127"), "{}", r.err);
}
