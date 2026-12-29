//! What a run does where a btrfs snapshot can't be made (load/late.rs): the
//! executor with the plan's real scripts, on programs that stand in for btrfs
//! and the archiver (`mounted_tests::Bench`).

use super::tests::{assert_order, events_with, mkfs_leaves, names, of_kind, opts_of, restored};
use super::*;
use crate::load::late::{self, Kind, Late};
use crate::load::shared::mounted_tests::{Bench, TOP, TS, chain, layout, two_snapshots};
use crate::testutil::Tree;
use std::cell::RefCell;

const MOUNTS: &str = "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n38 36 253:19 / /mnt/bko-target/home rw,relatime - btrfs /dev/vdb3 rw\n39 36 253:19 / /mnt/bko-target/mnt/top rw,relatime - btrfs /dev/vdb3 rw\n40 36 253:19 / /mnt/bko-target/srv/www rw,relatime - btrfs /dev/vdb3 rw\n";
const MOUNTINFO: &str = "/proc/self/mountinfo";
const WHOLE: &str = "/run/bko-holt/btrfs.whole";

struct Restore {
    b: Bench,
    s: Sys,
    lay: Layout,
    t: Tree,
    /// The steps that ran, and those that fail without running.
    ran: RefCell<Vec<Cmd>>,
    fails: &'static [&'static str],
}

impl Restore {
    /// The target disk made and mounted, @home on it, with ID 257.
    fn new(name: &str, v: Value) -> Self {
        let (t, s, _) = restored(name, "/usr/sbin/rustic-bko");
        t.bko_holt();
        for p in ["rustic-bko", "grub-install", "update-grub", "update-initramfs"] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.file(MOUNTINFO, MOUNTS);
        for f in ["fstab", "os-release"] {
            std::fs::remove_file(t.p(&format!("/mnt/bko-target/etc/{f}"))).unwrap();
        }
        let lay = Layout::from_json(v).unwrap();
        for (mkfs, dev) in [
            ("mke2fs", "/dev/vdb1"),
            ("mkswap", "/dev/vdb2"),
            ("mkfs.btrfs", "/dev/vdb3"),
        ] {
            mkfs_leaves(&t, &lay, &Cmd::new(&[mkfs, dev]));
        }
        let b = Bench::at(t.p("/"));
        b.write("next", "257");
        b.subvolume("@home");
        Self {
            b,
            s,
            lay,
            t,
            ran: RefCell::default(),
            fails: &[],
        }
    }

    /// `bko-holt load` with HOW: its exit status, its events and standard
    /// error.  A snapshot's step runs on the bench.
    fn load(&self, how: &[&str]) -> (u8, Vec<Value>, String) {
        self.ran.borrow_mut().clear();
        self.b.log("");
        let mut a = vec!["--map", "vda=vdb", "--repo", "/srv/r", "--password-file"];
        a.extend(["/k/pw", "--snapshot", "1a2b3c4d", "--commit"]);
        a.extend(how);
        let is_json = a.contains(&"--json");
        let step = |c: &Cmd,
                    _: &mut Option<std::fs::File>,
                    _: &Sys,
                    _: &mut Events<'_>,
                    _: &At|
         -> Result<Vec<String>, StepFail> {
            self.ran.borrow_mut().push(c.clone());
            // (Without its note, which names other steps.)
            let bare = Cmd {
                why: None,
                ..c.clone()
            };
            let text = format!("\n{}", bare.shell());
            // As the kernel shows it then.
            if text.contains("umount --recursive /mnt/bko-target;") {
                self.t.file(MOUNTINFO, "");
            } else if text.contains(" /dev/vdb3 /mnt/bko-target\n") {
                self.t.file(MOUNTINFO, MOUNTS);
            } else if text.contains(" 1a2b3c4d /mnt/bko-target") {
                self.t.file("/mnt/bko-target/etc/fstab", "");
                self.t.file("/mnt/bko-target/etc/os-release", "ID=debian\n");
            }
            let (code, out) = if self.fails.iter().any(|x| text.contains(x)) {
                (Some(1), "no such luck".to_string())
            } else if text.contains("/run/bko-holt/btrfs/") {
                self.b.run(c)
            } else {
                return Ok(Vec::new());
            };
            let code = code.unwrap();
            if code != 0 {
                let mut f = StepFail::of_text(format!("sh failed (exit status: {code}):\n    {out}"));
                f.facts.status = Some(code).filter(|_| is_json);
                return Err(f);
            }
            let warnings = out.lines().filter(|l| c.warns && l.contains("warning:"));
            Ok(warnings.map(str::to_string).collect())
        };
        let stages = opts_of(&a).stages();
        events_with(&self.lay, &a, &self.s, &stages, &step, &|| false)
    }

    /// Whether a step of the last run has WHAT.
    fn ran(&self, what: &str) -> bool {
        let ran = self.ran.borrow();
        let mut bare = ran.iter().map(|c| Cmd {
            why: None,
            ..c.clone()
        });
        bare.any(|c| c.shell().contains(what))
    }

    /// What the archiver restored on the bench, by where the backup has it.
    /// (It runs twice where the first is read back.)
    fn restored(&self) -> Vec<String> {
        let all = self.b.log("restore").into_iter();
        let of = |l: String| l.split_whitespace().rev().nth(1).unwrap().to_string();
        let mut all: Vec<_> = all.filter(|l| l.contains(" restore ")).map(of).collect();
        all.dedup();
        all
    }

    fn status(&self) -> Value {
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file"];
        let b = ["/k/pw", "--snapshot", "1a2b3c4d", "--only", "status", "--json"];
        let o = opts_of(&[&a[..], &b[..]].concat());
        crate::json::parse(&status::json_run(&self.lay, &o, &self.s).1).unwrap()
    }

    fn status_text(&self) -> String {
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file"];
        let b = ["/k/pw", "--snapshot", "1a2b3c4d", "--only", "status"];
        let o = opts_of(&[&a[..], &b[..]].concat());
        status::run(&self.lay, &o, &self.s).1
    }
}

/// STAGE's row of status's document: its state and why.
fn row(v: &Value, stage: &str) -> (String, String) {
    let all = v.get("stages").and_then(Value::as_array).unwrap();
    let r = all.iter().find(|r| r.get_str("name") == Some(stage)).unwrap();
    let s = |k: &str| r.get_str(k).unwrap().to_string();
    (s("state"), s("why"))
}

/// @s/2 of @s/1, @s/2 and @s/3, each made from the one before it, can't be
/// restored: the others are, @s/3 from @s/1, each with its ID and what the
/// backup has.  What could be had of @s/2 is under the temporary name.  The run
/// ends with 7 and names it, as it fails and at the end.  Then as the stick
/// goes on, with --through close: no snapshot is tried again before the system
/// has booted, and that ends with 7 too.  From then on status names it and
/// isn't done, and the same load tries it again, and only it.
#[test]
fn one_in_the_middle_of_a_chain_fails() {
    let r = Restore::new("late-chain", chain());
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    let (code, evs, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let here = |r: &Restore| ["@s/1", "@s/2", "@s/3"].map(|p| r.b.id(p));
    assert_eq!(here(&r), [Some(258), None, Some(260)], "{err}");
    assert_eq!(r.b.from("@s/1"), "1a2b3c4d:/mnt/top/@s/1");
    assert_eq!(r.b.from("@s/3"), "1a2b3c4d:/mnt/top/@s/3");
    let kept = ".bko-holt-unfinished-259";
    assert_eq!(r.b.names(), [kept, "@home", "@s"]);
    let why = "error: connection lost";
    let first = err.find("restore: WARNING: a btrfs snapshot, the restore goes on without it: @s/2");
    let last = err.find(&format!(
        "WARNING:   @s/2: failed: {why}; what could be restored is in {kept}\n"
    ));
    assert!(first.is_some() && first < last, "{err}");
    let said = "the system's own files are restored, but 1 of 3 btrfs snapshots wasn't restored completely:";
    assert!(err.contains(said) && err.contains("still in the backup"), "{err}");
    let how = "mount the btrfs with -o subvolid=5.  It takes up space.  You may delete it, with btrfs subvolume delete.";
    assert_eq!(err.matches(how).count(), 1, "{err}");
    assert!(!err.contains("@s/1") && !err.contains("@s/3"), "{err}");
    assert!(r.t.p(&status::restore_done_marker()).exists() && !evs.is_empty());
    // Boot is next, and the snapshot is named.
    let st = r.status();
    let (state, why) = row(&st, "restore");
    assert!(
        state == "done" && why.contains("1 of 3") && why.contains("@s/2"),
        "{why}"
    );
    assert_eq!(st.get_str("next"), Some("boot"));
    let ids = here(&r);
    let (code, evs, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}{evs:?}");
    assert!(r.restored().is_empty() && here(&r) == ids);
    let ran: Vec<_> = of_kind(&evs, "stage_done").iter().map(|e| e.get_str("stage").unwrap()).collect();
    assert_eq!(ran, ["boot", "close"]);
    assert!(
        err.contains("the system is restored and complete, but 1 of 3")
            && err.contains("@s/2: failed"),
        "{err}"
    );
    // Now it is due.
    let st = r.status();
    let (state, why) = row(&st, "restore");
    assert!(state == "partly" && why.ends_with(": @s/2"), "{state} {why}");
    assert_eq!(st.get_str("next"), Some("mount"), "{}", st.compact());
    assert_eq!(st.get_bool("all_done"), Some(false));
    let missing = st.get("snapshots_missing").and_then(Value::as_array).unwrap();
    assert_eq!(missing[0].get_str("path"), Some("@s/2"));
    let resume = st.at(&["resume", "stages"]).and_then(Value::as_array).unwrap();
    let resume: Vec<_> = resume.iter().filter_map(Value::as_str).collect();
    assert_eq!(resume, ["mount", "restore", "boot", "close"], "{}", st.compact());
    let text = r.status_text();
    assert!(
        text.contains("next: mount") && text.contains("1 of 3"),
        "{text}"
    );
    // Another run of close alone says it, and is no failure of close's.
    let (code, evs, err) = r.load(&["--only", "close"]);
    assert!(code == EXIT_OK && err.contains("@s/2: failed"), "{err}");
    assert_eq!(evs.last().unwrap().get_u64("snapshots_missing"), Some(1));
    // Of the same backup onto other disks nothing is said.
    let mark = r.t.p(&status::snapshots_failed_marker());
    let of_this = std::fs::read_to_string(&mark).unwrap();
    std::fs::write(&mark, of_this.replacen("target vda vdb", "target vda vdc", 1)).unwrap();
    assert!(!r.load(&["--only", "close"]).2.contains("@s/2"));
    std::fs::write(&mark, of_this).unwrap();
    // Once more: the whole ones stay, and this time it is made.
    r.b.write("bad", "");
    let (code, evs, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}{evs:?}");
    assert_eq!(r.restored(), ["1a2b3c4d:/mnt/top/@s/2"]);
    let now = here(&r);
    assert!((now[0], now[2]) == (ids[0], ids[2]) && now[1].is_some(), "{now:?}");
    assert_eq!(r.b.from("@s/2"), "1a2b3c4d:/mnt/top/@s/2");
    assert_eq!(r.b.names(), ["@home", "@s"]);
    assert!(!mark.exists());
    let st = r.status();
    assert_eq!((st.get_str("next"), st.get_bool("all_done")), (None, Some(true)), "{}", st.compact());
}

/// Closed before the boot stage has run: boot still comes first, with no snapshot
/// tried again.  Let go by hand once it has run: they are due, as after close.
#[test]
fn closed_or_let_go_out_of_turn() {
    let resume = |r: &Restore| {
        let st = r.status();
        assert_eq!((st.get_str("next"), st.get_bool("all_done")), (Some("mount"), Some(false)), "{}", st.compact());
        st.at(&["resume", "stages"]).unwrap().compact()
    };
    let r = Restore::new("late-turn", chain());
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    assert_eq!(r.load(&["--through", "restore"]).0, EXIT_SNAPSHOTS);
    assert_eq!(r.load(&["--only", "close"]).0, EXIT_OK);
    assert_eq!(resume(&r), r#"["mount","boot","close"]"#);
    assert_eq!(r.load(&["--through", "close"]).0, EXIT_SNAPSHOTS);
    assert!(r.restored().is_empty() && r.ran("grub-install"));
    let r = Restore::new("late-hand", chain());
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    assert_eq!(r.load(&["--through", "restore"]).0, EXIT_SNAPSHOTS);
    assert_eq!(r.load(&["--only", "boot"]).0, EXIT_OK);
    r.t.file(MOUNTINFO, "");
    assert_eq!(resume(&r), r#"["mount","restore","boot","close"]"#);
    assert!(r.status_text().contains("next: mount"));
}

/// On a full disk the one that found it full is deleted, and no other is begun;
/// what is whole stays.  The space is the reason, not the archiver's words
/// before it.
///
/// The live system's files are new all the same, though the archiver doesn't run for
/// the last snapshot: what an earlier boot stage kept of the old ones is gone.
#[test]
fn a_full_disk_ends_the_snapshots() {
    let r = Restore::new("late-full", chain());
    let kept = format!("{RUN_DIR}/lvm-devices.parent");
    r.t.file(&kept, "");
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    r.b.write("why", "error: writing /x: No space left on device (os error 28)\nerror: gave up");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_eq!(r.b.names(), ["@home", "@s"], "{err}");
    assert!(r.b.id("@s/1") == Some(258) && r.b.id("@s/3").is_none());
    let restored = r.restored();
    assert!(!restored.iter().any(|x| x.ends_with("@s/3")), "{restored:?}");
    let end = err.rfind("the system's own files are restored, but 2 of 3").unwrap();
    let end = &err[end..];
    assert!(end.contains("  @s/2: failed: no room\n") && end.contains("  @s/3: skipped, no room\n"), "{end}");
    assert!(r.t.p(&status::restore_done_marker()).exists());
    let whose = r.s.read(&kept::marker()).unwrap_or_default();
    assert!(!r.t.p(&kept).exists() && whose.starts_with("layout "), "{whose}");
}

/// A backup made without @s/2 (an exclude): the snapshot isn't made, and that is
/// said, but no failure; the one after it is made from the one before.
#[test]
fn one_that_the_backup_hasnt_got_is_no_failure() {
    let r = Restore::new("late-exclude", chain());
    r.b.write("gone", "1a2b3c4d:/mnt/top/@s/2\n");
    let (code, evs, err) = r.load(&["--through", "restore", "--json"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert_order(&evs);
    let said = "a btrfs snapshot isn't made: @s/2: the backup hasn't got it";
    assert!(err.contains(said) && !err.contains("damaged"), "{err}");
    assert!(of_kind(&evs, "warning").iter().any(|e| e.get_str("text").unwrap().contains(said)));
    assert_eq!(r.b.names(), ["@home", "@s"]);
    assert_eq!((r.b.id("@s/2"), r.b.id("@s/3")), (None, Some(260)));
    let st = r.status();
    let missing = st
        .get("snapshots_missing")
        .and_then(Value::as_array)
        .unwrap();
    assert_eq!(
        (missing.len(), missing[0].get_str("state")),
        (1, Some("not-in-backup"))
    );
    assert_eq!(row(&st, "restore").0, "done");
    assert!(evs.last().unwrap().get("snapshots_missing").is_none());
}

/// The events of a failure: each snapshot's in its command, then `failed` with
/// all of them, and `end` with their number.
#[test]
fn the_events_of_a_failed_snapshot() {
    let r = Restore::new("late-events", chain());
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    let (code, evs, _) = r.load(&["--through", "restore", "--json"]);
    assert_eq!(code, EXIT_SNAPSHOTS);
    assert_order(&evs);
    let one = of_kind(&evs, "snapshot_failed");
    assert_eq!(one.len(), 1);
    assert_eq!(one[0].get_str("path"), Some("@s/2"));
    assert!(one[0].get_str("cause").unwrap().contains("connection lost"));
    let n = names(&evs);
    assert_eq!(n[n.len() - 3..], ["stage_done", "failed", "end"]);
    let (f, end) = (&evs[evs.len() - 2], &evs[evs.len() - 1]);
    assert_eq!(f.get_str("code"), Some("snapshots_failed"));
    let missing = f.get("missing").and_then(Value::as_array).unwrap();
    assert_eq!(missing.len(), 1);
    assert!(missing[0].get_str("text").unwrap().starts_with("@s/2: failed: "));
    assert_eq!((one[0].get_str("at"), missing[0].get_str("at")), (Some("/mnt/top/@s/2"), Some("/mnt/top/@s/2")));
    let kept = "/mnt/top/.bko-holt-unfinished-259";
    assert_eq!(missing[0].get_str("kept_at"), Some(kept));
    assert_eq!(
        missing[0].get_str("kept_as"),
        Some(".bko-holt-unfinished-259")
    );
    assert_eq!(
        (end.get_u64("exit"), end.get_u64("snapshots_missing")),
        (Some(7), Some(1))
    );
}

/// Where the mark of what is missing can't be written, the run knows it all the
/// same.
#[test]
fn a_mark_that_cant_be_written_hides_nothing() {
    let r = Restore::new("late-mark", chain());
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    let mark = status::snapshots_failed_marker();
    r.b.write(&format!("{mark}/in-the-way"), "");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(err.contains("WARNING:   @s/2: failed: "), "{err}");
}

/// With mounts, on fstab's lines: the one that failed is an empty subvolume,
/// not mounted by the stage; the other is.
#[test]
fn a_mounted_one_that_fails() {
    let mut r = Restore::new("late-mounted", two_snapshots());
    let states = |r: &Restore| {
        let v = r.status();
        let all = v.get("snapshots_missing").and_then(Value::as_array);
        let state = |x: &Value| x.get_str("state").unwrap_or_default().to_string();
        all.into_iter().flatten().map(state).collect::<Vec<_>>()
    };
    r.b.write("bad", "1a2b3c4d:/mnt/a\n");
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(err.contains("; /mnt/a is empty\n"), "{err}");
    assert!(r.ran("sh /mnt/bko-target/mnt/b --run mount") && !r.ran("sh /mnt/bko-target/mnt/a --run mount"));
    assert!(r.ran("umount /run/bko-holt/btrfs/") && r.ran("atimes.before"));
    assert!(r.b.id("@a").is_some() && r.b.from("@a").is_empty());
    assert_eq!(r.b.from("@b"), "1a2b3c4d:/mnt/b");
    assert_eq!(r.b.names(), [".bko-holt-unfinished-258", "@a", "@b", "@home"]);
    assert_eq!(states(&r), ["incomplete"]);
    // Not put aside either: that is said.
    r.fails = &[" btrfs-snapshot aside "];
    let (_, _, err) = r.load(&["--only", "restore"]);
    assert!(
        err.contains(
            "; what was made of it may still be there, and is NOT complete (no such luck)"
        ),
        "{err}"
    );
    // Restored, but without its flag, or not mounted: it isn't empty.
    r.b.write("bad", "");
    r.fails = &["@b ro true", "sh /mnt/bko-target/mnt/a --run mount"];
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(err.contains("@b: restored, but it isn't read-only: "), "{err}");
    assert!(err.contains("@a: restored, but it isn't mounted at /mnt/a: ") && !err.contains("is empty"), "{err}");
    assert_eq!(states(&r), ["inexact", "inexact"]);
    // The top level can't be mounted: none of them, and the stage goes on; but not
    // where the system starts from one.
    let mut r = Restore::new("late-shut-live", chain_on_a_line(""));
    r.fails = &["\nmount -t btrfs -o subvolid=5,"];
    assert_eq!(r.load(&["--only", "restore"]).0, EXIT_FAILED);
    let mut r = Restore::new("late-shut", two_snapshots());
    r.fails = &["\nmount -t btrfs -o subvolid=5,"];
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let why = "skipped, its btrfs's top level couldn't be mounted";
    assert!(err.contains(&format!("@a: {why}")) && err.contains(&format!("@b: {why}")), "{err}");
    assert!(r.ran("atimes.before"));
}

/// The live system's failure ends the stage, with no snapshot made; one of a
/// snapshot that the system starts from does too.
#[test]
fn a_live_one_that_fails_ends_the_stage() {
    let mut r = Restore::new("late-live", two_snapshots());
    r.fails = &[" 1a2b3c4d /mnt/bko-target"];
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_FAILED, "{err}");
    assert!(!r.t.p(&status::restore_done_marker()).exists());
    assert!(r.restored().is_empty() && !err.contains("snapshot @"), "{err}");
    let mut v = chain();
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put("default_subvolume", crate::json::parse(r#"{"id": 259}"#).unwrap());
    let r = Restore::new("late-default", v);
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_FAILED, "{err}");
    assert!(!r.t.p(&status::restore_done_marker()).exists(), "{err}");
}

/// The snapshots known to be whole are that only of the backup being restored.
#[test]
fn another_backups_snapshots_arent_whole() {
    let r = Restore::new("late-other", chain());
    assert_eq!(r.load(&["--only", "restore"]).0, EXIT_OK);
    assert_eq!(r.restored().len(), 3);
    assert_eq!(r.load(&["--only", "restore"]).0, EXIT_OK);
    assert!(r.restored().is_empty());
    for m in [status::restore_started_marker(), status::restore_done_marker()] {
        let _ = std::fs::remove_file(r.t.p(&m));
    }
    let marks = std::fs::read_dir(r.t.p("/run/bko-holt")).unwrap();
    for m in marks.flatten().filter(|m| m.file_name().to_string_lossy().starts_with("copied")) {
        std::fs::remove_dir_all(m.path()).unwrap();
    }
    assert_eq!(r.load(&["--only", "restore"]).0, EXIT_OK);
    assert_eq!(r.restored().len(), 3);
}

/// What a failed archiver says: a full disk first, and then nothing of the
/// repository.
#[test]
fn a_full_disk_is_said_first() {
    use std::os::unix::process::ExitStatusExt;
    let mut c = Cmd::new(&["rustic-bko", "restore"]).archiver();
    let st = std::process::ExitStatus::from_raw(256);
    // Its own words on a full disk (0.12.0+backotter.11).
    let full = "[ERROR] restore a/b: contents not restored: couldn't write to buffer: `Os { code: 28, kind: StorageFull, message: \"No space left on device\" }`";
    let err = format!("{full}\n[ERROR] the contents of 1 file could not be restored\n");
    let tail = ["[ERROR] the contents of 1 file could not be restored"];
    let text = failed_text(&c, "rustic-bko", &st, &err, &tail);
    assert!(text.starts_with("rustic-bko failed (exit status: 1): No space left on device: the contents of 1 file "), "{text}");
    assert!(!text.contains("--read-data"), "{text}");
    let damaged = err.replace("No space left on device", "wrong hash");
    let text = failed_text(&c, "rustic-bko", &st, &damaged, &tail);
    assert!(text.contains("--read-data") && !text.contains("No space"), "{text}");
    c.argv = ["sh", "-c", "x"].map(String::from).to_vec();
    c.late = Some(Late::default());
    let text = failed_text(&c, "sh", &st, &err, &tail);
    assert!(text.starts_with("sh failed (exit status: 1): No space left on device"), "{text}");
}

fn of(name: &str, kind: Kind) -> Late {
    Late {
        fs: "u".into(),
        name: Some(name.into()),
        kind,
        ..Late::default()
    }
}

/// `late::Run` by itself: which steps run, and with what `STATE`.
#[test]
fn whose_turn_it_is() {
    let mut r = Run::default();
    let (a, b) = (of("a", Kind::Makes), of("b", Kind::Makes));
    assert_eq!((r.turn(&a), r.state(&a, &[])), (Turn::Run, None));
    // Its flag only: it is there.
    r.fail(&of("a", Kind::ReadOnly), "sh failed", Some(1));
    assert_eq!(r.turn(&a), Turn::Run);
    r.fail(&a, "sh failed (exit status: 1):\n    x\n    last", Some(1));
    assert_eq!(r.state(&b, &[]), None);
    assert_eq!(r.failed[1].cause, "last");
    assert_eq!((r.turn(&a), r.turn(&of("a", Kind::Quota)), r.turn(&b)), (Turn::Skip, Turn::Skip, Turn::Run));
    // A quota that is full is as good as a full disk, but only on that btrfs.
    r.fail(&b, "x: Disk quota exceeded", Some(1));
    assert_eq!(r.state(&of("c", Kind::Makes), &[]), Some(late::NO_ROOM));
    assert_eq!(r.state(&of("c", Kind::Mounts), &[]), None);
    let other = Late { fs: "v".into(), ..of("c", Kind::Makes) };
    assert_eq!(r.state(&other, &[]), None);
    r.fail(&of("c", Kind::Makes), "no room is left for it", Some(late::EXIT_NO_ROOM));
    assert!(r.failed[3].skipped && !r.failed[2].skipped);
    // What the backup hasn't got is no failure, but where the undoing fails.
    r.fail(&other, "ls: not found", Some(late::EXIT_NOT_THERE));
    assert_eq!((r.turn(&other), r.failed.len()), (Turn::Skip, 5));
    r.undone(4, Some(Left::default()), None);
    assert!(r.failed[4].is_absent && !Missing::of(&r.failed[4..], 1).is_failure());
    r.undone(
        4,
        None,
        Some("sh failed (exit status: 1): Read-only file system"),
    );
    assert!(!r.failed[4].is_absent && Missing::of(&r.failed[4..], 1).is_failure());
    assert!(
        r.failed[4].text().contains("Read-only file system"),
        "{}",
        r.failed[4].text()
    );
    // A step for all of them that fails keeps none of them.
    let all = Late { fs: "v".into(), ..Late::default() };
    r.fail(&all, "sync failed", Some(1));
    assert_eq!(r.turn(&of("d", Kind::Makes)), Turn::Run);
    r.fail(&Late { kind: Kind::Opens, ..all.clone() }, "mount failed", Some(32));
    let d = Late { fs: "v".into(), ..of("d", Kind::Makes) };
    assert!(matches!(r.turn(&d), Turn::Fail(_)) && r.turn(&all) == Turn::Skip);
    assert!(r.owed().is_empty());
}

/// The mark read back is what was written; one that can't be read hides
/// nothing.
#[test]
fn the_mark_of_the_missing() {
    let mut r = Run::default();
    r.fail(&Late { at: Some("/s/a".into()), beside: vec!["/s/info.xml".into()], ..of("a \"b\"\n", Kind::Makes) }, "x", Some(1));
    r.fail(&of("c", Kind::Quota), "x", Some(1));
    r.fail(&of("c", Kind::Mounts), "x", Some(1));
    let m = Missing::of(&r.failed, 5);
    assert_eq!(Missing::read(&m.mark()), m);
    assert_eq!(m.names(), ["a \"b\"\n", "c"]);
    assert!(
        m.text()
            .starts_with("2 of 5 btrfs snapshots weren't restored completely: "),
        "{}",
        m.text()
    );
    let due = Missing { due: true, ..m };
    assert_eq!(Missing::read(&due.mark()), due);
    for bad in ["", "{", "{}", "[]", "{\"missing\": []}"] {
        let m = Missing::read(bad);
        assert!(m.due && !m.all.is_empty(), "{bad}");
    }
}

/// `chain`, with a line of fstab for @s/2, which nothing had mounted.
fn chain_on_a_line(opts: &str) -> Value {
    layout(
        &[
            (257, "@home", 0, false),
            (258, "@s/1", 257, true),
            (259, "@s/2", 258, true),
            (260, "@s/3", 259, true),
        ],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[
            ("/home", "subvol=@home"),
            ("/srv/old", &format!("{opts}subvol=@s/2")),
        ],
    )
}

/// A snapshot that a line of fstab without `nofail` or `noauto` names, or one that is
/// nested in it, is a part of the live system, wherever that mounts it: its failure
/// ends the stage, with its name and that line's (the user, 2026-12-26).
#[test]
fn one_that_fstab_needs_is_live() {
    let snapper = "@s/.snapshots/7/snapshot";
    let etc = format!("{snapper}/etc");
    let on_lines = |opts: &str| {
        let v = layout(
            &[(257, "@home", 0, false), (258, "@old", 257, true)],
            &[("/home", "@home"), ("/mnt/old", "@old")],
            &[
                ("/home", "subvol=@home"),
                ("/mnt/old", &format!("{opts}subvol=@old")),
            ],
        );
        let nested = layout(
            &[
                (257, "@home", 0, false),
                (258, snapper, 257, true),
                (259, &etc, 0, false),
            ],
            &[("/home", "@home"), ("/mnt/top", "")],
            &[
                ("/home", "subvol=@home"),
                ("/media/etc", &format!("{opts}subvol={etc}")),
            ],
        );
        [
            (v, "@old", "it", "/mnt/old", "/mnt/old"),
            (
                chain_on_a_line(opts),
                "@s/2",
                "it",
                "/srv/old",
                "/mnt/top/@s/2",
            ),
            (
                nested,
                snapper,
                &*etc,
                "/media/etc",
                "/mnt/top/@s/.snapshots/7/snapshot",
            ),
        ]
    };
    for why in ["error: connection lost", "error: No space left on device"] {
        for (v, name, what, at, from) in on_lines("") {
            let r = Restore::new("needed", v);
            r.b.write("bad", &format!("1a2b3c4d:{from}\n"));
            r.b.write("why", why);
            let (code, _, err) = r.load(&["--through", "restore"]);
            assert_eq!(code, EXIT_FAILED, "{name}: {err}");
            let said = format!(
                "the btrfs snapshot {name} couldn't be restored, and is a part of the live system, as fstab mounts {what} at {at} without nofail or noauto: "
            );
            assert!(err.contains(&said) && err.contains(why), "{err}");
            assert!(!r.t.p(&status::restore_done_marker()).exists());
            // It goes on from there.
            r.b.write("bad", "");
            let (code, _, err) = r.load(&["--through", "restore"]);
            assert_eq!(code, EXIT_OK, "{err}");
            assert_eq!(r.b.from(name), format!("1a2b3c4d:{from}"));
        }
    }
    for opts in ["nofail,", "noauto,"] {
        for (v, name, _, _, from) in on_lines(opts) {
            let r = Restore::new("not-needed", v);
            r.b.write("bad", &format!("1a2b3c4d:{from}\n"));
            let (code, _, err) = r.load(&["--through", "restore"]);
            assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
            assert!(
                err.contains(&format!("  {name}: failed: error: connection lost")),
                "{err}"
            );
            assert!(r.t.p(&status::restore_done_marker()).exists());
        }
    }
    // The backup hasn't got the one that it is nested in: both are there, empty.
    let [_, _, (v, name, _, _, from)] = on_lines("");
    let r = Restore::new("needed-gone", v);
    r.b.write("gone", &format!("1a2b3c4d:{from}\n"));
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(r.b.id(name).is_some() && r.b.id(&etc).is_some(), "{err}");
}

/// One of the live system's that the backup hasn't got: an empty subvolume with its
/// ID, no failure, and status has it, so that nobody misses its files.
#[test]
fn a_live_one_that_the_backup_hasnt_got() {
    let work = layout(
        &[(257, "@home", 0, false), (258, "@work", 257, false)],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let www = layout(
        &[(257, "@home", 0, false), (258, "@www", 257, true)],
        &[("/home", "@home"), ("/srv/www", "@www")],
        &[("/home", "subvol=@home"), ("/srv/www", "subvol=@www")],
    );
    for (v, name, at) in [
        (work, "@work", "/mnt/top/@work"),
        (www, "@www", "/srv/www"),
        (chain_on_a_line(""), "@s/2", "/mnt/top/@s/2"),
    ] {
        let mut r = Restore::new("live-gone", v);
        if name == "@www" {
            r.b.write("next", "258");
            r.b.subvolume(name);
        }
        let id = r.b.id(name);
        r.b.write("gone", &format!("1a2b3c4d:{at}\n"));
        let (code, _, err) = r.load(&["--through", "restore"]);
        assert_eq!(code, EXIT_OK, "{err}");
        assert!(
            err.contains(&format!("{name}: the backup hasn't got it")),
            "{err}"
        );
        assert!(
            r.b.id(name).is_some() && (id.is_none() || r.b.id(name) == id),
            "{err}"
        );
        assert_eq!(
            std::fs::read_dir(r.b.top(name)).unwrap().count(),
            0,
            "{err}"
        );
        let st = r.status();
        let missing = st
            .get("snapshots_missing")
            .and_then(Value::as_array)
            .unwrap();
        assert_eq!(missing.len(), 1, "{}", st.compact());
        let has = ["path", "state", "at"].map(|k| missing[0].get_str(k).unwrap());
        assert_eq!(has, [name, "not-in-backup", at]);
        assert_eq!(row(&st, "restore").0, "done");
        // It can't be left empty either.
        r.fails = &[" btrfs-snapshot aside "];
        r.b.write(WHOLE, "");
        let (code, _, err) = r.load(&["--only", "restore"]);
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert!(
            err.contains(&format!("the btrfs snapshot {name} couldn't be restored")),
            "{err}"
        );
        assert!(err.contains("the backup hasn't got it"), "{err}");
    }
}

/// The source has a subvolume by a name that load gives what isn't whole yet, left
/// by an earlier restore that failed: load takes other names, and both come back.
#[test]
fn the_source_has_such_a_name() {
    let old = ".bko-holt-unfinished-258";
    let at = |sv: &str| format!("1a2b3c4d:/mnt/top/{sv}");
    // (Of another snapshot, and with its own ID.)
    for subs in [
        &[(258, "@s/9", 257, true), (259, old, 257, true)][..],
        &[(258, old, 257, true), (259, "@s/9", 258, true)],
    ] {
        let subs = [&[(257, "@home", 0, false)], subs].concat();
        let v = layout(
            &subs,
            &[("/home", "@home"), ("/mnt/top", "")],
            &[("/home", "subvol=@home")],
        );
        let id = |sv: &str| subs.iter().find(|s| s.1 == sv).map(|s| s.0);
        let r = Restore::new("such-a-name", v);
        r.b.write("bad", &format!("{}\n", at("@s/9")));
        let (code, _, err) = r.load(&["--through", "restore"]);
        assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
        assert_eq!((r.b.from(old), r.b.id(old)), (at(old), id(old)), "{err}");
        let kept = format!(".bko-holt-unfinished-2-{}", id("@s/9").unwrap());
        assert_eq!(r.b.names(), [&*kept, old, "@home"], "{err}");
        assert!(
            err.contains(&format!("what could be restored is in {kept}")),
            "{err}"
        );
        r.b.write("bad", "");
        let (code, _, err) = r.load(&["--only", "restore"]);
        assert_eq!(code, EXIT_OK, "{err}");
        for sv in [old, "@s/9"] {
            assert_eq!((r.b.from(sv), r.b.id(sv)), (at(sv), id(sv)), "{err}");
        }
        assert_eq!(r.b.names(), [old, "@home", "@s"]);
    }
}

/// The start: a line of fstab without `nofail` or `noauto` names a snapshot that
/// wasn't mounted.  Where the stage ends well, a subvolume is at its path, with its
/// ID.
#[test]
fn a_line_of_fstab_finds_a_subvolume() {
    for opts in ["nofail,", "noauto,"] {
        let r = Restore::new("start-nofail", chain_on_a_line(opts));
        r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
        let (code, _, err) = r.load(&["--through", "restore"]);
        assert_eq!((code, r.b.id("@s/2")), (EXIT_SNAPSHOTS, None), "{err}");
    }
    // The backup hasn't got it.
    let r = Restore::new("start-gone", chain_on_a_line(""));
    r.b.write("gone", "1a2b3c4d:/mnt/top/@s/2\n");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!((code, r.b.id("@s/2")), (EXIT_OK, Some(259)), "{err}");
    // Not even an empty one can be made.
    let mut r = Restore::new("start-none", chain_on_a_line(""));
    r.b.write("no-create", "");
    r.b.write("no-snapshot", "");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!((code, r.b.id("@s/2")), (EXIT_FAILED, None), "{err}");
    assert!(
        err.contains("as fstab mounts it at /srv/old without nofail"),
        "{err}"
    );
    assert!(!r.t.p(&status::restore_done_marker()).exists());
    // Nor can the top level be mounted.
    for f in ["no-create", "no-snapshot"] {
        std::fs::remove_file(r.b.path(f)).unwrap();
    }
    r.fails = &["\nmount -t btrfs -o subvolid=5,"];
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_FAILED, "{err}");
}

/// One that couldn't be put aside: what the run says of it isn't what it found
/// of the one before.
#[test]
fn what_is_left_of_each() {
    let mut r = Restore::new("left-of-each", two_snapshots());
    r.b.write("bad", "1a2b3c4d:/mnt/a\n1a2b3c4d:/mnt/b\n");
    r.fails =
        &[" btrfs-snapshot aside /run/bko-holt/btrfs/b7b7b7b7-0000-4000-8000-000000000003 @b "];
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let line = |n: &str| {
        err.lines()
            .rfind(|l| l.contains(&format!("  {n}: ")))
            .unwrap()
    };
    assert!(line("@a").contains("unfinished-258"), "{err}");
    assert!(
        line("@b").contains("may still be there") && !line("@b").contains("unfinished"),
        "{err}"
    );
}

/// The backup has snapper's record of a snapshot that is there from an earlier
/// restore: the record stays when the second one fails.
#[test]
fn the_record_of_one_that_stays() {
    let snapper = "@snapshots/7/snapshot";
    let v = layout(
        &[(257, "@home", 0, false), (258, snapper, 257, true)],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let r = Restore::new("old-record", v);
    let record = format!("{TOP}/@snapshots/7/info.xml");
    r.b.write(&record, "<snapshot/>");
    assert_eq!(r.load(&["--through", "restore"]).0, EXIT_OK);
    r.b.write(WHOLE, "");
    r.b.write("bad", &format!("1a2b3c4d:/mnt/top/{snapper}\n"));
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(
        r.b.path(&record).exists() && r.b.id(snapper).is_some(),
        "{err}"
    );
}

/// What the backup hasn't got and can't be put aside either is a failure.
#[test]
fn one_that_the_backup_hasnt_got_and_that_stays() {
    let mut r = Restore::new("gone-stays", two_snapshots());
    r.b.write("gone", "1a2b3c4d:/mnt/a\n");
    r.fails = &[" btrfs-snapshot aside "];
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(
        err.contains("@a: ") && err.contains("the backup hasn't got it"),
        "{err}"
    );
}

/// The backup has snapper's record of a snapshot, but not the snapshot: the record
/// goes, and that is said, with its name.  status names the snapshot, and has
/// nothing left to do for it.
#[test]
fn a_record_of_one_that_the_backup_hasnt_got() {
    let snapper = "@snapshots/7/snapshot";
    let v = layout(
        &[(257, "@home", 0, false), (258, snapper, 257, true)],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let r = Restore::new("gone-record", v);
    r.b.write(&format!("{TOP}/@snapshots/7/info.xml"), "<snapshot/>");
    r.b.write("gone", &format!("1a2b3c4d:/mnt/top/{snapper}\n"));
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(!r.b.top("@snapshots/7/info.xml").exists());
    let file = "/mnt/top/@snapshots/7/info.xml";
    assert!(err.contains(snapper) && err.contains(file), "{err}");
    let (code, _, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    let st = r.status();
    let missing = st
        .get("snapshots_missing")
        .and_then(Value::as_array)
        .unwrap();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].get_str("path"), Some(snapper));
    assert_eq!(missing[0].get_str("state"), Some("not-in-backup"));
    assert_eq!(
        missing[0].at(&["gone"]).unwrap().compact(),
        format!("[\"{file}\"]")
    );
    assert_eq!(
        (st.get_str("next"), st.get_bool("all_done")),
        (None, Some(true)),
        "{}",
        st.compact()
    );
}

/// What a stopped run left under a temporary name isn't taken for what could be
/// restored of another snapshot.
#[test]
fn a_leftover_of_another_snapshot() {
    let r = Restore::new("leftover", two_snapshots());
    for old in [".bko-holt-unfinished", ".bko-holt-unfinished-258-copy"] {
        r.b.subvolume(old);
        r.b.write(&format!("{TOP}/{old}/from"), "ANOTHER");
    }
    r.b.write("next", "258");
    r.b.write(&format!("{TOP}/@home/a"), "live");
    r.b.write("bad", "1a2b3c4d:/mnt/a\n");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let kept = ".bko-holt-unfinished-258";
    assert!(
        r.b.from(kept).is_empty() && r.b.top(kept).join("a").exists(),
        "{err}"
    );
    // One that goes well leaves no such name either.
    let r = Restore::new("leftover-ok", two_snapshots());
    r.b.subvolume(".bko-holt-unfinished-258-copy");
    r.b.write("next", "258");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(
        (code, r.b.names()),
        (EXIT_OK, ["@a", "@b", "@home"].map(String::from).to_vec()),
        "{err}"
    );
}

/// A snapshot that is whole is never deleted: not when it can't be put in its
/// place for want of room, nor when a restart lost the list of the whole ones and
/// the disk is full now.  Nor is one emptied that was found in its place.
#[test]
fn a_whole_one_is_never_deleted() {
    // (Once: the room of what was deleted is there a moment later.)
    let r = Restore::new("whole-once", chain());
    r.b.write("no-move", "once");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!((code, r.b.id("@s/1")), (EXIT_OK, Some(258)), "{err}");
    let r = Restore::new("whole-move", chain());
    r.b.write("no-move", "");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_eq!(
        r.b.from(".bko-holt-unfinished-258"),
        "1a2b3c4d:/mnt/top/@s/1",
        "{err}"
    );
    std::fs::remove_file(r.b.path("no-move")).unwrap();
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!((code, r.b.id("@s/1")), (EXIT_OK, Some(258)), "{err}");
    for (name, v, all) in [
        (
            "whole-unmounted",
            chain(),
            [("@s/1", "/mnt/top/@s/1"), ("@s/2", "/mnt/top/@s/2")],
        ),
        (
            "whole-mounted",
            two_snapshots(),
            [("@a", "/mnt/a"), ("@b", "/mnt/b")],
        ),
    ] {
        let r = Restore::new(name, v);
        assert_eq!(r.load(&["--through", "restore"]).0, EXIT_OK);
        r.b.write(WHOLE, "");
        r.b.write("bad", &format!("1a2b3c4d:{}\n", all[0].1));
        r.b.write("why", "error: No space left on device");
        let ids = all.map(|x| r.b.id(x.0));
        let (code, _, err) = r.load(&["--only", "restore"]);
        assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
        assert_eq!(all.map(|x| r.b.id(x.0)), ids, "{err}");
        for (path, at) in all {
            assert_eq!(r.b.from(path), format!("1a2b3c4d:{at}"), "{err}");
        }
        assert!(
            err.contains("what an earlier restore left there is still in its place"),
            "{err}"
        );
    }
}

/// A second try of a mounted snapshot starts from what it is a snapshot of, not
/// from the empty subvolume that the first left in its place: else it shares
/// nothing.
#[test]
fn a_second_try_shares_again() {
    let r = Restore::new("second", two_snapshots());
    r.b.write(&format!("{TOP}/@home/a"), "live");
    r.b.write("bad", "1a2b3c4d:/mnt/a\n");
    for why in ["error: connection lost", "error: No space left on device"] {
        r.b.write("why", why);
        let (code, _, err) = r.load(&["--only", "restore"]);
        assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
        assert!(r.b.id("@a").is_some() && !r.b.top("@a/a").exists(), "{err}");
    }
    r.b.write("bad", "");
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(
        r.b.top("@a/a").exists() && r.b.from("@a") == "1a2b3c4d:/mnt/a",
        "{err}"
    );
    assert_eq!(r.b.names(), ["@a", "@b", "@home"]);
}

/// @home and its snapshots SUBS (`chain`'s form), each seen through the top level's
/// mount, with the extra LINES of fstab.
fn with_lines(subs: &[(u64, &str, u64, bool)], lines: &[(&str, &str)]) -> Value {
    let subs = [&[(257, "@home", 0, false)], subs].concat();
    let lines = [&[("/home", "subvol=@home")], lines].concat();
    layout(&subs, &[("/home", "@home"), ("/mnt/top", "")], &lines)
}

/// What a failed snapshot leaves takes no ID that a later one needs: @a fails, and @b,
/// which a line of fstab mounts by its ID, has that all the same, at each try.  The
/// other way round it is @a that is tried again in the subvolume that has its ID.
#[test]
fn a_failed_one_takes_no_others_id() {
    let subs = [(258, "@a", 257, true), (259, "@b", 257, true)];
    for (a, b) in [
        ("nofail,subvol=@a", "nofail,subvolid=259"),
        ("nofail,subvolid=258", "subvolid=259"),
        ("nofail,subvol=@a", "subvol=@b"),
    ] {
        for why in ["error: connection lost", "error: No space left on device"] {
            let lines = [("/mnt/a", a), ("/mnt/b", b)];
            for v in [
                with_lines(&subs, &lines),
                layout(
                    &[&[(257, "@home", 0, false)], &subs[..]].concat(),
                    &[("/home", "@home"), ("/mnt/a", "@a"), ("/mnt/b", "@b")],
                    &[&[("/home", "subvol=@home")], &lines[..]].concat(),
                ),
            ] {
                let mounted = v.compact().contains(r#""target":"/mnt/a""#);
                let r = Restore::new("others-id", v);
                let at = if mounted { "/mnt/a" } else { "/mnt/top/@a" };
                r.b.write("bad", &format!("1a2b3c4d:{at}\n"));
                r.b.write("why", why);
                let (code, _, err) = r.load(&["--through", "restore"]);
                assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
                let is_by_id = |line: &str| line.contains("subvolid");
                assert!(!is_by_id(b) || r.b.id("@b") == Some(259), "{a} {b}: {err}");
                if is_by_id(a) {
                    assert_eq!((r.b.id("@a"), &*r.b.from("@a")), (Some(258), ""), "{err}");
                }
                r.b.write("bad", "");
                for _ in 0..2 {
                    let (code, _, err) = r.load(&["--only", "restore"]);
                    assert_eq!(code, EXIT_OK, "{err}");
                    for (sv, id, line) in [("@a", 258, a), ("@b", 259, b)] {
                        assert!(r.b.from(sv).ends_with(sv.trim_start_matches('@')), "{err}");
                        assert!(!is_by_id(line) || r.b.id(sv) == Some(id), "{sv}: {err}");
                    }
                    assert_eq!(r.b.names(), ["@a", "@b", "@home"]);
                }
            }
        }
    }
}

/// Where the ID that a line of fstab goes by can't be given back after all, the run
/// says which subvolume that line would mount, and what to write there.
#[test]
fn an_id_that_is_lost_is_said() {
    let subs = [(258, "@a", 257, true), (259, "@b", 257, true)];
    let r = Restore::new(
        "lost-id",
        with_lines(&subs, &[("/mnt/b", "nofail,subvolid=259")]),
    );
    r.b.write("next", "259");
    r.b.subvolume("@other");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let said = "@b: it has the ID 261 here, and fstab's line for /mnt/b goes by the ID 259: that would mount @other, the wrong one; in the restored system, put subvol=@b there, in place of subvolid=259";
    assert!(err.contains(said), "{err}");
    assert_eq!(r.b.from("@b"), "1a2b3c4d:/mnt/top/@b");
}

/// The same where the plan knows it already (@s/a, with the higher ID, was written
/// first): a line without `nofail` would stop the start, so the run ends with 7 and
/// says what to change before that, and where.  To try again wouldn't help.
#[test]
fn an_id_that_was_never_to_be_had_is_said() {
    let subs = [(258, "@s/b", 257, true), (260, "@s/a", 257, true)];
    for (opts, how) in [
        (
            "subvolid=258",
            "BEFORE you restart, put subvol=@s/b in place of subvolid=258 in /mnt/bko-target/etc/fstab, or the system stops as it starts; if that file isn't there any more, run load again with --only open (",
        ),
        (
            "nofail,subvolid=258",
            "in the restored system, put subvol=@s/b there, in place of subvolid=258",
        ),
    ] {
        let mut v = with_lines(&subs, &[("/mnt/b", opts)]);
        let all = v.at_mut(&["storage", "btrfs", "0", "subvolumes"]).unwrap();
        for x in all.as_array_mut().unwrap() {
            if x.get("id").and_then(Value::as_u64) == Some(258) {
                x.put("gen", 700u64);
            }
        }
        let r = Restore::new("never-had", v);
        for until in ["restore", "close"] {
            let (code, _, err) = r.load(&["--through", until]);
            assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
            let err = err.replace(&*r.t.p("/").to_string_lossy(), "");
            let said = format!(
                "@s/b: it has the ID 261 here, and fstab's line for /mnt/b goes by the ID 258: that finds nothing to mount; {how}"
            );
            assert!(err.contains(&said), "{err}");
            for no in ["To try them again", "start without them"] {
                assert!(opts.contains("nofail") || !err.contains(no), "{err}");
            }
        }
        assert!(r.t.p(&status::boot_marker()).exists());
    }
}

/// Three old snapshots of @home and then @work, a writable copy: the live system's.
fn old_and_live(work_of: u64) -> Value {
    let subs = [
        (258, "@s/1", 257, true),
        (259, "@s/2", 257, true),
        (260, "@s/3", 257, true),
        (261, "@work", work_of, false),
    ];
    with_lines(&subs, &[("/mnt/old", "noauto,subvolid=259")])
}

/// Without room for one of the live system's, the others that this run made go, the
/// oldest first, one at a time, until it fits; each is named, and they are tried again
/// at the next run.  What an ID is needed of stays, empty.
#[test]
fn a_live_one_without_room() {
    let r = Restore::new("live-room", old_and_live(257));
    let work = "1a2b3c4d:/mnt/top/@work";
    r.b.write("full-with", &format!("{work} @s/1\n{work} @s/2\n"));
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_eq!(r.b.from("@work"), work, "{err}");
    let ids = ["@s/1", "@s/2", "@s/3", "@work"].map(|p| r.b.id(p));
    assert_eq!(ids, [None, Some(259), Some(260), Some(261)], "{err}");
    assert_eq!(
        (&*r.b.from("@s/2"), r.b.from("@s/3").is_empty()),
        ("", false)
    );
    let why = "skipped, no room: deleted again, as @work, which the live system needs, had no room";
    let end = err.find("2 of 3 btrfs snapshots weren't").unwrap();
    for (now, n) in [(&err[..end], 1), (&err[end..], 1)] {
        for sv in ["@s/1", "@s/2"] {
            assert_eq!(
                now.matches(&format!("{sv}: {why}")).count(),
                n,
                "{sv}: {err}"
            );
        }
        assert!(
            now.find("@s/1: ") < now.find("@s/2: ") && !now.contains("@s/3"),
            "{err}"
        );
    }
    // Room again: only those two are made.
    r.b.write("full-with", "");
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_OK, "{err}");
    let made = ["1a2b3c4d:/mnt/top/@s/1", "1a2b3c4d:/mnt/top/@s/2"];
    assert_eq!(
        (r.restored(), r.b.id("@s/2")),
        (made.map(String::from).to_vec(), Some(259))
    );
}

/// What doesn't go for it: what it is a copy of, what an earlier run made, and what is
/// only maybe that.  Where it still has no room, the stage fails and says so.
#[test]
fn what_stays_though_a_live_one_has_no_room() {
    let work = "1a2b3c4d:/mnt/top/@work";
    let all = ["@s/1", "@s/2", "@s/3"];
    let full = |svs: &[&str]| {
        svs.iter()
            .map(|sv| format!("{work} {sv}\n"))
            .collect::<String>()
    };
    // Its base.
    let r = Restore::new("live-base", old_and_live(258));
    r.b.write("full-with", &full(&["@s/3"]));
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(
        (code, r.b.from("@work")),
        (EXIT_SNAPSHOTS, work.into()),
        "{err}"
    );
    assert!(
        r.b.id("@s/1") == Some(258) && r.b.id("@s/3").is_none(),
        "{err}"
    );
    let r = Restore::new("live-never", old_and_live(258));
    r.b.write("full-with", &full(&["@s/1"]));
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!((code, r.b.id("@s/1")), (EXIT_FAILED, Some(258)), "{err}");
    let said = "the btrfs snapshot @work couldn't be restored, and is a part of the live system: ";
    let advice = "it doesn't fit, not even without the snapshots @s/2, @s/3: use a bigger disk";
    assert!(err.contains(said) && err.contains(advice), "{err}");
    assert!(!r.t.p(&status::restore_done_marker()).exists());
    // One that can't be deleted isn't said to be gone.
    let r = Restore::new("live-stuck", old_and_live(257));
    r.b.write("full-with", &full(&["@s/3"]));
    r.b.write("no-delete", "");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!((code, r.b.id("@s/1")), (EXIT_FAILED, Some(258)), "{err}");
    let said = "@s/1: skipped, no room: to be deleted again, as @work, which the live system needs, had no room, but that failed";
    assert!(err.contains(said) && !err.contains("@s/1: skipped, no room: deleted"), "{err}");
    // Those of an earlier run: with its list, and without, as after a restart.
    for list in [true, false] {
        let r = Restore::new("live-earlier", old_and_live(257));
        r.b.write("bad", &format!("{work}\n"));
        let (code, _, err) = r.load(&["--through", "restore"]);
        assert_eq!(code, EXIT_FAILED, "{err}");
        assert!(
            err.contains("run the restore stage again: it goes on from there"),
            "{err}"
        );
        let ids = all.map(|p| r.b.id(p));
        r.b.write("bad", "");
        r.b.write("full-with", &full(&all));
        if !list {
            r.b.write(WHOLE, "");
        }
        let (code, _, err) = r.load(&["--only", "restore"]);
        assert_eq!(code, EXIT_FAILED, "{err}");
        let advice = "it doesn't fit: delete some of the old snapshots that this run didn't make, by hand (@s/1, @s/2), and run the restore stage again, or use a bigger disk";
        assert!(err.contains(advice), "{err}");
        assert_eq!(all.map(|p| r.b.id(p)), ids, "{err}");
        assert!(all.iter().all(|p| !r.b.from(p).is_empty()));
    }
}

/// What failed for another reason goes too, and one that keeps its place is emptied;
/// and what a live one is made from is made though the disk was full before.
#[test]
fn what_else_makes_room_for_a_live_one() {
    let work = "1a2b3c4d:/mnt/top/@work";
    let r = Restore::new("room-of-failed", old_and_live(257));
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/1\n");
    r.b.write("full-with", &format!("{work} .bko-holt-unfinished-258\n"));
    r.b.write(&format!("{TOP}/@home/a"), "live");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(
        (code, r.b.from("@work")),
        (EXIT_SNAPSHOTS, work.into()),
        "{err}"
    );
    assert_eq!(r.b.names(), ["@home", "@s", "@work"], "{err}");
    assert!(
        err.contains("@s/1: failed: error: connection lost; deleted again"),
        "{err}"
    );
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@old", 257, true),
            (259, "@work", 257, false),
            (262, "@var", 0, false),
        ],
        &[
            ("/home", "@home"),
            ("/mnt/old", "@old"),
            ("/var", "@var"),
            ("/mnt/top", ""),
        ],
        &[
            ("/home", "subvol=@home"),
            ("/mnt/old", "nofail,subvolid=258"),
            ("/var", "subvol=@var"),
        ],
    );
    let r = Restore::new("room-in-place", v);
    r.b.subvolume("@old");
    let at = |n: u32, p: &str| {
        format!("{n} 36 253:19 / /mnt/bko-target{p} rw,relatime - btrfs /dev/vdb3 rw\n")
    };
    r.t.file(
        MOUNTINFO,
        &[MOUNTS, &at(41, "/var"), &at(42, "/mnt/old")].concat(),
    );
    r.b.write("full-with", &format!("{work} @old\n"));
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(
        (code, r.b.from("@work")),
        (EXIT_SNAPSHOTS, work.into()),
        "{err}"
    );
    assert_eq!(
        (r.b.id("@old"), &*r.b.from("@old")),
        (Some(258), ""),
        "{err}"
    );
    assert!(err.contains("/mnt/old is empty"), "{err}");
    // @s/1 finds no room; @s/2 isn't tried, but @s/3 is, as @work is a copy of it.
    let r = Restore::new("room-base", old_and_live(260));
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/1\n");
    r.b.write("why", "error: No space left on device");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(!r.restored().iter().any(|x| x.ends_with("@s/2")), "{err}");
    assert_eq!(r.b.from("@s/3"), "1a2b3c4d:/mnt/top/@s/3", "{err}");
}

/// Timeshift keeps one record for the @ and the @home of a snapshot, and deletes
/// what has none: it stays while one of them is there.
#[test]
fn timeshifts_record_stays_for_the_other_one() {
    let home = TS.replace("/@", "/@home");
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, TS, 256, false),
            (259, &home, 257, false),
        ],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let dir = TS.strip_suffix("/@").unwrap();
    let info = format!("{TOP}/{dir}/info.json");
    for (bad, stays) in [
        (vec![&home[..]], true),
        (vec![TS], true),
        (vec![TS, &home], false),
    ] {
        let r = Restore::new("timeshift", v.clone());
        r.b.write(&info, "{}");
        let bad: String = bad
            .iter()
            .map(|x| format!("1a2b3c4d:/mnt/top/{x}\n"))
            .collect();
        r.b.write("bad", &bad);
        let (code, _, err) = r.load(&["--through", "restore"]);
        assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
        assert_eq!(r.b.path(&info).exists(), stays, "{bad}: {err}");
        assert_eq!(err.contains("info.json"), !stays, "{bad}: {err}");
    }
}

/// A subvolume nested in a snapshot that is in its place, where a symlink is on the way
/// to it now: it comes back as a directory.  The user is told, not the log alone, in the
/// text and in the events, once.  With a folder there nothing is said.
#[test]
fn a_nested_one_that_comes_back_as_a_directory_is_said() {
    let snapshot = "@s/.snapshots/7/snapshot";
    let nested = format!("{snapshot}/w/d");
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, snapshot, 257, true),
            (259, &nested, 0, false),
        ],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let said = format!(
        "warning: {nested}: comes back as a directory, not as a subvolume, as {snapshot}/w is a symlink now"
    );
    for is_link in [true, false] {
        for how in [&["--only", "restore"][..], &["--only", "restore", "--json"]] {
            let r = Restore::new("nested-link", v.clone());
            // As after a restart: there, with files, and not known to be whole.
            r.b.subvolume(snapshot);
            let real = r.b.top(snapshot).join("real");
            std::fs::create_dir(&real).unwrap();
            let w = r.b.top(snapshot).join("w");
            if is_link {
                std::os::unix::fs::symlink("real", &w).unwrap();
            } else {
                std::fs::create_dir(&w).unwrap();
            }
            let (code, evs, err) = r.load(how);
            assert_eq!(code, EXIT_OK, "{err}");
            assert_eq!(r.b.id(&nested).is_none(), is_link, "{err}");
            assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0, "{err}");
            let times = usize::from(is_link);
            let line = format!("bko-holt load: restore: {said}\n");
            assert_eq!(err.matches(&line).count(), times, "{how:?}: {err}");
            let warnings = of_kind(&evs, "warning");
            let its = warnings.iter().filter(|e| e.get_str("text") == Some(&said));
            assert_eq!(its.count(), times, "{how:?}: {evs:?}");
        }
    }
}
