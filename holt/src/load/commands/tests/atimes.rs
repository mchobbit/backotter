//! Tests of commands/atimes.rs: the scripts really run, on a tree of the
//! test's own.
#![cfg(target_os = "linux")]

use super::err_of;
use crate::load::atimesback::{Real, Tally, one};
use crate::load::commands::atimes::{atimes_cmd_in, atimes_list, atimes_script};
use crate::load::shell_quote;
use crate::testutil::{TempDir, Tree, executable};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Output};

/// The records of a list, each "ATIME\tPATH" and a NUL.
fn records(list: &[u8]) -> Vec<String> {
    let records = list.split(|&b| b == 0).filter(|r| !r.is_empty());
    let texts = records.map(|r| String::from_utf8_lossy(r).into_owned());
    texts.collect()
}

fn sorted(list: &[String]) -> Vec<String> {
    let mut sorted = list.to_vec();
    sorted.sort();
    sorted
}

/// A tree T of files, load's run directory for it, and a stand-in for
/// atimes-back that keeps what it reads.
struct Bench {
    t: Tree,
    d: TempDir,
    root: String,
    run: String,
    back: String,
    keep: Option<&'static str>,
}

impl Bench {
    fn new(t: Tree, tag: &str, keep: Option<&'static str>) -> Self {
        // autorewritten
        let d = TempDir::new(tag);
        let at = |name: &str| d.path().join(name).to_string_lossy().into_owned();
        let (root, run, back) = (t.root().to_string_lossy().into(), at("run"), at("back"));
        let bench = Self {
            t,
            d,
            root,
            run,
            back,
            keep,
        };
        let keep_it = format!("cat > {}", shell_quote(&bench.at("out")));
        bench.program("back", &keep_it);
        bench
    }

    /// NAME beside the run directory.
    fn at(&self, name: &str) -> String {
        self.d.path().join(name).to_string_lossy().into_owned()
    }

    fn program(&self, name: &str, body: &str) {
        let path = self.at(name);
        std::fs::create_dir_all(Path::new(&path).parent().unwrap()).unwrap();
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        executable(&path);
    }

    /// The script of WHAT ("before", "if-missing", "restore").
    fn script(&self, what: &str) -> String {
        atimes_script(&self.run, &self.back, &self.root, what, &[], &[], self.keep)
    }

    /// WHAT's script run by bash.
    fn sh(&self, what: &str) -> Output {
        let mut bash = Command::new("bash");
        bash.args(["-c", &self.script(what)]).output().unwrap()
    }

    /// `sh`, its `sort` the program in the directory SORT.
    fn sh_with_sort(&self, what: &str, sort: &str) -> Output {
        let path = std::env::var("PATH").unwrap();
        let mut bash = Command::new("bash");
        bash.args(["-c", &self.script(what)])
            .env("PATH", format!("{}:{path}", self.at(sort)))
            .output()
            .unwrap()
    }

    /// `sh`, which must work and say nothing.
    #[track_caller]
    fn sh_quiet(&self, what: &str) {
        let o = self.sh(what);
        assert_ran!(o, "{what}");
        assert_eq!(err_of(&o), "", "{what}");
    }

    /// Sets the atime of each of FILES (a symlink's own) to WHEN.
    fn read_at(&self, when: i64, files: &[&str]) {
        let when = format!("@{when}");
        let mut touch = Command::new("touch");
        touch.args(["-h", "-a", "-d", &when]);
        touch.args(files.iter().map(|f| self.t.p(f)));
        assert!(touch.status().unwrap().success());
    }

    #[cfg(target_pointer_width = "64")]
    #[track_caller]
    fn assert_atimes(&self, files: &[&str], when: i64) {
        for f in files {
            let meta = std::fs::symlink_metadata(self.t.p(f)).unwrap();
            assert_eq!(meta.atime(), when, "{f}");
        }
    }

    /// The path of the list NAME: "" the main one, "dev" and "run" those of
    /// T/dev and T/run apart.
    fn list_path(&self, name: &str) -> String {
        let dot = if name.is_empty() { "" } else { "." };
        format!("{}/atimes.before{dot}{name}.gz", self.run)
    }

    /// The records of `list_path`'s list NAME.
    #[track_caller]
    fn list(&self, name: &str) -> Vec<String> {
        let mut gzip = Command::new("gzip");
        let o = gzip.args(["-dc", &self.list_path(name)]).output().unwrap();
        assert_ran!(o, "{name}");
        records(&o.stdout)
    }

    /// What atimes-back was given.
    fn sent(&self) -> Vec<String> {
        records(&std::fs::read(self.at("out")).unwrap())
    }

    /// The paths in T that the records LIST are of, sorted.
    fn names(&self, list: &[String]) -> Vec<String> {
        let path = |r: &String| r.split_once('\t').unwrap().1.to_string();
        let names = list.iter().map(path);
        let names: Vec<String> = names.map(|p| p[self.root.len()..].to_string()).collect();
        sorted(&names)
    }

    /// The record in LIST of T's F.
    fn record(&self, list: &[String], f: &str) -> Option<String> {
        let end = format!("\t{}{f}", self.root);
        list.iter().find(|r| r.ends_with(&end)).cloned()
    }

    /// What atimes-back was given, put back by its own code.
    #[cfg(target_pointer_width = "64")]
    fn put_back(&self) {
        let sent = std::fs::read(self.at("out")).unwrap();
        let mut tally = Tally::default();
        for r in sent.split(|&b| b == 0).filter(|r| !r.is_empty()) {
            one(r, &mut Real, &mut tally);
        }
        assert_empty!(tally.failed);
    }
}

// The atimes' listing names the directories find won't come to (an openSUSE
// root's mount points in /.snapshots/1/snapshot), in every list of it alike,
// so that the boot stage's `comm` sees one whose atime moved; with none it's
// as it was.

/// The slot is pruned here, as a loop can't be made without root.
#[test]
fn atimes_list_names_the_dirs_find_leaves_out() {
    // autorewritten
    let t = Tree::new("atimes-dirs");
    t.dir("/.snapshots/1/snapshot/home")
        .dir("/.snapshots/1/snapshot/a b")
        .dir("/etc");
    let bench = Bench::new(t, "atimes-dirs-run", None);
    let slot = format!("{}/.snapshots/1/snapshot", bench.root);
    let list = |dirs: &[String]| -> Vec<String> {
        let cmd = atimes_list(&bench.root, std::slice::from_ref(&slot), dirs, None);
        let o = Command::new("sh").args(["-c", &cmd]).output().unwrap();
        assert_ran!(o, "{cmd}");
        assert_eq!(err_of(&o), "", "{cmd}");
        records(&o.stdout)
    };

    assert_eq!(
        bench.names(&list(&[])),
        ["", "/.snapshots", "/.snapshots/1", "/etc"]
    );
    let with_dirs = list(&[format!("{slot}/a b"), format!("{slot}/home")]);
    assert_eq!(
        bench.names(&with_dirs),
        [
            "",
            "/.snapshots",
            "/.snapshots/1",
            "/.snapshots/1/snapshot/a b",
            "/.snapshots/1/snapshot/home",
            "/etc"
        ]
    );
    assert_eq!(with_dirs, sorted(&with_dirs), "comm needs one sorted list");
}

#[test]
fn every_atimes_list_names_the_dirs_find_leaves_out() {
    // autorewritten
    let home = ["/t/.snapshots/1/snapshot/home".to_string()];
    for what in ["before", "if-missing", "restore"] {
        let with = atimes_cmd_in("/t", what, &[], &home, None);
        assert_has!(
            with,
            "; find /t/.snapshots/1/snapshot/home -maxdepth 0 -printf '%A@\\t%p\\0'; }",
            "{what}"
        );
        assert_has!(with, " | LC_ALL=C sort -z", "{what}");
        let without = atimes_cmd_in("/t", what, &[], &[], None);
        assert_lacks!(without, "-maxdepth 0 -printf '%A@", "{what}");
    }
}

// The lists' round trip.

/// A tree whose two files in /etc were read at 1000000000, "before" run.
fn two_files_listed(tag: &str) -> Bench {
    let t = Tree::new(tag);
    t.file("/etc/x", "x")
        .file("/etc/y", "y")
        .file("/run/z", "z");
    let bench = Bench::new(t, &format!("{tag}-run"), None);
    bench.read_at(1_000_000_000, &["/etc/x", "/etc/y"]);
    bench.sh_quiet("before");
    bench
}

#[test]
fn before_keeps_one_sorted_list() {
    // autorewritten
    let bench = two_files_listed("atimes-before");
    let part = format!("{}.part", bench.list_path(""));
    assert!(!Path::new(&part).exists());
    let before = bench.list("");
    assert_eq!(before, sorted(&before), "comm needs one sorted list");
    for f in ["/etc/x", "/etc/y"] {
        assert!(bench.record(&before, f).is_some(), "{f}: {before:?}");
    }
    assert_lacks!(before, "/run/z");
}

#[test]
fn if_missing_leaves_a_list_that_is_there() {
    // autorewritten
    let bench = two_files_listed("atimes-missing");
    let list = bench.list_path("");
    let state = || {
        let modified = std::fs::metadata(&list).unwrap().modified().unwrap();
        (std::fs::read(&list).unwrap(), modified)
    };
    let was = state();
    bench.read_at(2_000_000_000, &["/etc/x"]);
    assert_ran!(bench.sh("if-missing"));
    assert_eq!(state(), was);
}

#[test]
fn restore_hands_on_the_records_of_what_was_read_since() {
    // autorewritten
    let bench = two_files_listed("atimes-restore");
    let (before, before_run) = (bench.list(""), bench.list("run"));
    bench.read_at(2_000_000_000, &["/etc/x"]);
    bench.sh_quiet("restore");
    let sent = bench.sent();
    assert_eq!(
        bench.record(&sent, "/etc/x"),
        bench.record(&before, "/etc/x")
    );
    assert_eq!(bench.record(&sent, "/etc/y"), None, "{sent:?}");
    // Each a before record: the main list's, or T/run's (F4: listed apart).
    for r in &sent {
        assert!(before.contains(r) || before_run.contains(r), "{r:?}");
    }
}

/// Gzip finds it so.
#[test]
fn restore_fails_on_a_list_cut_short() {
    let bench = two_files_listed("atimes-cut");
    let list = bench.list_path("");
    let bytes = std::fs::read(&list).unwrap();
    std::fs::write(&list, &bytes[..bytes.len() / 2]).unwrap();
    assert!(!bench.sh("restore").status.success());
}

#[test]
fn before_leaves_no_list_when_its_sort_fails_part_way() {
    // autorewritten
    let bench = two_files_listed("atimes-sort");
    bench.program("bad/sort", "printf 'cut short\\0'; exit 1");
    let o = bench.sh_with_sort("before", "bad");
    assert!(!o.status.success(), "{o:?}");
    let list = bench.list_path("");
    for f in [list.clone(), format!("{list}.part")] {
        assert!(!Path::new(&f).exists(), "{f}");
    }
}

/// All three, as "before" would have written them.
#[test]
fn if_missing_writes_the_lists_that_arent_there() {
    // autorewritten
    let bench = two_files_listed("atimes-if-missing");
    bench.t.file("/dev/w", "w");
    for name in ["", "dev", "run"] {
        let _ = std::fs::remove_file(bench.list_path(name));
    }
    assert_ran!(bench.sh("if-missing"));
    for (name, file) in [("", "/etc/x"), ("dev", "/dev/w"), ("run", "/run/z")] {
        let list = bench.list(name);
        assert!(bench.record(&list, file).is_some(), "{file}: {list:?}");
    }
}

/// Each path is set to what it was.  T/run's own list (F4) comes first:
/// "restore" lists the apart ones before the main one.
#[test]
fn restore_sends_every_record_when_the_new_list_comes_out_empty() {
    let bench = two_files_listed("atimes-none");
    bench.program("none/sort", "cat > /dev/null");
    let before_run = bench.list("run");
    assert!(bench.record(&before_run, "/run/z").is_some());
    assert_ran!(bench.sh_with_sort("restore", "none"));
    assert_eq!(bench.sent(), [before_run, bench.list("")].concat());
}

// F4 (docs/design/stick-stacks.md): the restored T/dev and T/run (Debian's
// dev/fd and dev/std* symlinks, run/shm under the devtmpfs and tmpfs a running
// system mounts there) get their atimes back as the other paths do.  T/proc
// and T/sys are left out, as they were.

#[cfg(target_pointer_width = "64")]
const DEV_AND_RUN: [&str; 8] = [
    "/etc/x",
    "/dev/fd",
    "/dev/stdin",
    "/dev/stdout",
    "/run/shm",
    "/run/lock/f",
    "/proc/p",
    "/sys/s",
];

/// A tree of `DEV_AND_RUN`, each read at 1000000000, "before" run.
#[cfg(target_pointer_width = "64")]
fn dev_and_run_listed(tag: &str) -> Bench {
    // autorewritten
    let t = Tree::new(tag);
    t.file("/etc/x", "x")
        .symlink("/dev/fd", "/proc/self/fd")
        .symlink("/dev/stdin", "/proc/self/fd/0")
        .symlink("/dev/stdout", "/proc/self/fd/1")
        .symlink("/run/shm", "/dev/shm")
        .file("/run/lock/f", "f")
        .file("/proc/p", "p")
        .file("/sys/s", "s");
    let bench = Bench::new(t, &format!("{tag}-run"), None);
    bench.read_at(1_000_000_000, &DEV_AND_RUN);
    bench.sh_quiet("before");
    bench
}

#[test]
#[cfg(target_pointer_width = "64")]
fn dev_and_run_are_listed_apart() {
    // autorewritten
    let bench = dev_and_run_listed("atimes-apart");
    let main = bench.names(&bench.list(""));
    assert_one_is!(main, "/etc/x");
    for apart in ["/dev", "/run", "/proc/", "/sys/"] {
        assert!(!main.iter().any(|n| n.starts_with(apart)), "{main:?}");
    }
    let dev = bench.list("dev");
    assert_eq!(dev, sorted(&dev), "comm needs one sorted list");
    assert_eq!(
        bench.names(&dev),
        ["/dev", "/dev/fd", "/dev/stdin", "/dev/stdout"]
    );
    assert_eq!(
        bench.names(&bench.list("run")),
        ["/run", "/run/lock", "/run/lock/f", "/run/shm"]
    );
}

/// What reads the tree after the restore stage (the stick's check of the
/// restored files reads every link) moves them.  A symlink gets its own atime
/// back, not its target's.
#[test]
#[cfg(target_pointer_width = "64")]
fn dev_and_run_get_their_atimes_back() {
    // autorewritten
    let bench = dev_and_run_listed("atimes-devrun");
    let mut read_since = DEV_AND_RUN.to_vec();
    read_since.retain(|f| *f != "/dev/stdin");
    bench.read_at(2_000_000_000, &read_since);
    bench.sh_quiet("restore");

    let sent = bench.names(&bench.sent());
    for f in [
        "/etc/x",
        "/dev/fd",
        "/dev/stdout",
        "/run/shm",
        "/run/lock/f",
    ] {
        assert_one_is!(sent, f);
    }
    for f in ["/dev/stdin", "/proc/p", "/sys/s"] {
        assert!(!sent.contains(&f.to_string()), "{f}: {sent:?}");
    }
    bench.put_back();
    let (listed, left_out) = DEV_AND_RUN.split_at(6);
    bench.assert_atimes(listed, 1_000_000_000);
    bench.assert_atimes(left_out, 2_000_000_000);
    let shm = std::fs::read_link(bench.t.p("/run/shm")).unwrap();
    assert_eq!(shm, Path::new("/dev/shm"));
}

// F4's limits, with real mounts, in a user and mount namespace of the test's
// own (`unshare -rm`); skipped where the system allows none.

/// A tree with a mount point below its /run, or None where the system allows
/// no namespace.
fn mountable(tag: &str) -> Option<Bench> {
    // autorewritten
    let mut unshare = Command::new("unshare");
    let allowed = unshare.args(["-rm", "true"]).status();
    if !allowed.is_ok_and(|s| s.success()) {
        crate::skip::skip("no user namespace (unshare -rm)");
        return None;
    }
    let t = Tree::new(tag);
    t.file("/etc/x", "x")
        .symlink("/dev/fd", "/proc/self/fd")
        .symlink("/run/shm", "/dev/shm")
        .dir("/run/bko-esp/e");
    Some(Bench::new(t, &format!("{tag}-run"), None))
}

/// WHAT's script, run after a tmpfs with a file in it was mounted at AT of T,
/// in a namespace of its own: the mount is gone when it ends.  Its stderr.
#[track_caller]
fn sh_mounted(bench: &Bench, what: &str, at: &str) -> String {
    let at = shell_quote(&bench.t.p(at).to_string_lossy());
    let script = bench.script(what);
    let mounted = format!("mount -t tmpfs bko-test {at} && : > {at}/inside && {{ {script}; }}");
    let mut unshare = Command::new("unshare");
    let o = unshare.args(["-rm", "bash", "-c", &mounted]).output();
    let o = o.unwrap();
    assert_ran!(o, "{what}");
    err_of(&o)
}

/// Load's tree ESPs are mounted at run/bko-esp when "before" lists T/run: the
/// mount is neither listed nor gone into, its mount point's own record left
/// out too.
#[test]
fn before_lists_no_mount_below_run() {
    let Some(bench) = mountable("atimes-esp") else {
        return;
    };
    assert_eq!(sh_mounted(&bench, "before", "/run/bko-esp/e"), "");
    let run = bench.names(&bench.list("run"));
    assert_eq!(run, ["/run", "/run/bko-esp", "/run/shm"]);
    assert_eq!(bench.names(&bench.list("dev")), ["/dev", "/dev/fd"]);
}

/// The chroot's bind of the rescue system's /dev is over T/dev when "restore"
/// runs: that gets nothing of T/dev's list, and isn't listed; one line says
/// so.  T/run's list, made from T's own file system, still is put back.
#[test]
fn restore_puts_nothing_back_through_a_mount_over_dev() {
    // autorewritten
    let Some(bench) = mountable("atimes-mnt") else {
        return;
    };
    assert_eq!(sh_mounted(&bench, "before", "/run/bko-esp/e"), "");
    bench.read_at(2_000_000_000, &["/dev/fd", "/run/shm"]);
    assert_eq!(
        sh_mounted(&bench, "restore", "/dev"),
        format!(
            "atimes: {}/dev: its atimes not put back: it is not on the restored file system now\n",
            bench.root
        )
    );
    let sent = bench.names(&bench.sent());
    assert_one_is!(sent, "/run/shm");
    assert!(!sent.iter().any(|n| n.starts_with("/dev")), "{sent:?}");

    // Not mounted over: nothing said.
    bench.sh_quiet("restore");
}

// F4 with `RUN_KEEP` (Ubuntu Core's run/mnt, Tiny Hat's run/tinyhat, Puppy's
// run/puppy, EasyOS's run/easyos): the main list has T/run itself and the kept
// directory, as it had; the rest of T/run is listed apart, none of it twice.

#[cfg(target_pointer_width = "64")]
const KEPT_RUN: [&str; 6] = [
    "/run",
    "/run/mnt/data/f",
    "/run/shm",
    "/run/other",
    "/run/other/x",
    "/dev/fd",
];

/// A tree of `KEPT_RUN` that keeps run/mnt, each read at 1000000000, "before"
/// run.
///
/// The tree is `Tree::hidden`: another reader of its directories meanwhile
/// (the du -sk that `HoltTest2`'s gate:holt runs over its RAM directory every
/// 0.2 s) moved T/run's and T/run/other's atimes as a read of the script's
/// own would (relatime: the 1000000000 set is older than their ctime), and
/// "before" recorded the read's time.
#[cfg(target_pointer_width = "64")]
fn kept_run_listed(tag: &str) -> Bench {
    // autorewritten
    let t = Tree::hidden(tag);
    t.file("/run/mnt/data/f", "f")
        .symlink("/run/shm", "/dev/shm")
        .file("/run/other/x", "x")
        .symlink("/dev/fd", "/proc/self/fd");
    let bench = Bench::new(t, &format!("{tag}-run"), Some("mnt"));
    bench.read_at(1_000_000_000, &KEPT_RUN);
    bench.sh_quiet("before");
    bench
}

#[test]
#[cfg(target_pointer_width = "64")]
fn a_kept_run_directory_is_in_the_main_list_and_the_rest_apart() {
    // autorewritten
    let bench = kept_run_listed("atimes-keep");
    let main = bench.names(&bench.list(""));
    for f in ["/run", "/run/mnt", "/run/mnt/data", "/run/mnt/data/f"] {
        assert_one_is!(main, f);
    }
    for apart in ["/run/shm", "/run/other"] {
        assert!(!main.iter().any(|n| n.starts_with(apart)), "{main:?}");
    }
    assert_eq!(
        bench.names(&bench.list("run")),
        ["/run/other", "/run/other/x", "/run/shm"]
    );
    assert_eq!(bench.names(&bench.list("dev")), ["/dev", "/dev/fd"]);
}

/// T/run's own too, though T/run's apart listing reads it after "before"
/// recorded it: its record has what the restore set, not a read's time.
#[test]
#[cfg(target_pointer_width = "64")]
fn a_kept_run_gets_its_atimes_back() {
    // autorewritten
    let bench = kept_run_listed("atimes-keep-back");
    assert_eq!(
        bench.record(&bench.list(""), "/run"),
        Some(format!("1000000000.0000000000\t{}/run", bench.root))
    );
    bench.read_at(2_000_000_000, &KEPT_RUN);
    bench.sh_quiet("restore");
    bench.put_back();
    bench.assert_atimes(&KEPT_RUN, 1_000_000_000);
}
