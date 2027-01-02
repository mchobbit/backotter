//! The snapshots stage (load/snapstage.rs): what status says of it, by the lists on the
//! btrfs's, and how a run goes on.

use super::*;
use crate::load::snapstage::PRINT_LIST;
use crate::load::state;
use crate::sys::FakeRunner;

/// A list of BACKUP's restore with WHOLE, of a system that has BOOTED or not.
fn list(backup: &str, booted: bool, whole: &[&str]) -> String {
    let booted = if booted { "booted\n" } else { "" };
    let whole: String = whole.iter().map(|p| format!("whole u-{p} \"{p}\"\n")).collect();
    format!("bko-holt keeps this list.\nbackup \"{backup}\"\n{booted}{whole}")
}

const ALL: [&str; 3] = ["@s/1", "@s/2", "@s/3"];

impl Restore {
    /// What the btrfs on DEV has from now on: LIST ("": none), or it can't be read.
    fn has(&mut self, dev: &str, list: Option<&str>) {
        if let Some(list) = list {
            self.b.write(&format!("{TOP}/{}", state::NAME), list);
        }
        self.s = self.sys(list.is_some().then_some(dev));
    }

    /// This session restores the live system.
    fn copied(&self) {
        let (code, _, err) = self.load(&["--through", "restore"]);
        assert_eq!(code, EXIT_OK, "{err}");
    }

    /// The machine restarts: nothing is mounted, and load's own records are gone.
    fn restart(&self) {
        self.t.file(MOUNTINFO, "");
        self.t.file("/sys/block/vdb/device/serial", "BKOTGT-1\n");
        for e in std::fs::read_dir(self.t.p(RUN_DIR)).unwrap() {
            let at = e.unwrap().path();
            if at.ends_with("btrfs") {
                continue;
            } else if at.is_dir() {
                std::fs::remove_dir_all(at).unwrap();
            } else {
                std::fs::remove_file(at).unwrap();
            }
        }
    }

    fn status_with(&self, more: &[&str]) -> Value {
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw"];
        let b = ["--snapshot", "1a2b3c4d", "--only", "status", "--json"];
        let o = opts_of(&[&a[..], &b[..], more].concat());
        crate::json::parse(&status::json_run(&self.lay, &o, &self.s).1).unwrap()
    }
}

/// V, its disk known not to be the target (`target::other_disk`).
fn known(mut v: Value) -> Layout {
    v.at_mut(&["storage", "disks", "0"]).unwrap().put("serial", "BKOSRC-1");
    Layout::from_json(v).unwrap()
}

/// Go on's stages, and whether it is to be asked for again.
fn goes_on(v: &Value) -> String {
    let r = v.get("resume").unwrap();
    let again = r.get_bool("ask_again").map_or("", |_| ", ask again");
    let all = r.get("stages").and_then(Value::as_array).unwrap();
    let all: Vec<_> = all.iter().filter_map(Value::as_str).collect();
    format!("{}{again}", all.join(" "))
}

fn missing(v: &Value) -> Vec<String> {
    let all = v.get("snapshots_missing").and_then(Value::as_array);
    let all = all.into_iter().flatten();
    let s = |x: &Value, k: &str| x.get_str(k).unwrap_or_default().to_string();
    all.map(|x| format!("{} {} {}", s(x, "path"), s(x, "state"), s(x, "text"))).collect()
}

fn states(v: &Value) -> String {
    let of = |s: &str| row(v, s).0;
    format!("{} {} {}", of("restore"), of("boot"), of("snapshots"))
}

/// Ran stages of a run.
fn ran(evs: &[Value]) -> Vec<&str> {
    of_kind(evs, "stage_done").iter().map(|e| e.get_str("stage").unwrap()).collect()
}

/// Only a plan that has late snapshots has the stage: without it nothing is said of it,
/// but where it is asked for.
#[test]
fn a_plan_without_the_stage() {
    let none = layout(&[(257, "@home", 0, false)], &[("/home", "@home")], &[("/home", "subvol=@home")]);
    let mut r = Restore::new("stage-none", none);
    r.copied();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &[])));
    let v = r.status();
    assert!(!v.compact().contains(r#""name":"snapshots""#) && !v.compact().contains("ask_again"));
    assert_eq!(v.get_str("next"), Some("boot"));
    let (code, evs, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert!(!evs.iter().any(|e| e.get_str("stage") == Some("snapshots")), "{evs:?}");
    let (code, evs, err) = r.load(&["--only", "snapshots"]);
    assert_eq!((code, r.ran.borrow().len()), (EXIT_OK, 0), "{err}");
    let skip = of_kind(&evs, "skip");
    assert_eq!(skip[0].get_str("state"), Some("nothing"), "{evs:?}");
}

/// The rows, by what the list has, while the tree is up.
#[test]
fn what_the_list_says() {
    let mut r = Restore::new("stage-rows", chain());
    r.copied();
    let mut of = |list: Option<&str>| {
        r.has("/dev/vdb3", list);
        r.status()
    };
    let v = of(Some(&list("1a2b3c4d", true, &[])));
    assert_eq!(states(&v), "done done not_done");
    assert_eq!(row(&v, "snapshots").1, "not made yet: @s/1, @s/2, @s/3");
    assert_eq!((v.get_str("next"), v.get_bool("all_done")), (Some("snapshots"), Some(false)));
    assert_eq!(goes_on(&v), "snapshots close", "{}", v.compact());

    let v = of(Some(&list("1a2b3c4d", true, &["@s/1"])));
    assert_eq!(states(&v), "done done partly");
    assert_eq!(row(&v, "snapshots").1, "2 of 3 missing or not complete: @s/2, @s/3");
    let want = ["@s/2 not-made-yet @s/2: not made yet", "@s/3 not-made-yet @s/3: not made yet"];
    assert_eq!(missing(&v), want);
    assert!(v.compact().contains(r#""at":"/mnt/top/@s/2""#), "{}", v.compact());

    let v = of(Some(&list("1a2b3c4d", true, &ALL)));
    assert_eq!((states(&v), v.get_str("next")), ("done done partly".into(), Some("snapshots")));
    assert!(missing(&v).is_empty());

    // Boot hasn't ended: it is next, as before.
    let v = of(Some(&list("1a2b3c4d", false, &[])));
    assert_eq!((states(&v), v.get_str("next")), ("done not_done not_done".into(), Some("boot")));
    assert_eq!(goes_on(&v), "boot snapshots close", "{}", v.compact());

    // No list, half a list, and another backup's: none says that the system is complete.
    let v = of(Some(""));
    assert_eq!(states(&v), "done not_done done");
    for cut in ["\n", "bko-holt keeps this list.\nback", "bko-holt keeps this list.\n"] {
        let v = of(Some(cut));
        assert_eq!(states(&v), "done not_done unknown", "{cut:?}");
        assert!(row(&v, "snapshots").1.contains("can't be read"));
    }
    let v = of(Some(&list("99999999", true, &["@s/1"])));
    assert!(row(&v, "snapshots").1.contains("another backup, 99999999"), "{}", v.compact());
    assert_eq!((row(&v, "boot").0.as_str(), goes_on(&v).as_str()), ("not_done", ""));
    assert!(v.at(&["resume", "why"]).unwrap().compact().contains("another backup (99999999)"));
    let text = r.status_text();
    assert!(text.contains("snapshots") && text.contains("another backup"), "{text}");
}

/// After a restart, with no encryption: the list can be read at once.  A complete
/// system's restore and boot aren't run again; any other's are, from the start.
#[test]
fn after_a_restart() {
    let mut r = Restore::new("stage-restart", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &["@s/1"])));
    let v = r.status();
    assert_eq!((v.get_str("next"), v.get_bool("all_done")), (Some("mount"), Some(false)), "{}", v.compact());
    assert_eq!(states(&v), "done done partly");
    assert_eq!(goes_on(&v), "open mount snapshots close", "{}", v.compact());
    // A second restore that stopped, or its boot stage: the word is gone.
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", false, &["@s/1"])));
    let v = r.status();
    assert_eq!(goes_on(&v), "open mount restore boot snapshots close", "{}", v.compact());
}

/// CHAIN's layout, its btrfs in a LUKS container.
fn encrypted() -> Value {
    let mut v = crate::json::parse(&crate::load::layout::sample::luks_keyfile()).unwrap();
    for key in ["mounts", "backup_sources", "fstab", "btrfs"] {
        let of = chain().at(&["storage", key]).unwrap().compact();
        let of = of.replace("/dev/vda3", "/dev/mapper/cryptroot").replace("vda3", "dm-1");
        v.at_mut(&["storage"]).unwrap().put(key, crate::json::parse(&of).unwrap());
    }
    v
}

/// After a restart with LUKS the list can't be read: Go on opens the container, no more,
/// and is asked for again.  Then the list tells whether the restore is run.
#[test]
fn after_a_restart_with_luks() {
    let mut r = Restore::new("stage-luks", chain());
    r.lay = known(encrypted());
    let luks = crate::probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", "");
    let inside = std::fs::read(r.t.p("/dev/vdb3")).unwrap();
    r.t.file("/inside", inside).file("/dev/mapper/control", "");
    r.t.file("/dev/vdb3", luks);
    r.restart();
    r.has("/dev/vdb3", None);
    let key = ["--key-file", "cryptroot=/k/pw"];
    let v = r.status_with(&key);
    assert_eq!(goes_on(&v), "open, ask again", "{}", v.compact());
    assert_eq!(row(&v, "snapshots").0, "unknown");
    assert!(row(&v, "snapshots").1.contains("not open"), "{}", v.compact());
    // Without its key: no Go on, as ever.
    assert_eq!(goes_on(&r.status()), "");
    // As it says: open, and asked again.
    let (code, evs, err) = r.load(&["--only", "open", "--key-file", "cryptroot=/k/pw"]);
    assert_eq!((code, ran(&evs)), (EXIT_OK, vec!["open"]), "{err}");
    let on = "/dev/mapper/cryptroot";
    r.has(on, Some(&list("1a2b3c4d", false, &["@s/1"])));
    assert_eq!(goes_on(&r.status_with(&key)), "mount restore boot snapshots close");
    r.has(on, Some(&list("1a2b3c4d", true, &["@s/1"])));
    let v = r.status_with(&key);
    assert_eq!(goes_on(&v), "mount snapshots close", "{}", v.compact());
    // Opened, and still unread: nobody restores over what may be in use.
    r.has(on, None);
    let v = r.status_with(&key);
    assert_eq!(goes_on(&v), "");
    assert!(v.at(&["resume", "why"]).unwrap().compact().contains("in use since"), "{}", v.compact());
}

/// Of a list that can't be read while its container is closed, `--only snapshots` says so,
/// and doesn't ask for the boot stage.
#[test]
fn a_closed_container_is_opened_first() {
    let mut r = Restore::new("stage-closed", chain());
    r.lay = known(encrypted());
    let luks = crate::probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", "");
    r.t.file("/dev/vdb3", luks);
    r.restart();
    r.has("/dev/vdb3", None);
    let (code, _, err) = r.load(&["--only", "snapshots", "--key-file", "cryptroot=/k/pw"]);
    assert!(code != EXIT_OK && err.contains("run --only open first"), "{err}");
    assert!(!err.contains("boot stage hasn't ended"), "{err}");
}

/// Without --repo a run names no backup, so the list counts as this one's, whatever path
/// it has; and the row says so.
#[test]
fn status_without_the_repository() {
    let mut r = Restore::new("stage-no-repo", chain());
    r.lay = known(chain());
    let status = |r: &Restore, more: &[&str]| {
        let o = opts_of(&[&["--map", "vda=vdb", "--only", "status", "--json"], more].concat());
        crate::json::parse(&status::json_run(&r.lay, &o, &r.s).1).unwrap()
    };
    let list = list("1a2b3c4d:/mnt/src", true, &["@s/1"]);
    let its = ["--repo", "/srv/r", "--password-file", "/k/pw", "--snapshot", "1a2b3c4d:/mnt/src"];
    r.copied();
    assert_eq!(r.load(&["--only", "boot"]).0, EXIT_OK);
    r.has("/dev/vdb3", Some(&list));
    for (mounts, want) in [(MOUNTS, "snapshots close"), ("", "mount snapshots close")] {
        r.t.file(MOUNTINFO, mounts);
        let v = status(&r, &[]);
        assert_eq!((states(&v), goes_on(&v)), ("done done partly".into(), want.into()), "{}", v.compact());
    }
    r.restart();
    for more in [&[][..], &its] {
        let v = status(&r, more);
        assert_eq!(goes_on(&v), "open mount snapshots close", "{}", v.compact());
        let why = row(&v, "snapshots").1;
        let is_unsure = why.ends_with("; whether they are of this backup isn't known: no --repo to ask");
        assert_eq!(is_unsure, more.is_empty(), "{why}");
    }
    // With it, another path is another backup.
    let v = status(&r, &[&its[..5], &["1a2b3c4d"]].concat());
    assert!(goes_on(&v).is_empty() && row(&v, "snapshots").1.contains("another backup"), "{}", v.compact());
}

/// Of a system that is complete, `--through close` makes the snapshots only.
#[test]
fn only_the_snapshots_are_made() {
    let mut r = Restore::new("stage-only", chain());
    r.t.file(MOUNTINFO, "");
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &[])));
    let (code, evs, err) = r.load(&["--through", "close"]);
    assert_eq!(code, EXIT_OK, "{err}");
    assert_eq!(ran(&evs), ["mount", "snapshots", "close"], "{err}");
    assert!(!r.ran("grub-install") && !r.ran(" 1a2b3c4d /mnt/bko-target"));
    assert_eq!(ALL.map(|p| r.b.id(p).is_some()), [true; 3], "{err}");
}

/// Where the lists don't tell whether the system is in use, or are of another backup,
/// `--through close` runs nothing, be it mounted or not: to restore over it takes --only.
#[test]
fn nothing_goes_over_a_system_in_use() {
    let mut r = Restore::new("stage-doubt", chain());
    r.lay = known(chain());
    let other = list("99999999", true, &[]);
    for (list, why) in [
        (Some(&*other), "another backup (99999999)"),
        (Some("x\n"), "can't be read"),
        (None, "can't be mounted to look"),
    ] {
        for is_opened in [false, true] {
            r.restart();
            r.has("/dev/vdb3", list);
            if is_opened {
                assert_eq!(r.load(&["--only", "open"]).0, EXIT_OK);
            }
            for mounts in ["", MOUNTS] {
                r.t.file(MOUNTINFO, mounts);
                let (code, evs, err) = r.load(&["--through", "close"]);
                assert!(code != EXIT_OK && err.contains(why) && err.contains("--only restore"), "{err}");
                assert!(r.ran.borrow().is_empty(), "{evs:?}");
            }
        }
    }
    r.restart();
    r.has("/dev/vdb3", Some(&other));
    for only in ["open", "mount", "restore"] {
        let (code, _, err) = r.load(&["--only", only]);
        assert_eq!(code, EXIT_OK, "{err}");
    }
    assert!(r.ran(" 1a2b3c4d /mnt/bko-target"));
    let (_, evs, err) = r.load(&["--through", "boot"]);
    assert_eq!(ran(&evs), ["boot"], "{err}");
}

/// One list says that the system is complete, and another doesn't: nobody knows.
#[test]
fn lists_that_differ() {
    let r = Restore::new("stage-differ", chain());
    let o = opts_of(&["--map", "vda=vdb", "--repo", "/srv/r", "--snapshot", "1a2b3c4d"]);
    let mapping = crate::load::target::prepare(&r.lay, &o, &r.s).mapping;
    let mut built = crate::load::commands::build(&r.lay, &o, &mapping);
    let second = Late { fs: "second".into(), ..built.late[0].clone() };
    built.late.push(second);
    built.filesystems.push(("/dev/second".into(), "btrfs".into(), Some("second".into())));
    for (one, two) in [(true, true), (true, false), (false, true), (false, false)] {
        let mut runner = FakeRunner::default();
        for (dev, booted) in [("/dev/vdb3", one), ("/dev/second", two)] {
            let print = format!("unshare -m sh -c {PRINT_LIST} sh {dev}");
            runner = runner.with(&print, &list("1a2b3c4d", booted, &[]));
        }
        let s = Sys::new(r.t.root(), Box::new(runner), true);
        let seen = snapstage::Seen::of(&built, &|_| true, (false, false, false), &o, &s).unwrap();
        assert_eq!((seen.is_booted, seen.unseen.is_some()), (one && two, one != two));
        let doubt = seen.doubt().unwrap_or_default();
        assert_eq!(doubt.contains("some don't"), one != two, "{doubt}");
    }
}

/// In the session that restored the system its own marks tell too: closed before the
/// snapshots were made, only they are left.  Once they are made, nothing is.
#[test]
fn in_the_same_session() {
    let mut r = Restore::new("stage-session", chain());
    r.copied();
    assert_eq!(r.load(&["--only", "boot"]).0, EXIT_OK);
    r.t.file(MOUNTINFO, "");
    for list in [None, Some(list("1a2b3c4d", true, &[]))] {
        r.has("/dev/vdb3", list.as_deref());
        let v = r.status();
        assert_eq!((goes_on(&v).as_str(), v.get_str("next")), ("mount snapshots close", Some("mount")));
        assert!(r.status_text().contains("next: mount"));
    }
    let o = opts_of(&["--map", "vda=vdb"]);
    let m = crate::load::target::prepare(&r.lay, &o, &r.s).mapping;
    r.t.file(&status::snapshots_done_marker(), status::restore_mark_text(&r.lay, &m));
    r.has("/dev/vdb3", Some(""));
    let v = r.status();
    assert_eq!((v.get_str("next"), v.get_bool("all_done")), (None, Some(true)), "{}", v.compact());
    assert_eq!((states(&v), goes_on(&v)), ("done done done".into(), String::new()));
    // That is of this backup alone.
    let v = r.status_with(&["--snapshot", "99999999"]);
    assert_eq!((states(&v), v.get_str("next")), ("unknown unknown not_done".into(), Some("mount")));
    // A boot stage that is run again, and fails, leaves no system that is complete.
    r.t.file(MOUNTINFO, MOUNTS);
    r.fails = &["grub-install"];
    assert_ne!(r.load(&["--only", "boot"]).0, EXIT_OK);
    for (mounts, next) in [(MOUNTS, "boot"), ("", "mount")] {
        r.t.file(MOUNTINFO, mounts);
        let v = r.status();
        assert_eq!((v.get_str("next"), v.get_bool("all_done")), (Some(next), Some(false)));
        assert!(goes_on(&v).contains("boot"), "{}", v.compact());
    }
}

/// Whatever goes wrong in the stage, the system is complete and is closed, and the run
/// ends with 7.  The next one puts it right, and takes the list away.
#[test]
fn whatever_fails_close_still_runs() {
    let mut v = chain();
    v.at_mut(&["storage", "btrfs", "0"]).unwrap().put("quota_enabled", true);
    let cases: [(&[&str], &str); 11] = [
        (&["\nmount -t btrfs -o subvolid=5,"], "@s/1: skipped, its btrfs's top level couldn't be mounted"),
        (&[" btrfs-snapshot list-booted "], "@s/3: skipped, no such luck"),
        (&["archiver-profile.toml <<"], "@s/1: skipped, "),
        (&[" restore --help "], "@s/2: skipped, no such luck"),
        (&[" btrfs-snapshot make "], "@s/2: failed: no such luck"),
        (&[" btrfs-snapshot place "], "@s/2: failed: no such luck"),
        (&["@s/2 ro true"], "@s/2: restored, but it isn't read-only: no such luck"),
        (&["btrfs subvolume sync"], "no such luck"),
        (&["btrfs quota enable"], "no such luck"),
        (&["\numount /run/bko-holt/btrfs/"], "no such luck"),
        (&[" list-end "], "no such luck"),
    ];
    for (fails, said) in cases {
        let mut r = Restore::new("stage-fails", v.clone());
        assert_eq!(r.load(&["--through", "boot"]).0, EXIT_OK);
        r.fails = fails;
        let (code, evs, err) = r.load(&["--through", "close"]);
        assert_eq!((code, ran(&evs)), (EXIT_SNAPSHOTS, vec!["snapshots", "close"]), "{fails:?}: {err}");
        assert!(err.contains(said), "{fails:?}: {err}");
        let is_booted = r.list().contains("\nbooted\n");
        assert!(is_booted != fails[0].contains("list-booted") && !r.list().is_empty(), "{fails:?}: {}", r.list());
        let failed = of_kind(&evs, "failed");
        let at = if said == "no such luck" && fails[0] == " list-end " { "close" } else { "snapshots" };
        assert_eq!(failed[0].get_str("stage"), Some(at), "{fails:?}");
        r.fails = &[];
        let (code, evs, err) = r.load(&["--through", "close"]);
        let mut want = vec!["mount", "snapshots", "close"];
        want.retain(|s| at == "snapshots" || *s != "snapshots");
        assert_eq!((code, ran(&evs)), (EXIT_OK, want), "{fails:?}: {err}");
        assert_eq!(ALL.map(|p| r.b.id(p).is_some() && r.b.is_ro(p)), [true; 3], "{fails:?}: {err}");
        assert_eq!(r.list(), "", "{fails:?}: {err}");
        assert!(!r.t.p(&status::snapshots_failed_marker()).exists(), "{fails:?}");
    }
}

/// Stopped in the stage: that is no failure, and the next run makes only the rest.
#[test]
fn a_stop_in_the_stage() {
    let mut r = Restore::new("stage-stop", chain());
    r.stops = Some(" btrfs-snapshot place ");
    let (code, evs, err) = r.load(&["--through", "close", "--json"]);
    assert_eq!(code, EXIT_STOPPED, "{err}");
    assert!(!ran(&evs).contains(&"snapshots") && of_kind(&evs, "failed").is_empty(), "{evs:?}");
    assert_eq!(ALL.map(|p| r.b.id(p).is_some()), [true, false, false], "{err}");
    let whole = r.b.id("@s/1");
    assert_eq!(goes_on(&r.status()), "snapshots close");
    r.stops = None;
    let (code, evs, err) = r.load(&["--through", "close"]);
    assert_eq!((code, ran(&evs)), (EXIT_OK, vec!["snapshots", "close"]), "{err}");
    assert_eq!(r.restored(), ["@s/2", "@s/3"].map(|p| format!("1a2b3c4d:/mnt/top/{p}")));
    assert_eq!((r.b.id("@s/1"), &*r.list()), (whole, ""));
}

/// A stop that comes while a snapshot that failed is put aside, or while its room is
/// freed: nothing more runs, and it isn't the reason why that one stays (issue 63).
#[test]
fn a_stop_while_one_is_put_aside() {
    for why in ["error: connection lost", "error: No space left on device"] {
        let mut r = Restore::new("stage-stop-undo", chain());
        r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
        r.b.write("why", why);
        r.stops = Some(" btrfs-snapshot aside ");
        let (code, evs, err) = r.load(&["--through", "close", "--json"]);
        assert_eq!(code, EXIT_STOPPED, "{err}");
        assert_order(&evs);
        let last = r.ran.borrow().last().unwrap().shell();
        assert!(last.contains(" btrfs-snapshot aside "), "{last}");
        assert!(!ran(&evs).contains(&"snapshots"), "{evs:?}");
    }
}

/// Set in `text_undo_child`'s process: why the snapshot failed.
const TEXT_UNDO_CHILD: &str = "BKO_HOLT_TEST_TEXT_UNDO_CHILD";

/// In a process of its own (`a_signal_while_one_is_put_aside`'s): text mode, where a
/// SIGTERM ends the step that puts the failed snapshot aside.
#[test]
fn text_undo_child() {
    let Some(why) = std::env::var_os(TEXT_UNDO_CHILD) else {
        return;
    };
    assert!(crate::sys::catch_term_signals());
    let mut r = Restore::new("stage-signal", chain());
    println!("TREE {}", r.t.root().display());
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    r.b.write("why", why.to_str().unwrap());
    r.killed = Some(" btrfs-snapshot aside ");
    println!("UNDO-CHILD-RETURNED {:?}", r.load(&["--through", "close"]));
}

/// `a_stop_while_one_is_put_aside`, in text mode: it dies of the signal.
#[test]
fn a_signal_while_one_is_put_aside() {
    use std::os::unix::process::ExitStatusExt;
    let child = concat!(module_path!(), "::text_undo_child");
    let (_, child) = child.split_once("::").unwrap();
    for why in ["error: connection lost", "error: No space left on device"] {
        let out = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", child, "--nocapture", "--test-threads", "1"])
            .env(TEXT_UNDO_CHILD, why)
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        let text = String::from_utf8_lossy(&text);
        assert_eq!(out.status.signal(), Some(crate::sys::SIGTERM), "{text}");
        assert!(!text.contains("RETURNED"), "{text}");
        let root = text.split("TREE ").nth(1).unwrap().lines().next().unwrap();
        let log = std::fs::read_to_string(format!("{root}{RUN_DIR}/log/load.log")).unwrap();
        // (Of two that failed it would say the same.)
        assert!(log.contains("connection lost") != why.contains("No space"), "{log}");
        assert!(!log.contains("note: @s/2: ") && !log.contains("stage snapshots done"), "{log}");
        let _ = std::fs::remove_dir_all(root);
    }
}

/// The keys: in a run that begins with the stage they go after the archiver's last step,
/// or as it stops or fails; after boot they are gone already, and that was said once.
#[test]
fn the_keys_go_after_the_last_snapshot() {
    let key = ["--wipe-secret", "/k/pw"];
    let keys_done = |evs: &[Value]| {
        let all = of_kind(evs, "keys_done");
        all.iter().map(|e| e.get_str("stage").unwrap().to_string()).collect::<Vec<_>>()
    };
    for stops in [None, Some(" @s/2 259 --late ")] {
        let mut r = Restore::new("stage-keys", chain());
        assert_eq!(r.load(&["--through", "boot"]).0, EXIT_OK);
        r.stops = stops;
        let (code, evs, err) = r.load(&[&["--only", "snapshots", "--json"], &key[..]].concat());
        assert_eq!(code == EXIT_OK, stops.is_none(), "{err}");
        assert_eq!(keys_done(&evs), ["snapshots"], "{evs:?}");
        assert!(!r.t.p("/k/pw").exists());
        assert_order(&evs);
        // With the number of the last command that ended.
        let at = evs.iter().position(|e| e.get_str("event") == Some("keys_done")).unwrap();
        let last = of_kind(&evs[..at], "cmd_done").last().and_then(|e| e.get_u64("n"));
        assert!(last.is_some() && last == evs[at].get_u64("n"), "{evs:?}");
    }
    // One that is skipped or refused leaves them for the caller.
    let mut r = Restore::new("stage-keys-stay", chain());
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", false, &[])));
    let (code, evs, _) = r.load(&[&["--only", "snapshots", "--json"], &key[..]].concat());
    assert!(code != EXIT_OK && keys_done(&evs).is_empty() && r.t.p("/k/pw").exists());
    let r = Restore::new("stage-keys-boot", chain());
    let (code, evs, err) = r.load(&[&["--through", "close", "--json"], &key[..]].concat());
    assert_eq!((code, keys_done(&evs)), (EXIT_OK, vec!["boot".into()]), "{err}");
    assert!(!r.t.p("/k/pw").exists());
    assert_eq!(ALL.map(|p| r.b.id(p).is_some()), [true; 3], "{err}");
}

/// One in a live subvolume that is read-only, with the top level read-only too: both are
/// writable while the stage works there, and read-only after it.
#[test]
fn a_late_one_in_a_read_only_subvolume() {
    let mut v = layout(
        &[(257, "@home", 0, true), (258, "@home/s/1", 257, true)],
        &[("/home", "@home"), ("/mnt/top", "")],
        &[("/home", "subvol=@home")],
    );
    let fs = v.at_mut(&["storage", "btrfs", "0"]).unwrap();
    fs.put("top_level", crate::json::parse(r#"{"readonly": true}"#).unwrap());
    let mut r = Restore::new("stage-holders", v);
    let top = r.b.path(TOP);
    let (top, home) = (top.to_str().unwrap().to_string(), format!("{TOP}/@home"));
    for fails in [&[][..], &[" btrfs-snapshot fill "]] {
        r.fails = fails;
        assert_eq!(r.load_again().0 == EXIT_OK, fails.is_empty());
        let ran = r.ran.borrow();
        let flag = |ro: &str| {
            let is_it = |c: &Cmd| c.argv.iter().any(|a| a == ro) && c.argv.contains(&home);
            ran.iter().position(is_it).unwrap()
        };
        let make = ran.iter().position(|c| c.shell().contains(" btrfs-snapshot make ")).unwrap();
        assert!(flag("false") < make && make < flag("true"), "{fails:?}");
        assert!(ran[flag("true")].argv.last().is_some_and(|a| a == TOP), "the top level last");
        assert!(r.b.is_ro("@home"), "{fails:?}, {top}");
    }
}

/// What a run says at its end of those that are missing.
#[test]
fn how_to_make_them_later() {
    let m = Missing {
        total: 3,
        all: vec![Lacks {
            path: Some("@s/2".into()),
            text: "@s/2: failed: x".into(),
            ..Lacks::default()
        }],
        ..Missing::default()
    };
    let text = missing_text(&m, true, Some(true));
    assert!(text.contains("It makes only those that are missing") && text.contains("don't hibernate it"), "{text}");
    for (is_booted, later) in [(true, None), (false, None), (false, Some(true)), (false, Some(false)), (true, Some(false))] {
        assert!(!missing_text(&m, is_booted, later).contains("only those that are missing"));
    }
}

/// One fails after a restart: the system is complete all the same, whether close has run
/// or runs alone.
#[test]
fn one_fails_after_a_restart() {
    let mut r = Restore::new("stage-restart-fails", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &[])));
    assert_eq!(r.load(&["--only", "open"]).0, EXIT_OK);
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    for (how, want) in [(["--through", "close"], EXIT_SNAPSHOTS), (["--only", "close"], EXIT_OK)] {
        let (code, _, err) = r.load(&how);
        assert_eq!(code, want, "{err}");
        assert!(err.contains("It makes only those that are missing"), "{how:?}: {err}");
        assert!(!err.contains("run those first"), "{how:?}: {err}");
    }
}

/// Where the lists couldn't say that the system is complete, a restart would lose that.
#[test]
fn a_list_without_the_word_is_said() {
    let mut r = Restore::new("stage-no-word", chain());
    assert_eq!(r.load(&["--through", "boot"]).0, EXIT_OK);
    r.fails = &[" btrfs-snapshot list-booted "];
    for how in [["--through", "close"], ["--only", "close"]] {
        let err = r.load(&how).2;
        assert!(err.contains("make them BEFORE you restart"), "{how:?}: {err}");
        assert!(!err.contains("now or later"), "{how:?}: {err}");
    }
}

/// Status names the list while the restored tree shows it, for who compares that with
/// the backup.
#[test]
fn the_list_in_the_restored_tree() {
    let r = Restore::new("stage-own-file", chain());
    let own = |r: &Restore| r.status().get("own_files").map(Value::compact);
    assert_eq!(own(&r), None);
    r.t.file("/mnt/bko-target/mnt/top/.bko-holt-state", "");
    assert_eq!(own(&r).as_deref(), Some(r#"["/mnt/top/.bko-holt-state"]"#));
}

/// A dry run's figures say how many copies they leave out: the late ones too, where the
/// run makes them.
#[test]
fn a_dry_run_counts_the_late_ones() {
    let mut r = Restore::new("stage-dry", chain());
    let t = Tree::new("stage-dry-archiver");
    let archiver = super::super::tests::fake_dry_archiver(&t, 0);
    r.t.file(&archiver, "");
    let runner = FakeRunner::default().with(&format!("{archiver} --version"), "rustic 0.12.0+backotter.4\n");
    r.s = Sys::new(r.t.root(), Box::new(runner), true);
    for (stages, want) in [(&[Stage::Restore][..], 0), (&[Stage::Restore, Stage::Snapshots], 3)] {
        let a = ["--map", "vda=vdb", "--repo", "/srv/r", "--password-file", "/k/pw", "--archiver", &archiver, "--json"];
        let none: Step<'_> = &|c, _, _, _, _| panic!("nothing else runs: {:?}", c.argv);
        let (code, evs, err) = super::super::tests::events_of(&r.lay, &a, &r.s, stages, none, &|| false, || "SIGTERM", true);
        assert_eq!(code, EXIT_OK, "{err}");
        let done = of_kind(&evs, "stage_done");
        assert_eq!(done[0].at(&["would_restore", "not_run"]).and_then(Value::as_u64), Some(want), "{evs:?}");
    }
}

/// A run that ends after boot, or closes then, says what is still to come, and so does
/// status; one that makes the snapshots says nothing of it.
#[test]
fn what_is_still_to_come() {
    let mut r = Restore::new("stage-to-come", chain());
    let log = r.t.p(&format!("{RUN_DIR}/log/load.log"));
    let said = |r: &Restore, how: &[&str]| {
        let _ = std::fs::remove_file(&log);
        assert_eq!(r.load(how).0, EXIT_OK, "{how:?}");
        let log = std::fs::read_to_string(&log).unwrap();
        log.lines().filter(|l| l.contains("The system is complete")).map(str::to_string).collect::<Vec<_>>()
    };
    let (how, until) = ("To make them: this load with --repo and --through close.", "before you restart");
    assert!(said(&r, &["--through", "restore"]).is_empty());
    for run in [&["--through", "boot"], &["--only", "close"]] {
        let text = said(&r, run);
        assert!(text.len() == 1 && text[0].contains(how) && text[0].contains(until), "{run:?}: {text:?}");
        let status = r.status_text();
        assert!(status.contains(how) && status.contains(until), "{status}");
    }
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &[])));
    let status = r.status_text();
    assert!(status.contains(how) && !status.contains(until), "{status}");
    assert!(said(&r, &["--through", "close"]).is_empty());
    assert!(!r.status_text().contains(how));
}

/// The stage comes after boot, and needs the backup.
#[test]
fn boot_first() {
    let mut r = Restore::new("stage-first", chain());
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", false, &[])));
    let (code, evs, err) = r.load(&["--only", "snapshots"]);
    assert!(code != EXIT_OK && err.contains("the live system comes first"), "{err}");
    assert!(r.ran.borrow().is_empty());
    assert_eq!(of_kind(&evs, "failed")[0].get_str("code"), Some("commit_refused"));
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &[])));
    let (code, evs, err) = r.load(&["--only", "snapshots"]);
    assert_eq!((code, ran(&evs)), (EXIT_OK, vec!["snapshots"]), "{err}");
    let problems = |a: &[&str]| {
        let o = opts_of(&[&["--map", "vda=vdb", "--only"], a].concat());
        let p = plan::check(&r.lay, &o, &r.s);
        p.problems.iter().any(|x| x.to_string().contains("needs --repo"))
    };
    assert!(problems(&["snapshots"]) && !problems(&["boot"]));
}

/// A system that was started since and hibernates is left alone, and so is one that may
/// have been, as its list can't be read.
#[test]
fn a_hibernated_system_isnt_mounted() {
    let mut r = Restore::new("stage-hibernated", chain());
    let swap = std::fs::read(r.t.p("/dev/vdb2")).unwrap();
    let mut asleep = swap.clone();
    asleep[4086..4096].copy_from_slice(b"S1SUSPEND\0");
    let of = |booted| list("1a2b3c4d", booted, &[]);
    for (list, image, is_refused) in [
        (of(true), &asleep, true),
        ("x\n".into(), &asleep, true),
        (of(false), &asleep, false),
        (of(true), &swap, false),
    ] {
        r.t.file(MOUNTINFO, "");
        r.t.file("/dev/vdb2", image.clone());
        r.has("/dev/vdb3", Some(&list));
        let (code, _, err) = r.load(&["--only", "mount"]);
        assert_eq!(code != EXIT_OK, is_refused, "{err}");
        assert_eq!(err.contains("start that system and shut it down"), is_refused, "{err}");
        assert_eq!(r.ran.borrow().is_empty(), is_refused);
    }
    // The snapshots stage mounts the btrfs by itself.
    r.t.file(MOUNTINFO, "");
    r.t.file("/dev/vdb2", asleep);
    r.has("/dev/vdb3", Some(&of(true)));
    let (code, _, err) = r.load(&["--only", "snapshots"]);
    assert!(code != EXIT_OK && err.contains("start that system and shut it down"), "{err}");
    assert!(r.ran.borrow().is_empty());
}

/// The script that prints the list, with its own mount in place of the kernel's.
#[test]
fn prints_the_list() {
    let t = Tree::new("stage-print");
    t.file("/run/x", "");
    let run = t.p("/run");
    let script = PRINT_LIST.replace("/run", run.to_str().unwrap());
    let said = |mount: &str| {
        let text = format!("mount() {{ {mount}; }}\n{script}");
        let out = std::process::Command::new("sh").args(["-c", &text, "sh", "/dev/x"]).output().unwrap();
        (out.status.success(), String::from_utf8(out.stdout).unwrap())
    };
    let at = run.join(".bko-holt-state");
    assert_eq!(said("true"), (true, String::new()));
    std::fs::write(&at, "bko-holt\nbackup \"1\"\n").unwrap();
    assert_eq!(said("true"), (true, "bko-holt\nbackup \"1\"\n".into()));
    assert!(!said("false").0);
    std::fs::remove_file(&at).unwrap();
    for link in ["/nowhere", "x"] {
        std::os::unix::fs::symlink(link, &at).unwrap();
        assert_eq!(said("true"), (true, "\n".into()));
        std::fs::remove_file(&at).unwrap();
    }
    std::fs::create_dir(&at).unwrap();
    assert_eq!(said("true"), (true, "\n".into()));
}

#[path = "loop_tests.rs"]
mod loop_tests;

#[path = "nextstep_tests.rs"]
mod nextstep_tests;
