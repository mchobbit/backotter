use super::*;
use crate::load::commands::Cmd;
use crate::load::shared::mounted_tests::{Bench, TOP};
use crate::load::snapshots::VERB;
use crate::load::state::BACKUP;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod real;

/// Where the backup has the top level.
const FROM: &str = "latest:/.bko-holt/btrfs/u";
const SNAP: &str = "timeshift-btrfs/snapshots/d/@";

/// The list begins, with a rest of the subvolumes REST.
fn of_list(rest: Option<&[&str]>) -> Cmd {
    let mut a = vec!["bko-holt", VERB, "list-begin", TOP];
    a.extend(rest.map(|_| "--rest"));
    let subs = rest.unwrap_or_default().iter();
    a.extend(subs.flat_map(|s| ["--sub", s]));
    a.extend(["abcd1234", SNAP]);
    Cmd::new(&a)
}

/// The step for the subvolumes SUBS, with MORE.
fn step(subs: &[&str], more: &[&str]) -> Cmd {
    let subs = subs.iter().flat_map(|s| ["--sub", s]);
    let mut a = vec!["bko-holt", VERB, "rest", TOP];
    a.extend(subs.chain(["--leave", SNAP]).chain(more.iter().copied()));
    a.extend(["--from", FROM, "--run", "rustic-bko"]);
    Cmd::new(&a)
}

fn runs(b: &Bench, c: &Cmd) -> String {
    let (code, out) = b.run(c);
    assert_eq!(code, Some(0), "{}{out}", c.shell());
    out
}

/// C fails with the exit status CODE, and says all of WHY.
fn fails(b: &Bench, c: &Cmd, code: i32, why: &[&str]) -> String {
    let (got, out) = b.run(c);
    assert_eq!(got, Some(code), "{out}");
    assert!(why.iter().all(|w| out.contains(w)), "{out}");
    out
}

fn list(b: &Bench) -> State {
    State::read(&b.path(TOP)).unwrap().unwrap()
}

fn whole(b: &Bench) -> Vec<String> {
    list(b).whole.into_values().collect()
}

fn time(b: &Bench) -> SystemTime {
    fs::metadata(b.path(TOP)).unwrap().modified().unwrap()
}

/// A bench with the empty subvolumes SUBS, on the list, its top level of 2001.
fn bench(name: &str, subs: &[&str]) -> Bench {
    let b = Bench::new(&format!("rest-{name}"));
    subs.iter().for_each(|s| b.subvolume(s));
    let old = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let top = fs::File::open(b.path(TOP)).unwrap();
    top.set_modified(old).unwrap();
    runs(&b, &of_list(Some(subs)));
    b
}

/// One run restores all of it, and leaves out what it has to.  Then nothing is touched.
#[test]
fn one_run_restores_all_of_it() {
    let b = bench("one", &["@old", "@old/var"]);
    let all = list(&b);
    assert!(all.has_rest && !all.top);
    // (One with no more than another nested in it is empty too.)
    assert_eq!((all.ours.len(), all.empty.len()), (2, 2));
    let ro = format!("{TOP}/@old/var");
    runs(
        &b,
        &Cmd::new(&["btrfs", "property", "set", "-ts", &ro, "ro", "true"]),
    );
    b.log("");
    let c = step(
        &["@old/var", "@old"],
        &["--leave", "a\nb", "--leave", "@home"],
    );
    runs(&b, &c);
    let file = b.path("run/bko-holt/rest.globs");
    let run = format!(
        "restore restore --numeric-id --target-metadata --verify-existing --glob-file {} --glob !/a\nb --glob !/a\nb/** {FROM} {}",
        file.display(),
        b.path(TOP).display()
    );
    assert!(b.read("log").contains(&run), "{}", b.read("log"));
    let all_out = [
        SNAP,
        "@home",
        "timeshift-btrfs/snapshots/d/info.json",
        state::NAME,
        state::NEW,
    ];
    let want = all_out.map(|p| format!("!/{p}\n!/{p}/**\n")).concat();
    assert_eq!(fs::read_to_string(file).unwrap(), want);
    let all = list(&b);
    assert!(all.top && all.empty.is_empty() && !b.is_ro("@old/var"));
    assert_eq!(whole(&b), ["@old", "@old/var"]);
    assert!(all.changed == Some(time(&b)) && b.top("from").exists());
    b.log("");
    assert!(runs(&b, &c).contains("restored already"));
    assert!(b.log("").is_empty());
}

/// White space at a name's end is in braces.
#[test]
fn names_in_globs() {
    let (text, others) = globs(["a b", "two ", "t\u{9}", "x[1]*\\ ", "n\u{a0}", "e\n"].into_iter());
    assert_eq!(
        text,
        "!/a b\n!/a b/**\n!/two{ }\n!/two /**\n!/t{\t}\n!/t\t/**\n!/x\\[1\\]\\*\\\\{ }\n!/x\\[1\\]\\*\\\\ /**\n!/n{\u{a0}}\n!/n\u{a0}/**\n"
    );
    assert_eq!(others, ["!/e{\n}", "!/e\n/**"]);
}

/// What isn't load's to fill is left out, with what is in it, and named at every run.
#[test]
fn what_may_not_be_filled() {
    let subs = ["@a", "@b", "@c", "@d", "@d/e"];
    let b = bench("not", &subs);
    b.write(&format!("{TOP}/@a/mine"), "mine");
    for p in ["@b", "@d/e", "@d"] {
        runs(
            &b,
            &Cmd::new(&["btrfs", "subvolume", "delete", &format!("{TOP}/{p}")]),
        );
    }
    b.subvolume("@d");
    let c = step(&subs, &[]);
    let said = [
        "@a: not restored: something else is there",
        "@b: not restored: its subvolume isn't there any more",
        "@d: not restored: something else is there",
        "@d/e: not restored: it is in @d, which",
        "the backup has its files at latest:/.bko-holt/btrfs/u/@a",
    ];
    b.write("bad", &format!("{FROM}\n"));
    fails(
        &b,
        &c,
        1,
        &[&said[..], &["may not be complete: the top level's"]].concat(),
    );
    assert!(whole(&b).is_empty());
    b.write("bad", "");
    fails(&b, &c, 1, &said);
    assert_eq!(whole(&b), ["@c"]);
    for p in ["@a", "@b", "@d", "@d/e"] {
        let text = b.read("run/bko-holt/rest.globs");
        assert!(text.contains(&format!("!/{p}\n!/{p}/**\n")), "{text}");
    }
    assert!(list(&b).top && list(&b).empty.len() == 4);
    b.log("");
    let said = fails(
        &b,
        &c,
        1,
        &["@a: not restored: an earlier run", "@d/e: not"],
    );
    assert!(!said.contains("@c") && b.log("").is_empty());
    // The user deleted one that was whole.
    runs(
        &b,
        &Cmd::new(&["btrfs", "subvolume", "delete", &format!("{TOP}/@c")]),
    );
    runs(&b, &step(&["@c"], &[]));
}

/// A command for one of them runs where that is there and is load's: not once it was
/// deleted, or somebody stored files in it, nor after close has ended the list.
#[test]
fn a_command_for_one_of_them() {
    let subs = ["@a", "@b", "@c"];
    let b = bench("if-ours", &subs);
    b.write(&format!("{TOP}/@b/mine"), "mine");
    let delete = ["btrfs", "subvolume", "delete", &format!("{TOP}/@c")];
    runs(&b, &Cmd::new(&delete));
    let sets = |p: &str| {
        let at = format!("{TOP}/{p}");
        let set = ["btrfs", "property", "set", "-ts", &at, "ro", "true"];
        let a = [&["bko-holt", VERB, "if-ours", TOP, p, "--run"], &set[..]].concat();
        runs(&b, &Cmd::new(&a));
        b.is_ro(p)
    };
    assert_eq!(subs.map(sets), [true, false, false]);
    let c = Cmd::new(&["bko-holt", VERB, "if-ours", TOP, "@a", "--run", "false"]);
    assert_ne!(b.run(&c).0, Some(0));
    let c = Cmd::new(&["bko-holt", VERB, "if-ours", TOP, "@a"]);
    fails(&b, &c, 1, &["if-ours: no PATH and --run"]);
}

/// A failure names all of it, and the next run restores it.
#[test]
fn a_failure_leaves_what_is_there() {
    let b = bench("fails", &["@data"]);
    let (was, c) = (time(&b), step(&["@data"], &["--keep-free", "1000"]));
    let all = "what is there stays, but may not be complete: the top level's own files, @data";
    b.write("bad", &format!("{FROM}\n"));
    fails(&b, &c, 1, &["connection lost", all]);
    b.write("bad", "");
    // The backup hasn't got it.
    b.write("gone", &format!("{FROM}\n"));
    let gone = format!("the backup hasn't got {FROM}, though its dump says that it has");
    fails(&b, &c, 1, &[&gone, all]);
    b.write("gone", "");
    // No room.
    b.write("free", &format!("{}\n", 999 + AHEAD));
    fails(
        &b,
        &c,
        EXIT_LOW,
        &["stopped, as less than 1000 B was left free", all],
    );
    let all = list(&b);
    assert!(!all.top && all.whole.is_empty() && all.empty.is_empty());
    assert!(all.ours.len() == 1 && b.names() == ["@data", "from"]);
    assert_eq!(time(&b), was);
    b.write("no-sync", "");
    fails(&b, &c, 1, &["Input/output error"]);
    fs::remove_file(b.path("no-sync")).unwrap();
    assert!(!list(&b).top && time(&b) == was);
    b.write("free", &format!("{}\n", 1000 + AHEAD));
    b.write(&format!("{TOP}/@data/new"), "");
    fs::remove_file(b.top("from")).unwrap();
    runs(&b, &c);
    assert!(list(&b).top && whole(&b) == ["@data"] && time(&b) != was);
}

/// A subvolume that the backup lacks, though its dump says nothing of it.
#[test]
fn one_that_the_backup_hasnt_got() {
    let b = bench("lacks", &["@a", "@a/b", "@c"]);
    b.write("gone", &format!("{FROM}/@a\n{FROM}/@c\n"));
    b.write(&format!("{TOP}/@c/file"), "");
    let mut all = list(&b);
    all.empty.clear();
    all.write(&b.path(TOP)).unwrap();
    let c = step(&["@a", "@a/b", "@c"], &[]);
    // (A file that somebody stored in it is no sign that the backup has it.)
    let said = ["@a", "@c"].map(|p| format!("{p}: not restored: the backup hasn't got it"));
    fails(&b, &c, 1, &said.each_ref().map(String::as_str));
    assert_eq!((whole(&b), list(&b).top), (vec!["@a/b".to_string()], true));
}

/// One that holds others is left alone too, if files came into it before the step: but
/// what load itself puts there, a snapshot and the files beside it, is none of that.
#[test]
fn files_since_in_one_that_holds_another() {
    let subs = ["@data", "@data/snaps", "@old", "@old/a/b/in"];
    let b = Bench::new("rest-nest");
    subs.iter().for_each(|s| b.subvolume(s));
    runs(&b, &of_list(Some(&subs)));
    let snapshot = "@data/snaps/1/snapshot";
    b.subvolume(snapshot);
    for name in ["info.xml", ".bko-holt-info.xml"] {
        b.write(&format!("{TOP}/@data/snaps/1/{name}"), "load's");
    }
    b.write(&format!("{TOP}/{snapshot}/file"), "load's");
    b.write(&format!("{TOP}/@old/a/b/mine"), "mine");
    let c = step(&subs, &["--leave", snapshot]);
    let said = fails(&b, &c, 1, &["@old: not restored: something else is there"]);
    assert!(said.contains("@old/a/b/in: not restored: it is in @old, which"), "{said}");
    assert_eq!(whole(&b), ["@data", "@data/snaps"]);
}

/// Subvolumes called as the options are.
#[test]
fn names_like_options() {
    let subs = ["--run", "--rest", "--sub", "--from"];
    let b = bench("options", &subs);
    b.subvolume("--record");
    let mut c = of_list(Some(&subs));
    c.argv.push("--record".into());
    runs(&b, &c);
    assert_eq!((list(&b).ours.len(), list(&b).empty.len()), (5, 4));
    runs(&b, &step(&subs, &["--leave", "--run/x", "--leave", "--record"]));
    assert_eq!((whole(&b).len(), list(&b).top), (4, true));
    let text = b.read("run/bko-holt/rest.globs");
    assert!(text.contains("!/--record\n!/--record/**\n"), "{text}");
}

/// The step needs the list, but not where the btrfs was finished before.
#[test]
fn without_the_list() {
    let b = bench("no-list", &["@a"]);
    State::delete(&b.path(TOP)).unwrap();
    fails(&b, &step(&["@a"], &[]), 1, &["made no such list"]);
    let here = b.path(TOP);
    b.write("run/bko-holt/btrfs.ended", &format!("{}\n", here.display()));
    runs(&b, &step(&["@a"], &[]));
    assert!(b.log("restore").is_empty());
}

/// How much room is enough: nothing of it is deleted, so what isn't written yet counts in
/// full, and so does what may be written until the next look.
#[test]
fn all_of_the_reserve_stays_free() {
    use crate::load::snapshots::Room;
    struct Full(Cell<Room>);
    impl Host for Full {
        fn room(&self, _: &Path) -> Option<Room> {
            Some(self.0.get())
        }
        fn sync(&self, _: &Path) -> std::io::Result<()> {
            let Room { free, unwritten } = self.0.get();
            let free = free - unwritten / 2;
            self.0.set(Room { free, unwritten: 0 });
            Ok(())
        }
        fn run(&self, _: &[&str]) -> Result<u8, String> {
            unreachable!()
        }
        fn run_watched(
            &self,
            _: &[&str],
            _: crate::load::snapshots::IsLow<'_>,
        ) -> Result<Option<u8>, String> {
            unreachable!()
        }
        fn ask(&self, _: &[&str]) -> Result<(bool, String), String> {
            unreachable!()
        }
        fn is_sub(&self, _: &Path) -> bool {
            unreachable!()
        }
        fn rename(&self, _: &Path, _: &Path) -> std::io::Result<()> {
            unreachable!()
        }
        fn fs_uuids(&self, _: &Path) -> std::io::Result<[String; 2]> {
            unreachable!()
        }
        fn run_dir(&self) -> std::path::PathBuf {
            unreachable!()
        }
        fn state(&self) -> Option<String> {
            unreachable!()
        }
        fn backup(&self) -> Option<String> {
            unreachable!()
        }
        fn say(&self, _: &str) {}
        fn warn(&self, _: &str) {}
    }
    let disk = |free, unwritten| Full(Cell::new(Room { free, unwritten }));
    let host = disk(300, 0);
    let rest = |keep_free| Rest {
        host: &host,
        top: Path::new("/"),
        subs: Vec::new(),
        leave: Vec::new(),
        how: Fill {
            in_place: true,
            from: FROM,
            live: None,
            reads_back: false,
            keep_free,
            archiver: Vec::new(),
        },
    };
    let (r, last) = (rest(Some(10 * AHEAD)), Cell::new((None, 0)));
    let look = |free, unwritten| {
        host.0.set(Room {
            free: free * AHEAD,
            unwritten: unwritten * AHEAD,
        });
        r.is_low(false, &last).unwrap()
    };
    assert!(!look(30, 0) && !look(30, 5));
    // 9 less than before: as much again would leave 7.
    assert!(look(30, 14));
    // It compresses to half of that; then it doesn't.
    assert!(!r.is_low(true, &last).unwrap());
    assert!(!look(23, 0) && look(15, 0) && r.is_low(true, &last).unwrap());
    assert!(!look(15, 0) && look(9, 0));
    // Near the reserve it doesn't begin.
    let first = |free| {
        last.set((None, 0));
        look(free, 0)
    };
    assert!(!first(11) && first(10));
    host.0.set(Room {
        free: 0,
        unwritten: 0,
    });
    assert!(!rest(None).is_low(false, &last).unwrap());
}

/// A new restore keeps `top` only as it keeps `whole`: for the same backup, on a system
/// that wasn't complete.  What is empty then is on the list as that.
#[test]
fn a_new_restore() {
    let b = bench("new", &["@a", "@b"]);
    let c = step(&["@a", "@b"], &[]);
    let begin = |backup: &str| {
        let mut c = of_list(Some(&["@a", "@b"]));
        c.env.push((BACKUP.into(), backup.into()));
        c
    };
    for (backup, booted, is_kept) in [
        ("abcd1234", false, true),
        ("abcd1234", true, false),
        ("beef", false, false),
        ("latest", false, false),
    ] {
        b.write("bad", "");
        runs(&b, &c);
        let mut all = list(&b);
        all.booted = booted;
        all.write(&b.path(TOP)).unwrap();
        runs(&b, &begin(backup));
        let all = list(&b);
        assert!(all.has_rest && !all.booted && all.changed.is_none());
        assert_eq!(
            (all.top, all.whole.len()),
            (is_kept, if is_kept { 2 } else { 0 })
        );
        b.log("");
        runs(&b, &c);
        assert_eq!(b.log("restore").is_empty(), is_kept, "{backup}");
    }
    // Not where one of them was missing.
    let mut all = list(&b);
    let is_a = |path: &String| path == "@a";
    all.whole.retain(|_, path| is_a(path));
    all.write(&b.path(TOP)).unwrap();
    runs(&b, &begin("latest"));
    runs(&b, &c);
    assert_eq!(whole(&b), ["@a", "@b"]);
    // Without the option there is no rest.
    runs(&b, &of_list(None));
    assert!(!list(&b).has_rest && !list(&b).top);
    runs(&b, &of_list(Some(&[])));
    assert!(list(&b).has_rest && list(&b).empty.is_empty());
}
