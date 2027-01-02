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

/// Whether A and B, each as `named` gives them, are known to be two snapshots.
pub(crate) fn differ(a: &str, b: &str) -> bool {
    let ((a, a_path), (b, b_path)) = (parts(a), parts(b));
    let is_one = a.starts_with(b) || b.starts_with(a);
    a_path != b_path || is_id(a) && is_id(b) && !is_one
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
    let asks = |s: &Stage| {
        matches!(
            s,
            Stage::Plan | Stage::Status | Stage::Restore | Stage::Snapshots
        )
    };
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
    use std::os::unix::ffi::OsStringExt;

    const ID: &str = "3a91f0c27be845d1a6c2f9e07d4b8153c6e2a07f9d1b4c8e5f30a7b2d9c4e611";

    /// The archiver: its answer to every question, and the questions it got.
    struct Archiver {
        answer: Result<String, String>,
        questions: Rc<RefCell<Vec<String>>>,
    }

    impl Runner for Archiver {
        fn run(&self, prog: &str, _: &[&str]) -> Option<String> {
            panic!("{prog} was run")
        }

        fn run_archiver(
            &self,
            path: &str,
            _: &[&str],
            _: &[(String, String)],
            _: bool,
        ) -> Result<String, String> {
            panic!("{path} was run with no limit on its time")
        }

        fn ask_archiver(
            &self,
            path: &str,
            args: &[&str],
            env: &[(String, String)],
        ) -> Result<String, String> {
            // autorewritten
            let vars = env.iter().map(|(k, v)| format!("{k}={v} "));
            let question = vars.collect::<String>() + path + " " + &args.join(" ");
            self.questions.borrow_mut().push(question);
            self.answer.clone()
        }
    }

    /// A rescue system with four archivers and a password file.
    struct Host {
        tree: Tree,
        sys: Sys,
        questions: Rc<RefCell<Vec<String>>>,
    }

    impl Host {
        fn new(answer: Result<&str, &str>) -> Self {
            // autorewritten
            let tree = Tree::new("load-snapid");
            tree.file("/usr/sbin/rustic-bko", "")
                .file("/usr/sbin/restic-bko", "")
                .file("/opt/rustic/restic-0.18", "")
                .file("/opt/restic/rustic-0.9", "")
                // (Empty, as nothing here reads it.)
                .file("/k/pw", "");
            let questions = Rc::default();
            let archiver = Archiver {
                answer: owned(answer),
                questions: Rc::clone(&questions),
            };
            let sys = Sys::new(tree.root(), Box::new(archiver), true);
            Self {
                tree,
                sys,
                questions,
            }
        }

        /// One whose archiver says that every word is snapshot ID.
        fn knowing() -> Self {
            Self::new(Ok(&answer(ID)))
        }

        /// The questions since the last call.
        fn asked(&self) -> Vec<String> {
            self.questions.take()
        }
    }

    fn owned(r: Result<&str, &str>) -> Result<String, String> {
        r.map(Into::into).map_err(Into::into)
    }

    fn answer(id: &str) -> String {
        format!(r#"[{{"id": "{id}"}}]"#)
    }

    /// A run of the repository /srv/r with these ARGS, which may name another;
    /// '' is an empty one.
    fn opts(args: &str) -> Options {
        let all = format!("l.json --repo /srv/r {args}");
        let all: Vec<String> = all
            .split_whitespace()
            .map(|a| a.replace("''", ""))
            .collect();
        match parse_args(&all) {
            Ok(Parsed::Run(o)) => o,
            Ok(Parsed::Help) => panic!("{args}: help"),
            Err(e) => panic!("{args}: {e}"),
        }
    }

    /// The same with a password file, so that the environment isn't read.
    fn opts_pw(args: &str) -> Options {
        opts(&format!("--password-file /k/pw {args}"))
    }

    /// Hex digits only, however many, in either case.
    #[test]
    fn what_counts_as_an_id() {
        for id in ["3", "face", "3A91F0c2", ID, &format!("{ID}0")] {
            assert!(is_id(id), "{id}");
        }
        for word in [
            "", "latest", "latest~1", "3a91~1", "3a91 f0", "0x3a", "3a:/", "3é",
        ] {
            assert!(!is_id(word), "{word}");
        }
    }

    #[test]
    fn a_snapshot_and_its_path() {
        // autorewritten
        for (snap, want) in [
            ("", ("", "")),
            ("latest", ("latest", "")),
            ("latest:", ("latest", "")),
            ("latest:/", ("latest", "")),
            ("latest:/mnt/bko-src//", ("latest", "/mnt/bko-src")),
            ("3a91:/a:b/", ("3a91", "/a:b")),
            (":/mnt", ("", "/mnt")),
            (" latest: /x ", (" latest", " /x ")),
        ] {
            assert_eq!(parts(snap), want, "{snap}");
        }
    }

    /// Both archivers' answers, and what is none.
    #[test]
    fn the_one_snapshot_of_the_answer() {
        // autorewritten
        let one =
            format!(r#"{{"time": "t", "tree": "{ID}", "id": "{ID}", "short_id": "3a91f0c2"}}"#);
        let deep = |n: usize| "[".repeat(n) + &one + &"]".repeat(n);
        for out in [
            format!("[\n  {one}\n]\n\t"),
            format!(r#"[{{"group_key": {{}}, "snapshots": [{one}]}}]"#),
            // An empty group or list beside it, and other nestings.
            format!(r#"[{{"snapshots": []}}, {{"snapshots": [{one}]}}]"#),
            format!("[[], {one}]"),
            one.clone(),
            deep(200),
            // An object's own ID goes before its snapshots, if it is text.
            format!(r#"{{"id": "{ID}", "snapshots": {}}}"#, answer("x")),
            format!(r#"{{"id": 3, "snapshots": {one}}}"#),
        ] {
            assert_eq!(one_id(&out).as_deref(), Some(ID), "{out}");
        }
        let upper = ID.to_uppercase();
        assert_eq!(one_id(&answer(&upper)), Some(upper));

        for none in [
            String::new(),
            "null".into(),
            "[]".into(),
            r#"[{"group_key": {}, "snapshots": []}]"#.into(),
            // Two, even if they are the same or one of them has no whole ID.
            format!("[{one}, {one}]"),
            format!(r#"[{{"snapshots": [{one}]}}, {{"snapshots": [{one}]}}]"#),
            format!(r#"[{{"id": ""}}, {one}]"#),
            format!(r#"[{one}, {{"id": "x"}}]"#),
            // No whole ID: too short, too long, not hex, not text.
            answer(&ID[..8]),
            answer(&ID[..63]),
            answer(&format!("{ID}0")),
            answer(&format!("{ID} ")),
            answer(&format!("{}é", &ID[..63])),
            answer(&ID.replace('3', "x")),
            r#"[{"id": 3}]"#.into(),
            format!(r#"["{ID}"]"#),
            // No JSON, or nested too deeply.
            format!("[{one}"),
            format!("[{one}]\0"),
            deep(100_000),
        ] {
            assert_eq!(one_id(&none), None, "{none:.200}");
        }
    }

    /// The question, as the archiver's other runs name the repository; the
    /// snapshot's path isn't in it but stays in the answer, as given.
    #[test]
    fn what_the_archiver_is_asked() {
        // autorewritten
        let host = Host::knowing();
        let rustic = "/usr/sbin/rustic-bko -P /run/bko-holt/archiver-profile.toml \
            --repository /srv/r --password-file /k/pw --no-progress snapshots --json";
        let restic = "--repo /srv/r --password-file /k/pw snapshots --json";
        for (args, question, path) in [
            ("", format!("{rustic} latest"), ""),
            ("--json", format!("{rustic} latest"), ""),
            ("--snapshot --json", format!("{rustic} --json"), ""),
            ("--snapshot ''", format!("{rustic} "), ""),
            ("--snapshot latest:/", format!("{rustic} latest"), ":/"),
            ("--snapshot é:/x", format!("{rustic} é"), ":/x"),
            (
                "--snapshot latest:/a:b//",
                format!("{rustic} latest"),
                ":/a:b//",
            ),
            (
                "--archiver restic-bko",
                format!("/usr/sbin/restic-bko {restic} latest"),
                "",
            ),
            // Which archiver it is, its file's name says, not its directory's.
            (
                "--archiver /opt/rustic/restic-0.18",
                format!("/opt/rustic/restic-0.18 {restic} latest"),
                "",
            ),
            (
                "--archiver /opt/restic/rustic-0.9",
                rustic.replace("/usr/sbin/rustic-bko", "/opt/restic/rustic-0.9") + " latest",
                "",
            ),
            (
                "--archiver-threads 2",
                format!("BKO_ARCHIVER_THREADS=2 GOMAXPROCS=2 RAYON_NUM_THREADS=2 {rustic} latest"),
                "",
            ),
        ] {
            let id = named(&opts_pw(args), &host.sys);
            assert_eq!(id, Ok(format!("{ID}{path}")), "{args}");
            assert_eq!(host.asked(), [question], "{args}");
        }
        assert_eq!(host.sys.warnings(), [""; 0]);
    }

    /// Once a run, for every copy of its options, also when that failed.
    #[test]
    fn asked_once_a_run() {
        // autorewritten
        let failed = "it failed";
        for (host, want, compared) in [
            (Host::knowing(), Ok(ID), Same::Yes),
            (
                Host::new(Err(failed)),
                Err(failed),
                Same::Unknown(failed.into()),
            ),
        ] {
            let run = opts_pw("");
            let (copy, other) = (run.clone(), run.clone());
            for o in [&run, &copy, &other, &run] {
                assert_eq!(named(o, &host.sys), owned(want));
            }
            assert_eq!(same(ID, &copy, &host.sys), compared);
            assert_eq!(host.asked().len(), 1, "{want:?}");
            // Another run asks anew.
            assert_eq!(named(&opts_pw(""), &host.sys), owned(want));
            assert_eq!(host.asked().len(), 1, "{want:?}");
        }
    }

    /// Its error, without the repository's password, or that its answer was
    /// none.
    #[test]
    fn why_the_archiver_gave_no_id() {
        // autorewritten
        let failed = "rustic-bko exited 1: rest:https://u:REDACTED@h/r: refused";
        for secret in ["hunter2", "hunt/er2"] {
            let host = Host::new(Err(&failed.replace("REDACTED", secret)));
            assert_eq!(named(&opts_pw(""), &host.sys), Err(failed.into()));
        }
        let host = Host::new(Ok(""));
        for (archiver, exe) in [
            ("restic-bko", "/usr/sbin/restic-bko"),
            ("/opt/rustic/restic-0.18", "/opt/rustic/restic-0.18"),
        ] {
            let why = format!("{exe} gave no answer bko-holt can read");
            let o = opts_pw(&format!("--archiver {archiver}"));
            assert_eq!(named(&o, &host.sys), Err(why));
        }
    }

    /// Not asked: for an ID, or in a run that copies nothing.
    #[test]
    fn when_the_archiver_is_not_asked() {
        // autorewritten
        let host = Host::knowing();
        for snap in ["3a91f0c2", "3A91F0C2:/x/", ID] {
            // (Nor is a password missed.)
            let o = opts(&format!("--snapshot {snap}"));
            assert_eq!(named(&o, &host.sys), Ok(snap.into()));
            assert_eq!(host.asked(), [""; 0], "{snap}");
        }
        for (run, asks) in [
            ("--only plan", true),
            ("--only status", true),
            ("--only partition", false),
            ("--only assemble", false),
            ("--only open", false),
            ("--only format", false),
            ("--only mount --commit", false),
            ("--only restore", true),
            ("--only boot", false),
            ("--only close", false),
            ("--through mount --commit", false),
            ("--through restore --commit", true),
            ("--through close --commit", true),
        ] {
            let want = if asks {
                Ok(ID)
            } else {
                Err("this run copies nothing")
            };
            let o = opts_pw(run);
            assert_eq!(named(&o, &host.sys), owned(want), "{run}");
            assert_eq!(host.asked().len(), usize::from(asks), "{run}");
            // "Copies nothing" isn't kept as the archiver's answer.
            assert_eq!(o.snapshot_id.get().is_some(), asks, "{run}");
        }
    }

    /// Why nothing can be asked: the first reason, where there are several.
    #[test]
    fn the_first_reason_is_given() {
        // autorewritten
        let host = Host::knowing();
        let no_repo = "no repository to ask, or no password for it";
        let hidden = "the repository's address here has REDACTED for its password";
        let recorded = Some("sftp://u:REDACTED@nas/r");
        let sftp = Some("sftp:m@nas:/r");
        // Each row has the reasons of those below it too; the one without a
        // repository, those that aren't the repository's.
        for (repo, args, why) in [
            (None, "", no_repo),
            (recorded, "--json", no_repo),
            (recorded, "", hidden),
            (
                sftp,
                "",
                "the archiver would ask for the password: give --password-file",
            ),
            (
                sftp,
                "--password-file /k/pw",
                "its ssh might ask for a password",
            ),
            (
                Some("/srv/r"),
                "--password-file /k/pw",
                "/none/restic isn't installed here",
            ),
        ] {
            let mut o = opts(&format!("--archiver /none/restic {args}"));
            o.repo = repo.map(Into::into);
            let id = ask("latest", &o, &host.sys, &|_| None);
            assert_eq!(id, Err(why.into()), "{repo:?} {args}");
        }
        assert_eq!(host.asked(), [""; 0]);

        for (args, want) in [
            ("--archiver rustic", Err("rustic isn't installed here")),
            // rustic-bko has its sftp without ssh's questions.
            ("--repo sftp:m@nas:/r", Ok(ID)),
            ("--archiver restic-bko --repo /srv/sftp:r", Ok(ID)),
            ("--archiver restic-bko --repo SFTP:m@nas:/r", Ok(ID)),
            ("--repo rest:https://u:pw@h/r", Ok(ID)),
            ("--repo rest:https://u:pw@h/r --json", Err(no_repo)),
            // A run that writes has the address from its own command line.
            (
                "--repo rest:https://u:REDACTED@h/r --through close",
                Err(hidden),
            ),
            (
                "--repo rest:https://u:REDACTED@h/r --through close --commit",
                Ok(ID),
            ),
        ] {
            assert_eq!(named(&opts_pw(args), &host.sys), owned(want), "{args}");
            assert_eq!(host.asked().len(), usize::from(want.is_ok()), "{args}");
        }
    }

    /// Not asked where the question would cost the copy its password: one the
    /// archiver would ask for itself, or has from a pipe.  Whatever the run: a
    /// plan too.
    #[test]
    fn the_password_is_the_copys() {
        // autorewritten
        let host = Host::knowing();
        // Neither a directory nor a device is a regular file, as a pipe is
        // none.
        host.tree
            .dir("/dev/fd/63")
            .symlink("/k/null", "/dev/null")
            .symlink("/k/link", "pw");
        // The tree's /k/pw as seen from the working directory.
        let up = std::env::current_dir().unwrap().components().count() - 1;
        let pw = std::fs::canonicalize(host.tree.p("/k/pw")).unwrap();
        let relative = "../".repeat(up) + &pw.to_str().unwrap()[1..];
        let relative = format!("--password-file {relative}");
        let typed =
            || Err("the archiver would ask for the password: give --password-file".to_string());
        let pipe = |of: &str| {
            Err(format!(
                "{of} isn't a regular file (a pipe is read only once)"
            ))
        };
        // OWN is the archiver's own variable, OTHER the other archiver's; ? is
        // a byte that isn't UTF-8.
        for (args, vars, want) in [
            ("", &[][..], typed()),
            ("", &["OWN=?"], Ok(())),
            ("", &["OWN_COMMAND=cat /k/pw"], Ok(())),
            ("", &["OWN_FILE=/k/pw"], Ok(())),
            ("", &["OWN_FILE=/k/?"], pipe("OWN_FILE /k/\u{fffd}")),
            ("", &["OWN=", "OWN_COMMAND=", "OWN_FILE="], typed()),
            ("", &["OWN=pw", "OWN_FILE="], Ok(())),
            (
                "",
                &["OTHER=pw", "OTHER_COMMAND=cat /k/pw", "OTHER_FILE=/k/pw"],
                typed(),
            ),
            // The file goes before the others, and --password-file before all.
            (
                "",
                &["OWN=pw", "OWN_COMMAND=cat /k/pw", "OWN_FILE=/dev/fd/63"],
                pipe("OWN_FILE /dev/fd/63"),
            ),
            ("--password-file /k/pw", &["OWN_FILE=/dev/fd/63"], Ok(())),
            (
                "--password-file /dev/fd/63",
                &["OWN=pw", "OWN_FILE=/k/pw"],
                pipe("--password-file /dev/fd/63"),
            ),
            (
                "--password-file /k/null",
                &[],
                pipe("--password-file /k/null"),
            ),
            (
                "--password-file /k/none",
                &[],
                pipe("--password-file /k/none"),
            ),
            (
                "--password-file /k/pw/x",
                &[],
                pipe("--password-file /k/pw/x"),
            ),
            ("--password-file /k/link", &[], Ok(())),
            ("--password-file -", &[], pipe("--password-file -")),
            ("--password-file ''", &[], pipe("--password-file ")),
            (&relative, &[], Ok(())),
            // (It's there from the tree's root, not from here.)
            (
                "--password-file ./k/pw",
                &[],
                pipe("--password-file ./k/pw"),
            ),
        ] {
            for (archiver, own, other) in [
                ("rustic-bko", "RUSTIC_PASSWORD", "RESTIC_PASSWORD"),
                ("restic-bko", "RESTIC_PASSWORD", "RUSTIC_PASSWORD"),
                (
                    "/opt/rustic/restic-0.18",
                    "RESTIC_PASSWORD",
                    "RUSTIC_PASSWORD",
                ),
            ] {
                let real = |text: &str| text.replace("OWN", own).replace("OTHER", other);
                let var = |name: &str| {
                    let mut pairs = vars.iter().filter_map(|v| v.split_once('='));
                    let (_, value) = pairs.find(|(k, _)| real(k) == name)?;
                    let bytes = value.bytes().map(|b| if b == b'?' { 0xff } else { b });
                    Some(OsString::from_vec(bytes.collect()))
                };
                let want = want.clone().map_err(|why| real(&why));
                for run in ["--only status", "--through close --commit"] {
                    let row = format!("--archiver {archiver} {args} {run}");
                    let o = opts(&row);
                    assert_eq!(password_again(&o, &host.sys, &var), want, "{row} {vars:?}");
                    let id = ask("latest", &o, &host.sys, &var);
                    assert_eq!(id, want.clone().map(|()| ID.into()), "{row} {vars:?}");
                    let asked = host.asked().len();
                    assert_eq!(asked, usize::from(want.is_ok()), "{row} {vars:?}");
                }
            }
        }
    }

    /// The same ID, or one the start of the other, with the same path; a
    /// word by the ID it has now, asked for only where that decides.
    #[test]
    fn whose_copy_is_on_the_disks() {
        // autorewritten
        let host = Host::knowing();
        let other = ID.replace("3a91", "b70d");
        let last_digit = format!("{}2", &ID[..63]);
        let whole = format!("{ID}:/");
        let sub = format!("{ID}:/mnt/bko-src");
        let unnamed =
            || Same::Unknown("the archiver didn't say which it was as that copy began".into());
        for (there, given, want, asks) in [
            (ID, ID, Same::Yes, false),
            (ID, "3a91f0c2", Same::Yes, false),
            ("3a91f0c2", ID, Same::Yes, false),
            (ID, "3a91f0c3", Same::No, false),
            (ID, "3A91F0C2", Same::No, false),
            (ID, "f0c27be8", Same::No, false),
            (ID, &last_digit, Same::No, false),
            (ID, &whole, Same::Yes, false),
            (&whole, ID, Same::Yes, false),
            (&sub, "3a91f0c2:/mnt/bko-src/", Same::Yes, false),
            (ID, &sub, Same::No, false),
            (&sub, "3a91f0c2:/MNT/bko-src", Same::No, false),
            (ID, "latest", Same::Yes, true),
            ("3a91f0c2", "latest", Same::Yes, true),
            (&sub, "latest:/mnt/bko-src", Same::Yes, true),
            ("3A91F0C2", "latest", Same::No, true),
            ("f0c27be8", "latest", Same::No, true),
            (&other, "latest", Same::No, true),
            (&last_digit, "latest~1", Same::No, true),
            // With another path it's another, whatever its ID.
            (&sub, "latest", Same::No, false),
            (ID, "latest:/mnt/bko-src", Same::No, false),
            // The marks name a word: what it was then, nobody knows now.
            ("latest", ID, unnamed(), false),
            ("latest", "latest", unnamed(), false),
            ("latest:/x", "latest:/x/", unnamed(), false),
            ("latest", "latest~1", Same::No, false),
            ("latest", "LATEST", Same::No, false),
            ("latest", "latest:/mnt/bko-src", Same::No, false),
        ] {
            let o = opts_pw(&format!("--snapshot {given}"));
            assert_eq!(same(there, &o, &host.sys), want, "{there} {given}");
            assert_eq!(host.asked().len(), usize::from(asks), "{there} {given}");
        }

        // The archiver doesn't say, or isn't asked.
        let failing = Host::new(Err("it failed"));
        let unknown = |why: &str| Same::Unknown(why.into());
        for (args, want) in [
            ("", unknown("it failed")),
            ("--snapshot latest:/x", Same::No),
            ("--only mount", unknown("this run copies nothing")),
            ("--only mount --snapshot 3a91f0c2", Same::Yes),
        ] {
            assert_eq!(same(ID, &opts_pw(args), &failing.sys), want, "{args}");
        }
    }
}
