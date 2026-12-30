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
//! marker.  Not asked:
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
//! nothing of the backup: a note, and the run goes on.

use super::codes::{Note, NoteCode, Problem, ProblemCode, Problems};
use super::layout::Layout;
use super::{Options, Stage, plan, rawlist, rawvol, snapid};
use crate::other::{Family, restored_marker};
use crate::sys::Sys;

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
    let ask = |command: &str, path: &str| {
        let at = rawvol::snapshot_path(snap, path);
        let args: Vec<&str> = repo_args
            .iter()
            .map(String::as_str)
            .chain(["--no-progress", command, &at])
            .collect();
        sys.ask_archiver(exe, &args, &env)
    };

    let marker = marker_to_list(layout);
    match ask("ls", &marker) {
        Ok(_) => {
            if Family::of_layout(&layout.v) == Some(Family::FreeBsd) {
                // (No rc.conf there, or any other error: no name to compare.)
                let rc = ask("dump", "/etc/rc.conf").unwrap_or_default();
                notes.extend(another_host(layout.hostname(), &rc, snap));
            }
        }
        // rustic's word for a path that the snapshot doesn't have.
        Err(e) if e.contains("not found in tree") => problems.push(unusable(
            snap,
            "no_system",
            format!(
                "snapshot {snap} of the backup has no {marker}, so it isn't one of this system from its top directory: choose another with --snapshot ID, or, if the system was mounted at /DIR when it was backed up, give --snapshot ID:/DIR"
            ),
        )),
        Err(e) => {
            let e = plan::text_repo_redacted(&e);
            // Stopped at the time limit; or /etc may be a symbolic link there,
            // which `ls` doesn't follow.
            if e.contains(" gave no answer in ") || e.contains("is not a directory") {
                notes.push(Note::new(
                    NoteCode::Other,
                    format!("whether the backup can be read wasn't checked: {e}"),
                ));
            } else {
                problems.push(unusable(
                    snap,
                    "unread",
                    format!(
                        "snapshot {snap} of the backup can't be read, so nothing is erased: {e}"
                    ),
                ));
            }
        }
    }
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
/// An image-based system's is the top itself: that asks only whether the
/// snapshot can be read, and has the /DIR of a `--snapshot ID:/DIR`.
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
    use crate::load::{Parsed, parse_args};
    use crate::sys::Runner;
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::rc::Rc;

    /// The archiver's answer, and what it was asked.
    struct Says(Result<String, String>, Rc<RefCell<Vec<String>>>);

    impl Runner for Says {
        fn run(&self, _: &str, _: &[&str]) -> Option<String> {
            None
        }

        fn run_archiver(
            &self,
            path: &str,
            args: &[&str],
            _: &[(String, String)],
            asks: bool,
        ) -> Result<String, String> {
            assert!(!asks);
            self.1.borrow_mut().push(format!("{path} {}", args.join(" ")));
            self.0.clone()
        }
    }

    /// What the archiver is asked for a run with A, and the problems and notes
    /// of its ANSWER.
    fn asked(a: &[&str], answer: Result<&str, &str>) -> (Vec<String>, Vec<String>, Vec<String>) {
        asked_of(true, a, answer)
    }

    /// `asked`, of a dump with an fstab, or without.
    fn asked_of(fstab: bool, a: &[&str], answer: Result<&str, &str>) -> (Vec<String>, Vec<String>, Vec<String>) {
        let t = Tree::new("load-inbackup");
        let exe = "/usr/sbin/rustic-bko";
        t.file(exe, "").file("/k/pw", "pw");
        let log = Rc::default();
        let says = Says(answer.map(str::to_string).map_err(str::to_string), Rc::clone(&log));
        let sys = Sys::new(t.root(), Box::new(says), true);
        let v: Vec<String> = [&["l.json", "--repo", "/srv/r"], a]
            .concat()
            .iter()
            .map(ToString::to_string)
            .collect();
        let Parsed::Run(o) = parse_args(&v).unwrap() else {
            unreachable!()
        };
        let dump = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus/freebsd15/src.json");
        let mut v = crate::json::parse(&std::fs::read_to_string(dump).unwrap()).unwrap();
        if !fstab {
            v.at_mut(&["storage", "fstab"]).unwrap().as_array_mut().unwrap().clear();
        }
        let lay = Layout::from_json(v).unwrap();
        let (mut problems, mut notes) = (Problems::default(), Vec::new());
        check(&sys, &lay, &o, Some(exe), &mut problems, &mut notes);
        drop(sys);
        (
            Rc::into_inner(log).unwrap().into_inner(),
            problems.texts(),
            notes.iter().map(ToString::to_string).collect(),
        )
    }

    const PW: &[&str] = &["--password-file", "/k/pw"];

    #[test]
    fn a_backup_with_the_system_at_its_top_is_no_problem() {
        fn with<'a>(a: &[&'a str]) -> Vec<&'a str> {
            [PW, a].concat()
        }
        let (q, p, n) = asked(&with(&[]), Ok("fstab\n"));
        assert_eq!(
            q[0],
            "/usr/sbin/rustic-bko -P /run/bko-holt/archiver-profile.toml --repository /srv/r --password-file /k/pw --no-progress ls latest:/etc/fstab"
        );
        assert!(q.len() == 2 && q[1].ends_with(" --no-progress dump latest:/etc/rc.conf"), "{q:?}");
        assert!(p.is_empty() && n.is_empty(), "{p:?} {n:?}");
        let (q, p, _) = asked(&with(&["--snapshot", "1e2a93c1:/tmp/src"]), Ok("fstab\n"));
        assert!(q[0].ends_with(" ls 1e2a93c1:/tmp/src/etc/fstab"), "{q:?}");
        assert!(p.is_empty(), "{p:?}");
    }

    /// A FreeBSD that has no /etc/fstab (loader.conf says where / is): its
    /// good backup was refused for want of one.
    #[test]
    fn a_freebsd_without_an_fstab_is_asked_for_etc_rc() {
        let (q, p, _) = asked_of(false, PW, Ok("rc\n"));
        assert!(q[0].ends_with(" ls latest:/etc/rc"), "{q:?}");
        assert!(p.is_empty(), "{p:?}");
    }

    /// Each would have shown only after the disks were erased.
    #[test]
    fn a_backup_that_cannot_be_restored_is_a_problem() {
        let none = "snapshot latest of the backup has no /etc/fstab, so it isn't one of this system from its top directory: choose another with --snapshot ID, or, if the system was mounted at /DIR when it was backed up, give --snapshot ID:/DIR";
        assert_eq!(asked(PW, Err("Node `etc` not found in tree.")).1, [none]);
        let wrong = "The password that has been entered, seems to be incorrect.";
        assert_eq!(
            asked(PW, Err(wrong)).1,
            [format!("snapshot latest of the backup can't be read, so nothing is erased: {wrong}")]
        );
    }

    #[test]
    fn the_backup_of_another_machine_is_warned_of() {
        let note = |dumps: &str, rc: &str| another_host(dumps, rc, "latest").map(|n| n.text);
        let rc = "clear_tmp_enable=\"YES\"\nhostname=\"mbsd\" # mine\nsshd_enable=\"YES\"\n";
        let w = note("fbsd15", rc).unwrap();
        assert!(w.contains("named fbsd15, and snapshot latest of the backup has one named mbsd:"), "{w}");
        assert_eq!(note("mbsd", rc), None);
        assert_eq!(note("MBSD.example.org", rc), None);
        for (dumps, rc) in [
            ("fbsd15", ""),
            ("fbsd15", "hostname=\"\"\n"),
            ("fbsd15", "hostname=\"$(kenv x)\"\n"),
            ("fbsd15", "#hostname=\"other\"\n"),
            ("backotter", rc),
            ("?", rc),
        ] {
            assert_eq!(note(dumps, rc), None, "{dumps} {rc}");
        }
        // The last one stands, as sh reads it.
        assert_eq!(note("b", "hostname=a\nhostname='b'\n"), None);
    }

    /// No answer in time says nothing of the backup; and where the question
    /// would ask for the password, or nothing is restored, none is put.
    #[test]
    fn when_nothing_is_known_the_run_goes_on() {
        let (_, p, n) = asked(PW, Err("/usr/sbin/rustic-bko gave no answer in 20 seconds"));
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(n, ["whether the backup can be read wasn't checked: /usr/sbin/rustic-bko gave no answer in 20 seconds"]);
        // An /etc that is a symbolic link.
        let (_, p, n) = asked(PW, Err("Node `etc` is not a directory."));
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(n, ["whether the backup can be read wasn't checked: Node `etc` is not a directory."]);
        for a in [&[][..], &["--password-file", "/k/pw", "--through", "format"][..]] {
            assert!(asked(a, Err("no")).0.is_empty(), "{a:?}");
        }
    }
}
