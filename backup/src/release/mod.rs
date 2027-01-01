//! `verify-release`: whether a downloaded release is a real one
//! (docs/design/distribution.md, "Trust").  A release comes with a list of
//! its files, their sizes and their sums (`latest.json`, read by
//! manifest.rs).  The list is signed (`latest.json.minisig`) with one of the
//! two keys built into this program (keys.rs).  The signature is checked over
//! the list's bytes before anything in them is read.
//!
//! **Root copies the files first, then checks its own copies, and uses
//! those.**  A file is refused when another user owns it, can write it or can
//! change a folder on the way to it: by the time it is used it could be
//! another.  It must be copied, with `cp`: after a `mv` or a `chown`, whoever
//! has the file open can still write to it.
//!
//! The highest release number seen is kept (`state::RELEASE_SEEN`), so that
//! an old release can't be offered as the newest.  Known limit: a site that
//! goes on showing the last release it knows looks like one with nothing
//! new.  The release's date is shown for that.

pub mod keys;
pub mod manifest;

use crate::exit::{Exit, Stop};
use crate::run::bundle::{closed_dir, open_closed};
use crate::{lock, state};
use manifest::{Entry, Manifest, Wrong};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs::File;
use std::io::{ErrorKind, Read, Seek as _};
use std::path::{Path, PathBuf};

/// Held while the number kept is read, compared and written.  Two at once
/// could each keep their own, the lower one last.
pub const LOCK_FILE: &str = "release.lock";

/// The most bytes that a list may have.
const MANIFEST_MAX: u64 = 1 << 20;
/// The most bytes that a list's signature may have.
const SIGNATURE_MAX: u64 = 64 << 10;

/// What the checks go by: `this_machine`'s, except in tests.
pub struct Here<'a> {
    /// The folder of the number kept.
    pub state: &'a Path,
    /// The folder of `LOCK_FILE`.
    pub lock: &'a Path,
    /// The release keys, in the form of `keys::SHIPPED`.
    pub keys: &'a str,
    /// This program's version.
    pub version: &'a str,
}

impl Here<'static> {
    /// This machine and this program.
    ///
    /// # Errors
    ///
    /// Exit 3: the program was built without keys, or isn't run as root on
    /// Linux.
    pub fn this_machine() -> Result<Self, Stop> {
        // autoreviewed: original kept
        built_in(keys::SHIPPED)?;
        if !cfg!(target_os = "linux") {
            return Err(refused("not_linux", "a release is checked on Linux only"));
        }
        if bko_holt::sys::euid() != 0 {
            return Err(refused("not_root", "run it as root"));
        }
        Ok(Here {
            state: Path::new(state::STATE_DIR),
            lock: Path::new(lock::LOCK_DIR),
            keys: keys::SHIPPED,
            version: crate::api::VERSION,
        })
    }
}

/// What `verify-release` was asked.
#[derive(Debug)]
pub struct Ask {
    /// The release's list; its signature is beside it.
    pub manifest: PathBuf,
    pub files: Vec<PathBuf>,
    /// Take an older release too.
    pub older: bool,
    /// Answer with the list, for a script.
    pub list: bool,
}

/// A release whose list has a good signature.  It isn't older than this
/// program or than what this computer has seen, unless that was allowed.
/// Only `checked` makes one.
#[derive(Debug)]
pub struct Checked {
    manifest: Manifest,
    /// The key that signed it: `main` or `spare`.
    key: &'static str,
    /// No number was kept before.
    first: bool,
    /// What it is older than, in words; None: it isn't.
    older: Option<String>,
}

impl Checked {
    pub fn version(&self) -> &str {
        &self.manifest.version
    }

    pub fn date(&self) -> &str {
        &self.manifest.date
    }

    /// What it is older than, in words; None: it isn't.
    pub fn older(&self) -> Option<&str> {
        self.older.as_deref()
    }
}

fn refused(code: &'static str, text: impl Into<String>) -> Stop {
    Stop::new(Exit::Refused, code, text)
}

fn failed(code: &'static str, text: impl Into<String>) -> Stop {
    Stop::new(Exit::Failed, code, text)
}

/// The keys in TEXT.  A mistake in it counts as no keys: a test in keys.rs
/// keeps mistakes out of the real ones.
fn built_in(text: &str) -> Result<keys::Keys, Stop> {
    keys::parse(text).ok().flatten().ok_or_else(|| {
        refused(
            "no_release_keys",
            "this bko-backup was built without BackOtter's public release keys, so it can't check a release: install a released BackOtter from https://kotter.dev/",
        )
    })
}

/// The release that MANIFEST lists, once its signature, its form and its age
/// are found good.  Its number is kept when it is the highest yet.
///
/// # Errors
///
/// It isn't good, is older (without OLDER), or can't be checked: nothing of
/// it may be used.
pub fn checked(manifest: &Path, older: bool, here: &Here<'_>) -> Result<Checked, Stop> {
    // autorewritten
    let keys = built_in(here.keys)?;
    let _lock = lock::take(here.lock, LOCK_FILE)
        .map_err(|e| failed("lock", e))?
        .ok_or_else(|| {
            let text = "another verify-release is at work: try again once it has ended";
            Stop::new(Exit::Deferred, "busy", text)
        })?;
    let seen = seen(here.state)?;
    let (release, key) = signed(manifest, &keys)?;

    // DECISION(release-older-refused): a release whose number is below the highest seen on this
    // computer, or whose version is below this program's, is refused unless --older is given.
    // Alternative: only warn. Default, not asked.
    let below_seen = seen.filter(|&s| release.number < s);
    let below_own = match (
        manifest::version(&release.version),
        manifest::version(here.version),
    ) {
        (Some(its), Some(own)) => its < own,
        // This program's version isn't X.Y.Z: the release may well be older.
        _ => true,
    };
    let is_older = below_seen.is_some() || below_own;
    if is_older && !older {
        let than = match below_seen {
            Some(s) => format!("release {s} was already seen on this computer"),
            None => format!("this BackOtter is {}", here.version),
        };
        return Err(refused(
            "older_release",
            format!(
                "this is release {} ({}), and {than}: an old release was offered as the newest. Nothing was accepted. If you asked for an old one, add --older",
                release.number, release.version
            ),
        ));
    }

    // Only now: a release that is refused doesn't count as seen.  With --older a lower number
    // gets here too.
    if seen.is_none_or(|s| release.number > s) {
        let line = format!("{}\n", release.number);
        state::write_file(here.state, state::RELEASE_SEEN, line.as_bytes())
            .map_err(|e| failed("state", e))?;
    }
    let program = format!("this BackOtter ({})", here.version);
    Ok(Checked {
        manifest: release,
        key,
        first: seen.is_none(),
        older: is_older.then(|| match seen {
            Some(s) => format!("release {s} or than {program}"),
            None => program,
        }),
    })
}

/// The number kept in STATE; None when there is none.
fn seen(state: &Path) -> Result<Option<u64>, Stop> {
    // autorewritten
    let bad_state = |text: String| Stop::new(Exit::Usage, "bad_state", text);
    let or_remove = |why: String| {
        bad_state(format!(
            "{why}. It keeps the number of the newest release seen. If you know why it is so, remove it: the next release checked then counts as the first"
        ))
    };
    state::check_dir(state).map_err(bad_state)?;
    // DECISION(release-number-missing): with no number kept, the release checked counts as the
    // first; it still can't be older than this program. Alternative: refuse until the user says
    // so. Default, not asked.
    let Some(text) = state::read_own(state, state::RELEASE_SEEN, 64).map_err(or_remove)? else {
        return Ok(None);
    };
    let number = text.trim_end().parse().map_err(|_| {
        let file = state.join(state::RELEASE_SEEN);
        or_remove(format!("{} isn't a whole number", file.display()))
    })?;
    Ok(Some(number))
}

/// The list in the file MANIFEST, and the name of the key, one of KEYS, that
/// signed it.  Both files are read once: what was checked is what is used.
fn signed(manifest: &Path, keys: &keys::Keys) -> Result<(Manifest, &'static str), Stop> {
    // autorewritten
    let shown = manifest.display();
    let (dir, name) = place(manifest, "bad_manifest")?;
    let bytes = small(&dir, name, MANIFEST_MAX)?;
    let signature = small(&dir, &format!("{name}.minisig"), SIGNATURE_MAX)?;
    let key = std::str::from_utf8(&signature)
        .ok()
        .and_then(|s| keys::signed_by(keys, &bytes, s))
        .ok_or_else(|| {
            failed(
                "bad_signature",
                format!("{shown} isn't signed with BackOtter's release keys: don't use it or the files with it. Download both again; if this comes back, tell BackOtter"),
            )
        })?;
    match manifest::parse(&bytes) {
        Ok(list) => Ok((list, key)),
        Err(Wrong::Newer(n)) => Err(refused(
            "newer_manifest",
            format!(
                "the list of releases is in a newer form (schema {n}) than this BackOtter reads: install the new version by hand from https://kotter.dev/"
            ),
        )),
        Err(Wrong::Bad(e)) => Err(failed(
            "bad_manifest",
            format!("{shown} isn't a list of a BackOtter release: {e}"),
        )),
    }
}

/// The entry in RELEASE of the file PATH, once PATH is found to be that
/// released file.  PATH is root's own copy of a download, under its released
/// name.  A caller that needs a file of one kind, platform or architecture
/// goes by the entry, never by the name.
///
/// # Errors
///
/// It isn't that file, or others could change it: it may not be used.
pub fn check_file<'a>(release: &'a Checked, path: &Path) -> Result<&'a Entry, Stop> {
    check_open(release, path).map(|(_, entry)| entry)
}

/// `check_file`, and the open file that was checked, back at its start.
///
/// # Errors
///
/// As `check_file`.
pub fn check_open<'a>(release: &'a Checked, path: &Path) -> Result<(File, &'a Entry), Stop> {
    // autorewritten
    let bad = |text: String| failed("bad_file", text);
    let want = release
        .manifest
        .files
        .iter()
        .find(|f| path.file_name() == Some(OsStr::new(&f.name)))
        .ok_or_else(|| bad(format!("{} isn't in this release", path.display())))?;
    let (dir, name) = place(path, "bad_file")?;
    let (mut file, size) = opened(&dir, name, "bad_file")?;
    let right_size = |n: u64| {
        if n == want.size {
            Ok(())
        } else {
            Err(bad(format!(
                "{name} is {n} bytes, the release says {}: cut short, or another file",
                want.size
            )))
        }
    };

    // Its size first: a huge or cut file isn't read.
    right_size(size)?;
    let mut hash = bko_holt::bytes::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    // One that grows meanwhile is given up once it is too long.
    while hash.len() <= want.size {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hash.update(&buf[..n]),
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(bad(format!("{name}: {e}"))),
        }
    }
    // Again, by what was read: the file may have changed since.
    right_size(hash.len())?;
    let got = hash.hex();
    if got != want.sha256 {
        return Err(bad(format!(
            "{name} isn't the released file (SHA-256 {got}, the release says {})",
            want.sha256
        )));
    }
    file.rewind().map_err(|e| bad(format!("{name}: {e}")))?;
    Ok((file, want))
}

/// `verify-release`: the checks, then the text to print.
///
/// # Errors
///
/// As `checked` and `check_file`: the first check that fails.
pub fn verify(ask: &Ask, here: &Here<'_>) -> Result<String, Stop> {
    // autorewritten
    let release = checked(&ask.manifest, ask.older, here)?;
    for file in &ask.files {
        check_file(&release, file)?;
    }
    Ok(if ask.list {
        for_scripts(&release.manifest)
    } else {
        for_people(&release, &ask.files)
    })
}

/// Writes TEXT, the answer of `verify`, to OUT.
///
/// # Errors
///
/// Not all of it could be written: a script must not take a part of the list
/// for the whole.
pub fn answer(out: &mut impl std::io::Write, text: &str) -> Result<(), Stop> {
    crate::api::write_whole(out, text)
        .map_err(|e| failed("stdout", format!("can't write the answer: {e}")))
}

/// What RELEASE is, then a line for each of FILES, all of them checked.
fn for_people(release: &Checked, files: &[PathBuf]) -> String {
    // autorewritten
    let m = &release.manifest;
    let mut out = format!(
        "BackOtter release {}, version {}, of {}: signed with the {} key.",
        m.number, m.version, m.date, release.key
    );
    if release.first {
        out += " No earlier release was checked on this computer.";
    }
    out += "\n";
    if let Some(than) = &release.older {
        let _ = writeln!(
            out,
            "It is older than {than}, and taken because of --older."
        );
    }
    for name in files.iter().filter_map(|f| f.file_name()) {
        let _ = writeln!(out, "{}: as released.", name.display());
    }
    out
}

/// A line for the release, for each file, and for each architecture that has
/// no Linux image.  One space parts a line's fields: none is empty or holds
/// one.  A script skips a line whose first word it doesn't know, so later
/// versions can add some.
fn for_scripts(m: &Manifest) -> String {
    // autoreviewed: original kept
    let mut out = format!("release {} {} {}\n", m.number, m.version, m.date);
    for f in &m.files {
        let _ = writeln!(
            out,
            "file {} {} {} {} {} {} {} {}",
            f.kind, f.platform, f.arch, f.version, f.size, f.sha256, f.name, f.url
        );
    }
    for arch in &m.no_image {
        let _ = writeln!(out, "no-image {arch}");
    }
    out
}

/// The real path of P's folder, one that only root can change, and P's name
/// in it.  P must name the folder by that path, the one that `closed_dir`
/// checks: whoever owns a link on the way could turn it elsewhere after the
/// check.  CODE is for a P that names no file, or whose folder isn't there.
fn place<'a>(p: &'a Path, code: &'static str) -> Result<(PathBuf, &'a str), Stop> {
    // autorewritten
    let bad = |why: &dyn std::fmt::Display| failed(code, format!("{}: {why}", p.display()));
    let name = p
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| bad(&"not a file's name"))?;
    let dir = match p.parent() {
        Some(d) if !d.as_os_str().is_empty() => d,
        _ => Path::new("."),
    };
    // (For CODE: `closed_dir`'s own error would become `not_closed`.)
    std::fs::metadata(dir).map_err(|e| bad(&e))?;
    let real = closed_dir(dir).map_err(|e| not_closed(&e))?;
    // (A "." or a doubled slash makes no difference here; a link or ".." does.)
    if std::path::absolute(dir).map_err(|e| bad(&e))? != real {
        return Err(refused(
            "not_closed",
            format!(
                "{} is reached through a link or \"..\": name the real folder, {}",
                dir.display(),
                real.display()
            ),
        ));
    }
    Ok((real, name))
}

/// The plain file NAME in DIR, which others can't change, and its size.  CODE
/// is for one that isn't there.
fn opened(dir: &Path, name: &str, code: &'static str) -> Result<(File, u64), Stop> {
    let p = dir.join(name);
    let bad = |e: std::io::Error| failed(code, format!("{}: {e}", p.display()));
    // (For CODE, as in `place`.  A link is there, even one to nothing: `open_closed` refuses it.)
    std::fs::symlink_metadata(&p).map_err(bad)?;
    let file = open_closed(dir, name).map_err(|e| not_closed(&e))?;
    let size = file.metadata().map_err(bad)?.len();
    Ok((file, size))
}

/// WHY a file or a folder can't be trusted to stay as it is, and what to do
/// about it.
fn not_closed(why: &str) -> Stop {
    refused(
        "not_closed",
        format!(
            "{why}: copy the files as root (cp, not mv or chown) into a folder that only root can write, and check the copies"
        ),
    )
}

/// The bytes of the list or of its signature, NAME in DIR: at most MAX.
fn small(dir: &Path, name: &str, max: u64) -> Result<Vec<u8>, Stop> {
    // autorewritten
    let (file, size) = opened(dir, name, "bad_manifest")?;
    let bad = |why: String| {
        let p = dir.join(name);
        failed("bad_manifest", format!("{}: {why}", p.display()))
    };
    let too_long = || bad(format!("over {max} bytes: not a release's"));
    if size > max {
        return Err(too_long());
    }
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| bad(e.to_string()))?;
    // It may have grown since.
    if bytes.len() as u64 > max {
        return Err(too_long());
    }
    Ok(bytes)
}
