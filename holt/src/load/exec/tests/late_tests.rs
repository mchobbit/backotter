//! What a run does where a btrfs snapshot can't be made (load/late.rs): the
//! executor with the plan's real scripts, on programs that stand in for btrfs
//! and the archiver (`mounted_tests::Bench`).

use super::tests::{assert_order, events_with, mkfs_leaves, names, of_kind, opts_of, restored};
use super::*;
use crate::load::late::Late;
use crate::load::shared::mounted_tests::{
    Bench, ROW, TOP, TS, chain, layout, line, short, short_chain, two_snapshots, with_row,
};
use crate::sys::FakeRunner;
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
    /// The step that a stop comes with (bko-rescue's), or a signal that ends it.
    stops: Option<&'static str>,
    killed: Option<&'static str>,
    /// The kernel's mounts once the mount stage has run.
    mounts: String,
}

impl Restore {
    /// The target disk made and mounted, @home on it, with ID 257.
    fn new(name: &str, v: Value) -> Self {
        let (t, _, _) = restored(name, "/usr/sbin/rustic-bko");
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
        let mut r = Self {
            b,
            s: Sys::new(t.root(), Box::new(FakeRunner::default()), true),
            lay,
            t,
            ran: RefCell::default(),
            fails: &[],
            stops: None,
            killed: None,
            mounts: MOUNTS.into(),
        };
        r.s = r.sys(Some("/dev/vdb3"));
        r
    }

    /// The machine, where the list on the bench's btrfs can be read by DEV.
    fn sys(&self, dev: Option<&str>) -> Sys {
        let mut runner = FakeRunner::default().with("/usr/sbin/rustic-bko --version", "rustic 0.12.0+backotter.4\n");
        let list = self.b.path(&format!("{TOP}/{}", crate::load::state::NAME));
        let print = dev.map(|dev| format!("unshare -m sh -c {} sh {dev}", crate::load::snapstage::PRINT_LIST));
        runner.files.extend(print.map(|print| (print, list)));
        Sys::new(self.t.root(), Box::new(runner), true)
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
        let is_stopped = std::cell::Cell::new(false);
        let step = |c: &Cmd,
                    log: &mut Option<std::fs::File>,
                    sys: &Sys,
                    ev: &mut Events<'_>,
                    at: &At|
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
                self.t.file(MOUNTINFO, self.mounts.as_str());
            } else if text.contains(" 1a2b3c4d /mnt/bko-target") {
                self.t.file("/mnt/bko-target/etc/fstab", "");
                self.t.file("/mnt/bko-target/etc/os-release", "ID=debian\n");
            } else if text.contains("cryptsetup open") {
                std::fs::copy(self.t.p("/inside"), self.t.p("/dev/mapper/cryptroot")).unwrap();
            }
            is_stopped.set(is_stopped.get() || self.stops.is_some_and(|x| text.contains(x)));
            if self.killed.is_some_and(|x| text.contains(x)) {
                let kill = Cmd::new(&["sh", "-c", "kill -TERM $PPID; exec sleep 20"]);
                return run_text(&kill, log, sys, ev, at);
            }
            let (code, out) = if self.fails.iter().any(|x| text.contains(x)) {
                (Some(1), "no such luck".to_string())
            } else if text.contains(" list-end ") && self.b.disks.is_none() {
                // (`LIST_END` itself: sharing's own test.)
                let own = c.argv.iter().position(|a| a == crate::load::shtools::RUN).unwrap();
                self.b.run(&Cmd::new(&c.argv[own + 1..]))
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
        events_with(&self.lay, &a, &self.s, &stages, &step, &|| is_stopped.get())
    }

    /// The live system is restored again, over what is there, and the snapshots after it.
    fn load_again(&self) -> (u8, Vec<Value>, String) {
        for only in ["restore", "boot"] {
            let (code, _, err) = self.load(&["--only", only]);
            assert_eq!(code, EXIT_OK, "{err}");
        }
        self.load(&["--only", "snapshots"])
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

    /// The list on the btrfs (load/state.rs).
    fn list(&self) -> String {
        self.b.read(&format!("{TOP}/{}", crate::load::state::NAME))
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
/// backup has.  What could be had of @s/2 is under the temporary name.  Close still
/// runs, and the run ends with 7 and names it, as it fails and at the end.  From then
/// on status names it and isn't done, the list of them stays, and the same load tries
/// it again, and only it: the live system is left alone.
#[test]
fn one_in_the_middle_of_a_chain_fails() {
    let r = Restore::new("late-chain", chain());
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    let (code, evs, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let here = |r: &Restore| ["@s/1", "@s/2", "@s/3"].map(|p| r.b.id(p));
    assert_eq!(here(&r), [Some(258), None, Some(260)], "{err}");
    assert_eq!(r.b.from("@s/1"), "1a2b3c4d:/mnt/top/@s/1");
    assert_eq!(r.b.from("@s/3"), "1a2b3c4d:/mnt/top/@s/3");
    assert!(r.b.is_ro("@s/1") && r.b.is_ro("@s/3"));
    let kept = ".bko-holt-unfinished-259";
    assert_eq!(r.b.names(), [kept, "@home", "@s"]);
    let why = "error: connection lost";
    let first = err.find("snapshots: WARNING: a btrfs snapshot, load goes on without it: @s/2");
    let last = err.find(&format!(
        "WARNING:   @s/2: failed: {why}; what could be restored is in {kept}\n"
    ));
    assert!(first.is_some() && first < last, "{err}");
    let said = "the system is restored and complete, but 1 of 3 btrfs snapshots wasn't restored completely:";
    assert!(err.contains(said) && err.contains("still in the backup"), "{err}");
    let how = "mount the btrfs with -o subvolid=5.  It takes up space.  You may delete it, with btrfs subvolume delete.";
    assert_eq!(err.matches(how).count(), 1, "{err}");
    assert!(!err.contains("@s/1") && !err.contains("@s/3"), "{err}");
    let ran: Vec<_> = of_kind(&evs, "stage_done").iter().map(|e| e.get_str("stage").unwrap()).collect();
    assert_eq!(ran[ran.len() - 4..], ["restore", "boot", "snapshots", "close"]);
    assert!(r.list().contains("\nbooted\n") && !r.ran(" list-end "), "{}", r.list());
    let st = r.status();
    let (state, why) = row(&st, "snapshots");
    assert!(state == "partly" && why.contains("1 of 3") && why.contains("@s/2"), "{state} {why}");
    assert_eq!((&*row(&st, "restore").0, &*row(&st, "boot").0), ("done", "done"));
    assert_eq!((st.get_str("next"), st.get_bool("all_done")), (Some("mount"), Some(false)), "{}", st.compact());
    let missing = st.get("snapshots_missing").and_then(Value::as_array).unwrap();
    assert_eq!(missing[0].get_str("path"), Some("@s/2"));
    let resume = st.at(&["resume", "stages"]).unwrap().compact();
    assert_eq!(resume, r#"["mount","snapshots","close"]"#);
    let text = r.status_text();
    assert!(text.contains("next: mount") && text.contains("1 of 3"), "{text}");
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
    let ids = here(&r);
    r.b.write("bad", "");
    let (code, evs, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}{evs:?}");
    assert!(!r.ran("grub-install") && !r.ran(" 1a2b3c4d /mnt/bko-target"));
    assert_eq!(r.restored(), ["1a2b3c4d:/mnt/top/@s/2"]);
    let now = here(&r);
    assert!((now[0], now[2]) == (ids[0], ids[2]) && now[1].is_some(), "{now:?}");
    assert_eq!(r.b.from("@s/2"), "1a2b3c4d:/mnt/top/@s/2");
    assert_eq!((r.b.names(), &*r.list()), (["@home", "@s"].map(String::from).to_vec(), ""));
    assert!(!mark.exists());
    let st = r.status();
    assert_eq!((st.get_str("next"), st.get_bool("all_done")), (None, Some(true)), "{}", st.compact());
}

/// Closed before the boot stage has run: boot still comes first, then the snapshots.
/// Let go by hand once it has run: only the snapshots are left.
#[test]
fn closed_or_let_go_out_of_turn() {
    let resume = |r: &Restore| {
        let st = r.status();
        assert_eq!((st.get_str("next"), st.get_bool("all_done")), (Some("mount"), Some(false)), "{}", st.compact());
        st.at(&["resume", "stages"]).unwrap().compact()
    };
    let r = Restore::new("late-turn", chain());
    assert_eq!(r.load(&["--through", "restore"]).0, EXIT_OK);
    assert_eq!(r.load(&["--only", "close"]).0, EXIT_OK);
    assert_eq!(resume(&r), r#"["mount","boot","snapshots","close"]"#);
    let (code, _, err) = r.load(&["--through", "close"]);
    assert_eq!((code, r.restored().len()), (EXIT_OK, 3), "{err}");
    assert!(r.ran("grub-install") && r.list().is_empty());
    let r = Restore::new("late-hand", chain());
    assert_eq!(r.load(&["--through", "boot"]).0, EXIT_OK);
    r.t.file(MOUNTINFO, "");
    assert_eq!(resume(&r), r#"["mount","snapshots","close"]"#);
    assert!(r.status_text().contains("next: mount"));
}

/// On a full disk the one that found it full is deleted, and the next is tried, which
/// may be smaller; what is whole stays.  The space is the reason, not the archiver's words
/// before it.  The same where only what stays free for the system is left.
///
/// The live system's files are new all the same: what an earlier boot stage kept of the
/// old ones is gone.
#[test]
fn a_full_disk_ends_one_snapshot() {
    for is_low in [false, true] {
        a_full_disk(is_low);
    }
}

fn a_full_disk(is_low: bool) {
    let r = Restore::new("late-full", chain());
    let kept = format!("{RUN_DIR}/lvm-devices.parent");
    r.t.file(&kept, "");
    let mut but = "";
    if is_low {
        // (Four looks at the first, which is read back, one at the second, and then there is
        // room again.)
        let lots = "9999999999\n".repeat(4);
        r.b.write("free", &format!("{lots}1000\n{lots}"));
        but = ", but for what stays free for the system";
    } else {
        r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
        r.b.write("why", "error: writing /x: No space left on device (os error 28)\nerror: gave up");
    }
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_eq!(r.b.names(), ["@home", "@s"], "{err}");
    let ids = ["@s/1", "@s/2", "@s/3"].map(|p| r.b.id(p));
    assert_eq!(ids, [Some(258), None, Some(260)], "{err}");
    let end = err.rfind("the system is restored and complete, but 1 of 3").unwrap();
    let end = &err[end..];
    assert!(end.contains(&format!("  @s/2: failed: no room{but}\n")) && !end.contains("@s/3"), "{end}");
    assert!(r.t.p(&status::restore_done_marker()).exists());
    let whose = r.s.read(&kept::marker()).unwrap_or_default();
    assert!(!r.t.p(&kept).exists() && whose.starts_with("layout "), "{whose}");
}

/// Where not all may fit, the newest is made first, and one that is too big costs no
/// older one its place.
#[test]
fn the_newest_are_there_where_not_all_fit() {
    let r = Restore::new("late-newest", short_chain());
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    r.b.write("why", "error: writing /x: No space left on device (os error 28)");
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let ids = ["@s/3", "@s/2", "@s/1"].map(|p| r.b.id(p));
    assert_eq!(ids, [Some(260), None, Some(262)], "{err}");
    let restored = r.restored();
    let at = |p: &str| restored.iter().position(|x| x.ends_with(p));
    assert!(at("@s/3").is_some() && at("@s/3") < at("@s/1"), "{restored:?}");
    // Run again, once it fits.
    r.b.write("bad", "");
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(r.b.id("@s/2").is_some() && r.b.id("@s/3") == Some(260), "{err}");
}

/// A backup made without @s/2 (an exclude): the snapshot isn't made, and that is
/// said, but no failure; the one after it is made from the one before.
#[test]
fn one_that_the_backup_hasnt_got_is_no_failure() {
    let r = Restore::new("late-exclude", chain());
    r.b.write("gone", "1a2b3c4d:/mnt/top/@s/2\n");
    let (code, evs, err) = r.load(&["--through", "snapshots", "--json"]);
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
    let (code, evs, _) = r.load(&["--through", "snapshots", "--json"]);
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
    for how in ["snapshots", "close"] {
        let (code, evs, err) = r.load(&["--through", how, "--json"]);
        assert_eq!(code, EXIT_SNAPSHOTS, "{how}: {err}");
        assert!(err.contains("WARNING:   @s/2: failed: "), "{how}: {err}");
        assert_eq!(of_kind(&evs, "failed").len(), 1, "{how}: {evs:?}");
    }
}

/// With mounts, on fstab's lines: the one that failed is an empty subvolume.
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
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(err.contains("; /mnt/a is empty\n"), "{err}");
    assert!(r.ran("umount /run/bko-holt/btrfs/") && r.ran("atimes.before"));
    assert!(r.b.id("@a").is_some() && r.b.from("@a").is_empty());
    assert_eq!(r.b.from("@b"), "1a2b3c4d:/mnt/b");
    assert_eq!(r.b.names(), [".bko-holt-unfinished-258", "@a", "@b", "@home"]);
    assert_eq!(states(&r), ["incomplete"]);
    // Not put aside either: that is said.
    r.fails = &[" btrfs-snapshot aside "];
    let (_, _, err) = r.load(&["--only", "snapshots"]);
    assert!(
        err.contains(
            "; what was made of it may still be there, and is NOT complete (no such luck)"
        ),
        "{err}"
    );
    // Restored, but without its flag: it isn't empty.
    r.b.write("bad", "");
    r.fails = &["@b ro true"];
    let (code, _, err) = r.load(&["--only", "snapshots"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert!(err.contains("@b: restored, but it isn't read-only: "), "{err}");
    assert!(!err.contains("is empty"), "{err}");
    assert_eq!(states(&r), ["inexact"]);
    // The top level can't be mounted: none of them, and the stage goes on; but not
    // where the system starts from one.
    let mut r = Restore::new("late-shut-live", chain_on_a_line(""));
    r.fails = &["\nmount -t btrfs -o subvolid=5,"];
    assert_eq!(r.load(&["--only", "restore"]).0, EXIT_FAILED);
    let mut r = Restore::new("late-shut", two_snapshots());
    assert_eq!(r.load(&["--through", "boot"]).0, EXIT_OK);
    r.fails = &["\nmount -t btrfs -o subvolid=5,"];
    let (code, _, err) = r.load(&["--only", "snapshots"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let why = "skipped, its btrfs's top level couldn't be mounted";
    assert!(err.contains(&format!("@a: {why}")) && err.contains(&format!("@b: {why}")), "{err}");
    // (Nothing to unmount.)
    assert!(!r.ran("umount /run/bko-holt/btrfs/"));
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
    assert_eq!(r.load(&["--through", "snapshots"]).0, EXIT_OK);
    assert_eq!(r.restored().len(), 3);
    assert_eq!(r.load(&["--only", "snapshots"]).0, EXIT_OK);
    assert!(r.restored().is_empty());
    for m in [status::restore_started_marker(), status::restore_done_marker()] {
        let _ = std::fs::remove_file(r.t.p(&m));
    }
    let marks = std::fs::read_dir(r.t.p("/run/bko-holt")).unwrap();
    for m in marks.flatten().filter(|m| m.file_name().to_string_lossy().starts_with("copied")) {
        std::fs::remove_dir_all(m.path()).unwrap();
    }
    assert_eq!(r.load_again().0, EXIT_OK);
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
            let (code, _, err) = r.load(&["--through", "snapshots"]);
            assert_eq!(code, EXIT_FAILED, "{name}: {err}");
            let said = format!(
                "the btrfs snapshot {name} couldn't be restored, and is a part of the live system, as fstab mounts {what} at {at} without nofail or noauto: "
            );
            assert!(err.contains(&said) && err.contains(why), "{err}");
            assert!(!r.t.p(&status::restore_done_marker()).exists());
            // It goes on from there.
            r.b.write("bad", "");
            let (code, _, err) = r.load(&["--through", "snapshots"]);
            assert_eq!(code, EXIT_OK, "{err}");
            assert_eq!(r.b.from(name), format!("1a2b3c4d:{from}"));
        }
    }
    for opts in ["nofail,", "noauto,"] {
        for (v, name, _, _, from) in on_lines(opts) {
            let r = Restore::new("not-needed", v);
            r.b.write("bad", &format!("1a2b3c4d:{from}\n"));
            let (code, _, err) = r.load(&["--through", "snapshots"]);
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
    let (code, _, err) = r.load(&["--through", "snapshots"]);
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
        let missing = st.get("snapshots_missing").and_then(Value::as_array);
        let mut missing: Vec<_> = missing.unwrap().iter().collect();
        // (The late ones come after boot.)
        missing.retain(|x| x.get_str("state") != Some("not-made-yet"));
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
        let (code, _, err) = r.load(&["--through", "snapshots"]);
        assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
        assert_eq!((r.b.from(old), r.b.id(old)), (at(old), id(old)), "{err}");
        let kept = format!(".bko-holt-unfinished-2-{}", id("@s/9").unwrap());
        assert_eq!(r.b.names(), [&*kept, old, "@home"], "{err}");
        assert!(
            err.contains(&format!("what could be restored is in {kept}")),
            "{err}"
        );
        r.b.write("bad", "");
        let (code, _, err) = r.load(&["--only", "snapshots"]);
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
        let (code, _, err) = r.load(&["--through", "snapshots"]);
        assert_eq!((code, r.b.id("@s/2")), (EXIT_SNAPSHOTS, None), "{err}");
    }
    // The backup hasn't got it.
    let r = Restore::new("start-gone", chain_on_a_line(""));
    r.b.write("gone", "1a2b3c4d:/mnt/top/@s/2\n");
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!((code, r.b.id("@s/2")), (EXIT_OK, Some(259)), "{err}");
    // Not even an empty one can be made.
    let mut r = Restore::new("start-none", chain_on_a_line(""));
    r.b.write("no-create", "");
    r.b.write("no-snapshot", "");
    let (code, _, err) = r.load(&["--through", "snapshots"]);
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
    let (code, _, err) = r.load(&["--through", "snapshots"]);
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
    let (code, _, err) = r.load(&["--through", "snapshots"]);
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
    assert_eq!(r.load(&["--through", "snapshots"]).0, EXIT_OK);
    r.b.write(WHOLE, "");
    r.b.write("bad", &format!("1a2b3c4d:/mnt/top/{snapper}\n"));
    let (code, _, err) = r.load_again();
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
    let (code, _, err) = r.load(&["--through", "snapshots"]);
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
    assert_eq!(r.load(&["--through", "boot"]).0, EXIT_OK);
    // (A try that failed for another reason has renamed one.)
    let (info, hidden) = (r.b.top("@snapshots/7/info.xml"), r.b.top("@snapshots/7/.bko-holt-info.xml"));
    std::fs::rename(&info, &hidden).unwrap();
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(!info.exists() && !hidden.exists());
    let file = "/mnt/top/@snapshots/7/info.xml";
    assert!(err.contains(snapper) && err.contains(file), "{err}");
    let (code, _, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    // No later try makes it, so nothing of load's stays there.
    let left = std::fs::read_dir(r.b.top("@snapshots/7")).unwrap();
    assert_eq!((left.count(), &*r.list()), (0, ""));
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
    let (code, _, err) = r.load(&["--through", "snapshots"]);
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
    let (code, _, err) = r.load(&["--through", "snapshots"]);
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
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!((code, r.b.id("@s/1")), (EXIT_OK, Some(258)), "{err}");
    let r = Restore::new("whole-move", chain());
    r.b.write("no-move", "");
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_eq!(
        r.b.from(".bko-holt-unfinished-258"),
        "1a2b3c4d:/mnt/top/@s/1",
        "{err}"
    );
    std::fs::remove_file(r.b.path("no-move")).unwrap();
    let (code, _, err) = r.load(&["--only", "snapshots"]);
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
        assert_eq!(r.load(&["--through", "snapshots"]).0, EXIT_OK);
        r.b.write(WHOLE, "");
        r.b.write("bad", &format!("1a2b3c4d:{}\n", all[0].1));
        r.b.write("why", "error: No space left on device");
        let ids = all.map(|x| r.b.id(x.0));
        let (code, _, err) = r.load_again();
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
        let (code, _, err) = r.load(&["--through", "snapshots"]);
        assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
        assert!(r.b.id("@a").is_some() && !r.b.top("@a/a").exists(), "{err}");
    }
    r.b.write("bad", "");
    let (code, _, err) = r.load(&["--only", "snapshots"]);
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
        ("nofail,subvolid=258", "nofail,subvolid=259"),
        ("nofail,subvol=@a", "subvolid=259"),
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
                let (code, _, err) = r.load(&["--through", "snapshots"]);
                assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
                let is_by_id = |line: &str| line.contains("subvolid");
                assert!(!is_by_id(b) || r.b.id("@b") == Some(259), "{a} {b}: {err}");
                if is_by_id(a) {
                    assert_eq!((r.b.id("@a"), &*r.b.from("@a")), (Some(258), ""), "{err}");
                }
                r.b.write("bad", "");
                for _ in 0..2 {
                    let (code, _, err) = r.load(&["--only", "snapshots"]);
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
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let said = "@b: it has the ID 261 here, and fstab's line for /mnt/b goes by the ID 259: that would mount @other, the wrong one; in the restored system, put subvol=@b there, in place of subvolid=259";
    assert!(err.contains(said), "{err}");
    assert_eq!(r.b.from("@b"), "1a2b3c4d:/mnt/top/@b");
}

/// The same where the plan knows it already (@s/a, with the higher ID, was written
/// first, and is live if @s/b is): a line without `nofail` would stop the start, so the run ends with 7 and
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
        let of_a = opts.replace("subvolid=258", "subvol=@s/a");
        let mut v = with_lines(&subs, &[("/mnt/b", opts), ("/mnt/a", &of_a)]);
        let all = v.at_mut(&["storage", "btrfs", "0", "subvolumes"]).unwrap();
        for x in all.as_array_mut().unwrap() {
            if x.get("id").and_then(Value::as_u64) == Some(258) {
                x.put("gen", 700u64);
            }
        }
        let r = Restore::new("never-had", v);
        for until in ["snapshots", "close"] {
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

/// The same of a live one where another is made after boot: no stage that goes well later
/// hides it, be it in the same run or in the next.
#[test]
fn a_lost_id_of_a_live_one_is_said_to_the_end() {
    let subs = [(258, "@s/b", 257, true), (260, "@s/a", 257, true), (261, "@s/c", 257, true)];
    let mut v = with_lines(&subs, &[("/mnt/b", "subvolid=258"), ("/mnt/a", "subvol=@s/a")]);
    let all = v.at_mut(&["storage", "btrfs", "0", "subvolumes"]).unwrap();
    for x in all.as_array_mut().unwrap() {
        if x.get("id").and_then(Value::as_u64) == Some(258) {
            x.put("gen", 700u64);
        }
    }
    for runs in [&["close"][..], &["restore", "boot", "snapshots", "close"]] {
        let r = Restore::new("never-had-live", v.clone());
        for until in runs {
            let (code, evs, err) = r.load(&["--through", until, "--json"]);
            assert_eq!(code, EXIT_SNAPSHOTS, "{until}: {err}");
            let end = err.rsplit_once("bko-holt load: WARNING: the system").unwrap().1;
            assert!(end.contains("BEFORE you restart, put subvol=@s/b"), "{until}: {err}");
            let names: Vec<_> = of_kind(&evs, "failed")[0].get_arr("missing").unwrap().iter().filter_map(|x| x.get_str("path")).collect();
            assert_eq!(names, ["@s/b"], "{until}");
        }
        assert!(r.b.id("@s/c").is_some());
        assert_eq!(r.list(), "", "all that the stage makes are there");
        assert_eq!(row(&r.status(), "snapshots").0, "done");
    }
}

/// The live system's are made first, so an old one takes none of their room, not even one
/// that a live one is a copy of.  Where an earlier run made the old ones, load deletes
/// none: the stage fails, and says which may go.
#[test]
fn an_old_one_takes_no_room_of_a_live_one() {
    let at = |sv: &str| format!("1a2b3c4d:/mnt/top/{sv}");
    let old = ["@s/1", "@s/2", "@s/3"];
    for work_of in [257, 258] {
        let subs = [
            (258, old[0], 257, true),
            (259, old[1], 257, true),
            (260, old[2], 257, true),
            (261, "@work", work_of, false),
        ];
        let r = Restore::new("live-room", with_lines(&subs, &[]));
        let full = old.map(|sv| format!("{} {sv}\n", at("@work"))).concat();
        r.b.write("full-with", &full);
        r.b.write("bad", &format!("{}\n", at("@s/2")));
        r.b.write("why", "error: No space left on device");
        let (code, _, err) = r.load(&["--through", "snapshots"]);
        assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
        assert_eq!(r.restored(), ["@work", "@s/1", "@s/2", "@s/3"].map(at), "{err}");
        let ids = || ["@work", "@s/1", "@s/2", "@s/3"].map(|p| r.b.id(p));
        assert_eq!(ids(), [Some(261), Some(262), None, Some(264)], "{err}");
        assert!(err.contains("1 of 3 btrfs snapshots wasn't"), "{err}");
        // As after a restart, which loses the list of the whole ones.
        r.b.write(WHOLE, "");
        let (code, _, err) = r.load(&["--only", "restore"]);
        assert_eq!(code, EXIT_FAILED, "{err}");
        let said =
            "the btrfs snapshot @work couldn't be restored, and is a part of the live system: ";
        let advice = "it doesn't fit: use a bigger disk; or, if an earlier run made any of the other snapshots (@s/1, @s/2, @s/3), delete some of those by hand, and run the restore stage again";
        assert!(err.contains(said) && err.contains(advice), "{err}");
        assert_eq!((ids()[1], r.b.from("@s/1")), (Some(262), at("@s/1")));
    }
}

/// One that is filled in its place isn't among those that may go: only the format stage
/// makes it.  If it is gone all the same, each run says so.
#[test]
fn one_that_is_filled_in_place_may_not_go() {
    let v = layout(
        &[
            (257, "@home", 0, false),
            (258, "@old", 257, true),
            (259, "@work", 257, false),
        ],
        &[("/home", "@home"), ("/mnt/top", ""), ("/srv/www", "@old")],
        &[
            ("/home", "subvol=@home"),
            ("/srv/www", "nofail,subvolid=258"),
        ],
    );
    let r = Restore::new("in-place", v);
    r.b.subvolume("@old");
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!((code, r.b.id("@old")), (EXIT_OK, Some(258)), "{err}");
    r.b.write(WHOLE, "");
    r.b.write("bad", "1a2b3c4d:/mnt/top/@work\n");
    r.b.write("why", "error: No space left on device");
    let (code, _, err) = r.load(&["--only", "restore"]);
    assert_eq!(code, EXIT_FAILED, "{err}");
    assert!(err.contains("it doesn't fit: use a bigger disk\n"), "{err}");
    std::fs::remove_dir_all(r.b.top("@old")).unwrap();
    r.b.write("bad", "");
    for load in [Restore::load_again, |r: &Restore| r.load(&["--only", "snapshots"])] {
        let (code, _, err) = load(&r);
        assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
        let said = "@old: failed: ";
        let why = "it isn't there, and only the format stage makes it";
        assert!(err.contains(said) && err.contains(why), "{err}");
        assert_eq!(r.b.names(), ["@home", "@work"]);
    }
}

/// Timeshift keeps one record for the @ and the @home of a snapshot, and deletes
/// what has none, if it isn't read-only.  So where one of them fails, the record has
/// another name, and the other is read-only; once both are there, all is as on the
/// source.  The same where the backup has them only in its row: then the record comes
/// after the live system too, and where the backup lacks that, no flag is set.
#[test]
fn timeshift_lists_a_snapshot_once_all_of_it_is_there() {
    let home = TS.replace("/@", "/@home");
    let dir = TS.strip_suffix("/@").unwrap();
    let info = |name: &str| format!("{TOP}/{dir}/{name}info.json");
    let hidden = ".bko-holt-";
    for (in_row, has_record) in [(false, true), (true, true), (true, false)] {
        let root = if in_row { ROW } else { "/mnt/top" };
        let at = |p: &str| format!("1a2b3c4d:{root}/{p}\n");
        for bad in [vec![&home[..]], vec![TS], vec![TS, &home]] {
            let case = format!("{in_row} {has_record} {bad:?}");
            let r = Restore::new("timeshift", a_date(in_row));
            if !in_row {
                r.b.write(&info(""), "{}");
            } else if !has_record {
                r.b.write("gone", &at(&format!("{dir}/info.json")));
            }
            let all: String = bad.iter().map(|p| at(p)).collect();
            r.b.write("bad", &all);
            let (code, _, err) = r.load(&["--through", "snapshots"]);
            assert_eq!(code, EXIT_SNAPSHOTS, "{case}: {err}");
            let is_there = |name: &str| r.b.path(&info(name)).exists();
            // (With nothing there, nothing is fetched.)
            let is_hidden = has_record && !(in_row && bad.len() == 2);
            assert_eq!([is_there(""), is_there(hidden)], [false, is_hidden], "{case}: {err}");
            for p in [TS, &home] {
                let is_good = !bad.contains(&p);
                assert_eq!(r.b.id(p).is_some(), is_good, "{case}: {p}: {err}");
                assert_eq!(r.b.is_ro(p), is_good && has_record, "{case}: {p}: {err}");
                let held = format!("{p} is there, but stays read-only until");
                assert_eq!(err.contains(&held), is_good && has_record, "{case}: {err}");
            }
            assert!(!err.contains(&format!("{ROW}/{dir}/info.json")), "{case}: {err}");
            r.b.write("bad", "");
            if bad.len() == 1 && has_record {
                // Timeshift may delete it, as it tries to delete the whole.
                std::fs::remove_file(r.b.path(&info(hidden))).unwrap();
            }
            let (code, _, err) = r.load(&["--through", "close"]);
            assert_eq!(code, EXIT_OK, "{case}: {err}");
            assert_eq!([is_there(""), is_there(hidden)], [has_record, false], "{case}: {err}");
            for p in [TS, &home] {
                assert_eq!(r.b.from(p), at(p).trim(), "{case}");
                assert!(!r.b.is_ro(p), "{case}: {p}");
            }
            if in_row && has_record {
                let from = at(&format!("{dir}/info.json"));
                assert_eq!(r.b.read(&info("")), from, "{case}");
            }
        }
    }
}

/// Where only the record fails, the snapshot isn't put in its place: Timeshift would
/// delete it.  It is whole, so the next try restores the record alone.
#[test]
fn a_timeshift_snapshot_waits_for_its_record() {
    let home = TS.replace("/@", "/@home");
    let info = format!("{}/info.json", TS.strip_suffix("/@").unwrap());
    let r = Restore::new("timeshift-record", a_date(true));
    let from = format!("1a2b3c4d:{ROW}/{info}");
    r.b.write("bad", &format!("{from}\n"));
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    assert_eq!([TS, &home].map(|p| r.b.id(p)), [None; 2], "{err}");
    let dir = std::fs::read_dir(r.b.top(&info).parent().unwrap()).unwrap();
    assert_eq!(dir.count(), 0, "{err}");
    r.b.write("bad", "");
    let (code, _, err) = r.load(&["--only", "snapshots"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert_eq!(r.restored(), [from], "{err}");
    assert!([TS, &home].iter().all(|p| r.b.id(p).is_some() && !r.b.is_ro(p)), "{err}");
    assert!(r.b.top(&info).exists());
}

/// The Timeshift snapshot TS with its @home.  `IN_ROW`: no mount showed it.
fn a_date(in_row: bool) -> Value {
    let home = TS.replace("/@", "/@home");
    let subs = [(257, "@home", 0, false), (258, TS, 256, false), (259, &*home, 257, false)];
    let at = [("/home", "@home"), ("/mnt/top", "")];
    let lines = [("/home", "subvol=@home")];
    if in_row {
        with_row(layout(&subs, &at[..1], &lines), &[])
    } else {
        layout(&subs, &at, &lines)
    }
}

/// A stop once the first part is in its place: it is read-only, and Timeshift doesn't
/// list it.  Go on makes the other, and then all is as on the source; so it does after a
/// stop between the record's name and the flags.  But what was deleted since isn't made
/// again, nor is its record.
#[test]
fn a_stop_in_the_middle_of_a_timeshift_snapshot() {
    let home = TS.replace("/@", "/@home");
    let dir = TS.strip_suffix("/@").unwrap();
    let info = |r: &Restore, name: &str| r.b.top(&format!("{dir}/{name}info.json"));
    let has = |r: &Restore| ["", ".bko-holt-"].map(|name| info(r, name).exists());
    let parts = |r: &Restore| [TS, &home].map(|p| r.b.id(p).map(|_| r.b.is_ro(p)));
    let place = format!(" place {TOP} {TS} ");
    let place: &'static str = Box::leak(place.into_boxed_str());
    let stopped = |step| {
        let mut r = Restore::new("timeshift-stop", a_date(true));
        r.stops = Some(step);
        let (code, _, err) = r.load(&["--through", "snapshots"]);
        assert!(code != EXIT_OK && code != EXIT_SNAPSHOTS, "{err}");
        r.stops = None;
        r
    };
    let r = stopped(place);
    assert_eq!((parts(&r), has(&r)), ([Some(true), None], [false, true]));
    let (code, _, err) = r.load(&["--only", "snapshots"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert_eq!((parts(&r), has(&r)), ([Some(false); 2], [true, false]), "{err}");
    // Between the two: the record has its name, and nothing is writable yet.
    let r = stopped(" beside ");
    let ro = |p: &str| {
        let p = format!("{TOP}/{p}");
        Cmd::new(&["btrfs", "property", "set", "-ts", &p, "ro", "true"])
    };
    [TS, &home].iter().for_each(|p| _ = r.b.run(&ro(p)));
    assert_eq!((parts(&r), has(&r)), ([Some(true); 2], [true, false]));
    let (code, _, err) = r.load(&["--only", "snapshots"]);
    assert_eq!((code, parts(&r)), (EXIT_OK, [Some(false); 2]), "{err}");
    assert!(r.restored().is_empty(), "{:?}", r.restored());
    // Deleted since, with its folder.
    let r = stopped(place);
    let gone = format!("{TOP}/{TS}");
    r.b.run(&Cmd::new(&["btrfs", "subvolume", "delete", &gone]));
    let (code, _, err) = r.load(&["--only", "snapshots"]);
    assert_eq!((code, parts(&r)), (EXIT_OK, [None, Some(false)]), "{err}");
    assert_eq!(has(&r), [true, false], "{err}");
}

/// A part that the backup hasn't got doesn't keep the other from being listed; where it
/// has neither, there is nothing to list.
#[test]
fn a_part_of_a_timeshift_snapshot_that_the_backup_hasnt_got() {
    let home = TS.replace("/@", "/@home");
    let dir = TS.strip_suffix("/@").unwrap();
    for in_row in [false, true] {
        let root = if in_row { ROW } else { "/mnt/top" };
        for gone in [vec![&home[..]], vec![TS], vec![TS, &home]] {
            let r = Restore::new("timeshift-gone", a_date(in_row));
            let info = format!("{TOP}/{dir}/info.json");
            if !in_row {
                r.b.write(&info, "{}");
            }
            let all = gone.iter().map(|p| format!("1a2b3c4d:{root}/{p}\n"));
            r.b.write("gone", &all.collect::<String>());
            let (code, _, err) = r.load(&["--through", "snapshots"]);
            let case = format!("{in_row} {gone:?}: {err}");
            assert_eq!(code, EXIT_OK, "{case}");
            assert_eq!(r.b.path(&info).exists(), gone.len() == 1, "{case}");
            assert!(!r.b.path(&format!("{TOP}/{dir}/.bko-holt-info.json")).exists(), "{case}");
            for p in [TS, &home] {
                let is_there = !gone.contains(&p);
                assert_eq!((r.b.id(p).is_some(), r.b.is_ro(p)), (is_there, false), "{case}");
            }
        }
    }
}

/// Three snapshots that no mount showed, each of the one before it, where not all may
/// fit: the newest is made first, from the live subvolume, and has its files from the
/// backup's row.  One that fails costs no other its place.
#[test]
fn the_newest_of_those_that_no_mount_showed_come_first() {
    let subs = [
        (257, "@home", 0, false),
        (258, "s/1", 257, true),
        (259, "s/2", 258, true),
        (260, "s/3", 259, true),
    ];
    let v = layout(&subs, &[("/home", "@home")], &[("/home", "subvol=@home")]);
    let r = Restore::new("late-row-newest", short(with_row(v, &[])));
    let at = |p: &str| format!("1a2b3c4d:{ROW}/{p}");
    r.b.write("bad", &format!("{}\n", at("s/2")));
    r.b.write("why", "error: writing /x: No space left on device (os error 28)");
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
    let of_row = format!("1a2b3c4d:{ROW}");
    let all = [vec![of_row], ["s/3", "s/2", "s/1"].map(at).to_vec()].concat();
    assert_eq!(r.restored(), all, "{err}");
    let ids = ["s/3", "s/2", "s/1"].map(|p| r.b.id(p));
    assert_eq!(ids, [Some(260), None, Some(262)], "{err}");
    assert!(r.b.is_ro("s/1") && r.b.is_ro("s/3"));
}

/// Snapper's, where no mount showed them: the files beside each come with it, those that
/// the backup has, and it has them only once it is there.
#[test]
fn snappers_record_of_one_that_no_mount_showed() {
    let snapshot = "@snapshots/1/snapshot";
    let subs = [(257, "@home", 0, false), (258, "@snapshots", 0, false), (259, snapshot, 256, true)];
    let v = layout(&subs, &[("/home", "@home")], &[("/home", "subvol=@home")]);
    let r = Restore::new("late-row-snapper", with_row(v, &[]));
    r.b.subvolume("@snapshots");
    let at = |p: &str| format!("1a2b3c4d:{ROW}/@snapshots/1/{p}\n");
    r.b.write("gone", &at("grub-snapshot.cfg"));
    r.b.write("bad", &at("snapshot"));
    let names = |r: &Restore| {
        let all = std::fs::read_dir(r.b.top("@snapshots/1")).into_iter().flatten();
        let mut all: Vec<_> = all.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        all.sort();
        all
    };
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!((code, names(&r)), (EXIT_SNAPSHOTS, vec![]), "{err}");
    r.b.write("bad", "");
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!((code, names(&r)), (EXIT_OK, vec!["info.xml".into(), "snapshot".into()]), "{err}");
    assert_eq!(r.b.read(&format!("{TOP}/@snapshots/1/info.xml")), at("info.xml"));
    assert!(r.b.is_ro(snapshot));
}

/// The system starts from a snapshot that no mount showed: it is made in the restore
/// stage, and is the default there.  The record beside it isn't needed to start: if it
/// fails, load goes on, and says so.
#[test]
fn the_default_subvolume_that_no_mount_showed() {
    let subs = [(257, "@home", 0, false), (258, TS, 256, false)];
    let v = layout(&subs, &[("/home", "@home")], &[("/home", "subvol=@home")]);
    let mut v = with_row(v, &[]);
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put("default_subvolume", crate::json::parse(r#"{"id": 258}"#).unwrap());
    let info = format!("{}/info.json", TS.strip_suffix("/@").unwrap());
    for is_bad in [false, true] {
        let r = Restore::new("live-row", v.clone());
        if is_bad {
            r.b.write("bad", &format!("1a2b3c4d:{ROW}/{info}\n"));
        }
        let (code, _, err) = r.load(&["--through", "restore"]);
        let how = if is_bad { EXIT_SNAPSHOTS } else { EXIT_OK };
        assert_eq!((code, r.b.id(TS), r.b.is_ro(TS)), (how, Some(258), false), "{err}");
        assert!(r.ran(&format!("btrfs subvolume set-default {TOP}/{TS}\n")), "{err}");
        assert_eq!(r.b.top(&info).exists(), !is_bad, "{err}");
        let said = format!("{TS}: restored, but not info.json beside it, and Timeshift deletes");
        assert_eq!(err.contains(&said), is_bad, "{err}");
    }
}

/// `a_date`, of which the system starts from the @: it is the default subvolume, or else
/// a line of fstab mounts it.
fn a_date_with_a_live_part(in_row: bool, is_default: bool) -> Value {
    let mut v = a_date(in_row);
    if is_default {
        let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
        fs.put("default_subvolume", crate::json::parse(r#"{"id": 258}"#).unwrap());
    } else {
        line(&mut v, "/mnt/old", &format!("subvol={TS}"));
    }
    v
}

/// The system starts from the @ of a Timeshift snapshot, whose @home comes after boot: the
/// record is there before boot, and stays, whatever becomes of the @home, or Timeshift would
/// delete the @.  That is never read-only.
#[test]
fn a_timeshift_snapshot_that_the_system_starts_from() {
    let home = TS.replace("/@", "/@home");
    let info = format!("{}/info.json", TS.strip_suffix("/@").unwrap());
    for (in_row, is_default) in [(false, false), (false, true), (true, false), (true, true)] {
        for what in ["bad", "gone", ""] {
            let case = format!("{in_row} {is_default} {what}");
            let r = Restore::new("live-date", a_date_with_a_live_part(in_row, is_default));
            if !in_row {
                r.b.write(&format!("{TOP}/{info}"), "{}");
            }
            let is_right = |when: &str| {
                assert!(r.b.top(&info).exists() && !r.b.top(&info).with_file_name(".bko-holt-info.json").exists(), "{case} {when}");
                assert_eq!((r.b.id(TS), r.b.is_ro(TS)), (Some(258), false), "{case} {when}");
            };
            let (code, _, err) = r.load(&["--through", "boot"]);
            assert_eq!(code, EXIT_OK, "{case}: {err}");
            is_right("before the others");
            let root = if in_row { ROW } else { "/mnt/top" };
            if !what.is_empty() {
                r.b.write(what, &format!("1a2b3c4d:{root}/{home}\n"));
            }
            let (code, _, err) = r.load(&["--through", "snapshots"]);
            let how = if what == "bad" { EXIT_SNAPSHOTS } else { EXIT_OK };
            assert_eq!(code, how, "{case}: {err}");
            is_right("after them");
            assert_eq!(r.b.id(&home).is_some(), what.is_empty(), "{case}: {err}");
            r.b.write("bad", "");
            let (code, _, err) = r.load(&["--through", "close"]);
            assert_eq!(code, EXIT_OK, "{case}: {err}");
            is_right("at the end");
            assert!(what == "gone" || r.b.id(&home).is_some() && !r.b.is_ro(&home), "{case}: {err}");
        }
    }
}

/// The record of a snapshot that the system starts from fails: the run says what that
/// means, and the same load with --through close tries it again, also after a restart.
#[test]
fn the_record_of_a_live_one_is_tried_again() {
    let info = format!("{}/info.json", TS.strip_suffix("/@").unwrap());
    let from = format!("1a2b3c4d:{ROW}/{info}");
    let r = Restore::new("live-record", a_date_with_a_live_part(true, true));
    r.b.write("bad", &format!("{from}\n"));
    for how in ["boot", "close"] {
        let (code, _, err) = r.load(&["--through", how]);
        assert_eq!((code, r.b.top(&info).exists()), (EXIT_SNAPSHOTS, false), "{err}");
        assert!(err.contains(&format!("{TS}: restored, but not info.json")), "{err}");
    }
    r.b.write("bad", "");
    r.b.write(WHOLE, "");
    let (code, _, err) = r.load(&["--through", "close"]);
    assert_eq!((code, r.b.read(&format!("{TOP}/{info}")).trim()), (EXIT_OK, &*from), "{err}");
    assert!(!err.contains("info.json") && !r.b.is_ro(TS), "{err}");
}

/// The @ of a Timeshift snapshot had a mount of its own, and only the row has the record
/// beside it: that is fetched all the same, and the @ is read-only until all is there.
#[test]
fn a_mounted_part_whose_record_no_mount_showed() {
    let home = TS.replace("/@", "/@home");
    let info = format!("{}/info.json", TS.strip_suffix("/@").unwrap());
    let subs = [(257, "@home", 0, false), (258, TS, 256, false), (259, &*home, 257, false), (260, "@work", 257, false)];
    let at = [("/home", "@home"), ("/mnt/x", TS)];
    // (By the ID, and with @work, which takes that: filled in its place.)
    for (n, line, in_place) in [(2, None, false), (3, None, false), (4, Some("nofail,subvolid=258"), true)] {
        let lines: Vec<_> = [("/home", "subvol=@home")].into_iter().chain(line.map(|l| ("/mnt/x", l))).collect();
        let v = with_row(layout(&subs[..n], &at, &lines), &[TS, "@work"]);
        let new = || {
            let mut r = Restore::new("mounted-date", v.clone());
            if in_place {
                r.mounts += "41 36 253:19 / /mnt/bko-target/mnt/x rw,relatime - btrfs /dev/vdb3 rw\n";
                r.b.subvolume(TS);
                r.b.subvolume("@work");
            }
            r
        };
        let parts = |r: &Restore| [TS, &home].map(|p| r.b.id(p).map(|_| r.b.is_ro(p)));
        let last = (n > 2).then_some(false);
        let r = new();
        let (code, _, err) = r.load(&["--through", "snapshots"]);
        assert_eq!((code, parts(&r), r.b.top(&info).exists()), (EXIT_OK, [Some(false), last], true), "{n}: {err}");
        assert_eq!(r.ran(" --in-place --run "), in_place, "{n}");
        if n == 2 {
            continue;
        }
        let r = new();
        r.b.write("bad", &format!("1a2b3c4d:{ROW}/{home}\n"));
        let (code, _, err) = r.load(&["--through", "snapshots"]);
        assert_eq!((code, parts(&r), r.b.top(&info).exists()), (EXIT_SNAPSHOTS, [Some(true), None], false), "{n}: {err}");
        r.b.write("bad", "");
        // The main restore writes its folder's times.
        let (code, _, err) = r.load(&["--only", "restore"]);
        assert_eq!((code, r.b.is_ro(TS)), (EXIT_OK, false), "{n}: {err}");
        let mut r = new();
        r.stops = Some(Box::leak(format!(" place {TOP} {TS} ").into_boxed_str()));
        r.load(&["--through", "snapshots"]);
        assert_eq!((parts(&r), r.b.top(&info).exists()), ([Some(true), None], false), "{n}");
        r.stops = None;
        let (code, _, err) = r.load(&["--only", "snapshots"]);
        assert_eq!((code, parts(&r), r.b.top(&info).exists()), (EXIT_OK, [Some(false); 2], true), "{n}: {err}");
    }
}

/// The top level was mounted, but another mount hid it: only the row has the record.
#[test]
fn a_record_that_another_mount_hid() {
    let info = format!("{}/info.json", TS.strip_suffix("/@").unwrap());
    let mut v = a_date(false);
    let sources = v.at_mut(&["storage", "backup_sources"]).unwrap();
    let mut sources = sources.as_array_mut().unwrap().iter_mut();
    let top = sources.find(|s| s.get_str("path") == Some("/mnt/top")).unwrap();
    top.put(crate::covered::INSTEAD, Value::Null);
    let r = Restore::new("hidden-record", with_row(v, &[]));
    let (code, _, err) = r.load(&["--through", "snapshots"]);
    assert_eq!((code, r.b.read(&format!("{TOP}/{info}"))), (EXIT_OK, format!("1a2b3c4d:{ROW}/{info}\n")), "{err}");
}

/// A new restore over a system that was used: the record that was changed since is the
/// backup's again, and isn't there while the snapshot is made exact; but that of one that
/// is whole stays.
#[test]
fn a_new_restore_brings_the_record_anew() {
    let info = format!("{}/info.json", TS.strip_suffix("/@").unwrap());
    for v in [a_date(true), a_date_with_a_live_part(true, true)] {
        let r = Restore::new("record-anew", v);
        assert_eq!(r.load(&["--through", "snapshots"]).0, EXIT_OK);
        r.b.write(&format!("{TOP}/{info}"), "changed since");
        r.b.write(WHOLE, "");
        let (code, _, err) = r.load_again();
        assert_eq!((code, r.b.read(&format!("{TOP}/{info}"))), (EXIT_OK, format!("1a2b3c4d:{ROW}/{info}\n")), "{err}");
    }
    let mut r = Restore::new("record-anew", a_date(true));
    assert_eq!(r.load(&["--through", "snapshots"]).0, EXIT_OK);
    for only in ["restore", "boot"] {
        assert_eq!(r.load(&["--only", only]).0, EXIT_OK);
        assert!(!r.b.top(&info).exists());
    }
    assert_eq!(r.load(&["--only", "snapshots"]).0, EXIT_OK);
    // As if the system had never been complete.
    let list = r.list().replace("booted\n", "");
    r.b.write(&format!("{TOP}/{}", crate::load::state::NAME), &list);
    r.stops = Some(" list-begin ");
    r.load(&["--only", "restore"]);
    assert!(r.b.top(&info).exists() && r.list().contains("whole "), "{}", r.list());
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
        for how in [&["--through", "snapshots"][..], &["--through", "snapshots", "--json"]] {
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
            let line = format!("bko-holt load: snapshots: {said}\n");
            assert_eq!(err.matches(&line).count(), times, "{how:?}: {err}");
            let warnings = of_kind(&evs, "warning");
            let its = warnings.iter().filter(|e| e.get_str("text") == Some(&said));
            assert_eq!(its.count(), times, "{how:?}: {evs:?}");
        }
    }
}

#[path = "snapstage_tests.rs"]
mod snapstage_tests;

#[path = "rest_tests.rs"]
mod rest_tests;
