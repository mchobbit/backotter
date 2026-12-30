//! Setup step 2: the bundle installed (docs/design/bko-backup.md, decision
//! 4, open question 2).  The bundle is the `backup-bin` set
//! (`SHA256SUMS` naming `linux-<arch>/{bko-backup, bko-holt, rustic-bko}`),
//! as the release tarball and the image's partition 1 carry it; or an
//! installed bundle (the names plain).  Setup runs the bundle's own
//! bko-backup: the source is the folder it runs from, its `SHA256SUMS`
//! there or one folder up (the tarball's top).  Every file is checked
//! against the sums before anything is copied, and the running program
//! must be the bundle's bko-backup.  `/usr/local/lib` and
//! `/usr/local/sbin` (and the folders above) must be closed to other
//! users before anything is written, and a folder that holds others' files
//! too isn't replaced (`only_ours`).  The copy goes to
//! `/usr/local/lib/backotter/`, written whole beside it, checked, then
//! swapped in at once (the sums flat), and `/usr/local/sbin/bko-backup` is
//! a link to the installed bko-backup, for people to type (the timer and
//! the cron line run the bundle's path).  Then `bundle::verify` checks it
//! as every run does.
//!
//! A bundle may hold a fourth file, the script `backotter-get`
//! (docs/design/distribution.md, "Built (DI4)"), linked in
//! `/usr/local/bin` if that is closed to other users.  One without it is
//! as good: the image's may be.
//!
//! The package's bko-backup (`/usr/libexec/backotter/`, run/place.rs)
//! copies and links nothing: its bundle is checked where it is
//! (`in_place`), and what else a person may start by typing `bko-backup` is
//! said (`first_on_path`).

use crate::exit::{Exit, Stop};
use crate::run::bundle::{self, HOLT, RUSTIC, SUMS};
use crate::run::place::beside;
use std::fmt::Write as _;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub const BACKUP: &str = "bko-backup";

/// The bundle's three programs.
pub const FILES: [&str; 3] = [BACKUP, HOLT, RUSTIC];

/// The script that upgrades and removes this program: in a bundle when its
/// sums name it.  No program of the bundle starts it.
pub const GET: &str = "backotter-get";

/// The folders of the tarball's two links (run/place.rs): `SBIN/bko-backup`
/// and `BIN/backotter-get`.
#[derive(Debug, Clone)]
pub struct Links {
    pub sbin: PathBuf,
    pub bin: PathBuf,
}

/// The `linux-<arch>` folder name for this machine's architecture.
pub fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

fn fail(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Failed, "bundle", text)
}

/// A bundle found: each of `FILES`, and `GET` if it has one, with where it
/// is and its sum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub sums: PathBuf,
    pub files: Vec<(String, PathBuf, String)>,
}

/// The bundle around FOLDER, for ARCH: `FOLDER/SHA256SUMS`, else (FOLDER
/// being the tarball's `linux-ARCH`) `FOLDER/../SHA256SUMS`.  Either names
/// the files plain (they are beside it) or under `linux-ARCH/`.
///
/// # Errors
///
/// No sums, or sums that don't name the three programs for ARCH.
pub fn find(folder: &Path, arch: &str) -> Result<Source, Stop> {
    // autorewritten
    let mut tried = Vec::new();
    for top in folder.ancestors().take(2) {
        let sums = top.join(SUMS);
        match std::fs::read_to_string(&sums) {
            Ok(text) => return source_named_by(sums, &text, top, arch),
            // (Also one that can't be read, or isn't text.)
            Err(_) => tried.push(sums.display().to_string()),
        }
    }
    Err(fail(format!(
        "no bundle here: none of {} is there (run the bko-backup of a backup-bin set, from its tarball or a stick)",
        tried.join(", ")
    )))
}

/// The bundle for ARCH that TEXT, what SUMS in the folder TOP holds, names.
/// Other architectures' files and other names are passed over.
fn source_named_by(sums: PathBuf, text: &str, top: &Path, arch: &str) -> Result<Source, Stop> {
    // autorewritten
    let at = sums.display();
    let ours = format!("linux-{arch}");
    let mut files = Vec::new();
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        let (hash, name) = l
            .split_once("  ")
            .or_else(|| l.split_once(" *"))
            .filter(|(hash, _)| crate::rustic::parse::is_id(hash))
            .ok_or_else(|| fail(format!("{at}: {l:?} isn't `HASH  NAME`")))?;
        let name = name.trim_end();
        let base = match name.split_once('/') {
            Some((dir, base)) if dir == ours => base,
            Some(_) => continue,
            None => name,
        };
        if FILES.contains(&base) || base == GET {
            files.push((base.to_string(), top.join(name), hash.to_string()));
        }
    }
    for need in FILES.into_iter().chain([GET]) {
        match files.iter().filter(|(name, _, _)| name == need).count() {
            1 => {}
            0 if need == GET => {}
            0 => return Err(fail(format!("{at} doesn't name {need} for {ours}"))),
            _ => return Err(fail(format!("{at} names {need} for {ours} twice"))),
        }
    }
    Ok(Source { sums, files })
}

/// Each file of SRC read and checked against its sum; RUNNING, the
/// running program's bytes, must be its bko-backup.
///
/// # Errors
///
/// A file that can't be read or has another sum; another bko-backup
/// running.
fn read_checked(src: &Source, running: &[u8]) -> Result<Vec<(String, Vec<u8>, String)>, Stop> {
    // autorewritten
    let mut out = Vec::new();
    for (name, path, want) in &src.files {
        let at = path.display();
        let bytes = std::fs::read(path).map_err(|e| fail(format!("{at}: {e}")))?;
        let got = bko_holt::bytes::sha256_hex(&bytes);
        if got != *want {
            return Err(fail(format!(
                "{at} has SHA-256 {got}, {} says {want}: the bundle is damaged",
                src.sums.display()
            )));
        }
        if name == BACKUP && bytes != running {
            return Err(fail(format!(
                "this bko-backup isn't the bundle's {at}: run that one instead"
            )));
        }
        out.push((name.clone(), bytes, got));
    }
    Ok(out)
}

/// The nearest of P and the folders above it that is there (none: the
/// last of them).
fn nearest(p: &Path) -> &Path {
    let mut at = p;
    while std::fs::symlink_metadata(at).is_err()
        && let Some(up) = at.parent()
    {
        at = up;
    }
    at
}

/// Whether DEST and LINKS' `sbin` can hold what root runs: each, or the
/// nearest folder above it that is there, and every folder above that,
/// belongs to root (or this user) and no one else can write it
/// (`bundle::verify`'s rule).  (`bin` isn't asked: `commit` makes no link
/// in an open one.)  And `SBIN/bko-backup` is a link or isn't there.
/// Checked before anything is written: a group that could write
/// /usr/local/sbin could replace the link root runs, and the bundle there
/// now stays when the new one's link can't be made.
///
/// # Errors
///
/// Exit 1, naming the folder or the file and what to do.
pub fn check_places(dest: &Path, links: Option<&Links>) -> Result<(), Stop> {
    // autorewritten
    let closed = |p: &Path| {
        bundle::closed_dir(nearest(p)).map_err(|e| {
            fail(format!(
                "{e}: the bundle can't be installed there safely (chmod go-w, chown root, then run this again)"
            ))
        })
    };
    closed(dest)?;
    let Some(Links { sbin, .. }) = links else {
        return Ok(());
    };
    closed(sbin)?;
    let at = sbin.join(BACKUP);
    if occupied(&at)? {
        return Err(fail(format!(
            "{} is there and isn't a link to the bundle's: move it away, then run this again",
            at.display()
        )));
    }
    Ok(())
}

/// DEST is about to be replaced and removed: it must hold nothing but a
/// bundle's own files.
///
/// # Errors
///
/// Exit 3, naming (some of) the others; exit 1: it can't be read.
fn only_ours(dest: &Path) -> Result<(), Stop> {
    // autorewritten
    const SHOWN: usize = 5;
    let cant = |e: std::io::Error| fail(format!("{}: {e}", dest.display()));
    let entries = match std::fs::read_dir(dest) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(cant(e)),
    };
    let mut others = Vec::new();
    for entry in entries {
        let name = entry.map_err(cant)?.file_name();
        let mut ours = FILES.into_iter().chain([SUMS, GET]);
        if !ours.any(|n| name == n) {
            others.push(name.to_string_lossy().into_owned());
        }
    }
    if others.is_empty() {
        return Ok(());
    }
    others.sort();
    if others.len() > SHOWN {
        others.truncate(SHOWN);
        others.push("...".into());
    }
    Err(Stop::new(
        Exit::Refused,
        "other_files",
        format!(
            "{} also has files that aren't BackOtter's, and they would be deleted with it: {} (move them away, then run this again)",
            dest.display(),
            others.join(", ")
        ),
    ))
}

/// Whether something that isn't a link is at AT: not ours.
fn occupied(at: &Path) -> Result<bool, Stop> {
    match std::fs::symlink_metadata(at) {
        Ok(m) => Ok(!m.is_symlink()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(fail(format!("{}: {e}", at.display()))),
    }
}

/// Writes BYTES as NAME in DIR, mode MODE whatever the umask: `.NAME.new`
/// made new (never through a link), synced, renamed over NAME.
fn put(dir: &Path, name: &str, bytes: &[u8], mode: u32) -> Result<(), String> {
    // autorewritten
    let new = dir.join(format!(".{name}.new"));
    let at = dir.join(name);
    let write = || {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&new)?;
        f.set_permissions(std::fs::Permissions::from_mode(mode))?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&new, &at)
    };
    let _ = std::fs::remove_file(&new);
    write().map_err(|e| {
        let _ = std::fs::remove_file(&new);
        format!("can't write {}: {e}", at.display())
    })
}

/// DIR and each missing folder above it made, 0755 whatever the umask.
fn make_dirs(dir: &Path) -> Result<(), Stop> {
    let missing: Vec<&Path> = dir.ancestors().take_while(|d| !d.is_dir()).collect();
    for d in missing.into_iter().rev() {
        std::fs::create_dir(d)
            .and_then(|()| std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)))
            .map_err(|e| fail(format!("can't make {}: {e}", d.display())))?;
    }
    Ok(())
}

/// P removed, whatever it is, if it is there: never a link followed.
/// Whether it was there.
fn remove(p: &Path) -> Result<bool, Stop> {
    // autorewritten
    let Ok(m) = std::fs::symlink_metadata(p) else {
        return Ok(false);
    };
    let removed = if m.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    };
    removed
        .map(|()| true)
        .map_err(|e| fail(format!("can't remove {}: {e}", p.display())))
}

/// Linux's numbers for `exchange` not to be had: the file system can't
/// (EINVAL, or EOPNOTSUPP), or the kernel hasn't got the call (ENOSYS).
const EINVAL: i32 = 22;
const ENOSYS: i32 = 38;
const EOPNOTSUPP: i32 = 95;

/// FROM put at TO in one step: exchanged with what is at TO
/// (`renameat2(RENAME_EXCHANGE)`, so TO is never missing nor mixed), the
/// earlier one then at FROM; where the kernel or file system can't
/// exchange, TO moved aside first, then FROM renamed (a moment without
/// TO).  Ok(true): something was at TO and is now at FROM.
fn swap_in(from: &Path, to: &Path) -> std::io::Result<bool> {
    // autorewritten
    if std::fs::symlink_metadata(to).is_err() {
        std::fs::rename(from, to)?;
        return Ok(false);
    }
    match exchange(from, to) {
        Ok(()) => return Ok(true),
        // No exchange here: in steps, below.
        Err(e) if matches!(e.raw_os_error(), Some(EINVAL | ENOSYS | EOPNOTSUPP)) => {}
        Err(e) => return Err(e),
    }
    // (`.NAME.old`: `clear_leftovers` looks for this name after a stopped swap.)
    let aside = from.with_extension("old");
    let _ = std::fs::remove_dir_all(&aside);
    std::fs::rename(to, &aside)?;
    std::fs::rename(from, to).inspect_err(|_| {
        let _ = std::fs::rename(&aside, to);
    })?;
    std::fs::rename(&aside, from)?;
    Ok(true)
}

/// A and B change places in one step (Linux's renameat2, by its number: not
/// every C library has it).
#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn exchange(a: &Path, b: &Path) -> std::io::Result<()> {
    // autorewritten
    use std::ffi::{CString, c_int, c_long, c_uint};
    use std::os::unix::ffi::OsStrExt;
    const SYS_RENAMEAT2: c_long = if cfg!(target_arch = "x86_64") {
        316
    } else {
        276
    };
    const AT_FDCWD: c_int = -100;
    const RENAME_EXCHANGE: c_uint = 2;
    // SAFETY: syscall(2) is variadic in C; renameat2 takes two directory
    // descriptors, two NUL-terminated paths and flags.
    unsafe extern "C" {
        fn syscall(n: c_long, ...) -> c_long;
    }
    let a = CString::new(a.as_os_str().as_bytes())?;
    let b = CString::new(b.as_os_str().as_bytes())?;
    // SAFETY: A and B are NUL-terminated and live through the call.
    let r = unsafe {
        syscall(
            SYS_RENAMEAT2,
            AT_FDCWD,
            a.as_ptr(),
            AT_FDCWD,
            b.as_ptr(),
            RENAME_EXCHANGE,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// ENOSYS: `swap_in` then does without.
#[cfg(not(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
fn exchange(_a: &Path, _b: &Path) -> std::io::Result<()> {
    Err(std::io::Error::from_raw_os_error(ENOSYS))
}

/// A link to TO in DIR, by TO's name: made, or one to elsewhere replaced.
/// (`occupied` was asked before: what isn't a link is not ours.)  The line
/// said, if it wasn't there already.
fn link(to: &Path, dir: &Path) -> Result<Vec<String>, Stop> {
    // autorewritten
    let name = to.file_name().unwrap_or_default();
    let at = dir.join(name);
    if std::fs::read_link(&at).is_ok_and(|now| now == to) {
        return Ok(Vec::new());
    }
    make_dirs(dir)?;
    let new = dir.join(format!(".{}.new", name.display()));
    let _ = std::fs::remove_file(&new);
    std::os::unix::fs::symlink(to, &new)
        .and_then(|()| std::fs::rename(&new, &at))
        .map_err(|e| {
            fail(format!(
                "can't link {} to {}: {e}",
                at.display(),
                to.display()
            ))
        })?;
    Ok(vec![format!("{} links to {}", at.display(), to.display())])
}

/// A bundle written and checked, not yet in its place (`stage`): setup
/// runs its rustic-bko meanwhile, and `commit` puts it in place once the
/// repository is judged and made.  Dropped uncommitted, a new one is
/// removed: the earlier bundle stays as it was.
pub struct Staged {
    dest: PathBuf,
    held: Held,
}

/// Which bundle a `Staged` holds, and so where it is.
enum Held {
    /// A new one, still in this folder, `.NAME.new` beside DEST.
    New(PathBuf),
    /// The new one, swapped in: at DEST.
    Installed,
    /// The one at DEST, which is the same.
    Same,
    /// The package's (`in_place`), at DEST: its sums when it was checked.
    Package(Vec<(String, String)>),
}

impl Staged {
    /// Where the bundle's programs are until `commit`.
    pub fn dir(&self) -> &Path {
        match &self.held {
            Held::New(new) => new,
            Held::Installed | Held::Same | Held::Package(_) => &self.dest,
        }
    }

    /// The bundle put in DEST's place in one step (`swap_in`), the earlier
    /// one removed after; then checked as runs check it, and LINKS to it
    /// (None: the package's, which has its own).  The lines said.
    ///
    /// # Errors
    ///
    /// Exit 1: it couldn't be put in place, `bundle::verify` refuses it,
    /// or something else is at the link's place (the earlier one stays).
    /// Exit 3: as `only_ours`.
    pub fn commit(mut self, links: Option<&Links>) -> Result<Vec<String>, Stop> {
        // autorewritten
        if links.is_some() {
            check_places(&self.dest, links)?;
        }
        self.swap()?;
        let now = bundle::verify(&self.dest)?;
        let dest = self.dest.display();
        let mut said = vec![match &self.held {
            Held::New(_) | Held::Installed => {
                format!("installed the bundle (bko-backup, bko-holt, rustic-bko) in {dest}")
            }
            Held::Same => format!("the bundle in {dest} is this one"),
            Held::Package(sums) if *sums == now => format!("the package's bundle stays in {dest}"),
            Held::Package(_) => format!(
                "the package's bundle in {dest} was upgraded while setup ran: the backups from now on use the new one"
            ),
        }];
        if let Some(Links { sbin, bin }) = links {
            said.extend(link(&self.dest.join(BACKUP), sbin)?);
            let has_get = now.iter().any(|(n, _)| n == GET);
            said.extend(link_or_unlink_get(&self.dest.join(GET), bin, has_get)?);
        }
        Ok(said)
    }

    /// A new bundle put in DEST's place and, once that is on the disk, the
    /// earlier one removed.
    fn swap(&mut self) -> Result<(), Stop> {
        // autorewritten
        let Held::New(new) = &self.held else {
            return Ok(());
        };
        let new = new.clone();
        only_ours(&self.dest)?;
        let had = swap_in(&new, &self.dest)
            .map_err(|e| fail(format!("can't put {} in place: {e}", self.dest.display())))?;
        // At once: what is at NEW from here on isn't `drop`'s to remove.
        self.held = Held::Installed;
        sync_folder(self.dest.parent().unwrap_or(Path::new("/")))?;
        if had {
            let _ = std::fs::remove_dir_all(&new);
        }
        Ok(())
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        if let Held::New(new) = &self.held {
            let _ = std::fs::remove_dir_all(new);
        }
    }
}

/// What was made, renamed or removed in DIR is on the disk.
fn sync_folder(dir: &Path) -> Result<(), Stop> {
    std::fs::File::open(dir)
        .and_then(|d| d.sync_all())
        .map_err(|e| fail(format!("{}: {e}", dir.display())))
}

/// BIN's link to GET, the installed backotter-get: made where it may be if
/// this bundle has the script, else an earlier bundle's removed.  The line
/// said, if any.
fn link_or_unlink_get(get: &Path, bin: &Path, has_get: bool) -> Result<Vec<String>, Stop> {
    // autorewritten
    let link_path = bin.join(GET);
    let at = link_path.display();
    let linked = || std::fs::read_link(&link_path).is_ok_and(|to| to == get);
    if !has_get {
        if !linked() {
            return Ok(Vec::new());
        }
        std::fs::remove_file(&link_path).map_err(|e| fail(format!("can't remove {at}: {e}")))?;
        return Ok(vec![format!("removed {at}: this bundle has none")]);
    }
    if occupied(&link_path)? {
        // DECISION(own-backotter-get-stays): a file of the user's own at the link's place
        // stays, and that is said, as BackOtter never starts it from there.
        // Alternative: refuse, as for bko-backup. Default, not asked.
        return Ok(vec![format!(
            "{at} isn't a link to the bundle's, and stays as it is: the installed one is {}",
            get.display()
        )]);
    }
    if linked() {
        // (In an open folder too.)
        return Ok(Vec::new());
    }
    if let Err(e) = bundle::closed_dir(nearest(bin)) {
        // DECISION(no-link-in-an-open-folder): where others can write in the link's folder,
        // the link isn't made, and that is said: root never starts anything by it.
        // Alternative: refuse, as for bko-backup's. Default, not asked.
        return Ok(vec![format!(
            "{at} isn't made: {e}. The installed one is {}",
            get.display()
        )]);
    }
    link(get, bin)
}

/// SRC, RUNNING the running program's bytes, made ready to go to DEST: a
/// new bundle is written whole into a folder beside DEST (`.NAME.new`,
/// 0755), synced and checked as runs check it; the same bundle there
/// already is taken as it is.  Nothing at DEST changes until `commit`, so
/// an install that stops leaves the earlier bundle or the new one, never a
/// mix.
///
/// # Errors
///
/// Exit 1: a folder others could write or a file at the link's place
/// (`check_places`), a source file that isn't the one its sums name, a
/// write that failed, or a bundle `bundle::verify` refuses.  Exit 3: as
/// `only_ours`.
pub fn stage(
    src: &Source,
    dest: &Path,
    links: Option<&Links>,
    running: &[u8],
) -> Result<Staged, Stop> {
    // autorewritten
    check_places(dest, links)?;
    let files = read_checked(src, running)?;
    // Setup may run from DEST itself: there is nothing to put right with then,
    // good or not (`commit` says).  Both are always worked out, so that DEST is
    // looked at in the same way in either case.
    let runs_from_dest = src.files.iter().all(|(n, at, _)| {
        std::fs::canonicalize(at).ok() == std::fs::canonicalize(dest.join(n)).ok()
    });
    let same = holds_already(dest, &files);
    if runs_from_dest || same {
        return Ok(Staged {
            dest: dest.to_path_buf(),
            held: Held::Same,
        });
    }
    let (Some(parent), Some(new)) = (dest.parent(), beside(dest)) else {
        return Err(fail(format!("{} names no folder", dest.display())));
    };
    only_ours(dest)?;
    make_dirs(parent)?;
    remove(&new)?; // (a stopped install's)
    std::fs::DirBuilder::new()
        .mode(0o755)
        .create(&new)
        .map_err(|e| fail(format!("can't make {}: {e}", new.display())))?;
    // From here on, dropped: removed.
    let staged = Staged {
        dest: dest.to_path_buf(),
        held: Held::New(new),
    };
    write_bundle(staged.dir(), &files)?;
    Ok(staged)
}

/// Whether the bundle in DEST is good and has each of FILES (name, bytes,
/// sum).
fn holds_already(dest: &Path, files: &[(String, Vec<u8>, String)]) -> bool {
    // autorewritten
    let Ok(text) = std::fs::read_to_string(dest.join(SUMS)) else {
        return false;
    };
    let Ok(named) = bundle::parse(&text) else {
        return false;
    };
    files
        .iter()
        .all(|(n, _, h)| named.iter().any(|(m, g)| m == n && g == h))
        && bundle::verify(dest).is_ok()
}

/// FILES (name, bytes, sum) and their sums written into DIR, a new folder
/// (0755 whatever the umask), synced and checked as runs check them.
fn write_bundle(dir: &Path, files: &[(String, Vec<u8>, String)]) -> Result<(), Stop> {
    // autorewritten
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o755))
        .map_err(|e| fail(format!("{}: {e}", dir.display())))?;
    let mut sums = String::new();
    for (name, bytes, hash) in files {
        put(dir, name, bytes, 0o755).map_err(fail)?;
        let _ = writeln!(sums, "{hash}  {name}");
    }
    put(dir, SUMS, sums.as_bytes(), 0o644).map_err(fail)?;
    sync_folder(dir)?;
    bundle::verify(dir)?;
    Ok(())
}

/// `stage`, then `commit`: SRC installed into DEST, linked from LINKS.
///
/// # Errors
///
/// As theirs.
pub fn install(
    src: &Source,
    dest: &Path,
    links: Option<&Links>,
    running: &[u8],
) -> Result<Vec<String>, Stop> {
    stage(src, dest, links, running)?.commit(links)
}

/// What a killed install left beside DEST removed: the bundle it was
/// writing, or the earlier one (`swap_in`).  The lines said.
///
/// # Errors
///
/// Exit 1: it can't be removed.
pub fn clear_leftovers(dest: &Path) -> Result<Vec<String>, Stop> {
    // autoreviewed: original kept
    let mut said = Vec::new();
    if let Some(new) = beside(dest) {
        for p in [new.with_extension("old"), new] {
            if remove(&p)? {
                said.push(format!("removed {}, a stopped install's", p.display()));
            }
        }
    }
    Ok(said)
}

/// The package's bundle in DIR, taken where it is: checked as runs check
/// it, its bko-backup the running program (its bytes RUNNING).  `commit`
/// then only checks it again.
///
/// # Errors
///
/// Exit 1: `bundle::verify` refuses it, or its sums name no bko-backup;
/// exit 4 (`upgraded`): they name another than the running one, the package
/// having been upgraded since it started.
pub fn in_place(dir: &Path, running: &[u8]) -> Result<Staged, Stop> {
    let sums = bundle::verify(dir)?;
    let named = sums.iter().find(|(n, _)| n == BACKUP);
    let running = bko_holt::bytes::sha256_hex(running);
    bundle::same_sum(dir, named.map(|(_, h)| h.as_str()), &running)?;
    Ok(Staged {
        dest: dir.to_path_buf(),
        held: Held::Package(sums),
    })
}

/// What SBIN's `bko-backup` (`/usr/local/sbin`, before the package's
/// `/usr/sbin` on PATH) is, when it isn't OURS, the package's: a link a
/// tarball's setup left, a script.  It is said, never removed: the timer
/// and the cron line name OURS by its path.
pub fn first_on_path(sbin: &Path, ours: &Path) -> Option<String> {
    // autorewritten
    let at = sbin.join(BACKUP);
    std::fs::symlink_metadata(&at).ok()?;
    let Ok(real) = std::fs::canonicalize(&at) else {
        return Some(format!(
            "{} is a link to a program that is gone (an earlier setup from a tarball leaves one): remove it",
            at.display()
        ));
    };
    if std::fs::canonicalize(ours).is_ok_and(|ours| ours == real) {
        return None;
    }
    Some(format!(
        "{} is another program, and typing `bko-backup` may start it instead of the package's: remove or rename it",
        at.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn links(tp: &Path) -> Links {
        Links {
            sbin: tp.join("sbin"),
            bin: tp.join("bin"),
        }
    }

    /// A backup-bin set in DIR: SHA256SUMS at the top, the programs in
    /// linux-ARCH/ (and an arm64 line the amd64 install passes over).
    fn set(dir: &Path, arch: &str) -> PathBuf {
        let sub = dir.join(format!("linux-{arch}"));
        std::fs::create_dir_all(&sub).unwrap();
        let mut sums = String::new();
        for n in FILES {
            let b = format!("{n} program");
            std::fs::write(sub.join(n), &b).unwrap();
            let _ = writeln!(
                sums,
                "{}  linux-{arch}/{n}",
                bko_holt::bytes::sha256_hex(b.as_bytes())
            );
        }
        let _ = writeln!(sums, "{}  linux-other/bko-holt", "0".repeat(64));
        std::fs::write(dir.join(SUMS), sums).unwrap();
        sub
    }

    #[test]
    fn found_and_installed() {
        let t = bko_holt::testutil::TempDir::new("bkob-install");
        let tp = t.path();
        std::fs::set_permissions(tp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sub = set(&tp.join("tar"), "amd64");
        let src = find(&sub, "amd64").unwrap();
        assert_eq!(src.files.len(), 3);
        assert!(find(&sub, "riscv64").is_err());
        let dest = tp.join("lib/backotter");
        let links = links(tp);
        let sbin = links.sbin.clone();
        let said = install(&src, &dest, Some(&links), b"bko-backup program").unwrap();
        assert!(said[0].starts_with("installed the bundle"), "{said:?}");
        for n in FILES {
            let m = std::fs::metadata(dest.join(n)).unwrap();
            assert_eq!(m.permissions().mode() & 0o7777, 0o755, "{n}");
        }
        let sums = std::fs::read_to_string(dest.join(SUMS)).unwrap();
        assert!(sums.lines().all(|l| !l.contains('/')), "{sums}");
        assert_eq!(
            std::fs::read_link(sbin.join(BACKUP)).unwrap(),
            dest.join(BACKUP)
        );
        // Again: the same bundle, nothing written.
        let said = install(&src, &dest, Some(&links), b"bko-backup program").unwrap();
        assert_eq!(
            said,
            [format!("the bundle in {} is this one", dest.display())]
        );
        // From the installed folder itself (setup run again from it).
        let inst = find(&dest, "amd64").unwrap();
        install(&inst, &dest, Some(&links), b"bko-backup program").unwrap();
        // Another bundle: swapped in whole, nothing left beside it.
        let sub2 = tp.join("tar2/linux-amd64");
        std::fs::create_dir_all(&sub2).unwrap();
        let mut sums = String::new();
        for n in FILES {
            let b = format!("{n} program, version 2");
            std::fs::write(sub2.join(n), &b).unwrap();
            let _ = writeln!(
                sums,
                "{}  linux-amd64/{n}",
                bko_holt::bytes::sha256_hex(b.as_bytes())
            );
        }
        std::fs::write(tp.join("tar2").join(SUMS), sums).unwrap();
        let src2 = find(&sub2, "amd64").unwrap();
        let said = install(&src2, &dest, Some(&links), b"bko-backup program, version 2").unwrap();
        assert!(said[0].starts_with("installed the bundle"), "{said:?}");
        assert_eq!(
            std::fs::read(dest.join(HOLT)).unwrap(),
            b"bko-holt program, version 2"
        );
        bundle::verify(&dest).unwrap();
        let left: Vec<String> = std::fs::read_dir(tp.join("lib"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(left, ["backotter"], "{left:?}");
    }

    #[test]
    fn open_folders_refused_first() {
        let t = bko_holt::testutil::TempDir::new("bkob-install-open");
        let tp = t.path();
        std::fs::set_permissions(tp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sub = set(&tp.join("tar"), "amd64");
        let src = find(&sub, "amd64").unwrap();
        // A group could write the sbin folder: nothing written anywhere.
        let links = links(tp);
        let sbin = links.sbin.clone();
        std::fs::create_dir(&sbin).unwrap();
        std::fs::set_permissions(&sbin, std::fs::Permissions::from_mode(0o775)).unwrap();
        let dest = tp.join("lib/backotter");
        let e = install(&src, &dest, Some(&links), b"bko-backup program").unwrap_err();
        assert!(e.text.contains("can be written by other users"), "{e:?}");
        assert!(!tp.join("lib").exists());
        // The bin folder isn't asked: nothing of this bundle goes there.
        std::fs::set_permissions(&sbin, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::create_dir(&links.bin).unwrap();
        std::fs::set_permissions(&links.bin, std::fs::Permissions::from_mode(0o775)).unwrap();
        install(&src, &dest, Some(&links), b"bko-backup program").unwrap();
        // The lib folder's parent open: refused as well.
        let open = tp.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        let dest = open.join("lib/backotter");
        let e = install(&src, &dest, Some(&links), b"bko-backup program").unwrap_err();
        assert!(e.text.contains("can be written by other users"), "{e:?}");
        assert!(!open.join("lib").exists());
    }

    #[test]
    fn refusals() {
        let t = bko_holt::testutil::TempDir::new("bkob-install-bad");
        let tp = t.path();
        std::fs::set_permissions(tp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let sub = set(&tp.join("tar"), "amd64");
        let src = find(&sub, "amd64").unwrap();
        let dest = tp.join("lib");
        // Another bko-backup running.
        let e = install(&src, &dest, None, b"another").unwrap_err();
        assert!(e.text.contains("isn't the bundle's"), "{e:?}");
        assert!(!dest.exists());
        // A damaged file: nothing copied.
        std::fs::write(sub.join(HOLT), b"changed").unwrap();
        let e = install(&src, &dest, None, b"bko-backup program").unwrap_err();
        assert!(e.text.contains("the bundle is damaged"), "{e:?}");
        assert!(!dest.exists());
        // No sums at all.
        let e = find(&tp.join("nothing"), "amd64").unwrap_err();
        assert!(e.text.contains("no bundle here"), "{e:?}");
        // A file at the link's place that isn't ours.
        let sub = set(&tp.join("tar2"), "amd64");
        let src = find(&sub, "amd64").unwrap();
        let links = links(tp);
        let sbin = links.sbin.clone();
        std::fs::create_dir_all(&sbin).unwrap();
        // Not the umask's mode: a folder its group can write is refused before.
        std::fs::set_permissions(&sbin, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(sbin.join(BACKUP), b"#!/bin/sh\n").unwrap();
        let e = install(&src, &dest, Some(&links), b"bko-backup program").unwrap_err();
        assert!(e.text.contains("isn't a link"), "{e:?}");
        assert!(!dest.exists(), "refused before anything is written");
        // One that came since: the earlier bundle stays.
        std::fs::remove_file(sbin.join(BACKUP)).unwrap();
        let staged = stage(&src, &dest, Some(&links), b"bko-backup program").unwrap();
        std::fs::write(sbin.join(BACKUP), b"#!/bin/sh\n").unwrap();
        let e = staged.commit(Some(&links)).unwrap_err();
        assert!(e.text.contains("isn't a link"), "{e:?}");
        assert!(!dest.exists() && !beside(&dest).unwrap().exists());
    }

    /// A bundle with backotter-get: installed and linked with the others; a
    /// file of the user's own in the link's place stays; a later bundle
    /// without it takes the link away.
    #[test]
    fn with_backotter_get() {
        let t = bko_holt::testutil::TempDir::new("bkob-install-get");
        let tp = t.path();
        std::fs::set_permissions(tp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let get = b"#!/bin/sh\n# backotter-get\n";
        let bundle_of = |name: &str, tag: &str, get: Option<&[u8]>| {
            let sub = tp.join(name).join("linux-amd64");
            std::fs::create_dir_all(&sub).unwrap();
            let mut sums = String::new();
            let programs = FILES.map(|n| (n, format!("{n}{tag}").into_bytes()));
            for (n, b) in programs.into_iter().chain(get.map(|g| (GET, g.to_vec()))) {
                std::fs::write(sub.join(n), &b).unwrap();
                let sum = bko_holt::bytes::sha256_hex(&b);
                let _ = writeln!(sums, "{sum}  linux-amd64/{n}");
            }
            std::fs::write(tp.join(name).join(SUMS), sums).unwrap();
            find(&sub, "amd64").unwrap()
        };
        let with = bundle_of("with", "", Some(get));
        assert_eq!(with.files.len(), 4);
        let (dest, links) = (tp.join("lib/backotter"), links(tp));
        let at = links.bin.join(GET);
        let put = |src: &Source, running: &[u8]| install(src, &dest, Some(&links), running);
        put(&with, b"bko-backup").unwrap();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&dest.join(GET)), 0o755);
        assert_eq!(std::fs::read(&at).unwrap(), get);
        assert_eq!(std::fs::read_link(&at).unwrap(), dest.join(GET));
        let sums = std::fs::read_to_string(dest.join(SUMS)).unwrap();
        assert!(sums.contains("  backotter-get\n"), "{sums}");
        // From the installed folder: a link that is gone comes back.
        std::fs::remove_file(&at).unwrap();
        put(&find(&dest, "amd64").unwrap(), b"bko-backup").unwrap();
        assert_eq!(std::fs::read_link(&at).unwrap(), dest.join(GET));
        // The three the same, and only the script another: a new bundle.
        let newer = bundle_of("newer", "", Some(b"#!/bin/sh\n# newer\n"));
        put(&newer, b"bko-backup").unwrap();
        assert_eq!(std::fs::read(&at).unwrap(), b"#!/bin/sh\n# newer\n");
        // The user's own file.
        std::fs::remove_file(&at).unwrap();
        std::fs::write(&at, b"saved by hand").unwrap();
        let said = put(&with, b"bko-backup").unwrap();
        assert!(
            said.iter().any(|l| l.contains("stays as it is")),
            "{said:?}"
        );
        assert_eq!(std::fs::read(&at).unwrap(), b"saved by hand");
        // Another bundle, which has none: the link goes, not that file.
        let without = bundle_of("without", " 2", None);
        put(&without, b"bko-backup 2").unwrap();
        assert!(at.exists() && !dest.join(GET).exists());
        std::fs::remove_file(&at).unwrap();
        put(&with, b"bko-backup").unwrap();
        put(&without, b"bko-backup 2").unwrap();
        assert!(std::fs::symlink_metadata(&at).is_err());
        // Named twice: refused.
        let sums = tp.join("with").join(SUMS);
        let mut twice = std::fs::read_to_string(&sums).unwrap();
        let last = twice.lines().last().unwrap().to_string();
        let _ = writeln!(twice, "{last}");
        std::fs::write(&sums, twice).unwrap();
        let e = find(&tp.join("with/linux-amd64"), "amd64").unwrap_err();
        assert!(
            e.text.contains("names backotter-get for linux-amd64 twice"),
            "{e:?}"
        );
        // What killed installs leave, a link too: gone, and nothing it led to.
        let new = beside(&dest).unwrap();
        std::fs::create_dir(&new).unwrap();
        std::fs::write(new.join("x"), b"").unwrap();
        std::os::unix::fs::symlink(&dest, new.with_extension("old")).unwrap();
        assert_eq!(clear_leftovers(&dest).unwrap().len(), 2);
        assert!(clear_leftovers(&dest).unwrap().is_empty());
        bundle::verify(&dest).unwrap();
    }

    /// The package's bundle: taken as it is, nothing written, no link; and
    /// what would run in its place by name is said.
    #[test]
    fn the_packages_own() {
        use std::os::unix::fs::PermissionsExt;
        let t = bko_holt::testutil::TempDir::new("bkob-package");
        let d = t.path().join("libexec");
        let sbin = t.path().join("sbin");
        for p in [&d, &sbin] {
            std::fs::create_dir(p).unwrap();
        }
        let mut sums = String::new();
        for n in FILES {
            std::fs::write(d.join(n), n).unwrap();
            let _ = writeln!(sums, "{}  {n}", bko_holt::bytes::sha256_hex(n.as_bytes()));
        }
        std::fs::write(d.join(SUMS), sums).unwrap();
        for n in FILES.iter().chain([&SUMS]) {
            let mode = std::fs::Permissions::from_mode(0o755);
            std::fs::set_permissions(d.join(n), mode).unwrap();
        }
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o755)).unwrap();
        let s = in_place(&d, BACKUP.as_bytes()).unwrap();
        assert_eq!(s.dir(), d);
        let said = s.commit(None).unwrap();
        assert!(said.len() == 1 && said[0].contains("stays in"), "{said:?}");
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 2);
        // Replaced whole before this first check: put off, as `same_round`;
        // sums that name no bko-backup are no upgrade.
        let e = in_place(&d, b"another").err().unwrap();
        assert_eq!((e.exit, e.code), (Exit::Deferred, "upgraded"), "{e:?}");
        let sums = std::fs::read_to_string(d.join(SUMS)).unwrap();
        let unnamed: String = sums
            .lines()
            .filter(|l| !l.ends_with(BACKUP))
            .fold(String::new(), |t, l| t + l + "\n");
        std::fs::write(d.join(SUMS), unnamed).unwrap();
        let e = in_place(&d, BACKUP.as_bytes()).err().unwrap();
        assert_eq!((e.exit, e.code), (Exit::Failed, "bundle"), "{e:?}");
        std::fs::write(d.join(SUMS), sums).unwrap();

        let ours = d.join(BACKUP);
        let at = sbin.join(BACKUP);
        assert_eq!(first_on_path(&sbin, &ours), None);
        std::os::unix::fs::symlink(&ours, &at).unwrap();
        assert_eq!(first_on_path(&sbin, &ours), None);
        std::fs::remove_file(&at).unwrap();
        std::os::unix::fs::symlink("/nonexistent/bko-backup", &at).unwrap();
        assert!(first_on_path(&sbin, &ours).unwrap().contains("is gone"));
        std::fs::remove_file(&at).unwrap();
        std::fs::write(&at, "#!/bin/sh\n").unwrap();
        let said = first_on_path(&sbin, &ours).unwrap();
        assert!(said.contains("is another program"), "{said}");
        // Upgraded before `commit`: in part, then whole.
        let s = in_place(&d, BACKUP.as_bytes()).unwrap();
        let again = in_place(&d, BACKUP.as_bytes()).unwrap();
        std::fs::write(d.join(HOLT), "changed").unwrap();
        assert!(in_place(&d, BACKUP.as_bytes()).is_err());
        assert!(s.commit(None).is_err());
        let sum = |b: &str| bko_holt::bytes::sha256_hex(b.as_bytes());
        let sums = std::fs::read_to_string(d.join(SUMS)).unwrap();
        std::fs::write(d.join(SUMS), sums.replace(&sum(HOLT), &sum("changed"))).unwrap();
        let said = again.commit(None).unwrap();
        assert!(
            said.len() == 1 && said[0].contains("was upgraded while setup ran"),
            "{said:?}"
        );
    }
}
