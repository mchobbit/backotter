//! The raw images of the backup, looked for before anything is written
//! (docs/design/layload.md, "Raw images").
//!
//! A raw volume or raw partition comes back from one image of its own in the
//! snapshot, which the restore stage asks for long after the disks are
//! erased.  So with --repo the plan's checks, and a writing run's, list the
//! snapshot's `/.bko-holt` (the backup tool's own directory: the images and
//! a few small files) once, with the archiver's `ls` of that directory
//! alone, however many images there are and however big the rest of the
//! tree: an image that isn't there, or is of another size, is a plan
//! problem.  The listing also says which image has a SHA-256 beside it
//! (`IMAGE.sha256`), which the restore stage then checks it by
//! (load/rawvol.rs).

use super::codes::{Note, NoteCode, Notes, Problem, ProblemCode};
use super::layout::Layout;
use super::{Options, Stage};
use crate::json::Value;
use crate::sys::Sys;
use std::cell::OnceCell;
use std::collections::BTreeMap;

/// What the snapshot holds under `/.bko-holt`: each regular file's path and
/// its size, where the archiver's listing gives one (other nodes: no file).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Listing(BTreeMap<String, Option<u64>>);

/// The sidecar of IMAGE, if whoever made the image made one: its SHA-256 as
/// sha256sum prints it.
pub(crate) fn sidecar(image: &str) -> String {
    format!("{image}.sha256")
}

impl Listing {
    pub(crate) fn holds(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }

    /// The archiver's `ls` output (`ls_argv`): rustic's one JSON array, of
    /// objects (--long: `path`, relative to the directory listed, `type`,
    /// `size`) or of bare paths; restic's JSON lines, with absolute paths,
    /// the first the snapshot's.  None when any of it can't be read.
    fn parse(out: &str) -> Option<Self> {
        // autorewritten
        let nodes: Vec<Value> = if out.trim_start().starts_with('[') {
            crate::json::parse(out).ok()?.as_array()?.clone()
        } else {
            out.lines()
                .filter(|line| !line.trim().is_empty())
                .map(|line| crate::json::parse(line).ok())
                .collect::<Option<_>>()?
        };
        let mut files = BTreeMap::new();
        for (path, size) in nodes.iter().filter_map(listed_file) {
            let full = if path.starts_with('/') {
                path.to_string()
            } else {
                format!("{}/{path}", crate::luksfetch::BKO_DIR)
            };
            files.insert(full, size);
        }
        Some(Self(files))
    }
}

/// The path and the size of NODE, one entry of the archiver's listing, when
/// it is a file.  A bare path doesn't say what it is of: it counts as one.
fn listed_file(node: &Value) -> Option<(&str, Option<u64>)> {
    if let Some(bare) = node.as_str() {
        return Some((bare, None));
    }
    // (restic's snapshot line has no path.)
    if node.get_str("type") != Some("file") {
        return None;
    }
    Some((node.get_str("path")?, node.get_u64("size")))
}

/// What names REPO to OPTS's archiver, and the variables that go with it
/// (`crate::repofile::args`): an sftp repository's, `opendal:sftp` for
/// rustic-bko (`crate::sftp`), and --repo-file's, which is in the variables
/// alone.
fn repo_words(opts: &Options, repo: &str) -> (Vec<String>, Vec<(String, String)>) {
    // autorewritten
    let flag = if super::rawvol::is_restic(&opts.archiver) {
        "--repo"
    } else {
        "--repository"
    };
    crate::repofile::args(
        &opts.archiver,
        flag,
        repo,
        opts.repo_file.as_deref(),
        opts.ssh_key.as_deref(),
    )
}

/// The archiver's arguments before its command's: its repository, REPO.
pub(crate) fn repo_args(opts: &Options, repo: &str) -> Vec<String> {
    // rustic-bko's empty profile first (archprofile.rs).
    let mut args = super::archprofile::args(&opts.archiver);
    args.extend(repo_words(opts, repo).0);
    if let Some(file) = &opts.password_file {
        args.extend(["--password-file".to_string(), file.clone()]);
    }
    args
}

/// The variables it runs with then: an sftp repository's, --repo-file's,
/// and the thread cap, as the restore's (archcap.rs).
pub(crate) fn repo_env(opts: &Options, repo: &str) -> Vec<(String, String)> {
    let mut env = repo_words(opts, repo).1;
    env.extend(super::archcap::env(opts.archiver_threads));
    env
}

/// The archiver's listing of `/.bko-holt` in the snapshot, as JSON with
/// sizes (with LONG, which restic does without): its arguments.
fn ls_argv(opts: &Options, repo: &str, long: bool) -> Vec<String> {
    // autorewritten
    let dir = crate::luksfetch::BKO_DIR;
    let mut argv = repo_args(opts, repo);
    let mut add = |words: &[&str]| argv.extend(words.iter().map(ToString::to_string));
    if super::rawvol::is_restic(&opts.archiver) {
        add(&["ls", "--json", "--recursive", &opts.snapshot, dir]);
    } else {
        add(&["--no-progress", "ls", "--json"]);
        if long {
            add(&["--long"]);
        }
        let tree = super::rawvol::snapshot_path(&opts.snapshot, dir);
        add(&["--recursive", &tree]);
    }
    argv
}

/// An image the restore stage will ask for.
struct Image {
    /// Its path in the snapshot.
    path: String,
    /// The exact size it must have.
    bytes: Option<u64>,
    /// What it is the image of, for a message.
    of: String,
    /// A raw volume's `VG/LV`, as --accept-empty names it.
    lv: Option<String>,
    /// Whether load makes something on that raw volume: a missing image is
    /// `raw_stack_problems`' to refuse then, as --accept-empty is no answer.
    under_made: bool,
    /// Where fstab mounts a raw volume, which --accept-empty leaves in it.
    mount: Option<String>,
}

/// Every image LAYOUT's restore stage will ask for: the raw volumes', then
/// the raw partitions'.
fn images(layout: &Layout) -> Vec<Image> {
    // autorewritten
    let volumes = layout
        .arr(&["storage", "dm_devices"])
        .iter()
        .filter_map(|dm| volume_image(layout, dm));
    let partitions = crate::rawpart::of_layout(&layout.v)
        .into_iter()
        // (An empty one has no image.)
        .filter(|(_, _, raw)| raw.get_bool("empty") != Some(true))
        .map(|(name, _, raw)| Image {
            path: raw.get_str("image").unwrap_or_default().to_string(),
            bytes: raw.get_u64("size_bytes"),
            of: format!("raw partition {name}"),
            lv: None,
            under_made: false,
            mount: None,
        });
    volumes.chain(partitions).collect()
}

/// The image of DM, one of LAYOUT's device-mapper devices, when it is a raw
/// volume.
fn volume_image(layout: &Layout, dm: &Value) -> Option<Image> {
    // autorewritten
    let raw = dm.get("raw_volume").filter(|raw| !raw.is_null())?;
    let name = dm.get_str("name");
    let lv = super::rawvol::raw_lv(dm);
    // The first fstab entry of the device decides, and swap's names no
    // directory.
    let mount = layout
        .arr(&["storage", "fstab"])
        .iter()
        .find(|entry| name.is_some() && entry.get_str("resolves_to") == name)
        .and_then(|entry| entry.get_str("file"))
        .filter(|file| file.starts_with('/'));
    Some(Image {
        path: raw.get_str("image").unwrap_or_default().to_string(),
        bytes: dm.get_u64("size_bytes"),
        of: format!("raw volume {}", lv.as_deref().unwrap_or("?/?")),
        under_made: lv.is_some() && name.is_some_and(|name| layout.under_made(name)),
        lv,
        mount: mount.map(str::to_string),
    })
}

/// Whether this run, or the run this plan is for, reads the images yet: not
/// one of the stages after restore alone.
pub(super) fn before_restore(opts: &Options) -> bool {
    opts.stages()
        .into_iter()
        .any(|stage| stage == Stage::Plan || (stage.writes() && stage <= Stage::Restore))
}

/// The archiver's own ways to a password, beside --password-file.
const PASSWORD_VARS: [&str; 6] = [
    "RUSTIC_PASSWORD",
    "RUSTIC_PASSWORD_FILE",
    "RUSTIC_PASSWORD_COMMAND",
    "RESTIC_PASSWORD",
    "RESTIC_PASSWORD_FILE",
    "RESTIC_PASSWORD_COMMAND",
];

/// Whether the archiver would ask for the password: nothing gives it.
pub(crate) fn asks_password(opts: &Options) -> bool {
    let set = |name: &&str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    opts.password_file.is_none() && !PASSWORD_VARS.iter().any(set)
}

/// Whether OPTS's run may list at all: under --json not without a password
/// file, nor a repository with its password in its URL (`password_needed`
/// and `repo_has_password` are its problems then).
pub(crate) fn may_list(opts: &Options) -> bool {
    if !opts.json {
        return true;
    }
    let repo = opts.repo.as_deref();
    opts.password_file.is_some() && !repo.is_some_and(super::plan::repo_has_password)
}

/// Why a plan with OPTS asks the archiver nothing of REPO, where that has
/// `REDACTED` for its password: report-bug plans a run by its record, and
/// the server would get a wrong password.  A run that writes has REPO from
/// its own command line.
pub(crate) fn hidden(opts: &Options, repo: &str) -> Option<&'static str> {
    (!opts.commit && crate::redact::address::is_hidden(repo))
        .then_some("the repository's address here has REDACTED for its password")
}

/// The listing, or why the archiver didn't give one; listed once for CELL.
pub(crate) type Listed = OnceCell<Result<Listing, String>>;

/// What the plan's checks say of the images (PROBLEMS, NOTES), and the
/// snapshot's listing for the restore stage's commands: None when there is
/// nothing to look for, or nothing to look with (CELL: `may_list`).  EXE is
/// the archiver's path, once the checks have found it to be `BackOtter`'s.
/// A plan that would have the archiver ask for the password says the images
/// weren't looked for instead, with a CELL or without (--json, whose
/// document and its text then say so as the text plan does; where the text
/// plan lists but --json may not, they still differ: `may_list`); a run
/// that writes asks, as its restore stage would.  A text plan whose address
/// has its password `hidden` says the same, and doesn't ask.
pub(crate) fn check(
    sys: &Sys,
    layout: &Layout,
    opts: &Options,
    exe: Option<&str>,
    cell: Option<&Listed>,
    problems: &mut Vec<Problem>,
    notes: &mut Notes,
) -> Option<Listing> {
    // autoreviewed: original kept
    let repo = opts.repo.as_deref()?;
    let want = images(layout);
    if want.is_empty()
        || !before_restore(opts)
        || crate::other::Family::of_layout(&layout.v).is_some()
    {
        return None;
    }
    let exe = exe?;
    let asks = asks_password(opts);
    let unlooked = |why: &str| {
        Note::new(
            NoteCode::RawImagesUnchecked,
            format!(
                "the {} raw images this layout needs weren't looked for in the backup, as {why}; a run with --commit looks before it writes",
                want.len()
            ),
        )
    };
    if asks && !opts.commit {
        notes.push(unlooked(
            "the archiver would ask for the password (give --password-file)",
        ));
        return None;
    }
    let cell = cell?;
    if let Some(why) = hidden(opts, repo) {
        notes.push(unlooked(why));
        return None;
    }
    let listed = cell.get_or_init(|| {
        let env = repo_env(opts, repo);
        let run = |long: bool| {
            let a = ls_argv(opts, repo, long);
            let args: Vec<&str> = a.iter().map(String::as_str).collect();
            sys.run_archiver(exe, &args, &env, asks)
        };
        // rustic before 0.12 refuses --long with --json (a usage error,
        // exit 2): the names alone then, without sizes.
        let out = run(true).or_else(|e| {
            if e.contains(" exited 2") && !super::rawvol::is_restic(&opts.archiver) {
                run(false)
            } else {
                Err(e)
            }
        });
        // A backup without the directory (one made by hand): it has none of
        // the images, and each volume is a problem of its own.
        let out = match out {
            Err(e)
                if e.trim_end()
                    .ends_with("Node `.bko-holt` not found in tree.") =>
            {
                return Ok(Listing::default());
            }
            out => out?,
        };
        Listing::parse(&out).ok_or_else(|| "its listing isn't one bko-holt can read".into())
    });
    let dir = crate::luksfetch::BKO_DIR;
    let snap = &opts.snapshot;
    let problem = |path: Option<&str>, why: &str, text: String| {
        Problem::new(ProblemCode::RawImageMissing, text)
            .with("path", path.map_or(Value::Null, Value::from))
            .with("why", why)
    };
    let l = match listed {
        Ok(l) => l,
        Err(e) => {
            let e = super::plan::text_repo_redacted(e);
            problems.push(problem(None, "unlisted", format!(
                "the raw images in the backup couldn't be checked: listing {dir} of snapshot {snap} failed ({e}): a backup without that directory has none of the {} raw images this layout needs, and the restore would fail with the disks already erased",
                want.len()
            )));
            return None;
        }
    };
    let none = want.iter().all(|w| !l.holds(&w.path));
    // Without the volumes whose image isn't there and that --accept-empty
    // names, which come back empty (load/rawvol.rs `unstored`), or that load
    // makes something on, which are refused there (`raw_stack_problems`).
    let want_len = want.len();
    let want: Vec<Image> = want
        .into_iter()
        .filter(|w| {
            let empty = |f| opts.accept_empty.contains(f);
            l.holds(&w.path) || !(w.under_made || w.lv.as_ref().is_some_and(empty))
        })
        .collect();
    if none && !want.is_empty() && want.iter().all(|w| w.lv.is_none()) {
        problems.push(problem(None, "missing", format!(
            "snapshot {snap} holds none of the {want_len} raw images this layout needs ({} for {}, say): it isn't the backup this dump goes with, or the backup was made without them; nothing else gives those volumes back",
            want[0].path,
            want[0].of
        )));
        return Some(l.clone());
    }
    for w in &want {
        match (l.0.get(&w.path), w.bytes, &w.lv) {
            // One problem a volume, however many: each is its own answer.
            (None, _, Some(lv)) => {
                let how = if none {
                    format!("which holds none of the {want_len} raw images this layout needs: it isn't the backup this dump goes with, or the backup was made without them; nothing else gives its content back: choose another snapshot")
                } else {
                    "and nothing else gives its content back: back up again with it (the dump's storage.backup_sources lists it)".to_string()
                };
                problems.push(
                    problem(Some(&w.path), "missing", format!(
                        "{}: its raw image {} isn't in snapshot {snap}, {how}, or give --accept-empty {lv} if it may come back empty",
                        w.of, w.path
                    ))
                    .with("lv", lv.as_str())
                    .with("mount", w.mount.as_deref().map_or(Value::Null, Value::from)),
                );
            }
            (None, _, None) => problems.push(problem(Some(&w.path), "missing", format!(
                "{}: its raw image {} isn't in snapshot {snap}, and nothing else gives its content back: back up again with it (the dump's storage.backup_sources lists it)",
                w.of, w.path
            ))),
            (Some(Some(have)), Some(need), _) if *have != need => problems.push(
                problem(Some(&w.path), "size", format!(
                    "{}: its raw image {} in snapshot {snap} is {have} bytes, not the {need} this plan needs: it isn't the one the dump goes with, or the plan changed its size",
                    w.of, w.path
                ))
                .with("have_bytes", *have)
                .with("need_bytes", need),
            ),
            _ => {}
        }
    }
    Some(l.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    const EXE: &str = "/usr/bin/bko-archiver";

    /// One run of the archiver: its words, its variables, and whether it may
    /// ask for the password.
    #[derive(Debug, Clone, PartialEq)]
    struct Run {
        words: String,
        env: Vec<(String, String)>,
        asks: bool,
    }

    /// An archiver that gives ANSWERS, one a run, and no more than those.
    struct Archiver {
        answers: RefCell<std::vec::IntoIter<Result<String, String>>>,
        runs: Rc<RefCell<Vec<Run>>>,
    }

    impl crate::sys::Runner for Archiver {
        fn run(&self, prog: &str, _: &[&str]) -> Option<String> {
            panic!("{prog} was run")
        }
        fn run_archiver(
            &self,
            path: &str,
            args: &[&str],
            env: &[(String, String)],
            asks: bool,
        ) -> Result<String, String> {
            // autorewritten
            assert_eq!(path, EXE);
            self.runs.borrow_mut().push(Run {
                words: args.join(" "),
                env: env.to_vec(),
                asks,
            });
            let answer = self.answers.borrow_mut().next();
            answer.expect("the archiver was run once too often")
        }
    }

    /// What `check` said, and how it ran the archiver.
    struct Said {
        /// Each problem as the JSON plan has it.
        problems: Vec<String>,
        notes: Vec<String>,
        listing: Option<Listing>,
        runs: Vec<Run>,
    }

    impl Said {
        fn nothing(&self) -> bool {
            self.problems.is_empty()
                && self.notes.is_empty()
                && self.listing.is_none()
                && self.runs.is_empty()
        }
    }

    fn check_with(
        layout: &Layout,
        opts: &Options,
        exe: Option<&str>,
        cell: Option<&Listed>,
        answers: &[Result<&str, &str>],
    ) -> Said {
        // autorewritten
        let answers: Vec<Result<String, String>> = answers
            .iter()
            .map(|a| a.map(str::to_string).map_err(str::to_string))
            .collect();
        let runs = Rc::new(RefCell::new(Vec::new()));
        let archiver = Archiver {
            answers: RefCell::new(answers.into_iter()),
            runs: runs.clone(),
        };
        let sys = Sys::new("/nonexistent", Box::new(archiver), true);
        let (mut problems, mut notes) = (Vec::new(), Notes::new());
        let listing = check(&sys, layout, opts, exe, cell, &mut problems, &mut notes);
        let runs = runs.borrow().clone();
        Said {
            problems: problems.iter().map(|p| p.to_json().compact()).collect(),
            notes: notes.0.iter().map(|n| n.to_json().compact()).collect(),
            listing,
            runs,
        }
    }

    /// `check` with an archiver and a cell of its own.
    fn checked(layout: &Layout, opts: &Options, answers: &[Result<&str, &str>]) -> Said {
        check_with(layout, opts, Some(EXE), Some(&Listed::new()), answers)
    }

    fn layout(json: &str) -> Layout {
        Layout {
            v: crate::json::parse(json).unwrap(),
            disks: Vec::new(),
        }
    }

    /// Raw volume vg/NAME, 512 bytes, on /srv/NAME.
    fn volumes(names: &[&str]) -> Layout {
        // autorewritten
        let dms: Vec<String> = names
            .iter()
            .map(|n| {
                format!(
                    r#"{{"name": "dm-{n}", "size_bytes": 512, "dm": {{"vg": "vg", "lv": "{n}"}}, "raw_volume": {{"image": "/.bko-holt/{n}.img"}}}}"#
                )
            })
            .collect();
        let mounts: Vec<String> = names
            .iter()
            .map(|n| format!(r#"{{"resolves_to": "dm-{n}", "file": "/srv/{n}"}}"#))
            .collect();
        layout(&format!(
            r#"{{"storage": {{"dm_devices": [{}], "fstab": [{}]}}}}"#,
            dms.join(","),
            mounts.join(",")
        ))
    }

    /// Two raw partitions, vda1 and vda2, of 512 bytes each.
    fn partitions() -> Layout {
        layout(
            r#"{"storage": {"disks": [{"name": "vda", "partitions": [
                {"name": "vda1", "raw_partition": {"image": "/.bko-holt/p1.img", "size_bytes": 512}},
                {"name": "vda2", "raw_partition": {"image": "/.bko-holt/p2.img", "size_bytes": 512}}
            ]}]}}"#,
        )
    }

    /// A plan's options that give the archiver all it needs.
    fn opts() -> Options {
        Options {
            repo: Some("/r".into()),
            password_file: Some("/pw".into()),
            archiver: "rustic-bko".into(),
            snapshot: "1a2b".into(),
            ..Options::new("l.json")
        }
    }

    fn restic() -> Options {
        Options {
            archiver: "/opt/restic-bko".into(),
            ..opts()
        }
    }

    fn pairs(env: &[(&str, &str)]) -> Vec<(String, String)> {
        env.iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect()
    }

    #[test]
    fn a_listing_is_an_array_or_lines() {
        // autorewritten
        let listing = |files: &[(&str, Option<u64>)]| {
            let files = files
                .iter()
                .map(|(path, size)| ((*path).to_string(), *size));
            Some(Listing(files.collect()))
        };
        // rustic's paths are relative to the directory, restic's absolute;
        // what isn't a file with a path is passed over.
        let nodes = [
            r#"{"type": "file", "path": "raw/a", "size": 7}"#,
            r#"{"type": "file", "path": "/.bko-holt/b", "size": 0}"#,
            r#"{"type": "dir", "path": "raw", "size": 1}"#,
            r#"{"type": "symlink", "path": "l", "size": 1}"#,
            r#"{"path": "no-type", "size": 1}"#,
            r#"{"type": "file", "size": 1}"#,
            r#"{"type": "file", "path": 5}"#,
            r#"{"message_type": "snapshot", "paths": ["/"]}"#,
            "null",
            "3",
            r#"["nested"]"#,
            r#""bare""#,
            r#""/abs""#,
            r#"{"type": "file", "path": "none"}"#,
            r#"{"type": "file", "path": "text", "size": "7"}"#,
            r#"{"type": "file", "path": "minus", "size": -1}"#,
            r#"{"type": "file", "path": "half", "size": 0.5}"#,
        ];
        let want = listing(&[
            ("/.bko-holt/raw/a", Some(7)),
            ("/.bko-holt/b", Some(0)),
            ("/.bko-holt/bare", None),
            ("/abs", None),
            ("/.bko-holt/none", None),
            ("/.bko-holt/text", None),
            ("/.bko-holt/minus", None),
            ("/.bko-holt/half", None),
        ]);
        assert_eq!(Listing::parse(&format!(" \n[{}]\n", nodes.join(","))), want);
        // (A line that begins with '[' can't come first: that is an array.)
        assert_eq!(Listing::parse(&nodes.join("\r\n \u{a0}\n\n")), want);

        // A path twice: the last one, a size less included.
        let twice = |a: &str, b: &str| {
            Listing::parse(&format!(
                r#"[{{"type": "file", "path": "a"{a}}}, {{"type": "file", "path": "a"{b}}}]"#
            ))
        };
        let (one, two) = (r#", "size": 1"#, r#", "size": 2"#);
        assert_eq!(twice(one, two), listing(&[("/.bko-holt/a", Some(2))]));
        assert_eq!(twice(one, ""), listing(&[("/.bko-holt/a", None)]));

        for empty in ["", "\n \n", "[]", " [ ] "] {
            assert_eq!(Listing::parse(empty), listing(&[]), "{empty:?}");
        }
        for bad in [
            "[",
            r#"["a""#,
            r#"["a"] x"#,
            "[]\n[]",
            "\u{a0}[]",
            "raw/x",
            "\"a\"\nraw/x\n\"b\"",
            "\"a\"\n{",
        ] {
            assert_eq!(Listing::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_image_is_held_by_its_whole_path() {
        let l = Listing::parse(r#"["a.img", "a.img.sha256", "b.img"]"#).unwrap();
        assert!(l.holds("/.bko-holt/a.img"));
        assert!(l.holds(&sidecar("/.bko-holt/a.img")));
        assert!(!l.holds(&sidecar("/.bko-holt/b.img")));
        assert!(!l.holds("a.img") && !l.holds("/.bko-holt/a") && !l.holds(""));
    }

    #[test]
    fn the_archivers_words_and_variables() {
        // autorewritten
        let profile = crate::load::archprofile::path();
        let rustic = format!("-P {profile} --repository");
        let words =
            |o: &Options, long: bool| ls_argv(o, o.repo.as_deref().unwrap(), long).join(" ");
        assert_eq!(
            words(&opts(), true),
            format!(
                "{rustic} /r --password-file /pw --no-progress ls --json --long --recursive 1a2b:/.bko-holt"
            )
        );
        assert_eq!(
            words(&opts(), false),
            format!(
                "{rustic} /r --password-file /pw --no-progress ls --json --recursive 1a2b:/.bko-holt"
            )
        );
        for long in [true, false] {
            assert_eq!(
                words(&restic(), long),
                "--repo /r --password-file /pw ls --json --recursive 1a2b /.bko-holt"
            );
        }
        assert_eq!(repo_env(&opts(), "/r"), []);

        // The snapshot's subdirectory: one word with the path for rustic.
        let sub = |o: Options| Options {
            snapshot: "1a2b:/mnt/src/".into(),
            ..o
        };
        assert_eq!(
            ls_argv(&sub(opts()), "/r", true).last().unwrap(),
            "1a2b:/mnt/src/.bko-holt"
        );
        assert!(words(&sub(restic()), true).ends_with(" 1a2b:/mnt/src/ /.bko-holt"));

        // --repo-file: in the variables alone, before the thread cap's.
        let threads = [
            ("BKO_ARCHIVER_THREADS", "2"),
            ("GOMAXPROCS", "2"),
            ("RAYON_NUM_THREADS", "2"),
        ];
        let file = |o: Options| Options {
            repo_file: Some("/run/repo".into()),
            password_file: None,
            archiver_threads: Some(2),
            ..o
        };
        let env = pairs(&[&[("BKO_REPO_FILE", "/run/repo")], &threads[..]].concat());
        assert_eq!(repo_args(&file(opts()), "/r"), ["-P", &profile]);
        assert_eq!(repo_args(&file(restic()), "/r"), [""; 0]);
        assert_eq!(repo_env(&file(opts()), "/r"), env);
        assert_eq!(repo_env(&file(restic()), "/r"), env);

        // sftp: opendal's variables for rustic, the address for restic.
        let key = |o: Options| Options {
            ssh_key: Some("/key".into()),
            ..o
        };
        let url = "sftp://nas/bko";
        assert_eq!(
            repo_args(&key(opts()), url).join(" "),
            format!("{rustic} opendal:sftp --password-file /pw")
        );
        let env = repo_env(&key(opts()), url);
        assert!(
            env.contains(&("OPENDAL_KEY".into(), "/key".into())),
            "{env:?}"
        );
        assert_eq!(
            repo_args(&key(restic()), url),
            ["--repo", url, "--password-file", "/pw"]
        );
        assert_eq!(repo_env(&key(restic()), url), []);
    }

    /// Raw volumes in the dump's order, then raw partitions, each field.
    #[test]
    fn the_images_a_layout_needs() {
        // autorewritten
        let l = layout(
            r#"{"storage": {
                "disks": [{"name": "vda", "partitions": [
                    {"name": "vda1", "raw_partition": {"image": "/i/1", "size_bytes": 4096}},
                    {"name": "vda2", "raw_partition": {"image": null, "size_bytes": 1, "empty": true}},
                    {"name": "vda3", "raw_partition": {"image": "/i/3", "size_bytes": "8", "empty": false}},
                    {"name": "vda4", "raw_partition": null}
                ]}],
                "dm_devices": [
                    {"name": "dm-9", "size_bytes": 512, "dm": {"vg": "vg", "lv": "z"}, "raw_volume": {"image": "/i/z", "empty": true}},
                    {"name": "dm-0", "size_bytes": 1, "dm": {"vg": "vg", "lv": "plain"}, "raw_volume": null},
                    {"name": "dm-1", "dm": {"vg": "vg", "lv": "none"}},
                    {"name": "dm-2", "size_bytes": "512", "dm": {"vg": "vg", "lv": "a"}, "raw_volume": {"image": "/i/a"}},
                    {"name": "dm-3", "dm": {"vg": "vg", "lv": "swap"}, "raw_volume": {}},
                    {"name": "dm-4", "size_bytes": -1, "dm": {"vg": "vg"}, "raw_volume": {"image": "/i/4"}},
                    {"dm": {"vg": "vg", "lv": "nameless"}, "raw_volume": {"image": "/i/5"}}
                ],
                "md_arrays": [{"name": "md0", "md": {"members": [{"device": "dm-2"}, {"device": "dm-4"}]}}],
                "fstab": [
                    {"file": "/nowhere"},
                    {"resolves_to": "dm-9", "file": "/srv"},
                    {"resolves_to": "dm-9", "file": "/later"},
                    {"resolves_to": "dm-3", "file": "none"},
                    {"resolves_to": "dm-3", "file": "/later"},
                    {"resolves_to": "dm-2"},
                    {"resolves_to": "dm-2", "file": "/later"}
                ]
            }}"#,
        );
        let got: Vec<String> = images(&l)
            .into_iter()
            .map(|i| {
                let (lv, mount) = (i.lv.as_deref(), i.mount.as_deref());
                format!(
                    "{} {:?} {}: {lv:?} {} {mount:?}",
                    i.path, i.bytes, i.of, i.under_made
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                r#"/i/z Some(512) raw volume vg/z: Some("vg/z") false Some("/srv")"#,
                r#"/i/a None raw volume vg/a: Some("vg/a") true None"#,
                r#" None raw volume vg/swap: Some("vg/swap") false None"#,
                // Without its LV's whole name nothing is said to be on it.
                "/i/4 None raw volume ?/?: None false None",
                r#"/i/5 None raw volume vg/nameless: Some("vg/nameless") false None"#,
                "/i/1 Some(4096) raw partition vda1: None false None",
                "/i/3 None raw partition vda3: None false None",
            ]
        );
        assert!(images(&layout("{}")).is_empty());
    }

    #[test]
    fn runs_that_read_the_images_yet() {
        // autorewritten
        let only = |stage| Options {
            only: Some(stage),
            ..opts()
        };
        let through = |stage| Options {
            through: Some(stage),
            ..opts()
        };
        assert!(before_restore(&opts()));
        for stage in Stage::ALL {
            let after = [Stage::Status, Stage::Open, Stage::Boot, Stage::Close];
            assert_eq!(
                before_restore(&only(stage)),
                !after.contains(&stage),
                "{stage:?}"
            );
            // (--through a writing stage begins with partition.)
            let alone = [Stage::Status, Stage::Open];
            assert_eq!(
                before_restore(&through(stage)),
                !alone.contains(&stage),
                "{stage:?}"
            );
        }
    }

    /// (With none of `PASSWORD_VARS` set, as the scenarios need it too.)
    #[test]
    fn runs_that_may_ask_the_archiver() {
        // autorewritten
        let with = |repo: Option<&str>, password: bool, json: bool| Options {
            repo: repo.map(str::to_string),
            password_file: password.then(|| "/pw".into()),
            json,
            ..opts()
        };
        assert!(asks_password(&with(None, false, false)));
        assert!(!asks_password(&with(None, true, false)));
        let url = "rest:https://u:p@h/r";
        for repo in [None, Some("/r"), Some(url)] {
            for password in [false, true] {
                assert!(may_list(&with(repo, password, false)));
                let may = password && repo != Some(url);
                assert_eq!(may_list(&with(repo, password, true)), may, "{repo:?}");
            }
        }

        let recorded = "rest:https://u:REDACTED@h/r";
        assert_eq!(
            hidden(&opts(), recorded),
            Some("the repository's address here has REDACTED for its password")
        );
        assert_eq!(hidden(&opts(), url), None);
        let commit = Options {
            commit: true,
            ..opts()
        };
        assert_eq!(hidden(&commit, recorded), None);
    }

    const UNASKED: &str = r#"{"code":"raw_images_unchecked","text":"the 2 raw images this layout needs weren't looked for in the backup, as the archiver would ask for the password (give --password-file); a run with --commit looks before it writes"}"#;
    const HIDDEN: &str = r#"{"code":"raw_images_unchecked","text":"the 2 raw images this layout needs weren't looked for in the backup, as the repository's address here has REDACTED for its password; a run with --commit looks before it writes"}"#;

    #[test]
    fn nothing_to_look_for_or_with() {
        // autorewritten
        let l = volumes(&["a", "b"]);
        let asks = Options {
            password_file: None,
            ..opts()
        };
        let no_repo = Options {
            repo: None,
            ..asks.clone()
        };
        let after = Options {
            only: Some(Stage::Boot),
            ..asks.clone()
        };
        let mut freebsd = l.clone();
        freebsd.v.put(
            "os",
            crate::json::parse(r#"{"family": "freebsd"}"#).unwrap(),
        );
        assert!(checked(&l, &no_repo, &[]).nothing());
        assert!(checked(&l, &after, &[]).nothing());
        assert!(checked(&layout("{}"), &asks, &[]).nothing());
        assert!(checked(&freebsd, &asks, &[]).nothing());
        let cell = Listed::new();
        assert!(check_with(&l, &asks, None, Some(&cell), &[]).nothing());

        // The password comes before the cell, the cell before the address.
        let recorded = |o: Options| Options {
            repo: Some("rest:https://u:REDACTED@h/r".into()),
            ..o
        };
        for (o, cell, notes) in [
            (asks.clone(), Some(&cell), &[UNASKED][..]),
            (asks.clone(), None, &[UNASKED]),
            (recorded(asks), Some(&cell), &[UNASKED]),
            (recorded(opts()), Some(&cell), &[HIDDEN]),
            (recorded(opts()), None, &[]),
            (opts(), None, &[]),
        ] {
            let said = check_with(&l, &o, Some(EXE), cell, &[]);
            assert_eq!(said.notes, notes);
            assert!(said.problems.is_empty() && said.listing.is_none() && said.runs.is_empty());
        }
        assert!(cell.get().is_none());
    }

    #[test]
    fn a_volume_missing_or_of_another_size() {
        // autorewritten
        let l = volumes(&["a", "b", "c", "d"]);
        let out = r#"[{"type": "file", "path": "b.img", "size": 513},
            {"type": "file", "path": "c.img", "size": 512}, "d.img"]"#;
        let said = checked(&l, &opts(), &[Ok(out)]);
        assert_eq!(
            said.problems,
            [
                r#"{"code":"raw_image_missing","text":"raw volume vg/a: its raw image /.bko-holt/a.img isn't in snapshot 1a2b, and nothing else gives its content back: back up again with it (the dump's storage.backup_sources lists it), or give --accept-empty vg/a if it may come back empty","path":"/.bko-holt/a.img","why":"missing","lv":"vg/a","mount":"/srv/a"}"#,
                r#"{"code":"raw_image_missing","text":"raw volume vg/b: its raw image /.bko-holt/b.img in snapshot 1a2b is 513 bytes, not the 512 this plan needs: it isn't the one the dump goes with, or the plan changed its size","path":"/.bko-holt/b.img","why":"size","have_bytes":513,"need_bytes":512}"#,
            ]
        );
        assert!(said.notes.is_empty());
        assert_eq!(said.listing, Listing::parse(out));
        assert_eq!(said.runs.len(), 1);

        // None there: another snapshot, one problem a volume.
        let mut l = volumes(&["a", "b"]);
        l.v.at_mut(&["storage"]).unwrap().put("fstab", Value::Null);
        let said = checked(&l, &opts(), &[Ok("[]")]);
        let none = |lv: &str| {
            format!(
                r#"{{"code":"raw_image_missing","text":"raw volume vg/{lv}: its raw image /.bko-holt/{lv}.img isn't in snapshot 1a2b, which holds none of the 2 raw images this layout needs: it isn't the backup this dump goes with, or the backup was made without them; nothing else gives its content back: choose another snapshot, or give --accept-empty vg/{lv} if it may come back empty","path":"/.bko-holt/{lv}.img","why":"missing","lv":"vg/{lv}","mount":null}}"#
            )
        };
        assert_eq!(said.problems, [none("a"), none("b")]);
        assert_eq!(said.listing, Some(Listing::default()));
    }

    /// --accept-empty and what load makes on a volume answer for a missing
    /// image only, never for one of another size.
    #[test]
    fn a_volume_that_may_be_missing() {
        // autorewritten
        let mut l = volumes(&["a", "b"]);
        let accept = |lvs: &[&str]| Options {
            accept_empty: lvs.iter().map(ToString::to_string).collect(),
            ..opts()
        };
        let b_alone = r#"[{"type": "file", "path": "b.img", "size": 512}]"#;
        let said = checked(&l, &accept(&["vg/a"]), &[Ok(b_alone)]);
        assert!(said.problems.is_empty() && said.listing.is_some());
        // None there, and the count is of all of them still.
        let said = checked(&l, &accept(&["vg/a"]), &[Ok("[]")]);
        assert!(said.problems.len() == 1 && said.problems[0].contains(r#""lv":"vg/b""#));
        assert!(said.problems[0].contains("none of the 2 raw images"));
        let said = checked(&l, &accept(&["vg/a", "vg/b"]), &[Ok("[]")]);
        assert!(said.problems.is_empty() && said.listing.is_some());

        let short = r#"[{"type": "file", "path": "a.img", "size": 511}, "b.img"]"#;
        let of_size =
            |said: &Said| said.problems.len() == 1 && said.problems[0].contains(r#""why":"size""#);
        assert!(of_size(&checked(&l, &accept(&["vg/a"]), &[Ok(short)])));
        let array = r#"[{"name": "md0", "md": {"members": [{"device": "dm-a"}]}}]"#;
        let arrays = crate::json::parse(array).unwrap();
        l.v.at_mut(&["storage"]).unwrap().put("md_arrays", arrays);
        assert!(checked(&l, &opts(), &[Ok(b_alone)]).problems.is_empty());
        assert!(of_size(&checked(&l, &opts(), &[Ok(short)])));
    }

    #[test]
    fn a_partition_missing() {
        // autorewritten
        let l = partitions();
        let said = checked(&l, &opts(), &[Ok(r#"["p2.img"]"#)]);
        let p1 = r#"{"code":"raw_image_missing","text":"raw partition vda1: its raw image /.bko-holt/p1.img isn't in snapshot 1a2b, and nothing else gives its content back: back up again with it (the dump's storage.backup_sources lists it)","path":"/.bko-holt/p1.img","why":"missing"}"#;
        assert_eq!(said.problems, [p1]);

        // None there: one problem, as --accept-empty answers for none.
        let one = |count: usize| {
            format!(
                r#"{{"code":"raw_image_missing","text":"snapshot 1a2b holds none of the {count} raw images this layout needs (/.bko-holt/p1.img for raw partition vda1, say): it isn't the backup this dump goes with, or the backup was made without them; nothing else gives those volumes back","path":null,"why":"missing"}}"#
            )
        };
        let said = checked(&l, &opts(), &[Ok("")]);
        assert_eq!(said.problems, [one(2)]);
        assert_eq!(said.listing, Some(Listing::default()));

        // With a volume too: one each, but for a volume --accept-empty names.
        let mut l = l;
        let volume = volumes(&["a"]);
        let dms = volume.v.at(&["storage", "dm_devices"]).unwrap().clone();
        l.v.at_mut(&["storage"]).unwrap().put("dm_devices", dms);
        let said = checked(&l, &opts(), &[Ok("[]")]);
        assert_eq!(said.problems.len(), 3);
        assert!(said.problems[0].contains(r#""lv":"vg/a""#));
        assert_eq!(said.problems[1], p1);
        let accepted = Options {
            accept_empty: vec!["vg/a".into()],
            ..opts()
        };
        assert_eq!(checked(&l, &accepted, &[Ok("[]")]).problems, [one(3)]);
    }

    fn unlisted(why: &str) -> String {
        format!(
            r#"{{"code":"raw_image_missing","text":"the raw images in the backup couldn't be checked: listing /.bko-holt of snapshot 1a2b failed ({why}): a backup without that directory has none of the 1 raw images this layout needs, and the restore would fail with the disks already erased","path":null,"why":"unlisted"}}"#
        )
    }

    #[test]
    fn a_listing_that_fails() {
        // autorewritten
        let l = volumes(&["a"]);
        let usage = "rustic-bko exited 2: try '--help'";
        let no_dir = "exited 1: Node `.bko-holt` not found in tree.\n";
        let odd = "its listing isn't one bko-holt can read";
        // (The archiver's answers, and why there is no listing.)
        for (o, answers, why) in [
            (opts(), &[Err("exited 1: no")][..], Some("exited 1: no")),
            (opts(), &[Ok("raw/x")], Some(odd)),
            (opts(), &[Err(no_dir)], None),
            (restic(), &[Err(no_dir)], None),
            (
                opts(),
                &[Err("Node `.bko-holt` not found in tree. Stop")],
                Some("Node `.bko-holt` not found in tree. Stop"),
            ),
            // Asked again without --long: what is said then counts alone.
            (opts(), &[Err(usage), Ok("[]")], None),
            (opts(), &[Err(usage), Ok("raw/x")], Some(odd)),
            (
                opts(),
                &[Err(usage), Err("exited 1: no")],
                Some("exited 1: no"),
            ),
            (opts(), &[Err(usage), Err(no_dir)], None),
            (opts(), &[Err(usage), Err(usage)], Some(usage)),
            (restic(), &[Err(usage)], Some(usage)),
        ] {
            let said = checked(&l, &o, answers);
            assert_eq!(said.runs.len(), answers.len(), "{answers:?}");
            if let Some(why) = why {
                assert_eq!(said.problems, [unlisted(why)], "{answers:?}");
                assert_eq!(said.listing, None, "{answers:?}");
            } else {
                assert!(
                    said.problems[0].contains(r#""why":"missing""#),
                    "{answers:?}"
                );
                assert_eq!(said.listing, Some(Listing::default()), "{answers:?}");
            }
        }
    }

    /// Both runs have the same variables; a run that writes, without a
    /// password, may ask for it.
    #[test]
    fn how_the_archiver_is_run() {
        // autorewritten
        let l = volumes(&["a"]);
        for password_file in [Some("/pw".to_string()), None] {
            let o = Options {
                commit: true,
                through: Some(Stage::Restore),
                archiver_threads: Some(2),
                repo_file: Some("/run/repo".into()),
                password_file,
                ..opts()
            };
            let run = |long| Run {
                words: ls_argv(&o, "/r", long).join(" "),
                env: repo_env(&o, "/r"),
                asks: o.password_file.is_none(),
            };
            let said = checked(&l, &o, &[Err("x exited 2: usage"), Ok(r#"["a.img"]"#)]);
            assert!(said.problems.is_empty() && said.notes.is_empty());
            assert_eq!(said.runs, [run(true), run(false)]);
            assert_eq!(said.runs[0].env.len(), 4);
        }
    }

    /// The archiver is run once for a cell, whatever the next check's
    /// options are; the cell has its words as they were, the problem without
    /// a password.
    #[test]
    fn one_listing_for_a_cell() {
        // autorewritten
        let l = volumes(&["a"]);
        let cell = Listed::new();
        let why = "no answer from rest:https://u:pw@h/r";
        let said = check_with(&l, &opts(), Some(EXE), Some(&cell), &[Err(why)]);
        let shown = [unlisted("no answer from rest:https://u:REDACTED@h/r")];
        assert_eq!(said.problems, shown);
        assert_eq!(cell.get(), Some(&Err(why.to_string())));
        let said = check_with(&l, &restic(), Some(EXE), Some(&cell), &[]);
        assert_eq!(said.problems, shown);

        let cell = Listed::new();
        for answers in [&[Ok(r#"["a.img"]"#)][..], &[]] {
            let said = check_with(&l, &opts(), Some(EXE), Some(&cell), answers);
            assert!(said.problems.is_empty() && said.listing.is_some());
        }
    }
}
