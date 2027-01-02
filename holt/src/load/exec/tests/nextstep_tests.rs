//! What status names as the next stage, in both modes, where the plan has the snapshots
//! stage.  Two rules (user, 2027-01-02): a system that is complete, while its snapshots
//! are still to come, is never sent to a stage that erases it; and where load can't tell
//! whether the system there is complete, status says so before it names restore or boot.

use super::*;
use crate::load::commands::Built;

const REPO: [&str; 6] = [
    "--repo",
    "/srv/r",
    "--password-file",
    "/k/pw",
    "--snapshot",
    "1a2b3c4d",
];
const KEY: [&str; 2] = ["--key-file", "cryptroot=/k/pw"];
const LUKS: &str = "a3a3a3a3-0000-4000-8000-000000000003";
const KEPT: &str = "Don't run partition, assemble or format, nor --through";
const CAREFUL: &str = "# Careful: ";
/// Advice to copy over what is there, from before there was a snapshots stage.
const COPIES: [&str; 2] = ["copies what is missing", "--only restore copies"];

/// What status says of R, given MORE: its next stage, which both modes name, text mode's
/// whole text, and the document.  What holds in each state is checked here.
fn next(r: &Restore, more: &[&str]) -> (String, String, Value) {
    let base = ["--map", "vda=vdb", "--only", "status"];
    let text = status::run(&r.lay, &opts_of(&[&base[..], more].concat()), &r.s).1;
    let o = opts_of(&[&base[..], &["--json"], more].concat());
    let v = crate::json::parse(&status::json_run(&r.lay, &o, &r.s).1).unwrap();
    let said = text.lines().last().unwrap().strip_prefix("next: ").unwrap();
    let said = if said.starts_with("nothing") {
        None
    } else {
        Some(said)
    };
    assert_eq!(v.get_str("next"), said, "{text}\n{}", v.compact());
    assert!(
        said.is_none() || v.get_bool("all_done") == Some(false),
        "{text}"
    );
    // Both or neither; always before restore and boot, where load can't tell; and then
    // no other line says to copy.
    assert_eq!(
        text.contains(CAREFUL),
        v.get_str("doubt").is_some(),
        "{text}\n{}",
        v.compact()
    );
    if text.contains(CAREFUL) {
        assert!(COPIES.iter().all(|x| !text.contains(x)), "{text}");
    }
    let order = ["The system is complete and can start, but", KEPT];
    for of in order.iter().filter(|of| text.contains(**of)) {
        assert!(
            text.lines().rev().nth(1).unwrap().contains(of),
            "right before next: {text}"
        );
    }
    (said.unwrap_or("-").to_string(), text, v)
}

/// NEXT's stage alone.
fn stage(r: &Restore, more: &[&str]) -> String {
    next(r, more).0
}

/// A restore of chain() whose btrfs is in a LUKS container, which is closed.
fn in_luks(name: &str) -> Restore {
    let mut r = Restore::new(name, chain());
    r.lay = known(encrypted());
    let inside = std::fs::read(r.t.p("/dev/vdb3")).unwrap();
    r.t.file("/inside", inside).file("/dev/mapper/control", "");
    r.t.file("/dev/vdb3", crate::probe::luks::sample::luks2(LUKS, ""));
    r.t.file(MOUNTINFO, "");
    r
}

/// R's container is open, and its btrfs has LIST.
fn open(r: &mut Restore, list: Option<&str>) {
    std::fs::copy(r.t.p("/inside"), r.t.p("/dev/mapper/cryptroot")).unwrap();
    r.has("/dev/mapper/cryptroot", list);
}

fn close(r: &mut Restore) {
    let _ = std::fs::remove_file(r.t.p("/dev/mapper/cryptroot"));
    r.t.file(MOUNTINFO, "");
    r.has("/dev/vdb3", None);
}

/// This session's marks of R: its copy and its boot stage ended.
fn marks(r: &Restore) {
    let m = mark_of(r);
    for f in [
        status::restore_started_marker(),
        status::restore_done_marker(),
        status::boot_started_marker(),
    ] {
        r.t.file(&f, m.as_str());
    }
    r.t.file(&status::boot_marker(), "");
}

fn mark_of(r: &Restore) -> String {
    let o = opts_of(&["--map", "vda=vdb"]);
    let m = crate::load::target::prepare(&r.lay, &o, &r.s).mapping;
    status::restore_mark_text(&r.lay, &m)
}

fn files(r: &Restore) {
    for f in ["fstab", "os-release"] {
        r.t.file(&format!("/mnt/bko-target/etc/{f}"), "");
    }
}

fn gone(r: &Restore, node: &str) {
    r.t.file(node, vec![0u8; 8192]);
}

fn is_whole(r: &Restore, more: &[&str]) {
    let (said, text, v) = next(r, more);
    assert_eq!(
        (said.as_str(), v.get_bool("all_done")),
        ("-", Some(true)),
        "{text}"
    );
    assert!(
        text.ends_with("next: nothing; every stage is done\n"),
        "{text}"
    );
}

/// In the session that restored it, on plain partitions.
#[test]
fn in_one_session() {
    let mut r = Restore::new("next-session", chain());
    r.copied();
    assert_eq!(r.load(&["--only", "boot"]).0, EXIT_OK);
    let booted = list("1a2b3c4d", true, &["@s/1"]);
    for list in [None, Some(booted.as_str())] {
        r.has("/dev/vdb3", list);
        for more in [&REPO[..], &[]] {
            r.t.file(MOUNTINFO, MOUNTS);
            assert_eq!(stage(&r, more), "snapshots");
            r.t.file(MOUNTINFO, "");
            assert_eq!(stage(&r, more), "mount");
        }
    }
    // They are all made: close while anything is mounted, then nothing.
    r.t.file(&status::snapshots_done_marker(), mark_of(&r));
    r.has("/dev/vdb3", Some(""));
    for mounts in [MOUNTS, MOUNTS.split_inclusive('\n').next().unwrap()] {
        r.t.file(MOUNTINFO, mounts);
        assert_eq!(stage(&r, &REPO), "close");
    }
    r.t.file(MOUNTINFO, "");
    is_whole(&r, &REPO);
    // A table wiped by hand then: all is to be made.
    r.t.file("/dev/vdb", vec![0u8; 512]);
    assert_eq!(stage(&r, &REPO), "partition");
}

/// The same in a LUKS container: open comes before mount, and also where another
/// container is open already.
#[test]
fn in_one_session_with_luks() {
    let mut r = in_luks("next-luks");
    marks(&r);
    close(&mut r);
    for more in [&REPO[..], &[]] {
        assert_eq!(stage(&r, more), "open");
    }
    open(&mut r, Some(&list("1a2b3c4d", true, &[])));
    assert_eq!(stage(&r, &REPO), "mount");
    r.t.file(&status::snapshots_done_marker(), mark_of(&r));
    assert_eq!(stage(&r, &REPO), "close");
    close(&mut r);
    is_whole(&r, &REPO);
}

/// RULE 1.  A file system that the restore made is gone while snapshots are still to
/// come: never partition, assemble or format, in either mode, in the same session or
/// after a restart, closed or mounted.  Status says what is missing and how to go on.
#[test]
fn nothing_that_erases_a_complete_system() {
    let booted = list("1a2b3c4d", true, &["@s/1"]);
    let kept = |r: &Restore, more: &[&str], node: &str| {
        let (said, text, v) = next(r, more);
        assert_eq!(said, "close", "{text}");
        assert!(text.contains(KEPT) && text.contains(node), "{text}");
        assert!(
            !text.contains("this load with --repo and --through close"),
            "{text}"
        );
        let why = v.at(&["resume", "why"]).unwrap().compact();
        assert!(why.contains(KEPT) && why.contains(node), "{why}");
        assert!(goes_on(&v).is_empty(), "{}", v.compact());
    };
    // On plain partitions: the swap's signature, in this session and after a restart.
    for restarts in [false, true] {
        let mut r = Restore::new("next-gone", chain());
        r.lay = known(chain());
        marks(&r);
        files(&r);
        if restarts {
            r.restart();
        }
        r.has("/dev/vdb3", Some(&booted));
        gone(&r, "/dev/vdb2");
        for mounts in ["", MOUNTS] {
            r.t.file(MOUNTINFO, mounts);
            for more in [&REPO[..], &[]] {
                kept(&r, more, "/dev/vdb2");
            }
        }
        // Its disk's table too: it isn't there by mistake, for all load knows.
        r.t.file("/dev/vdb", vec![0u8; 512]).file(MOUNTINFO, "");
        kept(&r, &REPO, "");
    }
    // With the btrfs in a container: open, in this session; closed (the critique's case a).
    let mut r = in_luks("next-gone-luks");
    marks(&r);
    gone(&r, "/dev/vdb1");
    close(&mut r);
    kept(&r, &REPO, "/dev/vdb1");
    open(&mut r, Some(&booted));
    kept(&r, &REPO, "/dev/vdb1");
    // After a restart (case b): opened, the list says that the system is complete.  Closed,
    // nobody can tell; a container with its header is there, so it isn't made anew.
    r.restart();
    open(&mut r, Some(&booted));
    kept(&r, &[&REPO[..], &KEY].concat(), "/dev/vdb1");
    close(&mut r);
    for more in [&REPO[..], &[]] {
        kept(&r, more, "/dev/vdb1");
        let (_, text, _) = next(&r, more);
        assert!(
            text.contains(CAREFUL) && text.contains("not open"),
            "{text}"
        );
    }
}

/// The close that status names there runs, and doesn't send anyone to the erase either.
#[test]
fn the_close_it_names_doesnt_advise_the_erase() {
    let mut r = Restore::new("next-gone-close", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &[])));
    gone(&r, "/dev/vdb2");
    let (_, evs, err) = r.load(&["--only", "close"]);
    assert!(!err.contains("--erase /dev/vdb"), "{err}\n{evs:?}");
    assert!(
        err.contains("the restore isn't made (not made: /dev/vdb2"),
        "{err}"
    );
    let log = std::fs::read_to_string(r.t.p(&format!("{RUN_DIR}/log/load.log"))).unwrap();
    assert!(log.contains(KEPT), "{log}");
}

/// With --erase, the table of an earlier session has no record, and its row isn't done.
/// A complete system isn't sent to partition for that.
#[test]
fn erase_given_to_status_changes_nothing() {
    let mut r = Restore::new("next-erase", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &[])));
    let more = [&REPO[..], &["--erase", "/dev/vdb"]].concat();
    let (said, text, _) = next(&r, &more);
    assert!(
        said == "mount" && text.contains("\npartition  not done"),
        "{text}"
    );
    r.t.file(MOUNTINFO, MOUNTS);
    files(&r);
    assert_eq!(stage(&r, &more), "snapshots");
    // Where the list doesn't say so, the boot stage may have ended all the same.
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", false, &[])));
    let (said, text, _) = next(&r, &more);
    assert!(said == "restore" && text.contains(CAREFUL), "{text}");
}

/// A disk that is blank, or has only its partitions, or whose first restore stopped before
/// there was a list, holds no such system: nothing is said of one, and the rows decide.
#[test]
fn a_first_restore_hears_nothing_of_it() {
    let plain = || Restore::new("next-first", chain());
    let mut blank = plain();
    blank.t.file(MOUNTINFO, "").file("/dev/vdb", vec![0u8; 512]);
    for node in ["/dev/vdb1", "/dev/vdb2", "/dev/vdb3"] {
        gone(&blank, node);
    }
    blank.has("/dev/vdb3", None);
    let mut made = plain();
    made.t.file(MOUNTINFO, "");
    for node in ["/dev/vdb1", "/dev/vdb2", "/dev/vdb3"] {
        gone(&made, node);
    }
    made.has("/dev/vdb3", None);
    // (Format comes after the container: without it there is no file system yet.)
    let mut luks = in_luks("next-first-luks");
    for node in ["/dev/vdb1", "/dev/vdb2", "/dev/vdb3"] {
        gone(&luks, node);
    }
    close(&mut luks);
    for (r, want) in [
        (&blank, "partition"),
        (&made, "format"),
        (&luks, "assemble"),
    ] {
        for restarts in [false, true] {
            if restarts {
                r.restart();
            }
            for more in [&REPO[..], &[]] {
                let (said, text, _) = next(r, more);
                assert!(
                    said == want && !text.contains(CAREFUL) && !text.contains(KEPT),
                    "{want}: {text}"
                );
            }
        }
    }
}

/// After a restart, on plain partitions: what the list says decides.
#[test]
fn after_a_restart_by_the_list() {
    let mut r = Restore::new("next-restart", chain());
    r.lay = known(chain());
    r.restart();
    // (Each: mounted or not, with the restored files in the tree.)
    let mut of = |list: Option<&str>, mounts: &str, more: &[&str]| {
        r.has("/dev/vdb3", list);
        r.t.file(MOUNTINFO, mounts);
        files(&r);
        next(&r, more)
    };
    for whole in [&["@s/1"][..], &ALL] {
        let text = list("1a2b3c4d", true, whole);
        for more in [&REPO[..], &[]] {
            assert_eq!(of(Some(&text), "", more).0, "mount");
            let (said, text, _) = of(Some(&text), MOUNTS, more);
            assert!(said == "snapshots" && !text.contains(CAREFUL), "{text}");
        }
    }
    // A list says the same of a copy that was cut short and of a boot stage that ended
    // just before the restart.  Go on is offered all the same.
    let unsaid = list("1a2b3c4d", false, &["@s/1"]);
    for (more, want) in [(&REPO[..], "restore"), (&[], "boot")] {
        let (said, text, v) = of(Some(&unsaid), MOUNTS, more);
        assert_eq!(said, want, "{text}");
        for x in [
            CAREFUL,
            "a copy that was cut short",
            "leave the restore out: --only boot",
        ] {
            assert!(text.contains(x), "{x}: {text}");
        }
        assert!(goes_on(&v).contains("restore"), "{}", v.compact());
    }
}

/// RULE 2.  The list can't be read, or is another backup's: status says that the system
/// may be complete and in use before it names restore or boot, with and without --repo,
/// whether the tree was mounted after `--only open` or without it.
#[test]
fn in_doubt_it_says_so_first() {
    let other = list("99999999", true, &["@s/1"]);
    for (list, why) in [
        (None, "can't be mounted to look"),
        (Some("x\n"), "can't be read"),
        (Some(other.as_str()), "another backup (99999999)"),
    ] {
        for is_opened in [false, true] {
            let mut r = Restore::new("next-doubt", chain());
            r.lay = known(chain());
            r.restart();
            r.has("/dev/vdb3", list);
            files(&r);
            if is_opened {
                assert_eq!(r.load(&["--only", "open"]).0, EXIT_OK);
            }
            for (more, want) in [(&REPO[..], "restore"), (&[], "boot")] {
                // (Without --repo load can't tell that the list is of another backup.)
                if more.is_empty() && why.contains("99999999") {
                    continue;
                }
                r.t.file(MOUNTINFO, MOUNTS);
                let (said, text, v) = next(&r, more);
                assert_eq!(said, want, "{text}");
                let says = text
                    .lines()
                    .find(|l| l.starts_with(CAREFUL))
                    .unwrap_or_else(|| panic!("{text}"));
                assert!(
                    says.contains(why) && says.contains("undoes what was changed there since"),
                    "{says}"
                );
                assert!(v.get_str("doubt").unwrap().contains(why), "{}", v.compact());
                let row = text.lines().find(|l| l.starts_with("restore ")).unwrap();
                assert_eq!(row.contains(why), is_opened, "{row}");
                // Closed: no stage that goes over it is named, and no line sends there.
                r.t.file(MOUNTINFO, "");
                let (_, text, _) = next(&r, more);
                assert!(text.contains(CAREFUL), "{text}");
            }
        }
    }
}

/// With --erase too; and then no line sends anyone to --through, which could begin with the
/// partition stage.
#[test]
fn in_doubt_with_erase() {
    let mut r = Restore::new("next-doubt-erase", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", None);
    files(&r);
    let more = [&REPO[..], &["--erase", "/dev/vdb"]].concat();
    for (mounts, want) in [("", "mount"), (MOUNTS, "restore")] {
        r.t.file(MOUNTINFO, mounts);
        let (said, text, _) = next(&r, &more);
        assert_eq!(said, want, "{text}");
        assert!(
            text.contains("--only restore with --repo, --only boot, --only snapshots with --repo, then --only close")
                && !text.contains("--through"),
            "{text}"
        );
    }
}

/// The same with LUKS: closed, open comes first, and is said even where status names no
/// stage.
#[test]
fn in_doubt_with_luks() {
    let mut r = in_luks("next-doubt-luks");
    r.restart();
    close(&mut r);
    let (said, text, v) = next(&r, &[&REPO[..], &KEY].concat());
    assert_eq!(
        (said.as_str(), v.get_bool("all_done")),
        ("-", Some(false)),
        "{text}"
    );
    assert!(
        text.contains("Run --only open first, then ask status again"),
        "{text}"
    );
    assert!(
        text.ends_with("next: nothing that can be seen from here\n"),
        "{text}"
    );
    assert_eq!(goes_on(&v), "open, ask again");
    assert_eq!(r.load(&[&["--only", "open"], &KEY[..]].concat()).0, EXIT_OK);
    r.has("/dev/mapper/cryptroot", None);
    for more in [&REPO[..], &[]] {
        assert_eq!(stage(&r, more), "mount");
    }
    r.t.file(MOUNTINFO, MOUNTS);
    files(&r);
    for (more, want) in [(&REPO[..], "restore"), (&[], "boot")] {
        let (said, text, _) = next(&r, more);
        assert!(said == want && text.contains(CAREFUL), "{text}");
    }
}

/// The swap of V in a LUKS container of its own.
fn with_luks_swap(mut v: Value) -> Value {
    let json = |x: &str| crate::json::parse(x).unwrap();
    let at = ["storage", "disks", "0", "partitions", "1", "content"];
    let swap = v.at(&at).unwrap().compact();
    *v.at_mut(&at).unwrap() = json(&format!(
        r#"{{"type": "crypto_LUKS", "usage": "crypto", "uuid": "{SWAP_LUKS}", "label": null, "version": "2"}}"#
    ));
    let dm = format!(
        r#"{{"name": "dm-9", "kind": "dm", "size_bytes": 1000000000, "slaves": ["vda2"], "holders": [], "content": {swap},
            "dm": {{"dm_name": "cryptswap", "mapper_path": "/dev/mapper/cryptswap", "target": "crypt", "crypt_type": "LUKS2"}}}}"#
    );
    v.at_mut(&["storage", "dm_devices"])
        .unwrap()
        .as_array_mut()
        .unwrap()
        .push(json(&dm));
    let line = format!(
        r#"{{"name": "cryptswap", "device": "UUID={SWAP_LUKS}", "key_file": "/etc/keys/swap.key", "options": ["luks"], "resolves_to": "vda2"}}"#
    );
    let crypttab = v.at_mut(&["storage", "crypttab"]).unwrap();
    match crypttab.as_array_mut() {
        Some(all) => all.push(json(&line)),
        None => *crypttab = json(&format!("[{line}]")),
    }
    v
}

const SWAP_LUKS: &str = "a2a2a2a2-0000-4000-8000-000000000002";

/// Only some of the containers are closed: open, which makes nothing anew, and never
/// assemble, in this session and after a restart.
#[test]
fn partly_closed_is_opened() {
    let mut r = in_luks("next-partly");
    r.lay = known(with_luks_swap(encrypted()));
    let swap = std::fs::read(r.t.p("/dev/vdb2")).unwrap();
    r.t.file(
        "/dev/vdb2",
        crate::probe::luks::sample::luks2(SWAP_LUKS, ""),
    );
    marks(&r);
    // The swap's is open.
    r.t.file("/dev/mapper/cryptswap", swap);
    r.has("/dev/vdb3", None);
    let (said, text, _) = next(&r, &REPO);
    assert!(
        said == "open" && text.contains("\nassemble   partly"),
        "{text}"
    );
    r.restart();
    let (said, text, _) = next(&r, &REPO);
    assert!(said == "open" && text.contains(CAREFUL), "{text}");
    // The system's is, and the swap's isn't.
    std::fs::remove_file(r.t.p("/dev/mapper/cryptswap")).unwrap();
    open(&mut r, Some(&list("1a2b3c4d", true, &[])));
    let (said, text, _) = next(&r, &REPO);
    assert!(said == "open" && !text.contains(CAREFUL), "{text}");
}

/// The critique's case b: after a restart, the system's btrfs is on a plain partition and
/// its list says that it is complete; a container beside it is closed, and another file
/// system is gone.  The rows alone give partition.
#[test]
fn a_closed_container_beside_it_after_a_restart() {
    let mut r = Restore::new("next-beside", chain());
    r.lay = known(with_luks_swap(chain()));
    r.t.file(
        "/dev/vdb2",
        crate::probe::luks::sample::luks2(SWAP_LUKS, ""),
    );
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &[])));
    assert_eq!(stage(&r, &REPO), "open");
    gone(&r, "/dev/vdb1");
    let (said, text, _) = next(&r, &REPO);
    assert!(
        said == "close" && text.contains(KEPT) && text.contains("/dev/vdb1"),
        "{text}"
    );
    // So where the list doesn't say that it is complete, which it may be all the same.
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", false, &[])));
    let (said, text, _) = next(&r, &REPO);
    assert!(said == "close" && text.contains(KEPT), "{text}");
}

/// Two btrfs's after a restart: their lists differ, or one is gone as close was killed.
#[test]
fn two_lists() {
    let mut r = Restore::new("next-two", loop_tests::both());
    mkfs_leaves(&r.t, &r.lay, &Cmd::new(&["mkfs.btrfs", "/dev/vdb2"]));
    r.lay = known(loop_tests::both());
    r.restart();
    files(&r);
    let mounts =
        format!("{MOUNTS}41 36 253:18 / /mnt/bko-target/srv rw,relatime - btrfs /dev/vdb2 rw\n");
    let of = |booted| list("1a2b3c4d", booted, &["@s/2"]);
    for (one, two, want, is_doubt) in [
        (of(true), of(true), ["snapshots"; 2], false),
        (of(true), String::new(), ["snapshots"; 2], false),
        (of(false), of(false), ["restore", "boot"], true),
        (of(true), of(false), ["restore", "boot"], true),
        (of(false), of(true), ["restore", "boot"], true),
    ] {
        let mut runner = FakeRunner::default();
        for (dev, list) in [("/dev/vdb3", &one), ("/dev/vdb2", &two)] {
            runner = runner.with(&format!("unshare -m sh -c {PRINT_LIST} sh {dev}"), list);
        }
        r.s = Sys::new(r.t.root(), Box::new(runner), true);
        for (more, want) in [(&REPO[..], want[0]), (&[], want[1])] {
            r.t.file(MOUNTINFO, mounts.as_str());
            let (said, text, _) = next(&r, more);
            assert_eq!(said, want, "{text}");
            assert_eq!(text.contains(CAREFUL), is_doubt, "{text}");
            assert_eq!(
                text.contains("some don't"),
                is_doubt && one != two,
                "{text}"
            );
        }
        // Something is gone: whatever they say, the system may be complete.
        r.t.file(MOUNTINFO, "");
        let boot = std::fs::read(r.t.p("/dev/vdb1")).unwrap();
        gone(&r, "/dev/vdb1");
        assert_eq!(stage(&r, &REPO), "close");
        r.t.file("/dev/vdb1", boot);
    }
}

/// Once the containers are open and the list says that the system isn't complete: mount,
/// then restore; also without --repo while its files aren't there.
#[test]
fn a_copy_cut_off_early() {
    let mut r = Restore::new("next-cut", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", false, &[])));
    for f in ["fstab", "os-release"] {
        let _ = std::fs::remove_file(r.t.p(&format!("/mnt/bko-target/etc/{f}")));
    }
    r.t.file(MOUNTINFO, MOUNTS);
    for more in [&REPO[..], &[]] {
        assert_eq!(stage(&r, more), "restore");
    }
}

/// Not run as root, status can't see the system: it names no stage that would erase it.
#[test]
fn not_as_root() {
    let mut r = Restore::new("next-user", chain());
    r.lay = known(chain());
    r.restart();
    r.s = Sys::new(r.t.root(), Box::new(FakeRunner::default()), false);
    let (said, text, v) = next(&r, &REPO);
    assert_eq!(
        (said.as_str(), v.get_bool("all_done")),
        ("-", Some(false)),
        "{text}"
    );
    assert!(
        text.contains("Run status as root")
            && text.ends_with("next: nothing that can be seen from here\n"),
        "{text}"
    );
}

/// The way on after a restart with LUKS, each stage as both modes name it, to the end.
#[test]
fn from_a_restart_to_the_end() {
    let mut r = in_luks("next-way");
    r.restart();
    let more = [&REPO[..], &KEY].concat();
    close(&mut r);
    assert!(next(&r, &more).1.contains("--only open first"));
    assert_eq!(r.load(&[&["--only", "open"], &KEY[..]].concat()).0, EXIT_OK);
    let on = "/dev/mapper/cryptroot";
    r.has(on, Some(&list("1a2b3c4d", false, &["@s/1"])));
    let (said, _, v) = next(&r, &more);
    assert_eq!(
        (said.as_str(), goes_on(&v).as_str()),
        ("mount", "mount restore boot snapshots close")
    );
    r.has(on, Some(&list("1a2b3c4d", true, &["@s/1"])));
    let (said, _, v) = next(&r, &more);
    assert_eq!(
        (said.as_str(), goes_on(&v).as_str()),
        ("mount", "mount snapshots close")
    );
    // (The snapshots stage's own mark; what it makes is its own tests'.)
    r.t.file(&status::snapshots_done_marker(), mark_of(&r));
    r.has(on, Some(""));
    assert_eq!(stage(&r, &more), "close");
    close(&mut r);
    is_whole(&r, &more);
    // And for good: a restart later.
    r.restart();
    let text = next(&r, &more).1;
    assert!(
        text.ends_with("next: nothing that can be seen from here\n"),
        "{text}"
    );
}

/// The boot stage ran on files that no mark tells of (`--only boot` after a restart), and
/// the list doesn't say that the system is complete: the snapshots come next, and still
/// do once it is closed.  Go on agrees: it copies nothing over that.
#[test]
fn boot_on_files_with_no_record() {
    let mut r = Restore::new("next-boot-alone", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", false, &["@s/1"])));
    files(&r);
    r.t.file(&status::boot_started_marker(), mark_of(&r))
        .file(&status::boot_marker(), "");
    for more in [&REPO[..], &[]] {
        r.t.file(MOUNTINFO, MOUNTS);
        let (said, text, v) = next(&r, more);
        assert_eq!(said, "snapshots", "{text}");
        assert_eq!(goes_on(&v), "open snapshots close", "{}", v.compact());
        r.t.file(MOUNTINFO, "");
        let (said, text, v) = next(&r, more);
        assert_eq!(said, "mount", "{text}");
        assert_eq!(goes_on(&v), "open mount snapshots close", "{}", v.compact());
    }
    // The same where the open stage took the disks, and so recorded them.
    std::fs::remove_file(r.t.p(&status::boot_marker())).unwrap();
    assert_eq!(r.load(&["--only", "open"]).0, EXIT_OK);
    r.t.file(&status::boot_marker(), "");
    let (said, text, v) = next(&r, &REPO);
    assert_eq!(said, "mount", "{text}");
    assert_eq!(goes_on(&v), "mount snapshots close", "{}", v.compact());
    // No list, so no snapshot is missing: close, then nothing.
    r.has("/dev/vdb3", Some(""));
    r.t.file(MOUNTINFO, MOUNTS);
    assert_eq!(stage(&r, &REPO), "close");
    r.t.file(MOUNTINFO, "");
    assert_eq!(stage(&r, &REPO), "-");
}

/// RULE 1 there too: something that the restore made is gone.
#[test]
fn nothing_that_erases_what_boot_ran_on() {
    let mut r = Restore::new("next-alone-gone", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", false, &["@s/1"])));
    files(&r);
    r.t.file(&status::boot_started_marker(), mark_of(&r))
        .file(&status::boot_marker(), "");
    gone(&r, "/dev/vdb2");
    for mounts in ["", MOUNTS] {
        r.t.file(MOUNTINFO, mounts);
        for more in [&REPO[..], &[]] {
            let (said, text, v) = next(&r, more);
            assert_eq!(said, "close", "{text}");
            assert!(text.contains(KEPT) && text.contains("/dev/vdb2"), "{text}");
            assert!(goes_on(&v).is_empty(), "{}", v.compact());
        }
    }
    // Not where this session's own copy was cut off before: nothing there is complete.
    r.t.file(&status::restore_started_marker(), mark_of(&r));
    assert_eq!(stage(&r, &REPO), "format");
}

/// RULE 1 where this session restored a system, and a newer backup of it is asked for,
/// which has a layout of its own: none of the marks is that layout's.
#[test]
fn a_newer_backups_layout_in_the_same_session() {
    let mut r = sweep_tests::restored_here();
    r.lay.v.put("generated", "2027-01-02T00:00:00Z");
    r.lay = Layout::from_json(r.lay.v.clone()).unwrap();
    let more = [&REPO[..5], &["99999999"]].concat();
    for (node, want) in [
        (None, "restore"),
        (Some("/dev/vdb1"), "close"),
        (Some("/dev/vdb3"), "close"),
    ] {
        if let Some(node) = node {
            gone(&r, node);
        }
        let (said, text, _) = next(&r, &more);
        assert!(said == want && text.contains(CAREFUL), "{node:?}: {text}");
    }
}

/// This session made the partitions and what is on them anew, and what was there before
/// shows again: a list there that says the system is complete says it of an older one.
#[test]
fn a_list_from_before_the_partition_stage() {
    let r = sweep_tests::assembled_over();
    let (said, text, _) = next(&r, &REPO);
    assert!(
        said == "format" && !text.contains(KEPT) && !text.contains(CAREFUL),
        "{text}"
    );
}

/// A partition stage that failed before it changed anything, over a system of an earlier
/// session's; then the open stage takes the disk, and records it.
#[test]
fn a_partition_stage_that_changed_nothing() {
    let mut r = Restore::new("next-not-begun", chain());
    r.lay = known(chain());
    r.restart();
    r.fails = &["/dev/vdb"];
    let code = r.load(&["--only", "partition", "--erase", "/dev/vdb"]).0;
    assert_ne!(code, EXIT_OK);
    r.fails = &[];
    for opens in [false, true] {
        if opens {
            assert_eq!(r.load(&["--only", "open"]).0, EXIT_OK);
        }
        for booted in [true, false] {
            r.has("/dev/vdb3", Some(&list("1a2b3c4d", booted, &["@s/1"])));
            r.t.file(MOUNTINFO, MOUNTS);
            files(&r);
            let (said, text, _) = next(&r, &REPO);
            assert!(said == "close" && text.contains(KEPT), "{opens}: {text}");
            r.t.file(MOUNTINFO, "");
        }
    }
}

/// RULE 1 there with two btrfs's, where the one that is gone is one of them: the list on
/// the other, or none at all, is no reason to make anything anew.
#[test]
fn a_btrfs_gone_after_boot_ran_alone() {
    let mut r = Restore::new("next-alone-two", loop_tests::both());
    mkfs_leaves(&r.t, &r.lay, &Cmd::new(&["mkfs.btrfs", "/dev/vdb2"]));
    r.lay = known(loop_tests::both());
    r.restart();
    files(&r);
    r.t.file(&status::boot_started_marker(), mark_of(&r))
        .file(&status::boot_marker(), "");
    let mut runner = FakeRunner::default();
    for dev in ["/dev/vdb3", "/dev/vdb2"] {
        let text = list("1a2b3c4d", false, &[]);
        runner = runner.with(&format!("unshare -m sh -c {PRINT_LIST} sh {dev}"), &text);
    }
    r.s = Sys::new(r.t.root(), Box::new(runner), true);
    for node in ["/dev/vdb2", "/dev/vdb3"] {
        gone(&r, node);
        for more in [&REPO[..], &[]] {
            let (said, text, v) = next(&r, more);
            assert_eq!(said, "close", "{node}: {text}");
            assert!(text.contains(KEPT) && text.contains(node), "{text}");
            assert!(goes_on(&v).is_empty(), "{}", v.compact());
        }
    }
}

/// Two disks that are known not to be the source's, and --erase for one of them or both:
/// the system in the closed container is no old one, so it isn't sent to partition, also
/// where the other disk has lost its table.
#[test]
fn erase_on_disks_that_are_not_the_sources() {
    let machine = sweep_tests::two_disks_closed([false, false]);
    for erase in [
        &["--erase", "/dev/vdc"][..],
        &["--erase", "/dev/vdb", "--erase", "/dev/vdc"],
    ] {
        let (said, text, v) = next(
            &machine,
            &[&["--map", "vdb=vdc"], &REPO[..], &KEY, erase].concat(),
        );
        assert_eq!(said, "close", "{text}");
        assert!(text.contains(KEPT), "{text}");
        assert!(goes_on(&v).is_empty(), "{}", v.compact());
    }
}

/// A first restore onto a blank disk, which has no partitions' nodes either, or onto one
/// that has only its partitions: no warning, whatever --erase names.
#[test]
fn a_first_restore_with_erase_hears_nothing_of_it() {
    for (is_luks, name) in [(false, "next-blank"), (true, "next-blank-luks")] {
        let mut r = if is_luks {
            in_luks(name)
        } else {
            Restore::new(name, chain())
        };
        r.restart();
        for node in ["/dev/vdb1", "/dev/vdb2", "/dev/vdb3"] {
            gone(&r, node);
        }
        r.has("/dev/vdb3", None);
        for is_blank in [false, true] {
            if is_blank {
                r.t.file("/dev/vdb", vec![0u8; 512]);
                for node in ["/dev/vdb1", "/dev/vdb2", "/dev/vdb3"] {
                    std::fs::remove_file(r.t.p(node)).unwrap();
                }
            }
            for more in [&REPO[..], &[]] {
                let (said, text, _) = next(&r, &[more, &["--erase", "/dev/vdb"]].concat());
                assert!(
                    said == "partition" && !text.contains(CAREFUL) && !text.contains(KEPT),
                    "{text}"
                );
            }
        }
    }
}

/// A finished restore in a LUKS container, whose lists are deleted, and a boot loader
/// that is repaired after a restart: open, mount, boot and close, and every stage is done.
#[test]
fn a_loader_repair_in_luks_ends() {
    let mut r = in_luks("next-repair-luks");
    r.restart();
    let run = |r: &Restore, stage: &str| {
        let (code, _, err) = r.load(&[&["--only", stage], &KEY[..]].concat());
        assert_eq!(code, EXIT_OK, "{stage}: {err}");
    };
    run(&r, "open");
    open(&mut r, Some(""));
    std::fs::remove_file(r.b.path(&format!("{TOP}/{}", state::NAME))).unwrap();
    r.t.file(MOUNTINFO, MOUNTS);
    files(&r);
    run(&r, "boot");
    assert_eq!(stage(&r, &REPO), "close");
    close(&mut r);
    for more in [&REPO[..], &[]] {
        is_whole(&r, more);
        assert!(!next(&r, more).1.contains(CAREFUL));
    }
    // Boot ran on a list that is there: closed, it is still to be done.
    open(&mut r, Some(&list("1a2b3c4d", false, &["@s/1"])));
    r.t.file(MOUNTINFO, MOUNTS);
    run(&r, "boot");
    close(&mut r);
    assert_eq!(stage(&r, &REPO), "open");
}

/// Status with --erase, as a command line is run again after a restart: to do what it says
/// with the same --erase erases nothing.
#[test]
fn what_it_says_with_erase_erases_nothing() {
    const ERASE: [&str; 2] = ["--erase", "/dev/vdb"];
    let mut r = Restore::new("next-erase-come", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", Some(&list("1a2b3c4d", true, &["@s/1"])));
    files(&r);
    let (_, text, _) = next(&r, &[&REPO[..], &ERASE].concat());
    assert!(
        text.contains("To make them: --only mount (unless the tree is mounted), --only snapshots with --repo, then --only close."),
        "{text}"
    );
    assert!(!text.contains("this load with --repo"), "{text}");
    // One of them fails: what that run says to do doesn't erase the system either.
    assert_eq!(r.load(&["--only", "mount"]).0, EXIT_OK);
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    let no_erase = "leave --erase out of this load";
    for (more, says) in [(&ERASE[..], true), (&[], false)] {
        let (code, _, err) = r.load(&[&["--only", "snapshots"], more].concat());
        assert_eq!(code, EXIT_SNAPSHOTS, "{err}");
        assert_eq!(err.contains(no_erase), says, "{err}");
    }
    r.b.write("bad", "");
    for stage in ["mount", "snapshots", "close"] {
        let (code, evs, err) = r.load(&[&["--only", stage], &ERASE[..]].concat());
        assert!(!r.ran("wipefs") && !r.ran("mkfs"), "{stage}");
        assert_eq!((code, ran(&evs)), (EXIT_OK, vec![stage]), "{err}");
    }
    // Without it, as before.
    let (_, text, _) = next(&r, &REPO);
    assert!(!text.contains("unless the tree is mounted"), "{text}");
}

/// No snapshots stage, or all made: with --erase and no record of the table, close is
/// still all that is left, as the table is there; and then nothing is.
#[test]
fn erase_after_a_finished_restore_names_close() {
    for v in [
        crate::json::parse(&crate::load::layout::sample::bios_mbr()).unwrap(),
        chain(),
    ] {
        let mut r = Restore::new("next-erase-done", chain());
        r.lay = known(v);
        r.restart();
        marks(&r);
        if stage(&r, &REPO) != "-" {
            r.t.file(&status::snapshots_done_marker(), mark_of(&r));
        }
        r.has("/dev/vdb3", Some(""));
        let more = [&REPO[..], &["--erase", "/dev/vdb"]].concat();
        r.t.file(MOUNTINFO, MOUNTS);
        let (said, text, v) = next(&r, &more);
        assert_eq!(said, "close", "{text}");
        assert!(!goes_on(&v).contains("partition"), "{}", v.compact());
        r.t.file(MOUNTINFO, "");
        is_whole(&r, &more);
        // (Something gone is still missed.)
        let swap = std::fs::read(r.t.p("/dev/vdb2")).unwrap();
        gone(&r, "/dev/vdb2");
        assert_eq!(stage(&r, &more), "close");
        r.t.file("/dev/vdb2", swap);
        // Without its table, all is to be made.
        r.t.file("/dev/vdb", vec![0u8; 512]);
        assert_eq!(stage(&r, &more), "partition");
    }
}

/// The source machine's own disk, as far as can be told, with its container closed, and
/// --erase for it: the open stage doesn't take it, so partition is next.  Status says
/// before it what that erases if load restored it before.
#[test]
fn erase_on_what_may_be_the_sources_own_disk() {
    let mut r = in_luks("next-own-luks");
    r.lay = Layout::from_json(encrypted()).unwrap();
    r.restart();
    close(&mut r);
    let erase = [&REPO[..], &KEY, &["--erase", "/dev/vdb"]].concat();
    let (said, text, v) = next(&r, &erase);
    assert_eq!(said, "partition", "{text}");
    let says = text.lines().rev().nth(1).unwrap();
    assert!(
        says.starts_with(CAREFUL)
            && says.contains("the partition stage erases it")
            && says.contains("leave --erase out, run --only open"),
        "{text}"
    );
    assert!(v.get_str("doubt").unwrap().contains("erases it"));
    // That way on works, and then the list tells.
    assert_eq!(r.load(&[&["--only", "open"], &KEY[..]].concat()).0, EXIT_OK);
    r.has("/dev/mapper/cryptroot", Some(&list("1a2b3c4d", true, &[])));
    for more in [&erase[..], &REPO] {
        let (said, text, _) = next(&r, more);
        assert!(said == "mount" && !text.contains(CAREFUL), "{text}");
    }
    // A disk that is known to be another, and holds a restore: open, as it is taken.
    let mut r = in_luks("next-other-luks");
    r.restart();
    close(&mut r);
    assert_eq!(stage(&r, &erase), "open");
}

/// Boot ran on the restore of another backup, whose snapshots aren't made: not every
/// stage is done, and nothing says so.
#[test]
fn another_backups_restore_isnt_done() {
    let mut r = Restore::new("next-other-done", chain());
    r.lay = known(chain());
    r.restart();
    r.has("/dev/vdb3", Some(&list("99999999", false, &[])));
    r.t.file(&status::boot_started_marker(), mark_of(&r))
        .file(&status::boot_marker(), "");
    let (said, text, v) = next(&r, &REPO);
    assert!(said == "-" && text.contains(CAREFUL), "{text}");
    assert!(
        text.ends_with("next: nothing that can be seen from here\n"),
        "{text}"
    );
    assert_eq!(v.get_bool("all_done"), Some(false));
}

/// Killed in each stage, with and without a restart after it.
#[test]
fn killed_and_gone_on_with() {
    let mark = |r: &Restore, f: String| {
        r.t.file(&f, mark_of(r));
    };
    for restarts in [false, true] {
        let new = || {
            let mut r = Restore::new("next-killed", chain());
            r.lay = known(chain());
            files(&r);
            r
        };
        let after = |r: &mut Restore, of: &str| {
            if restarts {
                r.restart();
                r.t.file(MOUNTINFO, MOUNTS);
            }
            r.has("/dev/vdb3", Some(of));
        };
        // In snapshots.
        let mut r = new();
        marks(&r);
        after(&mut r, &list("1a2b3c4d", true, &["@s/1"]));
        assert_eq!(stage(&r, &REPO), "snapshots", "{restarts}");
        r.t.file(MOUNTINFO, "");
        assert_eq!(stage(&r, &REPO), "mount", "{restarts}");
        // In close, after they were all made: its list may be there or not.
        for of in [list("1a2b3c4d", true, &ALL), String::new()] {
            let mut r = new();
            marks(&r);
            mark(&r, status::snapshots_done_marker());
            after(&mut r, &of);
            let want = match (restarts, of.is_empty()) {
                (false, _) => "close",
                (true, false) => "snapshots",
                // (No list: as any restore whose session is forgotten.)
                (true, true) => "restore",
            };
            assert_eq!(stage(&r, &REPO), want, "{restarts} {of}");
        }
        // In boot, run again: it takes the word out of the list first.
        let mut r = new();
        marks(&r);
        std::fs::remove_file(r.t.p(&status::boot_marker())).unwrap();
        after(&mut r, &list("1a2b3c4d", false, &["@s/1"]));
        assert_eq!(stage(&r, &REPO), if restarts { "restore" } else { "boot" });
        // In restore.
        let mut r = new();
        mark(&r, status::restore_started_marker());
        after(&mut r, &list("1a2b3c4d", false, &[]));
        assert_eq!(stage(&r, &REPO), "restore", "{restarts}");
    }
}

/// A plan of the whole restore: only at boot does it say what it can't see yet, and it
/// doesn't say that the system is complete before the snapshots.
#[test]
fn a_plan_with_the_stage() {
    let r = Restore::new("next-plan", chain());
    for f in ["fstab", "os-release"] {
        let _ = std::fs::remove_file(r.t.p(&format!("/mnt/bko-target/etc/{f}")));
    }
    r.t.file(MOUNTINFO, "").file("/dev/vdb", vec![0u8; 512]);
    for node in ["/dev/vdb1", "/dev/vdb2", "/dev/vdb3"] {
        gone(&r, node);
    }
    let a = [&["--map", "vda=vdb", "--through", "close"], &REPO[..]].concat();
    let o = opts_of(&a);
    let (code, out, err) = run(&r.lay, &o, &r.s, &o.stages());
    assert_eq!(code, EXIT_OK, "{err}");
    let (boot, after) = out.split_once("# ---- boot ----\n").unwrap();
    let unseen = "The system's files aren't in /mnt/bko-target yet";
    assert!(
        after.starts_with(&format!("# {unseen}")) && !boot.contains(unseen),
        "{out}"
    );
    let (_, late) = after.split_once("# ---- snapshots ----\n").unwrap();
    assert!(
        !late.contains(unseen) && !out.contains("The system is complete and can start"),
        "{out}"
    );
    assert!(out.contains("# ---- close ----\n"), "{out}");
    let (code, evs, err) = {
        let a = [&a[..], &["--json"]].concat();
        let none: Step<'_> = &|c, _, _, _, _| panic!("nothing runs: {:?}", c.argv);
        events_with(&r.lay, &a, &r.s, &opts_of(&a).stages(), none, &|| false)
    };
    assert_eq!(code, EXIT_OK, "{err}");
    let says: Vec<_> = of_kind(&evs, "stage")
        .iter()
        .filter(|e| e.get("unseen").is_some())
        .map(|e| e.get_str("stage").unwrap().to_string())
        .collect();
    assert_eq!(says, ["boot"]);
    assert!(
        of_kind(&evs, "stage")
            .iter()
            .any(|e| e.get_str("stage") == Some("snapshots"))
    );
}

/// chain(), and beside it the volume group debvg on vda2, which LVM can't make: a volume
/// bigger than its disk.  On debvg/boot is a btrfs of /srv with late snapshots of its own.
fn beside_a_group() -> Value {
    use crate::load::layout::sample;
    let json = |x: &str| crate::json::parse(x).unwrap();
    let list = |v: &Value, key: &str| {
        v.at(&["storage", key])
            .and_then(Value::as_array)
            .unwrap()
            .to_vec()
    };
    let second = loop_tests::both();
    let is_second = |x: &Value| {
        let text = x.compact();
        text.contains(loop_tests::SECOND) || text.contains("\"vda2\"")
    };
    let moved = |x: &Value| {
        json(
            &x.compact()
                .replace("/dev/vda2", "/dev/mapper/debvg-boot")
                .replace("\"vda2\"", "\"dm-1\""),
        )
    };
    let mut v = json(&sample::second_group(true));
    for key in ["btrfs", "mounts", "backup_sources", "fstab"] {
        let mut all = list(&chain(), key);
        all.retain(|x| x.get_str("type") != Some("swap"));
        all.extend(
            list(&second, key)
                .iter()
                .filter(|x| is_second(x))
                .map(moved),
        );
        v.at_mut(&["storage"]).unwrap().put(key, Value::Arr(all));
    }
    let content = ["storage", "disks", "0", "partitions", "1", "content"];
    let content = moved(second.at(&content).unwrap());
    v.at_mut(&["storage", "dm_devices", "1"])
        .unwrap()
        .put("content", content);
    let part = v
        .at_mut(&["storage", "disks", "0", "partitions", "1"])
        .unwrap();
    part.put("size_bytes", 1_999_634_432u64);
    let pv = [
        "storage",
        "lvm",
        "volume_groups",
        "0",
        "physical_volumes",
        "0",
    ];
    v.at_mut(&pv).unwrap().put("pe_count", 477u64);
    v
}

const LEAVE: [&str; 2] = ["--leave-out-vg", "debvg"];

/// A btrfs with late snapshots on a volume group that is left out goes with the group:
/// no step, no list and no row is about its snapshots.  Those beside it are made as ever.
#[test]
fn late_snapshots_on_a_group_left_out() {
    let whole = known(beside_a_group());
    let left = whole.leave_out_vgs(&["debvg".into()]);
    assert!(
        left.problems.is_empty(),
        "{:?}",
        left.problems.iter().map(|p| &p.text).collect::<Vec<_>>()
    );
    let build = |lay: &Layout, more: &[&str]| {
        let o = opts_of(&[&["--map", "vda=vdb"], &REPO[..], more].concat());
        let mapping =
            crate::load::target::prepare(lay, &o, &Restore::new("next-vg-map", chain()).s).mapping;
        crate::load::commands::build(lay, &o, &mapping)
    };
    let paths = |b: &Built| {
        let mut all: Vec<_> = b.late.iter().filter_map(|l| l.name.clone()).collect();
        all.sort();
        all
    };
    assert_eq!(
        paths(&build(&whole, &[])),
        ["@s/1", "@s/2", "@s/3", "@srv/s/1", "@srv/s/2"]
    );
    let b = build(&left.layout, &LEAVE);
    assert_eq!(paths(&b), ALL);
    let alone = build(&known(chain()), &[]);
    let text = |b: &Built, s: Stage| b.stage(s).iter().map(Cmd::shell).collect::<String>();
    assert_eq!(text(&b, Stage::Snapshots), text(&alone, Stage::Snapshots));
    for s in Stage::WRITING {
        let text = text(&b, s);
        // (Boot gives /srv's line in the restored fstab "nofail", so it names the btrfs.)
        let is_named = text.contains(loop_tests::SECOND) && s != Stage::Boot;
        assert!(
            !text.contains("@srv/s/") && !is_named,
            "{}: {text}",
            s.name()
        );
    }
}

/// One of those beside it fails: exit 7 names it, close names the group, and the next
/// load makes it.
#[test]
fn one_fails_beside_a_group_left_out() {
    let mut r = Restore::new("next-vg-fails", chain());
    r.lay = known(beside_a_group());
    r.t.file("/dev/vdb2", vec![0u8; 8192]);
    r.b.write("bad", "1a2b3c4d:/mnt/top/@s/2\n");
    let run = |r: &Restore| r.load(&[&["--through", "close"], &LEAVE[..]].concat());
    marks(&r);
    files(&r);
    r.b.write(
        &format!("{TOP}/{}", state::NAME),
        &list("1a2b3c4d", false, &[]),
    );
    let (code, evs, err) = run(&r);
    assert_eq!(
        (code, ran(&evs)),
        (EXIT_SNAPSHOTS, vec!["snapshots", "close"]),
        "{err}"
    );
    assert!(
        err.contains("@s/2: failed") && !err.contains("@srv"),
        "{err}"
    );
    let (said, text, _) = next(&r, &[&REPO[..], &LEAVE].concat());
    assert_eq!(said, "mount", "{text}");
    let close = text.lines().find(|l| l.starts_with("close ")).unwrap();
    assert!(close.contains("debvg") && close.contains("done"), "{text}");
    r.b.write("bad", "");
    let (code, _, err) = run(&r);
    assert_eq!(code, EXIT_OK, "{err}");
    is_whole(&r, &[&REPO[..], &LEAVE].concat());
}

#[path = "sweep_tests.rs"]
mod sweep_tests;
