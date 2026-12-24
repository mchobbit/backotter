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
use std::io::IsTerminal;
use std::rc::Rc;

/// The archiver's answer: the ID --snapshot's word has, or why it gave none.
/// Asked for at most once a run, whose `Options` share it.
pub(crate) type Asked = Rc<OnceCell<Result<String, String>>>;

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
/// the same ID or one the start of the other.
pub(crate) fn same(there: &str, opts: &Options, sys: &Sys) -> Same {
    let ((a, a_path), (b, b_path)) = (parts(there), parts(&opts.snapshot));
    if a_path != b_path || !(is_id(a) || is_id(b) || a == b) {
        return Same::No;
    }
    if !is_id(a) {
        return Same::Unknown("the archiver didn't say which it was as that copy began".into());
    }
    match id_now(opts, sys) {
        Ok(b) if a.starts_with(&b) || b.starts_with(a) => Same::Yes,
        Ok(_) => Same::No,
        Err(why) => Same::Unknown(why),
    }
}

/// OPTS's snapshot by its ID, with the path given, or why it isn't known.
pub(crate) fn named(opts: &Options, sys: &Sys) -> Result<String, String> {
    let path = opts.snapshot.find(':').map_or("", |i| &opts.snapshot[i..]);
    id_now(opts, sys).map(|id| id + path)
}

/// The ID OPTS's snapshot has now: the one given, or the archiver's answer.
fn id_now(opts: &Options, sys: &Sys) -> Result<String, String> {
    let (word, _) = parts(&opts.snapshot);
    if is_id(word) {
        return Ok(word.to_string());
    }
    // Every run reads status's rows, `--only mount` too.
    let minds = |s: &Stage| matches!(s, Stage::Plan | Stage::Status | Stage::Restore);
    if !opts.stages().iter().any(minds) {
        return Err("this run copies nothing".into());
    }
    opts.snapshot_id
        .get_or_init(|| ask(word, opts, sys, std::io::stdin().is_terminal()))
        .clone()
}

/// Asks the archiver which snapshot WORD is.  TTY: whether standard input is
/// a terminal, where a password can be typed twice.
fn ask(word: &str, opts: &Options, sys: &Sys, tty: bool) -> Result<String, String> {
    let repo = opts.repo.as_deref().filter(|_| rawlist::may_list(opts));
    let repo = repo.ok_or("no repository to ask, or no password for it")?;
    let asks = rawlist::asks(opts);
    if asks && !opts.commit {
        return Err("the archiver would ask for the password: give --password-file".into());
    }
    if let Some(why) = rawlist::hidden(opts, repo) {
        return Err(why.into());
    }
    // A pipe gives the password once (`--password-file <(...)`, or restic-bko's
    // standard input), and the copy needs it.
    if asks && !tty {
        return Err("a password from standard input can be read only once".into());
    }
    if let Some(f) = &opts.password_file {
        let at = if f.starts_with('/') {
            sys.p(f)
        } else {
            f.into()
        };
        if std::fs::metadata(at).is_ok_and(|m| !m.is_file()) {
            return Err(format!("--password-file {f} can be read only once"));
        }
    }
    let exe = plan::find(sys, &opts.archiver)
        .ok_or_else(|| format!("{} isn't installed here", opts.archiver))?;
    let mut a = rawlist::repo_args(opts, repo);
    if !super::rawvol::is_restic(&opts.archiver) {
        a.push("--no-progress".into());
    }
    a.extend(["snapshots", "--json", word].map(String::from));
    let args: Vec<&str> = a.iter().map(String::as_str).collect();
    if asks {
        eprintln!(
            "bko-holt load: {} needs the password to say which snapshot {word} is, and once more if it restores it",
            opts.archiver
        );
    }
    let out = sys
        .run_archiver(&exe, &args, &rawlist::repo_env(opts, repo), asks)
        .map_err(|e| plan::text_repo_redacted(&e).into_owned())?;
    one_id(&out).ok_or_else(|| format!("{exe} gave no answer bko-holt can read"))
}

/// The ID of the one snapshot in OUT, the archiver's `snapshots --json`: a
/// list of them (restic's), or of groups with one each (rustic's).
fn one_id(out: &str) -> Option<String> {
    fn find(v: &Value, ids: &mut Vec<String>) {
        if let Some(a) = v.as_array() {
            a.iter().for_each(|x| find(x, ids));
        } else if let Some(id) = v.get_str("id") {
            ids.push(id.to_string());
        } else if let Some(s) = v.get("snapshots") {
            find(s, ids);
        }
    }
    let mut ids = Vec::new();
    find(&crate::json::parse(out).ok()?, &mut ids);
    let one = ids.pop().filter(|_| ids.is_empty())?;
    (is_id(&one) && one.len() == 64).then_some(one)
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
        std::fs::create_dir_all(t.p("/dev/fd/63")).unwrap();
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

    /// Not asked: for an ID, in a run that copies nothing, or where that
    /// would prompt for the password with nothing written, or use up a
    /// password that can be read only once.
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
        let asks = "the archiver would ask for the password: give --password-file";
        let (q, named) = asked(&["--only", "status"], Ok(&one));
        assert_eq!((q, named), (vec![], Err(asks.to_string())));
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
        let once = "--password-file /dev/fd/63 can be read only once";
        let a = [
            "--password-file",
            "/dev/fd/63",
            "--through",
            "close",
            "--commit",
        ];
        assert_eq!(asked(&a, Ok(&one)), (vec![], Err(once.to_string())));
        // A run that copies asks at a terminal, as its copy will; a password
        // piped in (the tests' standard input is no terminal) is the copy's.
        let a = ["--repo", "/srv/r", "--through", "close", "--commit"];
        let t = Tree::new("load-snapid-tty");
        t.file("/usr/sbin/rustic-bko", "");
        let log = Rc::default();
        let says = Says(Ok(one), Rc::clone(&log));
        let s = Sys::new(t.root(), Box::new(says), true);
        let once = Err("a password from standard input can be read only once".to_string());
        assert_eq!(ask("latest", &opts(&a), &s, false), once);
        assert!(log.borrow().is_empty());
        assert_eq!(ask("latest", &opts(&a), &s, true), Ok(ID.to_string()));
        assert!(matches!(&log.borrow()[..], [(_, true)]));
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
