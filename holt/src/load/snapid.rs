//! Which snapshot --snapshot's word names (docs/design/holt-json.md, "The
//! copy marks (J10)").
//!
//! `latest` is another snapshot once a newer backup is made.  So the copy
//! marks name the one it was as the copy began by its ID, which both
//! archivers give (`snapshots --json latest`), and a later run's `latest` is
//! compared with theirs by the ID it has then.  An ID is never asked about.
//! Where the archiver doesn't say, the word and an ID count as one snapshot:
//! the run goes on, and says that this isn't known.

use super::{Options, Stage, plan, rawlist};
use crate::json::Value;
use crate::sys::Sys;
use std::cell::OnceCell;
use std::ffi::OsString;
use std::rc::Rc;

/// The archiver's answer: the ID --snapshot's word has, or why it gave none.
/// Asked for at most once a run, whose `Options` share it.
pub(crate) type Asked = Rc<OnceCell<Result<String, String>>>;

/// The environment's variables, by name.
pub(crate) type Var<'a> = &'a dyn Fn(&str) -> Option<OsString>;

/// Whether the copy on the disks is of the snapshot a run restores.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Same {
    Yes,
    No,
    /// It counts as the same one; why that isn't known.
    Unknown(String),
}

/// --snapshot's SNAP: its ID or word, and its path ("" for the whole).
fn parts(snap: &str) -> (&str, &str) {
    let (id, path) = snap.split_once(':').unwrap_or((snap, ""));
    (id, path.trim_end_matches('/'))
}

/// Whether ID is a snapshot's ID, or the start of one, not a word.
pub(crate) fn is_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Whether THERE, the copy marks' snapshot, is OPTS's: the same path, and
/// the same ID or one the start of the other.  Unknown: the ID that a word
/// among them stands for isn't known.
pub(crate) fn same(there: &str, opts: &Options, sys: &Sys) -> Same {
    // autorewritten
    let (copied, copied_path) = parts(there);
    let (given, given_path) = parts(&opts.snapshot);
    if copied_path != given_path {
        return Same::No;
    }
    if !is_id(copied) {
        // The ID that word has now says nothing of then.  Two words that
        // differ count as two snapshots.
        return if is_id(given) || given == copied {
            Same::Unknown("the archiver didn't say which it was as that copy began".into())
        } else {
            Same::No
        };
    }
    match id_now(opts, sys) {
        Ok(now) if copied.starts_with(&now) || now.starts_with(copied) => Same::Yes,
        Ok(_) => Same::No,
        Err(why) => Same::Unknown(why),
    }
}

/// OPTS's snapshot by its ID, with the path as given, or why it isn't known.
pub(crate) fn named(opts: &Options, sys: &Sys) -> Result<String, String> {
    let (word, _) = parts(&opts.snapshot);
    id_now(opts, sys).map(|id| id + &opts.snapshot[word.len()..])
}

/// The ID OPTS's snapshot has now: the one given, or the archiver's answer.
fn id_now(opts: &Options, sys: &Sys) -> Result<String, String> {
    // autorewritten
    let (word, _) = parts(&opts.snapshot);
    if is_id(word) {
        return Ok(word.to_string());
    }
    // Runs that copy nothing come here too, for status's rows (`--only
    // mount`), but only these stages are worth a question.
    let asks = |s: &Stage| matches!(s, Stage::Plan | Stage::Status | Stage::Restore);
    if !opts.stages().iter().any(asks) {
        return Err("this run copies nothing".into());
    }
    opts.snapshot_id
        .get_or_init(|| ask(word, opts, sys, &|v| std::env::var_os(v)))
        .clone()
}

/// Asks the archiver which snapshot WORD is.  The copy, which comes after,
/// goes on as if it weren't asked: nothing asks for a password on the
/// terminal, no password is used up, and an answer isn't waited for longer
/// than `Runner::ask_archiver` does.
fn ask(word: &str, opts: &Options, sys: &Sys, var: Var<'_>) -> Result<String, String> {
    // autorewritten
    let repo = opts
        .repo
        .as_deref()
        .filter(|_| rawlist::may_list(opts))
        .ok_or("no repository to ask, or no password for it")?;
    if let Some(why) = rawlist::hidden(opts, repo) {
        return Err(why.into());
    }
    password_again(opts, sys, var)?;
    let restic = super::rawvol::is_restic(&opts.archiver);
    if restic && repo.starts_with("sftp:") {
        return Err("its ssh might ask for a password".into());
    }
    let exe = plan::find(sys, &opts.archiver)
        .ok_or_else(|| format!("{} isn't installed here", opts.archiver))?;
    let repo_args = rawlist::repo_args(opts, repo);
    let mut args: Vec<&str> = repo_args.iter().map(String::as_str).collect();
    if !restic {
        args.push("--no-progress");
    }
    args.extend(["snapshots", "--json", word]);
    let out = sys
        .ask_archiver(&exe, &args, &rawlist::repo_env(opts, repo))
        .map_err(|e| plan::text_repo_redacted(&e).into_owned())?;
    one_id(&out).ok_or_else(|| format!("{exe} gave no answer bko-holt can read"))
}

/// Whether the archiver has the repository's password from what can be read
/// again: a regular file, or a value or a command in a variable of its own
/// (VAR).  Else why not: it would ask for it, or it's a pipe
/// (`--password-file <(...)`), whose one reading is the copy's.
pub(crate) fn password_again(opts: &Options, sys: &Sys, var: Var<'_>) -> Result<(), String> {
    // autorewritten
    let own = if super::rawvol::is_restic(&opts.archiver) {
        "RESTIC_PASSWORD"
    } else {
        "RUSTIC_PASSWORD"
    };
    let set = |v: &str| var(v).filter(|x| !x.is_empty());
    let own_file = format!("{own}_FILE");
    // A file goes first: restic reads it rather than a value.  rustic
    // doesn't, but refusing a pipe then is the safe side.
    let (from, file) = if let Some(f) = &opts.password_file {
        ("--password-file", f.clone())
    } else if let Some(f) = set(&own_file) {
        (own_file.as_str(), f.to_string_lossy().into_owned())
    } else if set(own).is_some() || set(&format!("{own}_COMMAND")).is_some() {
        return Ok(());
    } else {
        return Err("the archiver would ask for the password: give --password-file".into());
    };
    // `Sys::p` is for absolute paths; a relative one is from here, as it is
    // for the archiver.
    let path = if file.starts_with('/') {
        sys.p(&file)
    } else {
        file.as_str().into()
    };
    if path.is_file() {
        Ok(())
    } else {
        Err(format!(
            "{from} {file} isn't a regular file (a pipe is read only once)"
        ))
    }
}

/// The ID of the one snapshot in OUT, the archiver's `snapshots --json`: a
/// list of them (restic's), or of groups with one each (rustic's).  None
/// where there are several, or no whole ID.
fn one_id(out: &str) -> Option<String> {
    // autorewritten
    fn find<'a>(v: &'a Value, ids: &mut Vec<&'a str>) {
        // autorewritten
        if let Some(list) = v.as_array() {
            for x in list {
                find(x, ids);
            }
        } else if let Some(id) = v.get_str("id") {
            ids.push(id);
        } else if let Some(snapshots) = v.get("snapshots") {
            find(snapshots, ids);
        }
    }
    let answer = crate::json::parse(out).ok()?;
    let mut ids = Vec::new();
    find(&answer, &mut ids);
    match ids[..] {
        [id] if id.len() == 64 && is_id(id) => Some(id.to_string()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::{Parsed, parse_args};
    use crate::sys::Runner;
    use crate::testutil::Tree;
    use std::cell::RefCell;

    const ID: &str = "3a91f0c27be845d1a6c2f9e07d4b8153c6e2a07f9d1b4c8e5f30a7b2d9c4e611";

    /// The archiver: its answer, and each question with whether it asks for
    /// the password.
    struct Says(Result<String, String>, Rc<RefCell<Vec<(String, bool)>>>);

    impl Runner for Says {
        fn run(&self, _: &str, _: &[&str]) -> Option<String> {
            None
        }

        fn run_archiver(
            &self,
            path: &str,
            args: &[&str],
            env: &[(String, String)],
            asks: bool,
        ) -> Result<String, String> {
            let env: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
            let line = [&env[..], &[path.into(), args.join(" ")]]
                .concat()
                .join(" ");
            self.1.borrow_mut().push((line, asks));
            self.0.clone()
        }
    }

    fn opts(a: &[&str]) -> Options {
        let v: Vec<String> = [&["l.json"], a]
            .concat()
            .iter()
            .map(ToString::to_string)
            .collect();
        match parse_args(&v).unwrap() {
            Parsed::Run(o) => o,
            Parsed::Help => unreachable!(),
        }
    }

    /// The question for a run with A, and its answer when the archiver says
    /// ANSWER.
    fn asked(
        a: &[&str],
        answer: Result<&str, &str>,
    ) -> (Vec<(String, bool)>, Result<String, String>) {
        let t = Tree::new("load-snapid");
        t.file("/usr/sbin/rustic-bko", "")
            .file("/usr/sbin/restic-bko", "");
        t.file("/k/pw", "pw");
        let log = Rc::default();
        let says = Says(
            answer.map(str::to_string).map_err(str::to_string),
            Rc::clone(&log),
        );
        let s = Sys::new(t.root(), Box::new(says), true);
        let o = opts(&[&["--repo", "/srv/r"], a].concat());
        let id = named(&o, &s);
        // Asked once a run, for every copy of its options.
        assert_eq!(named(&o.clone(), &s), id);
        drop(s);
        (Rc::into_inner(log).unwrap().into_inner(), id)
    }

    /// Both archivers' answers, and what is none: the word stays then.
    #[test]
    fn the_one_snapshot_of_the_answer() {
        let one =
            format!(r#"{{"time": "t", "tree": "{ID}", "id": "{ID}", "short_id": "3a91f0c2"}}"#);
        let id = Some(ID.to_string());
        assert_eq!(one_id(&format!("[{one}]\n")), id);
        assert_eq!(
            one_id(&format!(r#"[{{"group_key": {{}}, "snapshots": [{one}]}}]"#)),
            id
        );
        for none in [
            String::new(),
            "null".into(),
            "[]".into(),
            r#"[{"group_key": {}, "snapshots": []}]"#.into(),
            format!("[{one}, {one}]"),
            format!(r#"[{{"snapshots": [{one}]}}, {{"snapshots": [{one}]}}]"#),
            format!(r#"[{{"id": "{}"}}]"#, &ID[..8]),
            format!(r#"[{{"id": "{}"}}]"#, ID.replace('3', "x")),
            format!("[{one}"),
        ] {
            assert_eq!(one_id(&none), None, "{none}");
        }
    }

    /// The question, as the archiver's other runs name the repository; its
    /// path isn't in it but stays in the answer.
    #[test]
    fn what_the_archiver_is_asked() {
        let one = format!(r#"[{{"id": "{ID}"}}]"#);
        let pw = ["--password-file", "/k/pw", "--only", "status"];
        let (q, a) = asked(
            &[&pw[..], &["--snapshot", "latest:/mnt/bko-src"]].concat(),
            Ok(&one),
        );
        assert_eq!(a, Ok(format!("{ID}:/mnt/bko-src")));
        let rustic = "/usr/sbin/rustic-bko -P /run/bko-holt/archiver-profile.toml --repository /srv/r --password-file /k/pw --no-progress snapshots --json latest";
        assert_eq!(q, [(rustic.to_string(), false)]);
        let (q, a) = asked(&[&pw[..], &["--archiver", "restic-bko"]].concat(), Ok(&one));
        assert_eq!(a, Ok(ID.to_string()));
        let restic =
            "/usr/sbin/restic-bko --repo /srv/r --password-file /k/pw snapshots --json latest";
        assert_eq!(q, [(restic.to_string(), false)]);
        // Its error, without the repository's password.
        for secret in ["hunter2", "hunt/er2"] {
            let e = format!("rustic-bko exited 1: rest:https://u:{secret}@h/r: refused");
            let (_, a) = asked(&pw, Err(&e));
            assert_eq!(a, Err(e.replace(secret, "REDACTED")));
        }
    }

    /// Not asked: for an ID, or in a run that copies nothing.
    #[test]
    fn when_the_archiver_is_not_asked() {
        let one = format!(r#"[{{"id": "{ID}"}}]"#);
        let pw = ["--password-file", "/k/pw"];
        for (a, want) in [
            (&["--snapshot", "3a91f0c2:/x"][..], Ok("3a91f0c2:/x")),
            (
                &["--only", "mount", "--commit"],
                Err("this run copies nothing"),
            ),
            (
                &["--through", "mount", "--commit"],
                Err("this run copies nothing"),
            ),
        ] {
            let (q, named) = asked(&[&pw[..], a].concat(), Ok(&one));
            assert_eq!(
                (q, named),
                (vec![], want.map(str::to_string).map_err(str::to_string))
            );
        }
        // With the address of a run's record (QA 30), nothing written.
        let hidden = ["--repo", "rest:https://zelda:REDACTED@hyrule/castle"];
        let why = "the repository's address here has REDACTED for its password";
        for a in [["--only", "status"], ["--through", "close"]] {
            let (q, named) = asked(&[&pw[..], &hidden, &a].concat(), Ok(&one));
            assert_eq!((q, named), (vec![], Err(why.to_string())), "{a:?}");
        }
        let (q, named) = asked(
            &[&pw[..], &hidden, &["--through", "close", "--commit"]].concat(),
            Ok(&one),
        );
        assert_eq!((q.len(), named), (1, Ok(ID.to_string())));
    }

    /// Nor where the question would cost the copy its password: one it would
    /// ask for itself, or has from a pipe.  Whatever the run: a plan too.
    #[test]
    fn the_password_is_the_copys() {
        let t = Tree::new("load-snapid-password");
        t.file("/usr/sbin/rustic-bko", "")
            .file("/usr/sbin/restic-bko", "")
            .file("/k/pw", "pw");
        // (No regular file, as a pipe is none.)
        std::fs::create_dir_all(t.p("/dev/fd/63")).unwrap();
        let types = "the archiver would ask for the password: give --password-file";
        let pipe = |of: &str| format!("{of} isn't a regular file (a pipe is read only once)");
        let restic = ["--archiver", "restic-bko"];
        let sftp = ["--archiver", "restic-bko", "--repo", "sftp:m@nas:/r"];
        for (a, var, why) in [
            (&[][..], "", types.into()),
            (&[], "RUSTIC_PASSWORD=pw", String::new()),
            (&[], "RUSTIC_PASSWORD_COMMAND=cat /k/pw", String::new()),
            (&[], "RUSTIC_PASSWORD_FILE=/k/pw", String::new()),
            (&[], "RUSTIC_PASSWORD_FILE=", types.into()),
            (&[], "RUSTIC_PASSWORD_FILE=/dev/fd/63", pipe("RUSTIC_PASSWORD_FILE /dev/fd/63")),
            (&[], "RESTIC_PASSWORD=pw", types.into()),
            (&restic, "RESTIC_PASSWORD=pw", String::new()),
            (&restic, "RUSTIC_PASSWORD=pw", types.into()),
            (&sftp, "RESTIC_PASSWORD=pw", "its ssh might ask for a password".into()),
            (&["--password-file", "/dev/fd/63"], "", pipe("--password-file /dev/fd/63")),
            (&["--password-file", "-"], "", pipe("--password-file -")),
            (&["--password-file", "/k/pw"], "RUSTIC_PASSWORD_FILE=/dev/fd/63", String::new()),
        ] {
            for run in [&["--only", "status"][..], &["--through", "close", "--commit"]] {
                let log = Rc::default();
                let one = format!(r#"[{{"id": "{ID}"}}]"#);
                let s = Sys::new(t.root(), Box::new(Says(Ok(one), Rc::clone(&log))), true);
                let repo: &[&str] = if a.contains(&"--repo") { &[] } else { &["--repo", "/srv/r"] };
                let (name, value) = var.split_once('=').unwrap_or_default();
                let named = ask("latest", &opts(&[repo, a, run].concat()), &s, &|v| {
                    (v == name).then(|| value.into())
                });
                let want = if why.is_empty() { Ok(ID.into()) } else { Err(why.clone()) };
                assert_eq!(named, want, "{a:?} {var} {run:?}");
                let q: Vec<bool> = log.borrow().iter().map(|(_, asks)| *asks).collect();
                assert_eq!(q, vec![false; usize::from(why.is_empty())], "{a:?} {var} {run:?}");
            }
        }
    }

    /// The same ID, or one the start of the other, with the same path; a
    /// word by the ID it has now.
    #[test]
    fn whose_copy_is_on_the_disks() {
        let t = Tree::new("load-snapid-same");
        t.file("/usr/sbin/rustic-bko", "").file("/k/pw", "pw");
        let other = ID.replace("3a91", "b70d");
        let path = format!("{ID}:/mnt/bko-src");
        let is = |there: &str, given: &str, latest: Option<&str>| {
            let answer = latest.map(|id| format!(r#"[{{"id": "{id}"}}]"#));
            let says = Says(answer.ok_or("it failed".into()), Rc::default());
            let s = Sys::new(t.root(), Box::new(says), true);
            let a = [
                "--repo",
                "/srv/r",
                "--password-file",
                "/k/pw",
                "--snapshot",
                given,
            ];
            same(there, &opts(&a), &s)
        };
        for (there, given, yes) in [
            (ID, ID, true),
            (ID, "3a91f0c2", true),
            ("3a91f0c2", ID, true),
            (ID, &format!("{ID}:/"), true),
            (&path, "3a91f0c2:/mnt/bko-src/", true),
            (ID, "latest", true),
            ("3a91f0c2", "latest", true),
            (&path, "latest:/mnt/bko-src", true),
            (&path, "latest", false),
            (ID, "latest:/mnt/bko-src", false),
            (&other, "latest", false),
            (&other, "latest~1", false),
            (ID, "3a91f0c3", false),
            (ID, &path, false),
            // Two words, neither of them known.
            ("latest", "latest~1", false),
            ("latest", "latest:/mnt/bko-src", false),
        ] {
            let want = if yes { Same::Yes } else { Same::No };
            assert_eq!(is(there, given, Some(ID)), want, "{there} {given}");
        }
        for (there, given) in [("latest", ID), ("latest", "latest"), (ID, "latest")] {
            let s = is(there, given, None);
            assert!(matches!(s, Same::Unknown(_)), "{there} {given}: {s:?}");
        }
    }
}
