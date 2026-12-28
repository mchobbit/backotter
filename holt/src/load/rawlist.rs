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
//!
//! `check_shim` looks in the same way for the boot loader of a `RakuOS`
//! backup.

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

/// An image the restore stage will ask for: its path in the snapshot, the
/// exact size it must have, what it is the image of, for a message, and a
/// raw volume's `VG/LV`, as --accept-empty names it.
struct Image {
    path: String,
    bytes: Option<u64>,
    of: String,
    lv: Option<String>,
    /// Whether load makes something on that raw volume: a missing image is
    /// `raw_stack_problems`' to refuse then, as --accept-empty is no answer.
    under_made: bool,
    /// Where fstab mounts a raw volume, which --accept-empty leaves in it.
    mount: Option<String>,
}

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
    /// the first the snapshot's.  DIR: the directory listed.
    fn parse(out: &str, dir: &str) -> Option<Self> {
        let full = |p: &str| {
            if p.starts_with('/') {
                p.to_string()
            } else {
                format!("{dir}/{p}")
            }
        };
        let nodes: Vec<Value> = match out.trim_start().starts_with('[') {
            true => crate::json::parse(out).ok()?.as_array()?.clone(),
            false => out
                .lines()
                .filter(|l| !l.trim().is_empty())
                .map(|l| crate::json::parse(l).ok())
                .collect::<Option<_>>()?,
        };
        let mut m = BTreeMap::new();
        for n in &nodes {
            if let Some(p) = n.as_str() {
                m.insert(full(p), None);
                continue;
            }
            // (restic's snapshot line has no path.)
            let file = n.get("type").and_then(Value::as_str) == Some("file");
            if let Some(p) = n.get("path").and_then(Value::as_str).filter(|_| file) {
                m.insert(full(p), n.get("size").and_then(Value::as_u64));
            }
        }
        Some(Self(m))
    }
}

/// What names REPO to OPTS's archiver, and the variables that go with it
/// (`crate::repofile::args`): an sftp repository's, rustic-bko's opendal:sftp
/// (crate::sftp), and --repo-file's, which is in the variables alone.
fn repo_words(opts: &Options, repo: &str) -> (Vec<String>, Vec<(String, String)>) {
    let restic = super::rawvol::is_restic(&opts.archiver);
    crate::repofile::args(
        &opts.archiver,
        if restic { "--repo" } else { "--repository" },
        repo,
        opts.repo_file.as_deref(),
        opts.ssh_key.as_deref(),
    )
}

/// The archiver's arguments before its command's: its repository, REPO.
pub(crate) fn repo_args(opts: &Options, repo: &str) -> Vec<String> {
    // rustic-bko's empty profile first (archprofile.rs).
    let mut a = super::archprofile::args(&opts.archiver);
    a.extend(repo_words(opts, repo).0);
    if let Some(p) = &opts.password_file {
        a.extend(["--password-file".to_string(), p.clone()]);
    }
    a
}

/// The variables it runs with then: an sftp repository's, --repo-file's,
/// and the thread cap, as the restore's (archcap.rs).
pub(crate) fn repo_env(opts: &Options, repo: &str) -> Vec<(String, String)> {
    let mut env = repo_words(opts, repo).1;
    env.extend(super::archcap::env(opts.archiver_threads));
    env
}

/// The archiver's listing of DIR in the snapshot, as JSON with sizes (with
/// LONG, which restic does without): its arguments.
fn ls_argv(opts: &Options, repo: &str, dir: &str, long: bool) -> Vec<String> {
    let restic = super::rawvol::is_restic(&opts.archiver);
    let mut a = repo_args(opts, repo);
    let (words, end): (&[&str], Vec<String>) = if restic {
        (
            &["ls", "--json", "--recursive"],
            vec![opts.snapshot.clone(), dir.to_string()],
        )
    } else {
        (
            &["--no-progress", "ls", "--json", "--long", "--recursive"],
            vec![super::rawvol::snapshot_path(&opts.snapshot, dir)],
        )
    };
    let words = words.iter().filter(|w| long || **w != "--long");
    a.extend(words.map(ToString::to_string));
    a.extend(end);
    a
}

/// Every image LAYOUT's restore stage will ask for.
fn images(layout: &Layout) -> Vec<Image> {
    let get = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let mut out: Vec<Image> = layout
        .arr(&["storage", "dm_devices"])
        .iter()
        .filter_map(|d| {
            let r = d.get("raw_volume").filter(|r| !r.is_null())?;
            let lv = super::rawvol::raw_lv(d);
            let made = lv.is_some() && get(d, "name").is_some_and(|n| layout.under_made(&n));
            Some(Image {
                path: get(r, "image").unwrap_or_default(),
                bytes: d.get("size_bytes").and_then(Value::as_u64),
                of: format!("raw volume {}", lv.as_deref().unwrap_or("?/?")),
                lv,
                under_made: made,
                mount: layout
                    .arr(&["storage", "fstab"])
                    .iter()
                    .find(|e| get(e, "resolves_to").is_some_and(|n| get(d, "name") == Some(n)))
                    .and_then(|e| get(e, "file"))
                    .filter(|f| f.starts_with('/')),
            })
        })
        .collect();
    for (name, _, r) in crate::rawpart::of_layout(&layout.v) {
        if r.get("empty").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        out.push(Image {
            path: get(&r, "image").unwrap_or_default(),
            bytes: r.get("size_bytes").and_then(Value::as_u64),
            of: format!("raw partition {name}"),
            lv: None,
            under_made: false,
            mount: None,
        });
    }
    out
}

/// Whether this run, or the run this plan is for, reads the images yet: not
/// one of the stages after restore alone.
pub(super) fn before_restore(opts: &Options) -> bool {
    opts.stages()
        .iter()
        .any(|s| *s == Stage::Plan || (s.writes() && *s <= Stage::Restore))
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
    let set = |v: &&str| std::env::var_os(v).is_some_and(|x| !x.is_empty());
    opts.password_file.is_none() && !PASSWORD_VARS.iter().any(|v| set(&v))
}

/// Whether OPTS's run may list at all: under --json not without a password
/// file, nor a repository with its password in its URL (`password_needed`
/// and `repo_has_password` are its problems then).
pub(crate) fn may_list(opts: &Options) -> bool {
    let in_url = opts
        .repo
        .as_deref()
        .is_some_and(super::plan::repo_has_password);
    !opts.json || (opts.password_file.is_some() && !in_url)
}

/// Why a plan with OPTS asks the archiver nothing of REPO, where that has
/// `REDACTED` for its password: report-bug plans a run by its record, and
/// the server would get a wrong password.  A run that writes has REPO from
/// its own command line.
pub(crate) fn hidden(opts: &Options, repo: &str) -> Option<&'static str> {
    (!opts.commit && crate::redact::address::is_hidden(repo))
        .then_some("the repository's address here has REDACTED for its password")
}

/// What of the snapshot was listed, each directory once: its listing, or why
/// the archiver didn't give one.
#[derive(Default)]
pub(crate) struct Listed {
    images: OnceCell<Result<Listing, String>>,
    shim: OnceCell<Result<Listing, String>>,
}

impl Listed {
    pub(crate) fn new() -> Self {
        Self::default()
    }
}

/// The archiver's listing of DIR, or why there is none; EXE is its path.
fn list(sys: &Sys, opts: &Options, repo: &str, exe: &str, dir: &str) -> Result<Listing, String> {
    let env = repo_env(opts, repo);
    let asks = asks_password(opts);
    let run = |long: bool| {
        let a = ls_argv(opts, repo, dir, long);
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
    })?;
    Listing::parse(&out, dir).ok_or_else(|| "its listing isn't one bko-holt can read".into())
}

/// Why a plan with a repository doesn't ask the archiver: `asks_password`.
const WOULD_ASK: &str = "the archiver would ask for the password (give --password-file)";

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
    let repo = opts.repo.as_deref()?;
    let want = images(layout);
    if want.is_empty()
        || !before_restore(opts)
        || crate::other::Family::of_layout(&layout.v).is_some()
    {
        return None;
    }
    let exe = exe?;
    let unlooked = |why: &str| {
        Note::new(
            NoteCode::RawImagesUnchecked,
            format!(
                "the {} raw images this layout needs weren't looked for in the backup, as {why}; a run with --commit looks before it writes",
                want.len()
            ),
        )
    };
    if asks_password(opts) && !opts.commit {
        notes.push(unlooked(WOULD_ASK));
        return None;
    }
    let cell = cell?;
    if let Some(why) = hidden(opts, repo) {
        notes.push(unlooked(why));
        return None;
    }
    let dir = crate::luksfetch::BKO_DIR;
    let listed = cell.images.get_or_init(|| {
        // A backup without the directory (one made by hand): it has none of
        // the images, and each volume is a problem of its own.
        list(sys, opts, repo, exe, dir).or_else(|e| {
            if e.trim_end()
                .ends_with("Node `.bko-holt` not found in tree.")
            {
                Ok(Listing::default())
            } else {
                Err(e)
            }
        })
    });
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

/// The same for the boot loader of a `RakuOS` backup (PROBLEMS, NOTES;
/// docs/design/rakuos-support.md, section 4): nothing mounts its EFI
/// partition, so one backup can lack what the dump saw.
pub(crate) fn check_shim(
    sys: &Sys,
    layout: &Layout,
    opts: &Options,
    exe: Option<&str>,
    cell: Option<&Listed>,
    problems: &mut Vec<Problem>,
    notes: &mut Notes,
) {
    let Some(dir) = crate::rakuos::shim_dir(&layout.v).filter(|_| before_restore(opts)) else {
        return;
    };
    let why = match opts.repo.as_deref() {
        None => Some("there is no --repo"),
        Some(_) if asks_password(opts) && !opts.commit => Some(WOULD_ASK),
        Some(repo) => hidden(opts, repo).or_else(|| {
            let no_cell = "--json lists it only with --password-file";
            cell.is_none().then_some(no_cell)
        }),
    };
    if let Some(why) = why {
        notes.push(format!(
            "RakuOS: its boot loader ({dir}/shim*.efi) wasn't looked for in the backup, as {why}; a backup made while the EFI partition wasn't mounted lacks it, and the restored system wouldn't start"
        ));
        return;
    }
    // (Without the archiver, that is the problem.)
    let (Some(repo), Some(exe), Some(cell)) = (opts.repo.as_deref(), exe, cell) else {
        return;
    };
    let shim = |p: &String| {
        let file = p.strip_prefix(&dir).and_then(|f| f.strip_prefix('/'));
        file.is_some_and(crate::rakuos::is_shim)
    };
    let snap = &opts.snapshot;
    let text = match cell.shim.get_or_init(|| list(sys, opts, repo, exe, &dir)) {
        Ok(l) if l.0.keys().any(shim) => return,
        // (rustic fails where there is no such directory.)
        Err(e) if !e.trim_end().ends_with(" not found in tree.") => format!(
            "RakuOS: its boot loader couldn't be looked for in the backup: listing {dir} of snapshot {snap} failed ({}); without it the restored system wouldn't start, with the disks already erased",
            super::plan::text_repo_redacted(e)
        ),
        _ => format!(
            "RakuOS: snapshot {snap} has no boot loader ({dir}/shim*.efi), so the restored system wouldn't start: the EFI partition wasn't mounted at /boot/efi while the backup was made. Choose another snapshot, or mount it, then dump and back up again. If the source is gone, its files can still be restored: run load without --repo and with --through mount, restore the snapshot into {t} by hand, copy the EFI directory from another backup of this system to {t}/boot/efi, then run load with --only boot",
            t = opts.target.trim_end_matches('/')
        ),
    };
    problems.push(Problem::from(text));
}
