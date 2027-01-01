//! Whether the backup can be restored from at all, asked before the disks are
//! erased: a repository that isn't there, a wrong password, a snapshot that
//! doesn't exist, or one with the system somewhere else than at its top (a
//! disk that was mounted at /mnt/old for the backup, another machine's home
//! directory).  Without it each of these showed only once the restore stage
//! began, with the disks erased already.
//!
//! One question to the archiver: `ls` of the file that the restore stage's
//! read-back looks for in the restored tree (`other::restored_marker`:
//! /etc/fstab on most systems, /etc/rc on a FreeBSD without one), or of the
//! snapshot's top directory for an image-based system, which has another
//! marker.  (With a `--snapshot ID:/DIR`, that is of a name below DIR which no
//! system has: `ls` of a DIR that is a file says that all is well.)  Not asked:
//!
//! - in a run that erases nothing (a stage of its own on disks partitioned
//!   already: `plan` doesn't call `check` then), or that restores nothing;
//! - where the archiver would ask for the password on the terminal, or reads
//!   it from a pipe, which the restore stage needs whole
//!   (`snapid::password_again`);
//! - where the repository's address has REDACTED for its password
//!   (`rawlist::hidden`);
//! - under --json: bko-rescue has read the dump out of that snapshot before.
//!
//! A second question on FreeBSD and `MidnightBSD`: the name that the backup's
//! /etc/rc.conf gives the machine.  Another one than the dump's is a warning,
//! no refusal: a machine can have been renamed between the two.
//!
//! An answer that doesn't come within `Runner::ask_archiver`'s limit says
//! nothing of the backup: a note, and the run goes on.  So it does where /etc
//! is a symbolic link in the snapshot, which `ls` doesn't follow, and which
//! `ls -l` tells from a file; but not where the /DIR of a `--snapshot ID:/DIR`
//! is a link or a file: the restore doesn't follow it either.

use super::codes::{Note, NoteCode, Problem, ProblemCode, Problems};
use super::layout::Layout;
use super::{Options, Stage, plan, rawlist, rawvol, snapid};
use crate::other::{Family, restored_marker};
use crate::sys::Sys;

/// A name that no system has at its top.
const NO_SUCH_NAME: &str = ".bko-holt-no-such-name";

/// What rustic says of a part of a path that a directory doesn't have, and of
/// one below what is no directory.
const NOT_FOUND: &str = "not found in tree";
const NO_DIRECTORY: &str = "is not a directory";

/// What `Runner::ask_archiver` says of an archiver that it stopped.
const NO_ANSWER: &str = " gave no answer in ";

/// The end of the texts about a /DIR that isn't one.
const GIVE_DIR: &str = "Give the directory that the system was mounted at when it was backed up as --snapshot ID:/DIR, or choose another snapshot";

/// What is wrong with OPTS's backup, or why that isn't known.  EXE is the
/// archiver's path, once the checks have found it to be `BackOtter`'s.
pub(crate) fn check(
    sys: &Sys,
    layout: &Layout,
    opts: &Options,
    exe: Option<&str>,
    problems: &mut Problems,
    notes: &mut Vec<Note>,
) {
    // autorewritten
    let (Some(repo), Some(exe)) = (opts.repo.as_deref(), exe) else {
        return;
    };
    if !may_be_asked(sys, opts, repo) {
        return;
    }
    let snap = opts.snapshot.as_str();
    let repo_args = rawlist::repo_args(opts, repo);
    let env = rawlist::repo_env(opts, repo);
    // (SNAPSHOT:PATH is rustic-bko's own: `plan::archiver_problem` lets no
    // other archiver run.)
    let ask = |command: &[&str], path: &str| {
        let at = rawvol::snapshot_path(snap, path);
        let args: Vec<&str> = repo_args
            .iter()
            .map(String::as_str)
            .chain(["--no-progress"])
            .chain(command.iter().copied())
            .chain([at.as_str()])
            .collect();
        sys.ask_archiver(exe, &args, &env)
    };

    let marker = marker_to_list(layout);
    // The /DIR that has to be the top of an image-based system.
    let dir = snap
        .split_once(':')
        .map(|(_, dir)| dir.trim_end_matches('/'))
        .filter(|dir| marker == "/" && !dir.is_empty());
    let path = match dir {
        Some(_) => format!("/{NO_SUCH_NAME}"),
        None => marker.clone(),
    };
    let not_at = |dir: &str, what: &str| {
        let text = format!(
            "snapshot {snap} of the backup can't be restored from: {dir} {what}. {GIVE_DIR}"
        );
        unusable(snap, "no_system", text)
    };
    match ask(&["ls"], &path) {
        Ok(_) => {
            if Family::of_layout(&layout.v) == Some(Family::FreeBsd) {
                // (No rc.conf there, or any other error: no name to compare.)
                let rc = ask(&["dump"], "/etc/rc.conf").unwrap_or_default();
                notes.extend(another_host(layout.hostname(), &rc, snap));
            }
        }
        // rustic's word for a path that the snapshot doesn't have.
        Err(e) if e.contains(NOT_FOUND) => problems.extend(match dir {
            // DIR is a directory.
            Some(_) if part_named(&e, NOT_FOUND) == Some(NO_SUCH_NAME) => None,
            Some(dir) => Some(not_at(dir, "isn't there in the snapshot")),
            None => Some(unusable(
                snap,
                "no_system",
                format!(
                    "snapshot {snap} of the backup has no {marker}, so it isn't one of this system from its top directory: choose another with --snapshot ID, or, if the system was mounted at /DIR when it was backed up, give --snapshot ID:/DIR"
                ),
            )),
        }),
        Err(e) => {
            let mut e = plan::text_repo_redacted(&e).into_owned();
            let mut etc_is_a_link = false;
            // Said of the marker's own name: of an /etc that is a link or a
            // file, or of a DIR that has a part of that name.
            let part = part_named(&e, NO_DIRECTORY);
            if part.is_some() && part == marker.strip_prefix("/etc/") {
                match ask(&["ls", "-l"], "/etc") {
                    // By its mode.
                    Ok(line) => etc_is_a_link = line.starts_with('l'),
                    Err(second) => {
                        let of_path = [NO_DIRECTORY, NOT_FOUND]
                            .iter()
                            .any(|said| part_named(&second, said).is_some());
                        // Another error, or no answer: that is what is known.
                        if !of_path {
                            e = plan::text_repo_redacted(&second).into_owned();
                        }
                    }
                }
            }
            if etc_is_a_link || e.contains(NO_ANSWER) {
                notes.push(Note::new(
                    NoteCode::Other,
                    format!("whether the backup can be read wasn't checked: {e}"),
                ));
                return;
            }
            problems.push(match (part_named(&e, NO_DIRECTORY), dir) {
                (Some(_), Some(dir)) => not_at(
                    dir,
                    "isn't a directory in the snapshot, but a file or a symbolic link, which isn't followed, or it is below one",
                ),
                (Some(_), None) => unusable(
                    snap,
                    "no_system",
                    format!(
                        "snapshot {snap} of the backup has no {marker}: something on the way to it isn't a directory in the snapshot, but a file or a symbolic link, which isn't followed. {GIVE_DIR}"
                    ),
                ),
                (None, _) => unusable(
                    snap,
                    "unread",
                    format!(
                        "snapshot {snap} of the backup can't be read, so nothing is erased: {e}"
                    ),
                ),
            });
        }
    }
}

/// The part of the path asked for of which rustic's error E says SAID
/// (`node_from_path` in `rustic_core`): that no directory has it, or that what
/// is above it is none.
fn part_named<'a>(e: &'a str, said: &str) -> Option<&'a str> {
    let (_, part) = e.split_once("Node `")?;
    Some(part.split_once(&format!("` {said}"))?.0)
}

/// Whether OPTS's run restores from REPO, and the archiver can be asked of it
/// without a password typed or used up (the file's header has the cases).
fn may_be_asked(sys: &Sys, opts: &Options, repo: &str) -> bool {
    let restores = |s: &Stage| matches!(s, Stage::Plan | Stage::Restore);
    !opts.json
        && opts.stages().iter().any(restores)
        && rawlist::hidden(opts, repo).is_none()
        && snapid::password_again(opts, sys, &|v| std::env::var_os(v)).is_ok()
}

/// The path that a backup of LAYOUT's system has, from the snapshot's top.
/// An image-based system's is the top itself: that tells only whether the
/// snapshot can be read (and `check` asks for the /DIR of a `--snapshot
/// ID:/DIR`).
fn marker_to_list(layout: &Layout) -> String {
    let path = match restored_marker(&layout.v) {
        m @ ("etc/fstab" | "etc/rc" | "etc/vfstab" | "etc/hostname" | "system" | "boot") => m,
        _ => "",
    };
    format!("/{path}")
}

/// The problem TEXT of snapshot SNAP; WHY is its word for a screen.
fn unusable(snap: &str, why: &str, text: String) -> Problem {
    Problem::new(ProblemCode::BackupUnusable, text)
        .with("why", why)
        .with("snapshot", snap)
}

/// The warning that snapshot SNAP is of another machine than the dump's
/// (DUMPS), by the name that its /etc/rc.conf (RC) sets.  A machine named by
/// DHCP or by a variable has none there to compare, and a dump made on the
/// rescue system has the rescue system's.
fn another_host(dumps: &str, rc: &str, snap: &str) -> Option<Note> {
    // autorewritten
    // The last one stands, as sh reads it.
    let value = rc
        .lines()
        .rev()
        .find_map(|l| l.trim().strip_prefix("hostname="))?;
    let set = up_to_first(value, '#').trim().trim_matches(['"', '\'']);

    let not_a_name = set.is_empty() || set.contains(['$', '`', ' ']);
    // (`?`: `Layout::hostname`'s for a dump without one.  `backotter`: the
    // rescue system.)
    let not_the_dumps_own = matches!(dumps, "?" | "" | "backotter");
    // (One of the two may have its domain.)
    let same = up_to_first(set, '.').eq_ignore_ascii_case(up_to_first(dumps, '.'));
    if not_a_name || not_the_dumps_own || same {
        return None;
    }
    Some(Note::new(
        NoteCode::Other,
        format!(
            "WARNING: the layout is of a machine named {dumps}, and snapshot {snap} of the backup has one named {set}: go on only if that is the same machine, renamed; another machine's files in this layout don't make a system that starts"
        ),
    ))
}

/// TEXT before its first END, or all of it.
fn up_to_first(text: &str, end: char) -> &str {
    text.split_once(end).map_or(text, |(before, _)| before)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::Value;
    use crate::load::{Parsed, parse_args};
    use crate::sys::Runner;
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::rc::Rc;

    const EXE: &str = "/usr/sbin/rustic-bko";
    /// A run's arguments with a password that can be read again.
    const PW: &[&str] = &["--repo", "/srv/r", "--password-file", "/k/pw"];

    /// The archiver's word for a snapshot without the path asked for.
    const NOT_THERE: &str = "Node `etc` not found in tree.";

    /// What it says to `ls -l` of an /etc that is a symbolic link.
    const ETC_IS_A_LINK: &str =
        "lrwxrwxrwx        m        m         0 30 Dec 2026 07:14 \"etc\" -> real\n";

    /// What it says to an `ls` that finds no directory to look for PART in, or
    /// has no PART in one.
    fn node_error(part: &str, what: &str) -> String {
        format!(
            "error: `rustic_core` experienced an error related to `internal operations`.\n\nMessage:\nNode `{part}` {what}.\n\nWe believe this is a bug"
        )
    }

    /// The archiver: what it says to `ls` (of a path that ends in /etc: `etc`)
    /// and to `dump`, and its questions, each with the variables it got.
    struct Archiver {
        ls: Result<String, String>,
        etc: Result<String, String>,
        dump: Result<String, String>,
        asked: Rc<RefCell<Vec<String>>>,
    }

    impl Runner for Archiver {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            panic!("no question for the archiver: {prog} {args:?}")
        }

        fn run_archiver(
            &self,
            _: &str,
            args: &[&str],
            _: &[(String, String)],
            _: bool,
        ) -> Result<String, String> {
            panic!("asked without a time limit: {args:?}")
        }

        fn ask_archiver(
            &self,
            path: &str,
            args: &[&str],
            env: &[(String, String)],
        ) -> Result<String, String> {
            let vars = env.iter().map(|(k, v)| format!("{k}={v}"));
            let words = [path].into_iter().chain(args.iter().copied());
            let line: Vec<String> = vars.chain(words.map(str::to_string)).collect();
            self.asked.borrow_mut().push(line.join(" "));
            if args.contains(&"dump") {
                self.dump.clone()
            } else if args.last().is_some_and(|at| at.ends_with("/etc")) {
                self.etc.clone()
            } else {
                self.ls.clone()
            }
        }
    }

    /// What `check` asked, and what it said, as the documents carry it.
    #[derive(Debug)]
    struct Checked {
        asked: Vec<String>,
        problems: Vec<String>,
        notes: Vec<String>,
    }

    impl Checked {
        /// The end of each question: its command and what it is of.
        fn questions(&self) -> Vec<&str> {
            self.asked
                .iter()
                .map(|l| l.split_once(" --no-progress ").unwrap().1)
                .collect()
        }
    }

    /// The corpus's dump of SYSTEM, with EDIT done to it.
    fn layout(system: &str, edit: impl FnOnce(&mut Value)) -> Layout {
        let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
        let dump = std::fs::read_to_string(format!("{corpus}/{system}/src.json")).unwrap();
        let mut v = crate::json::parse(&dump).unwrap();
        edit(&mut v);
        Layout::from_json(v).unwrap()
    }

    /// A FreeBSD named host1, with an /etc/fstab.
    fn freebsd() -> Layout {
        layout("freebsd15", |_| ())
    }

    fn options(args: &[&str]) -> Options {
        let args = ["l.json"].iter().chain(args);
        match parse_args(&args.map(ToString::to_string).collect::<Vec<_>>()).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => unreachable!(),
        }
    }

    /// `check`, where the archiver answers LS and DUMP, and /etc is a symbolic
    /// link if it's asked.
    fn checked(
        layout: &Layout,
        opts: &Options,
        exe: Option<&str>,
        ls: Result<&str, &str>,
        dump: Result<&str, &str>,
    ) -> Checked {
        checked_with_etc(layout, opts, exe, [ls, Ok(ETC_IS_A_LINK)], dump)
    }

    /// `check`, where the archiver answers LS, the second to an `ls` of /etc,
    /// and DUMP.  What was found before it stays, and stays first.
    fn checked_with_etc(
        layout: &Layout,
        opts: &Options,
        exe: Option<&str>,
        [ls, etc]: [Result<&str, &str>; 2],
        dump: Result<&str, &str>,
    ) -> Checked {
        let owned = |r: Result<&str, &str>| r.map(str::to_string).map_err(str::to_string);
        let t = Tree::new("load-inbackup");
        t.file(EXE, "").file("/k/pw", "pw");
        let asked = Rc::default();
        let archiver = Archiver {
            ls: owned(ls),
            etc: owned(etc),
            dump: owned(dump),
            asked: Rc::clone(&asked),
        };
        let sys = Sys::new(t.root(), Box::new(archiver), true);
        let mut problems = Problems::from(vec!["a problem before"]);
        let mut notes = vec![Note::from("a note before")];
        check(&sys, layout, opts, exe, &mut problems, &mut notes);
        assert_eq!(problems.0.remove(0).text, "a problem before");
        assert_eq!(notes.remove(0).text, "a note before");
        Checked {
            asked: asked.take(),
            problems: problems.0.iter().map(|p| p.to_json().compact()).collect(),
            notes: notes.iter().map(|n| n.to_json().compact()).collect(),
        }
    }

    /// `checked` of the FreeBSD, for a run with PW and ARGS.
    fn answered(args: &[&str], ls: Result<&str, &str>) -> Checked {
        let opts = options(&[PW, args].concat());
        checked(&freebsd(), &opts, Some(EXE), ls, Ok(""))
    }

    /// Whether a run with OPTS asks anything.
    fn asks(opts: &Options) -> bool {
        let c = checked(&freebsd(), opts, Some(EXE), Ok(""), Ok(""));
        assert!(c.problems.is_empty() && c.notes.is_empty(), "{c:?}");
        !c.asked.is_empty()
    }

    #[test]
    fn a_backup_with_the_system_at_its_top_is_no_problem() {
        let c = answered(&["--archiver-threads", "2"], Ok("fstab\n"));
        let both = "BKO_ARCHIVER_THREADS=2 GOMAXPROCS=2 RAYON_NUM_THREADS=2 /usr/sbin/rustic-bko -P /run/bko-holt/archiver-profile.toml --repository /srv/r --password-file /k/pw --no-progress";
        assert_eq!(
            c.asked,
            [
                format!("{both} ls latest:/etc/fstab"),
                format!("{both} dump latest:/etc/rc.conf")
            ]
        );
        assert!(c.problems.is_empty() && c.notes.is_empty(), "{c:?}");
    }

    #[test]
    fn a_system_below_the_snapshots_top_is_looked_for_there() {
        for snapshot in ["1e2a93c1:/tmp/src", "1e2a93c1:/tmp/src//"] {
            let c = answered(&["--snapshot", snapshot], Ok("fstab\n"));
            assert_eq!(
                c.questions(),
                [
                    "ls 1e2a93c1:/tmp/src/etc/fstab",
                    "dump 1e2a93c1:/tmp/src/etc/rc.conf"
                ]
            );
            assert!(c.problems.is_empty() && c.notes.is_empty(), "{c:?}");
        }
    }

    /// A FreeBSD that has no /etc/fstab (loader.conf says where / is): its
    /// good backup was refused for want of one.
    #[test]
    fn a_freebsd_without_an_fstab_is_asked_for_etc_rc() {
        let bare = layout("freebsd15", |v| {
            let fstab = v.at_mut(&["storage", "fstab"]).unwrap();
            fstab.as_array_mut().unwrap().clear();
        });
        let c = checked(&bare, &options(PW), Some(EXE), Ok("rc\n"), Ok(""));
        assert_eq!(
            c.questions(),
            ["ls latest:/etc/rc", "dump latest:/etc/rc.conf"]
        );
        assert!(c.problems.is_empty() && c.notes.is_empty(), "{c:?}");

        let c = checked(&bare, &options(PW), Some(EXE), Err(NOT_THERE), Ok(""));
        assert_eq!(
            c.problems,
            [
                r#"{"code":"backup_unusable","text":"snapshot latest of the backup has no /etc/rc, so it isn't one of this system from its top directory: choose another with --snapshot ID, or, if the system was mounted at /DIR when it was backed up, give --snapshot ID:/DIR","why":"no_system","snapshot":"latest"}"#
            ]
        );
    }

    /// Each system's own file; and of an image-based one, whose marker isn't
    /// a plain system's, only that the snapshot can be read.  Only FreeBSD's
    /// /etc/rc.conf is read.
    #[test]
    fn another_system_is_asked_one_question() {
        let of_family = |family: &str| {
            layout("freebsd15", |v| {
                v.at_mut(&["os"]).unwrap().put("family", family);
            })
        };
        for (system, layout, ls) in [
            ("linux", layout("debian13", |_| ()), "ls latest:/etc/fstab"),
            ("netbsd", of_family("netbsd"), "ls latest:/etc/fstab"),
            ("openbsd", of_family("openbsd"), "ls latest:/etc/fstab"),
            ("dragonfly", of_family("dragonfly"), "ls latest:/etc/fstab"),
            ("illumos", of_family("illumos"), "ls latest:/etc/vfstab"),
            ("redox", of_family("redox"), "ls latest:/etc/hostname"),
            ("haiku", of_family("haiku"), "ls latest:/system"),
            ("genode", of_family("genode"), "ls latest:/boot"),
            ("ostree", layout("kinoite44", |_| ()), "ls latest:/"),
            ("gnomeos", layout("gnomeos51", |_| ()), "ls latest:/"),
        ] {
            let renamed = Ok("hostname=other\n");
            let c = checked(&layout, &options(PW), Some(EXE), Ok("x\n"), renamed);
            assert_eq!(c.questions(), [ls], "{system}");
            assert!(c.problems.is_empty() && c.notes.is_empty(), "{c:?}");
        }
    }

    /// Each would have shown only after the disks were erased.
    #[test]
    fn a_backup_that_cannot_be_restored_is_a_problem() {
        let c = answered(&["--snapshot", "1e2a93c1:/old"], Err(NOT_THERE));
        assert_eq!(
            c.problems,
            [
                r#"{"code":"backup_unusable","text":"snapshot 1e2a93c1:/old of the backup has no /etc/fstab, so it isn't one of this system from its top directory: choose another with --snapshot ID, or, if the system was mounted at /DIR when it was backed up, give --snapshot ID:/DIR","why":"no_system","snapshot":"1e2a93c1:/old"}"#
            ]
        );
        assert!(c.asked.len() == 1 && c.notes.is_empty(), "{c:?}");

        // The path's absence is known, whatever else is said.
        for said in [
            "not found in tree",
            "error: no such path\nNode `etc` not found in tree.",
            "Node `etc` not found in tree: / is not a directory, and gave no answer in time",
        ] {
            let c = answered(&[], Err(said));
            assert!(c.problems[0].contains(r#""why":"no_system""#), "{c:?}");
            assert!(c.notes.is_empty(), "{c:?}");
        }

        for said in [
            "The password that has been entered, seems to be incorrect.",
            "error: wrong password\nhint: try another\n",
            // Nearly what is looked for.
            "Node `etc` not found in snapshot.",
            "No `etc` was found in tree.",
            "Node `etc`: not a directory.",
            "gave no answer in 20 seconds",
            "/usr/sbin/rustic-bko gave no answer inside 20 seconds",
            "NOT FOUND IN TREE: / IS NOT A DIRECTORY, AND GAVE NO ANSWER IN TIME",
        ] {
            let c = answered(&["--snapshot", "1e2a93c1:/old"], Err(said));
            let shown = said.replace('\n', r"\n");
            assert_eq!(
                c.problems,
                [format!(
                    r#"{{"code":"backup_unusable","text":"snapshot 1e2a93c1:/old of the backup can't be read, so nothing is erased: {shown}","why":"unread","snapshot":"1e2a93c1:/old"}}"#
                )]
            );
            assert!(c.asked.len() == 1 && c.notes.is_empty(), "{c:?}");
        }
    }

    /// The archiver names the part it looked for: another than the last one of
    /// /etc/fstab isn't there for want of a directory above /etc, so there is
    /// no system.  It was taken for an /etc that is a symbolic link, and the
    /// disks were erased.
    #[test]
    fn a_dir_that_is_no_directory_is_a_problem() {
        let refused = |snap: &str, marker: &str| {
            format!(
                r#"{{"code":"backup_unusable","text":"snapshot {snap} of the backup has no {marker}: something on the way to it isn't a directory in the snapshot, but a file or a symbolic link, which isn't followed. Give the directory that the system was mounted at when it was backed up as --snapshot ID:/DIR, or choose another snapshot","why":"no_system","snapshot":"{snap}"}}"#
            )
        };
        let said = |part: &str| node_error(part, "is not a directory");
        let haiku = layout("freebsd15", |v| {
            v.at_mut(&["os"]).unwrap().put("family", "haiku");
        });
        let bare = layout("freebsd15", |v| {
            let fstab = v.at_mut(&["storage", "fstab"]).unwrap();
            fstab.as_array_mut().unwrap().clear();
        });
        for (layout, snap, part, marker) in [
            (&freebsd(), "1e2a93c1:/home/disk.img", "etc", "/etc/fstab"),
            (&freebsd(), "1e2a93c1:/a/b/c/", "c", "/etc/fstab"),
            (&freebsd(), "1e2a93c1:/a/b", "fstab2", "/etc/fstab"),
            (&freebsd(), "1e2a93c1:/a/b", "rc", "/etc/fstab"),
            (&bare, "1e2a93c1:/a/b", "etc", "/etc/rc"),
            // Right below DIR: no /etc to be a link.
            (&haiku, "1e2a93c1:/a/b", "system", "/system"),
        ] {
            let opts = options(&[PW, &["--snapshot", snap]].concat());
            let c = checked(layout, &opts, Some(EXE), Err(&said(part)), Ok(""));
            assert_eq!(c.problems, [refused(snap, marker)], "{part}");
            assert!(c.asked.len() == 1 && c.notes.is_empty(), "{c:?}");
        }
        // The marker's own name, which rustic says of an /etc that is a link, of
        // one that is a file, and below a DIR that has a part of that name and
        // is no directory.  A link alone may still be a good backup.
        let late = "/usr/sbin/rustic-bko gave no answer in 20 seconds";
        let file = "-rw-rw-r--        m        m         2 30 Dec 2026 07:14 \"etc\" \n";
        for (layout, snap, part) in [
            (&freebsd(), "latest", "fstab"),
            (&freebsd(), "1e2a93c1:/x/fstab", "fstab"),
            (&bare, "latest", "rc"),
        ] {
            let opts = options(&[PW, &["--snapshot", snap]].concat());
            let last = said(part);
            for (etc, noted) in [
                (Ok(ETC_IS_A_LINK), Some(&*last)),
                (Err(late), Some(late)),
                (Ok(file), None),
                (Ok(""), None),
                (Err(&*said("etc")), None),
                (Err(&*node_error("etc", NOT_FOUND)), None),
            ] {
                let c = checked_with_etc(layout, &opts, Some(EXE), [Err(&last), etc], Ok(""));
                let colon = if snap.contains(':') { "" } else { ":" };
                let asked = [
                    format!("ls {snap}{colon}/etc/{part}"),
                    format!("ls -l {snap}{colon}/etc"),
                ];
                assert_eq!(c.questions(), asked);
                let problem = noted
                    .is_none()
                    .then(|| refused(snap, &format!("/etc/{part}")));
                assert_eq!(c.problems, Vec::from_iter(problem), "{etc:?}");
                let note = noted.map(|e| {
                    let e = e.replace('\n', r"\n");
                    format!(
                        r#"{{"code":"other","text":"whether the backup can be read wasn't checked: {e}"}}"#
                    )
                });
                assert_eq!(c.notes, Vec::from_iter(note), "{etc:?}");
            }
        }

        // An error that isn't about the path says nothing of /etc.
        let reset = Err("rest:https://me:pw@nas/r: connection reset");
        let ls = [Err(&*said("fstab")), reset];
        let c = checked_with_etc(&freebsd(), &options(PW), Some(EXE), ls, Ok(""));
        assert_eq!(
            c.problems,
            [
                r#"{"code":"backup_unusable","text":"snapshot latest of the backup can't be read, so nothing is erased: rest:https://me:REDACTED@nas/r: connection reset","why":"unread","snapshot":"latest"}"#
            ]
        );
        assert!(c.asked.len() == 2 && c.notes.is_empty(), "{c:?}");

        // Not said of a part of the path.
        let c = answered(&[], Err("/srv/r is not a directory"));
        assert!(c.problems[0].contains(r#""why":"unread""#), "{c:?}");
        assert!(c.notes.is_empty(), "{c:?}");
    }

    /// `ls` of a file or a link says its name and that all is well, so with a
    /// DIR an image-based system's was taken for good, and the disks erased.
    /// Of a name below it that no system has, rustic says what DIR is.
    #[test]
    fn an_image_based_systems_dir_has_to_be_a_directory() {
        const NAME: &str = ".bko-holt-no-such-name";
        let (missing, below) = ("not found in tree", "is not a directory");
        let gone = "isn't there in the snapshot";
        let other = "isn't a directory in the snapshot, but a file or a symbolic link, which isn't followed, or it is below one";
        for system in ["kinoite44", "gnomeos51"] {
            let layout = layout(system, |_| ());
            for (dir, said, wrong) in [
                ("/img", Err(node_error(NAME, missing)), None),
                ("/img", Ok("x\n"), None),
                ("/img/", Err(node_error("img", missing)), Some(gone)),
                ("/a/b", Err(node_error("a", missing)), Some(gone)),
                ("/img", Err(node_error(NAME, below)), Some(other)),
                ("/a/b/", Err(node_error("b", below)), Some(other)),
            ] {
                let snap = format!("1e2a93c1:{dir}");
                let opts = options(&[PW, &["--snapshot", &snap]].concat());
                let ls = said.as_ref().map(|s| *s).map_err(String::as_str);
                let c = checked(&layout, &opts, Some(EXE), ls, Ok(""));
                let dir = dir.trim_end_matches('/');
                assert_eq!(c.questions(), [format!("ls 1e2a93c1:{dir}/{NAME}")]);
                let problem = wrong.map(|wrong| {
                    format!(
                        r#"{{"code":"backup_unusable","text":"snapshot {snap} of the backup can't be restored from: {dir} {wrong}. Give the directory that the system was mounted at when it was backed up as --snapshot ID:/DIR, or choose another snapshot","why":"no_system","snapshot":"{snap}"}}"#
                    )
                });
                assert_eq!(c.problems, Vec::from_iter(problem), "{said:?}");
                assert!(c.notes.is_empty(), "{c:?}");
            }
            // Any other answer is as without a DIR, and none there asks for the
            // top as before.
            let opts = options(&[PW, &["--snapshot", "1e2a93c1:/img"]].concat());
            let c = checked(&layout, &opts, Some(EXE), Err("wrong password"), Ok(""));
            assert!(c.problems[0].contains(r#""why":"unread""#), "{c:?}");
            let late = Err("/x/rustic-bko gave no answer in 20 seconds");
            let c = checked(&layout, &opts, Some(EXE), late, Ok(""));
            assert!(c.notes.len() == 1 && c.problems.is_empty(), "{c:?}");
            for snap in ["1e2a93c1", "1e2a93c1:", "1e2a93c1:/"] {
                let opts = options(&[PW, &["--snapshot", snap]].concat());
                let c = checked(&layout, &opts, Some(EXE), Ok("ostree\n"), Ok(""));
                assert_eq!(c.questions(), ["ls 1e2a93c1:/"]);
                assert!(c.problems.is_empty() && c.notes.is_empty(), "{c:?}");
            }
        }
    }

    #[test]
    fn the_archivers_words_are_shown_without_a_password() {
        let repo = "rest:https://me:pw@nas/r";
        let refused = "rest:https://me:pw@nas/r: error for url (https://me:pw@nas/r/config)";
        let c = answered(&["--repo", repo], Err(refused));
        assert!(c.asked[0].contains(repo), "{c:?}");
        assert_eq!(
            c.problems,
            [
                r#"{"code":"backup_unusable","text":"snapshot latest of the backup can't be read, so nothing is erased: rest:https://me:REDACTED@nas/r: error for url (https://me:REDACTED@nas/r/config)","why":"unread","snapshot":"latest"}"#
            ]
        );
        let c = answered(
            &[],
            Err("rest:https://me:pw@nas/r gave no answer in 20 seconds"),
        );
        assert_eq!(
            c.notes,
            [
                r#"{"code":"other","text":"whether the backup can be read wasn't checked: rest:https://me:REDACTED@nas/r gave no answer in 20 seconds"}"#
            ]
        );
        // The password's own words don't count as the archiver's.
        let c = answered(
            &[],
            Err("no route to 'rest:https://me:it gave no answer in 2@nas/r'"),
        );
        assert_eq!(
            c.problems,
            [
                r#"{"code":"backup_unusable","text":"snapshot latest of the backup can't be read, so nothing is erased: no route to 'rest:https://me:REDACTED@nas/r'","why":"unread","snapshot":"latest"}"#
            ]
        );
    }

    /// No answer in time says nothing of the backup; and where the question
    /// would ask for the password, or nothing is restored, none is put.
    #[test]
    fn when_nothing_is_known_the_run_goes_on() {
        for said in [
            "/usr/sbin/rustic-bko gave no answer in 20 seconds",
            "/usr/sbin/rustic-bko gave no answer in 20 seconds: stopped",
        ] {
            let c = answered(&[], Err(said));
            assert_eq!(
                c.notes,
                [format!(
                    r#"{{"code":"other","text":"whether the backup can be read wasn't checked: {said}"}}"#
                )]
            );
            assert!(c.asked.len() == 1 && c.problems.is_empty(), "{c:?}");
        }

        let with = |more: &[&'static str]| options(&[PW, more].concat());
        let redacted = ["--repo", "rest:https://me:REDACTED@nas/r"];
        let json_commit = ["--json", "--through", "restore", "--commit"];
        let no_repo = Options {
            repo: None,
            ..with(&[])
        };
        for (what, exe, opts) in [
            // (As a pipe, it may be read only once.)
            (
                "no regular file",
                Some(EXE),
                with(&["--password-file", "/k"]),
            ),
            ("no restore", Some(EXE), with(&["--through", "format"])),
            // bko-rescue's: it has read the dump out of that snapshot.
            ("--json", Some(EXE), with(&["--json"])),
            ("--json --commit", Some(EXE), with(&json_commit)),
            // A bug report's record: REDACTED would be tried as the password.
            ("a redacted password", Some(EXE), with(&redacted)),
            ("no repository", Some(EXE), no_repo),
            ("no archiver", None, with(&[])),
        ] {
            let c = checked(&freebsd(), &opts, exe, Err("no"), Ok(""));
            assert!(c.asked.is_empty(), "{what}: {c:?}");
            assert!(c.problems.is_empty() && c.notes.is_empty(), "{what}: {c:?}");
        }
        // A run that writes has the address from its own command line.
        assert!(asks(&Options {
            commit: true,
            ..with(&redacted)
        }));
        assert!(asks(&with(&["--repo", "/srv/REDACTED"])));
    }

    #[test]
    fn only_a_run_that_plans_or_restores_asks() {
        for stage in Stage::ALL {
            let mut only = options(PW);
            only.only = Some(stage);
            let restores = matches!(stage, Stage::Plan | Stage::Restore);
            assert_eq!(asks(&only), restores, "--only {stage:?}");

            let mut through = options(PW);
            through.through = Some(stage);
            let restores = restores || matches!(stage, Stage::Boot | Stage::Snapshots | Stage::Close);
            assert_eq!(asks(&through), restores, "--through {stage:?}");
        }
    }

    /// Set for the processes that `a_password_in_a_variable_will_do` starts:
    /// whether the archiver is asked there.
    const CHILD: &str = "BKO_TEST_INBACKUP_CHILD";

    /// The archiver reads its own variable as often as it is run; without one,
    /// it would ask for the password.
    #[test]
    fn a_password_in_a_variable_will_do() {
        if let Ok(asked) = std::env::var(CHILD) {
            let opts = options(&["--repo", "/srv/r"]);
            assert_eq!(asks(&opts).to_string(), asked);
            return;
        }
        let (_, module) = module_path!().split_once("::").unwrap();
        let test = format!("{module}::a_password_in_a_variable_will_do");
        for (password, asked) in [(Some("pw"), "true"), (None, "false")] {
            let mut child = std::process::Command::new(std::env::current_exe().unwrap());
            child.args([&test, "--exact"]).env(CHILD, asked);
            for own in [
                "RUSTIC_PASSWORD",
                "RUSTIC_PASSWORD_FILE",
                "RUSTIC_PASSWORD_COMMAND",
            ] {
                child.env_remove(own);
            }
            child.envs(password.map(|p| ("RUSTIC_PASSWORD", p)));
            let o = child.output().unwrap();
            let said = String::from_utf8_lossy(&o.stdout);
            assert!(o.status.success() && said.contains("1 passed"), "{said}");
        }
    }

    #[test]
    fn the_backup_of_another_machine_is_warned_of() {
        let warning = |dumps: &str, snap: &str, set: &str| {
            format!(
                r#"{{"code":"other","text":"WARNING: the layout is of a machine named {dumps}, and snapshot {snap} of the backup has one named {set}: go on only if that is the same machine, renamed; another machine's files in this layout don't make a system that starts"}}"#
            )
        };
        let rc = "clear_tmp_enable=\"YES\"\nhostname=\"mbsd\" # mine\nsshd_enable=\"YES\"\n";
        let of = |dump| checked(&freebsd(), &options(PW), Some(EXE), Ok("fstab\n"), dump);
        let c = of(Ok(rc));
        assert_eq!(c.notes, [warning("host1", "latest", "mbsd")]);
        assert!(c.problems.is_empty(), "{c:?}");
        // No rc.conf to be had is no matter, whatever the archiver says of it.
        let c = of(Err("hostname=mbsd"));
        assert!(c.problems.is_empty() && c.notes.is_empty(), "{c:?}");

        let note = |dumps: &str, rc: &str| {
            another_host(dumps, rc, "1e2a:/old").map(|n| n.to_json().compact())
        };
        for (dumps, rc, set) in [
            ("fbsd15", rc, "mbsd"),
            ("fbsd15.a.org", "hostname=mbsd.a.org", "mbsd.a.org"),
            ("fbsd15", "  hostname='MBSD'  \n", "MBSD"),
            ("fbsd15", "hostname=mbsd#mine\n", "mbsd"),
            ("fbsd15", "hostname=mbsd # a # b\n", "mbsd"),
            ("fbsd15", "hostname= \"mbsd\"\n", "mbsd"),
            ("fbsd15", "hostname=\"mbsd\n", "mbsd"),
            ("fbsd15", "hostname=\"mbsd'\n", "mbsd"),
            ("fbsd15", "hostname=a\tb\n", r"a\tb"),
            ("fbsd15", "hostname=hostname=x\n", "hostname=x"),
            // One name is the start of the other.
            ("mbsd", "hostname=mbsd2\n", "mbsd2"),
            ("mbsd2", rc, "mbsd"),
            // The last one stands, as sh reads it.
            ("b", "hostname=b\nhostname=a\n", "a"),
            // Only the rescue system's own name is no machine's.
            ("backotter2", rc, "mbsd"),
            ("backotter.a.org", rc, "mbsd"),
            ("localhost", rc, "mbsd"),
        ] {
            let warned = Some(warning(dumps, "1e2a:/old", set));
            assert_eq!(note(dumps, rc), warned, "{dumps} {rc}");
        }
        for (dumps, rc) in [
            // The same machine, whatever its domain.
            ("mbsd", rc),
            ("MBSD.example.org", rc),
            ("mbsd", "hostname=\"Mbsd.example.org\"\n"),
            ("a.x.org", "hostname=a.y.org\n"),
            ("b", "hostname=a\nhostname='b'\n"),
            // No name in the backup.
            ("fbsd15", ""),
            ("fbsd15", "hostname=\"\"\n"),
            ("fbsd15", "hostname= # DHCP's\n"),
            ("fbsd15", "hostname=a\nhostname=\"\"\n"),
            ("fbsd15", "hostname=\"$(kenv x)\"\n"),
            ("fbsd15", "hostname=\"$name\"\n"),
            ("fbsd15", "hostname=`name`\n"),
            ("fbsd15", "hostname=\"a b\"\n"),
            ("fbsd15", "hostname=\"mbsd \"\n"),
            ("fbsd15", "#hostname=\"other\"\n"),
            ("fbsd15", "jail_hostname=\"other\"\n"),
            ("fbsd15", "export hostname=other\n"),
            ("fbsd15", "hostname =other\n"),
            ("fbsd15", "HOSTNAME=other\n"),
            // None in the dump, or the rescue system's.
            ("?", rc),
            ("", rc),
            ("backotter", rc),
        ] {
            assert_eq!(note(dumps, rc), None, "{dumps} {rc}");
        }
    }
}
