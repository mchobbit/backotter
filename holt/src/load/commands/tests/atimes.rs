//! Tests of commands/atimes.rs.

use crate::load::commands::atimes::{atimes_cmd_in, atimes_list, atimes_script};
use crate::load::shell_quote;

/// The atimes' listing names the directories find won't come to (an
/// openSUSE root's mount points in /.snapshots/1/snapshot), in every list of
/// it alike, so that the boot stage's `comm` sees one whose atime moved;
/// with none it's as it was.  Run for real: the slot is pruned here, as a
/// loop can't be made without root.
#[test]
#[cfg(target_os = "linux")]
fn atimes_list_names_the_dirs_find_leaves_out() {
    let t = crate::testutil::Tree::new("atimes-dirs");
    let root = t.root().to_string_lossy().into_owned();
    let slot = format!("{root}/.snapshots/1/snapshot");
    std::fs::create_dir_all(format!("{slot}/home")).unwrap();
    std::fs::create_dir_all(format!("{slot}/a b")).unwrap();
    std::fs::create_dir_all(format!("{root}/etc")).unwrap();
    let dirs = [format!("{slot}/a b"), format!("{slot}/home")];
    let list = |dirs: &[String]| -> Vec<String> {
        let cmd = atimes_list(&root, std::slice::from_ref(&slot), dirs, None);
        let o = std::process::Command::new("sh")
            .args(["-c", &cmd])
            .output()
            .unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{cmd}: {o:?}");
        o.stdout
            .split(|&b| b == 0)
            .filter(|e| !e.is_empty())
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect()
    };
    let names = |l: &[String]| -> Vec<String> {
        let mut n: Vec<String> = l
            .iter()
            .map(|e| e.split_once('\t').unwrap().1[root.len()..].to_string())
            .collect();
        n.sort();
        n
    };
    assert_eq!(
        names(&list(&[])),
        ["", "/.snapshots", "/.snapshots/1", "/etc"]
    );
    let l = list(&dirs);
    assert_eq!(
        names(&l),
        [
            "",
            "/.snapshots",
            "/.snapshots/1",
            "/.snapshots/1/snapshot/a b",
            "/.snapshots/1/snapshot/home",
            "/etc"
        ]
    );
    let mut sorted = l.clone();
    sorted.sort();
    assert_eq!(l, sorted, "comm needs one sorted list");
    for what in ["before", "if-missing", "restore"] {
        let with = atimes_cmd_in(
            "/t",
            what,
            &[],
            &["/t/.snapshots/1/snapshot/home".into()],
            None,
        );
        assert!(
            with.contains(
                "; find /t/.snapshots/1/snapshot/home -maxdepth 0 -printf '%A@\\t%p\\0'; }"
            ) && with.contains(" | LC_ALL=C sort -z"),
            "{with}"
        );
        assert!(!atimes_cmd_in("/t", what, &[], &[], None).contains("-maxdepth 0 -printf '%A@"));
    }
}

/// The atimes lists' round trip, run for real (`atimes_script`, bash, a run
/// directory of the test's own, a stand-in for atimes-back that keeps what
/// it reads): "before" keeps one sorted list, gzipped, and no `.part`;
/// "if-missing" leaves it as it is; "restore" hands on the before record of
/// the path whose atime moved and not of the one that didn't.  A list cut
/// short fails "restore"; a `sort` that fails part-way fails "before" and
/// leaves no list; an after list that comes out empty sends every record
/// (each set to what it was).
#[test]
#[cfg(target_os = "linux")]
fn atimes_round_trip_compressed() {
    use std::process::{Command, Output};
    let t = crate::testutil::Tree::new("atimes-gz");
    t.file("/etc/x", "x")
        .file("/etc/y", "y")
        .file("/run/z", "z");
    let root = t.root().to_string_lossy().into_owned();
    let d = crate::testutil::TempDir::new("atimes-gz-run");
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();
    let (run, out) = (p("run"), p("out"));
    let b = format!("{run}/atimes.before.gz");
    let part = format!("{b}.part");
    let exe = p("back");
    let script = |path: &str, body: &str| {
        std::fs::write(path, format!("#!/bin/sh\n{body}\n")).unwrap();
        crate::testutil::executable(path);
    };
    script(&exe, &format!("cat > {}", shell_quote(&out)));
    std::fs::create_dir(p("bad")).unwrap();
    std::fs::create_dir(p("none")).unwrap();
    script(&p("bad/sort"), "printf 'cut short\\0'; exit 1");
    script(&p("none/sort"), "cat > /dev/null");
    let sh = |what: &str, stub: Option<&str>| -> Output {
        let s = atimes_script(&run, &exe, &root, what, &[], &[], None);
        let mut c = Command::new("bash");
        c.args(["-c", &s]);
        if let Some(dir) = stub {
            c.env(
                "PATH",
                format!("{}:{}", p(dir), std::env::var("PATH").unwrap()),
            );
        }
        c.output().unwrap()
    };
    let records = |bytes: &[u8]| -> Vec<String> {
        bytes
            .split(|&c| c == 0)
            .filter(|e| !e.is_empty())
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect()
    };
    let unzipped = || {
        let o = Command::new("gzip").args(["-dc", &b]).output().unwrap();
        assert!(o.status.success(), "{o:?}");
        records(&o.stdout)
    };
    let touch = |when: &str, f: &str| {
        let s = Command::new("touch")
            .args(["-a", "-d", when, &t.p(f).to_string_lossy()])
            .status()
            .unwrap();
        assert!(s.success());
    };
    let rec = |l: &[String], f: &str| -> Option<String> {
        let path = t.p(f).to_string_lossy().into_owned();
        l.iter()
            .find(|e| e.ends_with(&format!("\t{path}")))
            .cloned()
    };
    touch("@1000000000", "/etc/x");
    touch("@1000000000", "/etc/y");

    let o = sh("before", None);
    assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
    assert!(!std::path::Path::new(&part).exists());
    let before = unzipped();
    let mut sorted = before.clone();
    sorted.sort();
    assert_eq!(before, sorted, "comm needs one sorted list");
    assert!(
        rec(&before, "/etc/x").is_some() && rec(&before, "/etc/y").is_some(),
        "{before:?}"
    );
    assert!(!before.iter().any(|e| e.contains("/run/z")), "{before:?}");

    touch("@2000000000", "/etc/x");
    let meta = |f: &str| std::fs::metadata(f).unwrap().modified().unwrap();
    let (bytes, when) = (std::fs::read(&b).unwrap(), meta(&b));
    let o = sh("if-missing", None);
    assert!(o.status.success(), "{o:?}");
    assert_eq!(
        (std::fs::read(&b).unwrap(), meta(&b)),
        (bytes.clone(), when)
    );

    let o = sh("restore", None);
    assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
    let back = records(&std::fs::read(&out).unwrap());
    assert!(back.contains(&rec(&before, "/etc/x").unwrap()), "{back:?}");
    assert!(rec(&back, "/etc/y").is_none(), "{back:?}");
    // Each a before record: the main list's, or T/run's (F4: listed apart).
    let o = Command::new("gzip")
        .args(["-dc", &format!("{run}/atimes.before.run.gz")])
        .output()
        .unwrap();
    let apart = records(&o.stdout);
    assert!(
        back.iter().all(|e| before.contains(e) || apart.contains(e)),
        "{back:?}"
    );

    // Cut short: gzip finds it so, and the step fails.
    std::fs::write(&b, &bytes[..bytes.len() / 2]).unwrap();
    assert!(!sh("restore", None).status.success());
    // A sort that fails part-way: no list, and no part of one.
    let o = sh("before", Some("bad"));
    assert!(!o.status.success(), "{o:?}");
    assert!(!std::path::Path::new(&b).exists() && !std::path::Path::new(&part).exists());
    // "if-missing" makes it again; an after list that comes out empty
    // sends every record.
    assert!(sh("if-missing", None).status.success());
    let before = unzipped();
    // T/run's own list (F4): the tree's /run, listed apart, sent too (first:
    // "restore" lists the apart ones before the main one).
    let o = Command::new("gzip")
        .args(["-dc", &format!("{run}/atimes.before.run.gz")])
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}");
    let run_list = records(&o.stdout);
    assert!(rec(&run_list, "/run/z").is_some(), "{run_list:?}");
    std::fs::remove_file(&out).unwrap();
    assert!(sh("restore", Some("none")).status.success());
    assert_eq!(
        records(&std::fs::read(&out).unwrap()),
        [run_list, before].concat()
    );
}

/// F4 (docs/design/stick-stacks.md): the restored T/dev and T/run (Debian's
/// dev/fd and dev/std* symlinks, run/shm under the devtmpfs and tmpfs a
/// running system mounts there) get their atimes back as the other paths
/// do, run for real through atimes-back's calls (`atimesback::one`, Real):
/// "before" lists each apart, sorted and gzipped; "restore" sends the
/// before record of each that moved, a symlink's own atime, and nothing of
/// one that didn't, nor of T/proc and T/sys (left out as they were).  The
/// main list is as it was: nothing of T/dev or T/run in it.
#[test]
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn atimes_dev_and_run_put_back() {
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;
    let t = crate::testutil::Tree::new("atimes-devrun");
    t.file("/etc/x", "x")
        .symlink("/dev/fd", "/proc/self/fd")
        .symlink("/dev/stdin", "/proc/self/fd/0")
        .symlink("/dev/stdout", "/proc/self/fd/1")
        .symlink("/run/shm", "/dev/shm")
        .file("/run/lock/f", "f")
        .file("/proc/p", "p")
        .file("/sys/s", "s");
    let root = t.root().to_string_lossy().into_owned();
    let d = crate::testutil::TempDir::new("atimes-devrun-run");
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();
    let (run, out, exe) = (p("run"), p("out"), p("back"));
    std::fs::write(&exe, format!("#!/bin/sh\ncat > {}\n", shell_quote(&out))).unwrap();
    crate::testutil::executable(&exe);
    let sh = |what: &str| {
        let s = atimes_script(&run, &exe, &root, what, &[], &[], None);
        let o = Command::new("bash").args(["-c", &s]).output().unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{what}: {o:?}");
    };
    let touch = |when: &str, f: &str| {
        let s = Command::new("touch")
            .args(["-h", "-a", "-d", when, &t.p(f).to_string_lossy()])
            .status()
            .unwrap();
        assert!(s.success());
    };
    let atime = |f: &str| std::fs::symlink_metadata(t.p(f)).unwrap().atime();
    let files = [
        "/etc/x",
        "/dev/fd",
        "/dev/stdin",
        "/dev/stdout",
        "/run/shm",
        "/run/lock/f",
        "/proc/p",
        "/sys/s",
    ];
    for f in files {
        touch("@1000000000", f);
    }
    sh("before");
    let gz = |name: &str| -> Vec<String> {
        let o = Command::new("gzip")
            .args(["-dc", &format!("{run}/{name}")])
            .output()
            .unwrap();
        assert!(o.status.success(), "{name}: {o:?}");
        o.stdout
            .split(|&c| c == 0)
            .filter(|e| !e.is_empty())
            .map(|e| String::from_utf8_lossy(e).into_owned())
            .collect()
    };
    let names = |l: &[String]| -> Vec<String> {
        l.iter()
            .map(|e| e.split_once('\t').unwrap().1[root.len()..].to_string())
            .collect()
    };
    let main = names(&gz("atimes.before.gz"));
    assert!(main.contains(&"/etc/x".to_string()), "{main:?}");
    assert!(
        !main.iter().any(|n| ["/dev", "/run", "/proc/", "/sys/"]
            .iter()
            .any(|d| n.starts_with(d))),
        "{main:?}"
    );
    let (dev, runl) = (gz("atimes.before.dev.gz"), gz("atimes.before.run.gz"));
    let mut sorted = dev.clone();
    sorted.sort();
    assert_eq!(dev, sorted, "comm needs one sorted list");
    let mut dn = names(&dev);
    dn.sort();
    assert_eq!(
        dn,
        ["/dev", "/dev/fd", "/dev/stdin", "/dev/stdout"].map(String::from)
    );
    let mut rn = names(&runl);
    rn.sort();
    assert_eq!(
        rn,
        ["/run", "/run/lock", "/run/lock/f", "/run/shm"].map(String::from)
    );

    // What reads the tree after the restore stage (the stick's check of the
    // restored files reads every link) moves them.
    for f in files {
        if f != "/dev/stdin" {
            touch("@2000000000", f);
        }
    }
    sh("restore");
    let sent: Vec<Vec<u8>> = std::fs::read(&out)
        .unwrap()
        .split(|&c| c == 0)
        .filter(|e| !e.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    let sent_names: Vec<String> = sent
        .iter()
        .map(|e| String::from_utf8_lossy(e).split_once('\t').unwrap().1[root.len()..].to_string())
        .collect();
    for f in [
        "/etc/x",
        "/dev/fd",
        "/dev/stdout",
        "/run/shm",
        "/run/lock/f",
    ] {
        assert!(sent_names.contains(&f.to_string()), "{f}: {sent_names:?}");
    }
    for f in ["/dev/stdin", "/proc/p", "/sys/s"] {
        assert!(!sent_names.contains(&f.to_string()), "{f}: {sent_names:?}");
    }
    let mut tally = crate::load::atimesback::Tally::default();
    for r in &sent {
        crate::load::atimesback::one(r, &mut crate::load::atimesback::Real, &mut tally);
    }
    assert!(tally.failed.is_empty(), "{:?}", tally.failed);
    for f in [
        "/etc/x",
        "/dev/fd",
        "/dev/stdin",
        "/dev/stdout",
        "/run/shm",
        "/run/lock/f",
    ] {
        assert_eq!(atime(f), 1_000_000_000, "{f}");
    }
    for f in ["/proc/p", "/sys/s"] {
        assert_eq!(atime(f), 2_000_000_000, "{f}");
    }
    // Their links are as they were: a symlink's own atime, not its target's.
    assert_eq!(
        std::fs::read_link(t.p("/run/shm")).unwrap(),
        std::path::Path::new("/dev/shm")
    );
}

/// F4's limits, with real mounts (a user and mount namespace of the test's
/// own: `unshare -rm`; skipped where the system allows none): a mount
/// below T/run when "before" lists it (load's tree ESPs at run/bko-esp) is
/// neither listed nor gone into, its mount point's own record left out too;
/// a mount over T/dev when "restore" runs (the chroot's bind of the rescue
/// system's /dev) gets nothing of T/dev's list, and isn't listed; T/run's
/// list, made from T's own file system, still is put back.  With RUN_KEEP,
/// T/run is the main listing's as it was, and only T/dev is apart.
#[test]
#[cfg(target_os = "linux")]
fn atimes_apart_never_through_a_mount() {
    use std::process::Command;
    if !Command::new("unshare")
        .args(["-rm", "true"])
        .status()
        .is_ok_and(|s| s.success())
    {
        crate::skip::skip("no user namespace (unshare -rm)");
        return;
    }
    let t = crate::testutil::Tree::new("atimes-mnt");
    t.file("/etc/x", "x")
        .symlink("/dev/fd", "/proc/self/fd")
        .symlink("/run/shm", "/dev/shm")
        .dir("/run/bko-esp/e");
    let root = t.root().to_string_lossy().into_owned();
    let d = crate::testutil::TempDir::new("atimes-mnt-run");
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();
    let (run, out, exe) = (p("run"), p("out"), p("back"));
    std::fs::write(&exe, format!("#!/bin/sh\ncat > {}\n", shell_quote(&out))).unwrap();
    crate::testutil::executable(&exe);
    // WHAT's script, run after MOUNT (a tmpfs at a path of T, with a file in
    // it), in a namespace of its own: the mount is gone when it ends.
    // Its stderr.
    let sh = |what: &str, mount: &str| -> String {
        let s = atimes_script(&run, &exe, &root, what, &[], &[], None);
        let m = shell_quote(&t.p(mount).to_string_lossy());
        let full = format!("mount -t tmpfs bko-test {m} && : > {m}/inside && {{ {s}; }}");
        let o = Command::new("unshare")
            .args(["-rm", "bash", "-c", &full])
            .output()
            .unwrap();
        assert!(o.status.success(), "{what}: {o:?}");
        String::from_utf8_lossy(&o.stderr).into_owned()
    };
    // NAME's paths, sorted.
    let gz = |name: &str| -> Vec<String> {
        let o = Command::new("gzip")
            .args(["-dc", &format!("{run}/{name}")])
            .output()
            .unwrap();
        assert!(o.status.success(), "{name}: {o:?}");
        let mut v: Vec<String> = o
            .stdout
            .split(|&c| c == 0)
            .filter(|e| !e.is_empty())
            .map(|e| {
                String::from_utf8_lossy(e).split_once('\t').unwrap().1[root.len()..].to_string()
            })
            .collect();
        v.sort();
        v
    };
    assert_eq!(sh("before", "/run/bko-esp/e"), "");
    assert_eq!(
        gz("atimes.before.run.gz"),
        ["/run", "/run/bko-esp", "/run/shm"].map(String::from)
    );
    assert_eq!(
        gz("atimes.before.dev.gz"),
        ["/dev", "/dev/fd"].map(String::from)
    );
    for f in ["/dev/fd", "/run/shm"] {
        let s = Command::new("touch")
            .args(["-h", "-a", "-d", "@2000000000", &t.p(f).to_string_lossy()])
            .status()
            .unwrap();
        assert!(s.success());
    }
    // The mount over T/dev is said, one line naming it.
    let err = sh("restore", "/dev");
    assert_eq!(
        err,
        format!(
            "atimes: {root}/dev: its atimes not put back: it is not on the restored file system now\n"
        )
    );
    let sent: Vec<String> = std::fs::read(&out)
        .unwrap()
        .split(|&c| c == 0)
        .filter(|e| !e.is_empty())
        .map(|e| String::from_utf8_lossy(e).split_once('\t').unwrap().1[root.len()..].to_string())
        .collect();
    assert!(sent.contains(&"/run/shm".to_string()), "{sent:?}");
    assert!(!sent.iter().any(|n| n.starts_with("/dev")), "{sent:?}");

    // Not mounted over: nothing said.
    let s = atimes_script(&run, &exe, &root, "restore", &[], &[], None);
    let o = Command::new("bash").args(["-c", &s]).output().unwrap();
    assert!(o.status.success() && o.stderr.is_empty(), "{o:?}");
}

/// F4 with `RUN_KEEP` (Ubuntu Core's run/mnt, Tiny Hat's run/tinyhat, Puppy's
/// run/puppy, EasyOS's run/easyos): the main list has T/run itself and the
/// kept directory, as it had; the rest of T/run is listed apart, none of it
/// twice, and its atimes come back as without RUN_KEEP's, through
/// atimes-back's calls; T/run's own too, though T/run's apart listing reads
/// it after "before" recorded it.
///
/// The tree is `Tree::hidden`: another reader of its directories meanwhile
/// (the du -sk that HoltTest2's gate:holt runs over its RAM directory every
/// 0.2 s) moved T/run's and T/run/other's atimes as a read of the script's
/// own would (relatime: the 1000000000 set is older than their ctime), and
/// "before" recorded the read's time.
#[test]
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn atimes_run_keep_lists_the_rest_apart() {
    use std::os::unix::fs::MetadataExt;
    use std::process::Command;
    let t = crate::testutil::Tree::hidden("atimes-keep");
    t.file("/run/mnt/data/f", "f")
        .symlink("/run/shm", "/dev/shm")
        .file("/run/other/x", "x")
        .symlink("/dev/fd", "/proc/self/fd");
    let root = t.root().to_string_lossy().into_owned();
    let d = crate::testutil::TempDir::new("atimes-keep-run");
    let p = |n: &str| d.path().join(n).to_string_lossy().into_owned();
    let (run, out, exe) = (p("run"), p("out"), p("back"));
    std::fs::write(&exe, format!("#!/bin/sh\ncat > {}\n", shell_quote(&out))).unwrap();
    crate::testutil::executable(&exe);
    let sh = |what: &str| {
        let s = atimes_script(&run, &exe, &root, what, &[], &[], Some("mnt"));
        let o = Command::new("bash").args(["-c", &s]).output().unwrap();
        assert!(o.status.success() && o.stderr.is_empty(), "{what}: {o:?}");
    };
    let touch = |when: &str, f: &str| {
        let s = Command::new("touch")
            .args(["-h", "-a", "-d", when, &t.p(f).to_string_lossy()])
            .status()
            .unwrap();
        assert!(s.success());
    };
    let atime = |f: &str| std::fs::symlink_metadata(t.p(f)).unwrap().atime();
    let all = [
        "/run",
        "/run/mnt/data/f",
        "/run/shm",
        "/run/other",
        "/run/other/x",
        "/dev/fd",
    ];
    for f in all {
        touch("@1000000000", f);
    }
    sh("before");
    let gz = |name: &str| -> Vec<String> {
        let o = Command::new("gzip")
            .args(["-dc", &format!("{run}/{name}")])
            .output()
            .unwrap();
        assert!(o.status.success(), "{name}: {o:?}");
        let mut v: Vec<String> = o
            .stdout
            .split(|&c| c == 0)
            .filter(|e| !e.is_empty())
            .map(|e| {
                String::from_utf8_lossy(e).split_once('\t').unwrap().1[root.len()..].to_string()
            })
            .collect();
        v.sort();
        v
    };
    let main = gz("atimes.before.gz");
    for f in ["/run", "/run/mnt", "/run/mnt/data", "/run/mnt/data/f"] {
        assert!(main.contains(&f.to_string()), "{f}: {main:?}");
    }
    assert!(
        !main
            .iter()
            .any(|n| n.starts_with("/run/shm") || n.starts_with("/run/other")),
        "{main:?}"
    );
    assert_eq!(
        gz("atimes.before.run.gz"),
        ["/run/other", "/run/other/x", "/run/shm"].map(String::from)
    );
    assert_eq!(
        gz("atimes.before.dev.gz"),
        ["/dev", "/dev/fd"].map(String::from)
    );
    // T/run as "before" recorded it: what the restore set, not a read's.
    let rec = std::process::Command::new("bash")
        .args([
            "-c",
            &format!(
                "gzip -dc {}/atimes.before.gz | tr '\\0' '\\n' | grep -x '[^\t]*\t{root}/run'",
                shell_quote(&run)
            ),
        ])
        .output()
        .unwrap();
    let rec = String::from_utf8_lossy(&rec.stdout);
    assert_eq!(
        rec.trim_end(),
        format!("1000000000.0000000000\t{root}/run"),
        "T/run's record"
    );
    for f in all {
        touch("@2000000000", f);
    }
    sh("restore");
    let sent: Vec<Vec<u8>> = std::fs::read(&out)
        .unwrap()
        .split(|&c| c == 0)
        .filter(|e| !e.is_empty())
        .map(<[u8]>::to_vec)
        .collect();
    let mut tally = crate::load::atimesback::Tally::default();
    for r in &sent {
        crate::load::atimesback::one(r, &mut crate::load::atimesback::Real, &mut tally);
    }
    assert!(tally.failed.is_empty(), "{:?}", tally.failed);
    for f in all {
        assert_eq!(atime(f), 1_000_000_000, "{f}");
    }
}
