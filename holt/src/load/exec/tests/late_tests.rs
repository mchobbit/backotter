//! What a run does where a btrfs snapshot can't be made (load/late.rs): the
//! executor with the plan's real scripts, on programs that stand in for btrfs
//! and the archiver (`mounted_tests::Bench`).

use super::*;
use crate::load::late::{self, Kind, Late};
use crate::load::shared::mounted_tests::{Bench, chain, two_snapshots};

const MOUNTS: &str = "36 35 253:19 / /mnt/bko-target rw,relatime - btrfs /dev/vdb3 rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n38 36 253:19 / /mnt/bko-target/home rw,relatime - btrfs /dev/vdb3 rw\n39 36 253:19 / /mnt/bko-target/mnt/top rw,relatime - btrfs /dev/vdb3 rw\n";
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
            let text = c.shell();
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
        self.ran.borrow().iter().any(|c| c.shell().contains(what))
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
    let why = "sh failed (exit status: 1): error: connection lost";
    let first = err.find("restore: WARNING: a btrfs snapshot, the restore goes on without it: @s/2");
    let last = err.find(&format!(
        "WARNING:   @s/2: failed: {why}; what could be restored is in {kept}\n"
    ));
    assert!(first.is_some() && first < last, "{err}");
    let said = "the system's own files are restored, but 1 of its 3 btrfs snapshots aren't, or not wholly:";
    assert!(err.contains(said) && err.contains("still in the backup"), "{err}");
    assert!(!err.contains("@s/1") && !err.contains("@s/3"), "{err}");
    assert!(r.t.p(&status::restore_done_marker()).exists() && !evs.is_empty());
    // Boot is next, and the snapshot is named.
    let st = r.status();
    let (state, why) = row(&st, "restore");
    assert!(state == "done" && why.contains("1 of its 3") && why.contains("@s/2"), "{why}");
    assert_eq!(st.get_str("next"), Some("boot"));
    let ids = here(&r);
    let (code, evs, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}{evs:?}");
    assert!(r.restored().is_empty() && here(&r) == ids);
    let ran: Vec<_> = of_kind(&evs, "stage_done").iter().map(|e| e.get_str("stage").unwrap()).collect();
    assert_eq!(ran, ["boot", "close"]);
    assert!(err.contains("the system is restored and complete, but 1 of its 3") && err.contains("@s/2: failed"), "{err}");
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
    assert!(text.contains("next: mount") && text.contains("1 of its 3"), "{text}");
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
#[test]
fn a_full_disk_ends_the_snapshots() {
    let r = Restore::new("late-full", chain());
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    r.b.write("why", "error: writing /x: No space left on device (os error 28)\nerror: gave up");
    let (code, _, err) = r.load(&["--through", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_eq!(r.b.names(), ["@home", "@s"], "{err}");
    assert!(r.b.id("@s/1") == Some(258) && r.b.id("@s/3").is_none());
    let restored = r.restored();
    assert!(!restored.iter().any(|x| x.ends_with("@s/3")), "{restored:?}");
    let end = err.rfind("the system's own files are restored, but 2 of its 3").unwrap();
    let end = &err[end..];
    assert!(end.contains("  @s/2: failed: no room\n") && end.contains("  @s/3: skipped, no room\n"), "{end}");
    assert!(r.t.p(&status::restore_done_marker()).exists());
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
    let said = "the backup hasn't got the btrfs snapshot @s/2, so it isn't made";
    assert!(err.contains(said) && !err.contains("damaged"), "{err}");
    assert!(of_kind(&evs, "warning").iter().any(|e| e.get_str("text").unwrap().contains(said)));
    assert_eq!(r.b.names(), ["@home", "@s"]);
    assert_eq!((r.b.id("@s/2"), r.b.id("@s/3")), (None, Some(260)));
    assert!(r.status().get("snapshots_missing").is_none());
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
    assert_eq!(one[0].get_str("kept_as"), Some(".bko-holt-unfinished-259"));
    assert!(one[0].get_str("cause").unwrap().contains("connection lost"));
    let n = names(&evs);
    assert_eq!(n[n.len() - 3..], ["stage_done", "failed", "end"]);
    let (f, end) = (&evs[evs.len() - 2], &evs[evs.len() - 1]);
    assert_eq!(f.get_str("code"), Some("snapshots_failed"));
    let missing = f.get("missing").and_then(Value::as_array).unwrap();
    assert_eq!(missing.len(), 1);
    assert!(missing[0].get_str("text").unwrap().starts_with("@s/2: failed: "));
    assert_eq!((one[0].get_str("at"), missing[0].get_str("at")), (Some("/mnt/top/@s/2"), Some("/mnt/top/@s/2")));
    assert_eq!((end.get_u64("exit"), end.get_u64("snapshots_missing")), (Some(7), Some(1)));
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
    r.b.write("bad", "1a2b3c4d:/mnt/a\n");
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(err.contains("; /mnt/a is empty\n"), "{err}");
    assert!(r.ran("sh /mnt/bko-target/mnt/b --run mount") && !r.ran("sh /mnt/bko-target/mnt/a --run mount"));
    assert!(r.ran("umount /run/bko-holt/btrfs/") && r.ran("atimes.before"));
    assert!(r.b.id("@a").is_some() && r.b.from("@a").is_empty());
    assert_eq!(r.b.from("@b"), "1a2b3c4d:/mnt/b");
    assert_eq!(r.b.names(), [".bko-holt-unfinished-258", "@a", "@b", "@home"]);
    // Not put aside either: that is said.
    r.fails = &["; stays=$6; beside=$7;"];
    let (_, _, err) = r.load(&["--only", "restore"]);
    assert!(err.contains("what is there of it is NOT complete and must be deleted"), "{err}");
    // Restored, but without its flag, or not mounted: it isn't empty.
    r.b.write("bad", "");
    r.fails = &["@b ro true", "sh /mnt/bko-target/mnt/a --run mount"];
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(err.contains("@b: restored, but it isn't read-only: "), "{err}");
    assert!(err.contains("@a: restored, but it isn't mounted at /mnt/a: ") && !err.contains("is empty"), "{err}");
    // The top level can't be mounted: none of them, and the stage goes on.
    r.fails = &["\nmount -t btrfs -o subvolid=5,"];
    r.b.write(WHOLE, "");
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
    assert_eq!((r.turn(&a), r.state(&a)), (Turn::Run, None));
    // Its flag only: it is there.
    assert_eq!(r.fail(&of("a", Kind::ReadOnly), "sh failed", Some(1)), None);
    assert_eq!(r.turn(&a), Turn::Run);
    assert_eq!(r.fail(&a, "sh failed (exit status: 1):\n    x\n    last", Some(1)), None);
    assert_eq!(r.failed[1].cause, "sh failed (exit status: 1): last");
    assert_eq!((r.turn(&a), r.turn(&of("a", Kind::Quota)), r.turn(&b)), (Turn::Skip, Turn::Skip, Turn::Run));
    // A quota that is full is as good as a full disk, but only on that btrfs.
    assert_eq!(r.fail(&b, "x: Disk quota exceeded", Some(1)), Some(late::NO_ROOM));
    assert_eq!(r.state(&of("c", Kind::Makes)), Some(late::NO_ROOM));
    assert_eq!(r.state(&of("c", Kind::Mounts)), None);
    let other = Late { fs: "v".into(), ..of("c", Kind::Makes) };
    assert_eq!(r.state(&other), None);
    r.fail(&of("c", Kind::Makes), "no room is left for it", Some(late::EXIT_NO_ROOM));
    assert!(r.failed[3].skipped && !r.failed[2].skipped);
    r.leave_out(&other);
    assert_eq!((r.turn(&other), r.failed.len()), (Turn::Skip, 4));
    // A step for all of them that fails keeps none of them.
    let all = Late { fs: "v".into(), ..Late::default() };
    r.fail(&all, "sync failed", Some(1));
    assert_eq!(r.turn(&of("d", Kind::Makes)), Turn::Run);
    r.fail(&Late { kind: Kind::Opens, ..all.clone() }, "mount failed", Some(32));
    let d = Late { fs: "v".into(), ..of("d", Kind::Makes) };
    assert!(matches!(r.turn(&d), Turn::Fail(_)) && r.turn(&all) == Turn::Skip && !r.can_undo(&d));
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
    assert!(m.text().starts_with("2 of its 5 btrfs snapshots aren't, or not wholly: "));
    let due = Missing { due: true, ..m };
    assert_eq!(Missing::read(&due.mark()), due);
    for bad in ["", "{", "{}", "[]", "{\"missing\": []}"] {
        let m = Missing::read(bad);
        assert!(m.due && !m.all.is_empty(), "{bad}");
    }
}
