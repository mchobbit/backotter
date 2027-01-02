use super::*;
use crate::load::commands::Cmd;
use crate::load::late::{DROP, NO_ROOM, STATE};
use crate::load::shared::mounted_tests::{Bench, TOP};
use crate::load::snapshots::{Left, VERB};
use crate::testutil::TempDir;

mod loop_tests;

/// A late snapshot of the bench's, by its path, and where the backup has it.
const SLOT: &str = "@s/.snapshots/7/snapshot";
const FROM: &str = "latest:/.snapshots/7/snapshot";
/// Its temporary name.
const PART: &str = ".bko-holt-unfinished-258";

fn list() -> State {
    let set = |all: &[&str]| all.iter().map(ToString::to_string).collect();
    State {
        backup: "abcd1234:/mnt/src".into(),
        booted: true,
        changed: Some(UNIX_EPOCH + Duration::new(1_000_000_000, 7)),
        ours: set(&["u1", "u2"]),
        begun: set(&["u2"]),
        empty: set(&["u1"]),
        whole: [("u3".into(), "@s/a \"b\"\nbooted".into())].into(),
        has_rest: false,
        top: false,
    }
}

/// One for which `rest` has something to do.
fn with_rest() -> State {
    State {
        has_rest: true,
        top: true,
        ..list()
    }
}

/// It is read as it was written, for its owner alone, and the directory keeps its times.
#[test]
fn it_is_read_as_it_was_written() {
    use std::os::unix::fs::PermissionsExt;
    let t = TempDir::new("state");
    let top = t.path();
    assert_eq!(State::read(top).unwrap(), None);
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let since_then = || fs::File::open(top).unwrap().set_modified(old).unwrap();
    since_then();
    for all in [State::default(), list(), with_rest()] {
        all.write(top).unwrap();
        assert_eq!(State::read(top).unwrap(), Some(all));
    }
    let mode = fs::metadata(top.join(NAME)).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o600);
    // (A stop left the new one.)
    fs::write(top.join(NEW), "bko-ho").unwrap();
    since_then();
    list().write(top).unwrap();
    State::delete(top).unwrap();
    State::delete(top).unwrap();
    assert_eq!(fs::read_dir(top).unwrap().count(), 0);
    assert_eq!(fs::metadata(top).unwrap().modified().unwrap(), old);
}

/// A load from before `rest` takes a list's first line by its first word, and doesn't read
/// this one.  Without a rest the list is as that load writes it.
#[test]
fn an_older_load_doesnt_read_one_with_a_rest() {
    let is_read = |s: &State| s.text().starts_with("bko-holt ");
    assert!(is_read(&list()) && !is_read(&with_rest()));
    assert!(!list().text().contains("top"));
    let newer = with_rest()
        .text()
        .replace(FIRST_REST, &format!("{REST}, and more"));
    assert_eq!(State::parse(&newer), Some(with_rest()));
}

/// One that was cut off says no more than what is there; what isn't a list is none, and
/// a new one never goes where a symlink leads.
#[test]
fn what_is_half_written() {
    let text = with_rest().text();
    for end in 0..text.len() {
        let Some(got) = State::parse(&text[..end]) else {
            continue;
        };
        let all = list();
        assert_eq!(got.backup, all.backup);
        assert!(got.ours.is_subset(&all.ours) && got.begun.is_subset(&all.begun));
        assert!(got.empty.is_subset(&all.empty));
        assert!(!got.top && got.has_rest, "{end}");
        assert!(got.whole.is_empty() || got.whole == all.whole);
        assert!(got.changed.is_none() || got.changed == all.changed);
    }
    assert!(State::parse(&text.replace("\nbooted\n", "\nboo\n")).is_some_and(|s| !s.booted));
    let t = TempDir::new("state-odd");
    let (top, other) = (t.path().join("top"), t.path().join("other"));
    fs::create_dir(&top).unwrap();
    for odd in ["", "booted\n", "bko-holt x\nbooted\n"] {
        fs::write(top.join(NAME), odd).unwrap();
        assert!(State::read(&top).is_err(), "{odd}");
    }
    fs::remove_file(top.join(NAME)).unwrap();
    fs::write(&other, &text).unwrap();
    std::os::unix::fs::symlink(&other, top.join(NAME)).unwrap();
    assert!(State::read(&top).is_err());
    State::default().write(&top).unwrap();
    assert_eq!(State::read(&top).unwrap(), Some(State::default()));
    assert_eq!(fs::read_to_string(&other).unwrap(), text);
}

/// A step for the lists: VERB, of the bench's top level, and ARGS.
fn of_lists(verb: &str, args: &[&str]) -> Cmd {
    Cmd::new(&[&["bko-holt", VERB, verb, TOP], args].concat())
}

/// A step for the late snapshot at SLOT.
fn step(verb: &str, args: &[&str]) -> Cmd {
    Cmd::new(&[&["bko-holt", VERB, verb, TOP, SLOT, "258", "--late"], args].concat())
}

fn with(mut c: Cmd, name: &str, value: &str) -> Cmd {
    c.env.push((name.into(), value.into()));
    c
}

fn fill(more: &[&str]) -> Cmd {
    let run = ["--from", FROM, "--run", "rustic-bko"];
    step("fill", &[more, &run].concat())
}

/// `make`, `fill` and `place`.
fn all_steps() -> [Cmd; 3] {
    let make = step("make", &["--base", "@rootfs"]);
    [make, fill(&[]), step("place", &[])]
}

fn runs(b: &Bench, c: &Cmd) -> String {
    let (code, out) = b.run(c);
    assert_eq!(code, Some(0), "{}{out}", c.shell());
    out
}

fn fails(b: &Bench, c: &Cmd, why: &str) {
    let (code, out) = b.run(c);
    assert!(code == Some(1) && out.contains(why), "{code:?} {out}");
}

/// A bench with @rootfs, a list for the late one, and nothing in its place.
fn bench(name: &str) -> Bench {
    let b = Bench::new(&format!("state-{name}"));
    b.write("next", "257");
    b.subvolume("@rootfs");
    b.write(&format!("{TOP}/@rootfs/a"), "live");
    fs::create_dir_all(b.top("@s/.snapshots/7")).unwrap();
    runs(&b, &of_lists("list-begin", &["abcd1234", SLOT]));
    b
}

fn read(b: &Bench) -> State {
    State::read(&b.path(TOP)).unwrap().unwrap()
}

fn left(b: &Bench) -> Left {
    Left::read(&b.read("run/bko-holt/btrfs.left")).unwrap()
}

/// Restore begins it, boot's end is written in all of them or in none, a boot that
/// begins again takes that back, and close deletes it once nothing is missing.
#[test]
fn what_the_stages_write() {
    let b = bench("stages");
    let place = "/run/bko-holt/btrfs/second";
    let second = b.path(place);
    fs::create_dir_all(&second).unwrap();
    let both = |verb: &str| of_lists(verb, &[place]);
    assert_eq!(read(&b).backup, "abcd1234");
    b.write("run/bko-holt/boot.done", "");
    fails(&b, &both("list-booted"), "made no such list");
    assert!(!read(&b).booted);
    let other = State {
        backup: "abcd".into(),
        ..State::default()
    };
    other.write(&second).unwrap();
    let as_if = |now: &str| with(both("list-booted"), BACKUP, now);
    fails(&b, &as_if("beef"), "another backup, abcd1234, not beef");
    assert!(!read(&b).booted);
    fs::remove_file(b.path("run/bko-holt/boot.done")).unwrap();
    fails(&b, &as_if("abcd1234"), "run that first");
    b.write("run/bko-holt/boot.done", "");
    runs(&b, &as_if("abcd1234"));
    // After a restart the lists' own word is enough, and a stop has changed the time.
    fs::remove_file(b.path("run/bko-holt/boot.done")).unwrap();
    let time = || fs::metadata(b.path(TOP)).unwrap().modified().unwrap();
    let was = time();
    fs::create_dir(b.top("x")).unwrap();
    fs::remove_dir(b.top("x")).unwrap();
    assert!(read(&b).changed == Some(was) && time() != was);
    runs(&b, &as_if("abcd1234"));
    assert_eq!(time(), was);
    assert!(read(&b).booted && State::read(&second).unwrap().unwrap().booted);
    runs(&b, &both("list-boot"));
    assert!(!read(&b).booted && !State::read(&second).unwrap().unwrap().booted);
    runs(&b, &both("list-end"));
    assert!(b.top(NAME).exists());
    b.write("run/bko-holt/snapshots.done", "");
    runs(&b, &both("list-end"));
    assert_eq!(b.names(), ["@rootfs", "@s"]);
    // Where there is none, boot has nothing to take back.
    runs(&b, &both("list-boot"));
    assert_eq!(b.names(), ["@rootfs", "@s"]);
    b.write("other-fs", "");
    fails(&b, &of_lists("list-boot", &[]), "isn't mounted there");
}

/// Close was cut off between two lists: the btrfs without one is finished, and the
/// stage's steps leave it alone.  In the session that ran boot both must be there.
#[test]
fn close_was_cut_off_between_two_lists() {
    let b = bench("one-gone");
    let place = "/run/bko-holt/btrfs/second";
    fs::create_dir_all(b.path(place)).unwrap();
    let list = State {
        backup: "abcd1234".into(),
        booted: true,
        ..State::default()
    };
    list.write(&b.path(place)).unwrap();
    State::delete(&b.path(TOP)).unwrap();
    let begins = of_lists("list-booted", &[place]);
    b.write("run/bko-holt/boot.done", "");
    fails(&b, &begins, "made no such list");
    fails(&b, &step("make", &[]), "made no such list");
    fs::remove_file(b.path("run/bko-holt/boot.done")).unwrap();
    runs(&b, &begins);
    for c in all_steps() {
        runs(&b, &c);
    }
    assert_eq!(b.names(), ["@rootfs", "@s"]);
    assert!(b.id(SLOT).is_none() && b.log("restore").is_empty());
}

/// A late one goes by the list in the btrfs alone, and is whole after a restart too.
#[test]
fn it_is_on_the_list_once_it_is_whole() {
    let b = bench("whole");
    let [make, fill, place] = all_steps();
    runs(&b, &make);
    b.write("no-sync", "");
    fails(&b, &fill, "Input/output error");
    assert!(read(&b).whole.is_empty());
    fails(&b, &place, "isn't whole");
    fs::remove_file(b.path("no-sync")).unwrap();
    runs(&b, &fill);
    let whole = [("u258".to_string(), SLOT.to_string())].into();
    assert_eq!(read(&b).whole, whole);
    runs(&b, &place);
    fs::remove_dir_all(b.path("run/bko-holt/btrfs.whole")).unwrap_err();
    b.log("");
    assert!(runs(&b, &make).contains("whole already"));
    runs(&b, &fill);
    runs(&b, &place);
    assert!(b.log("restore").is_empty() && b.id(SLOT) == Some(258));
    // Without the list nothing is begun.
    State::delete(&b.path(TOP)).unwrap();
    for c in [make, fill, place, step("aside", &[])] {
        fails(&b, &c, "made no such list");
    }
}

/// A subvolume in its place that load knows nothing of, empty or not, isn't touched by
/// any step, and the snapshot fails.
#[test]
fn somebody_elses_is_left_alone() {
    for has_files in [false, true] {
        let b = bench("stranger");
        b.subvolume(SLOT);
        let info = format!("{TOP}/@s/.snapshots/7/info.xml");
        b.write(&info, "its own");
        if has_files {
            b.write(&format!("{TOP}/{SLOT}/mine"), "mine");
        }
        let is_there = || {
            assert_eq!(b.id(SLOT), Some(258));
            assert_eq!(b.top(SLOT).join("mine").exists(), has_files);
            assert!(!b.top(SLOT).join("from").exists() && !b.is_ro(SLOT));
            assert_eq!(b.read(&info), "its own");
        };
        let nest = step("nest", &["etc"]);
        let nest = Cmd::new(&{
            let mut a = nest.argv.clone();
            a.retain(|x| x != "etc");
            a.insert(6, "etc".into());
            a
        });
        let mut steps = all_steps().to_vec();
        steps.extend([nest, fill(&["--in-place"]), step("beside", &[])]);
        for c in &steps {
            fails(&b, c, "something else is there");
            is_there();
        }
        fails(
            &b,
            &with(steps[0].clone(), STATE, NO_ROOM),
            "something else is there",
        );
        let aside = ["--stays", "--ro", "--beside", "info.xml"];
        for state in ["", NO_ROOM] {
            let c = step("aside", &aside);
            runs(
                &b,
                &if state.is_empty() {
                    c
                } else {
                    with(c, STATE, state)
                },
            );
            assert_eq!(left(&b), Left::default());
            is_there();
        }
        assert!(!b.top(PART).exists());
        // One that comes while the snapshot is under its temporary name.
        let gone = ["btrfs", "subvolume", "delete", &format!("{TOP}/{SLOT}")];
        runs(&b, &Cmd::new(&gone));
        b.write("next", "258");
        let [make, fill, place] = all_steps();
        runs(&b, &make);
        runs(&b, &fill);
        b.subvolume(SLOT);
        fails(&b, &place, "something else is there");
        assert_eq!(b.id(SLOT), Some(259));
        runs(&b, &step("aside", &aside));
        assert!(left(&b).is_whole && b.id(PART) == Some(258));
    }
}

/// One that was whole and was deleted since isn't made again, nor is what took its name
/// touched.
#[test]
fn one_that_was_deleted_isnt_made_again() {
    let b = bench("deleted");
    let steps = all_steps();
    steps.iter().for_each(|c| _ = runs(&b, c));
    let gone = ["btrfs", "subvolume", "delete", &format!("{TOP}/{SLOT}")];
    runs(&b, &Cmd::new(&gone));
    b.log("");
    let mut all = steps.to_vec();
    let id = ["bko-holt", VERB, "id", TOP, SLOT, "258", "/mnt/x", "--late"];
    all.extend([
        Cmd::new(&id),
        step("beside", &["--beside", "info.xml"]),
        fill(&["--in-place"]),
    ]);
    let run_all = || all.iter().map(|c| runs(&b, c)).collect::<String>();
    // (`make` says it, and what fills one in its place.)
    assert_eq!(run_all().matches("deleted since it was made").count(), 2);
    assert!(b.id(SLOT).is_none() && !b.top(PART).exists());
    b.subvolume(SLOT);
    let id = b.id(SLOT);
    run_all();
    assert!(b.id(SLOT) == id && !b.top(SLOT).join("from").exists());
    assert!(b.log("restore").is_empty());
}

/// A second restore may replace all that is in the places when it begins, and does so,
/// but for what is whole from the same backup, on a system that wasn't used since.
#[test]
fn a_second_restore() {
    let b = bench("second");
    let steps = all_steps();
    let hidden = b.top("@s/.snapshots/7/.bko-holt-info.xml");
    for (backup, booted, is_kept) in [
        ("abcd1234", false, true),
        ("abcd1234", true, false),
        ("beef", false, false),
        ("latest", false, false),
        ("latest", false, false),
    ] {
        steps.iter().for_each(|c| _ = runs(&b, c));
        let mut all = read(&b);
        assert_eq!(all.whole.len(), 1);
        all.booted = booted;
        all.write(&b.path(TOP)).unwrap();
        fs::write(&hidden, "").unwrap();
        runs(&b, &of_lists("list-begin", &[backup, SLOT, "@none"]));
        let now = read(&b);
        assert_eq!((now.backup.as_str(), now.booted), (backup, false));
        assert_eq!(
            (now.whole.len(), now.ours.len()),
            if is_kept { (1, 0) } else { (0, 1) }
        );
        assert!(!hidden.exists());
        b.log("");
        steps.iter().for_each(|c| _ = runs(&b, c));
        assert_eq!(b.log("restore").is_empty(), is_kept, "{backup}");
        assert_eq!((b.id(SLOT), b.from(SLOT)), (Some(258), FROM.into()));
    }
    // The ID that exec knows goes before the plan's word; an unreadable list is made anew.
    b.write(&format!("{TOP}/{NAME}"), "x");
    let begin = of_lists("list-begin", &["latest", SLOT]);
    assert!(runs(&b, &with(begin, BACKUP, "beef")).contains("a new one is made"));
    assert_eq!(read(&b).backup, "beef");
}

/// The empty one that a failure leaves in its place gives way to the snapshot, and the
/// files beside it, which were only renamed, get their names back then.
#[test]
fn one_that_failed_can_be_made_later() {
    let b = bench("failed");
    let [make, fill, place] = all_steps();
    let beside = ["--beside", "info.xml", "--beside", "grub-snapshot.cfg"];
    let aside = step("aside", &[&["--stays"], &beside[..]].concat());
    let show = step("beside", &beside);
    let dir = b.top("@s/.snapshots/7");
    let (info, hidden) = (dir.join("info.xml"), dir.join(".bko-holt-info.xml"));
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
    let since_then = || fs::File::open(&dir).unwrap().set_modified(old).unwrap();
    let is_old = || fs::metadata(&dir).unwrap().modified().unwrap() == old;
    fs::write(&info, "7").unwrap();
    since_then();
    // The second time with nothing of it made, as btrfs makes no snapshot.
    for _ in 0..2 {
        b.write("bad", &format!("{FROM}\n"));
        let _ = b.run(&make);
        assert_eq!(
            b.run(&fill).0.unwrap_or_default(),
            i32::from(b.id(PART).is_some())
        );
        runs(&b, &aside);
        let l = left(&b);
        assert!(l.is_empty && l.is_hidden && l.gone == ["info.xml"], "{l:?}");
        assert!(!info.exists() && fs::read(&hidden).unwrap() == b"7" && is_old());
        assert!(read(&b).ours.contains(&format!("u{}", b.id(SLOT).unwrap())));
        fails(&b, &show, "isn't whole");
        for p in [PART, SLOT] {
            if b.id(p).is_some() {
                runs(
                    &b,
                    &Cmd::new(&["btrfs", "subvolume", "delete", &format!("{TOP}/{p}")]),
                );
            }
        }
        since_then();
        b.write("no-snapshot", "");
    }
    fs::remove_file(b.path("no-snapshot")).unwrap();
    b.write("bad", "");
    b.write("next", "258");
    // Somebody's own is there by now.
    fs::write(&info, "new").unwrap();
    for c in [&make, &fill, &place] {
        runs(&b, c);
    }
    fails(&b, &show, "info.xml is there already");
    assert!(fs::read(&info).unwrap() == b"new" && hidden.exists());
    fs::remove_file(&info).unwrap();
    since_then();
    runs(&b, &show);
    runs(&b, &show);
    assert!(fs::read(&info).unwrap() == b"7" && !hidden.exists() && is_old());
}

/// One that format made, and that is filled in its place: what it has is emptied when it
/// fails only if load put it there.
#[test]
fn one_that_is_filled_in_its_place() {
    let b = Bench::new("state-in-place");
    b.write("next", "258");
    b.subvolume(SLOT);
    let begin = of_lists("list-begin", &["abcd1234", SLOT]);
    let (fill, aside) = (fill(&["--in-place"]), step("aside", &[]));
    runs(&b, &begin);
    b.write("bad", &format!("{FROM}\n"));
    fails(&b, &fill, "connection lost");
    b.write(&format!("{TOP}/{SLOT}/half"), "");
    // (Restore begins again: it is still what load began.)
    runs(&b, &begin);
    runs(&b, &aside);
    assert!(left(&b).is_empty && left(&b).kept.is_some());
    b.write("bad", "");
    runs(&b, &fill);
    assert_eq!((b.id(SLOT), b.from(SLOT)), (Some(258), FROM.into()));
    let mut all = read(&b);
    assert_eq!(all.whole.len(), 1);
    // Whole once, and used since.
    all.booted = true;
    all.write(&b.path(TOP)).unwrap();
    runs(&b, &begin);
    b.write("bad", &format!("{FROM}\n"));
    fails(&b, &fill, "connection lost");
    runs(&b, &aside);
    assert!(left(&b).is_old && b.from(SLOT) == FROM);
}

/// The empty one that load leaves in its place may be in use since: with files it is as
/// somebody else's, but for a restore that begins anew.
#[test]
fn files_in_the_one_left_empty_stay() {
    for in_place in [false, true] {
        let b = bench("used");
        let (make, mut fill) = (step("make", &["--base", "@rootfs"]), fill(&[]));
        if in_place {
            b.subvolume(SLOT);
            fill = self::fill(&["--in-place"]);
            runs(&b, &of_lists("list-begin", &["abcd1234", SLOT]));
        } else {
            runs(&b, &make);
        }
        b.write("bad", &format!("{FROM}\n"));
        fails(&b, &fill, "connection lost");
        runs(&b, &step("aside", &["--stays"]));
        assert!(left(&b).is_empty);
        let mine = format!("{TOP}/{SLOT}/mine");
        b.write(&mine, "mine");
        b.write("bad", "");
        let first = if in_place { &fill } else { &make };
        fails(&b, first, "something else is there");
        let aside = step("aside", &["--stays"]);
        for c in [aside.clone(), with(aside, STATE, DROP)] {
            runs(&b, &c);
            assert_eq!(b.read(&mine), "mine", "{}", c.shell());
        }
        // Emptied again, or with a new restore, it is made.
        for is_new in [false, true] {
            if is_new {
                runs(&b, &of_lists("list-begin", &["beef", SLOT]));
            } else {
                fs::remove_file(b.path(&mine)).unwrap();
            }
            if in_place {
                runs(&b, &fill);
            } else {
                for c in [&make, &fill, &step("place", &[])] {
                    runs(&b, c);
                }
            }
            assert_eq!(b.from(SLOT), FROM);
        }
    }
}
