//! The snapshots stage (load/snapstage.rs): what status says of it, by the lists on the
//! btrfs's, and how a run goes on.  No plan has it yet, so these tests turn it on.

use super::*;
use crate::load::commands::SNAPSHOTS_STAGE;
use crate::load::snapstage::PRINT_LIST;
use crate::sys::FakeRunner;

/// Plans have the stage while this lives.
struct On;

impl On {
    fn new() -> Self {
        SNAPSHOTS_STAGE.set(true);
        Self
    }
}

impl Drop for On {
    fn drop(&mut self) {
        SNAPSHOTS_STAGE.set(false);
    }
}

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
        let mut runner = FakeRunner::default().with("/usr/sbin/rustic-bko --version", "rustic 0.12.0+backotter.4\n");
        if let Some(list) = list {
            runner = runner.with(&format!("unshare -m sh -c {PRINT_LIST} sh {dev}"), list);
        }
        self.s = Sys::new(self.t.root(), Box::new(runner), true);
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
    let mut r = Restore::new("stage-none", chain());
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
    let _on = On::new();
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
    let _on = On::new();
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
    let _on = On::new();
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
    let _on = On::new();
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

/// Of a system that is complete, `--through close` makes the snapshots only.
#[test]
fn only_the_snapshots_are_made() {
    let _on = On::new();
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
    let _on = On::new();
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
    let _on = On::new();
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
        let seen = snapstage::Seen::of(&built, &|_| true, (false, false), &o, &s).unwrap();
        assert_eq!((seen.is_booted, seen.unseen.is_some()), (one && two, one != two));
        let doubt = seen.doubt().unwrap_or_default();
        assert_eq!(doubt.contains("some don't"), one != two, "{doubt}");
    }
}

/// In the session that restored the system its own marks tell too: closed before the
/// snapshots were made, only they are left.  Once they are made, nothing is.
#[test]
fn in_the_same_session() {
    let _on = On::new();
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
    let text = missing_text(&m, true, true);
    assert!(text.contains("It makes only those that are missing") && text.contains("don't hibernate it"), "{text}");
    for (is_booted, has_stage) in [(true, false), (false, false), (false, true)] {
        assert!(!missing_text(&m, is_booted, has_stage).contains("only those that are missing"));
    }
}

/// The stage comes after boot, and needs the backup.
#[test]
fn boot_first() {
    let _on = On::new();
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
    let _on = On::new();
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
