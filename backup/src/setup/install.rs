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
    use bko_holt::bytes::sha256_hex;
    use bko_holt::testutil::TempDir;
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};

    const WITH_GET: [&str; 4] = [BACKUP, HOLT, RUSTIC, GET];
    const NOWHERE: &str = "/nonexistent/x";

    /// What the file NAME of the bundle TAG holds.
    fn program(name: &str, tag: &str) -> String {
        format!("{name} {tag}")
    }

    /// The sums of the bundle TAG of FILES, each name after DIR.
    fn sums_of(tag: &str, files: &[&str], dir: &str) -> String {
        let line = |n: &&str| format!("{}  {dir}{n}\n", sha256_hex(program(n, tag).as_bytes()));
        files.iter().map(line).collect::<Vec<_>>().concat()
    }

    /// The system's text for its error NUMBER.
    fn os(number: i32) -> String {
        std::io::Error::from_raw_os_error(number).to_string()
    }

    fn read(p: &Path) -> String {
        fs::read_to_string(p).unwrap()
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    fn chmod(p: &Path, mode: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// A new folder, its mode not the umask's: one its group can write is refused.
    fn folder(p: &Path, mode: u32) {
        fs::create_dir(p).unwrap();
        chmod(p, mode);
    }

    /// The names in DIR, sorted, with a blank between.
    fn names(dir: &Path) -> String {
        let name = |e: std::io::Result<fs::DirEntry>| e.unwrap().file_name().into_string();
        let mut names: Vec<_> = fs::read_dir(dir).unwrap().flat_map(name).collect();
        names.sort();
        names.join(" ")
    }

    /// The text of R's error, which has this exit and code.
    #[track_caller]
    fn stopped<T>(r: Result<T, Stop>, exit: Exit, code: &str) -> String {
        let e = r.err().expect("an error");
        assert_eq!((e.exit, e.code), (exit, code), "{e:?}");
        e.text
    }

    #[track_caller]
    fn failed<T>(r: Result<T, Stop>) -> String {
        stopped(r, Exit::Failed, "bundle")
    }

    fn in_the_way(at: &Path) -> String {
        let at = at.display();
        format!("{at} is there and isn't a link to the bundle's: move it away, then run this again")
    }

    /// A machine to install on: nothing in it but `lib`.
    struct Machine {
        top: PathBuf,
        lib: PathBuf,
        dest: PathBuf,
        /// Where a new bundle is written.
        new: PathBuf,
        links: Links,
        _t: TempDir,
    }

    impl Machine {
        fn new(tag: &str) -> Self {
            // autorewritten
            let t = TempDir::new(tag);
            let top = fs::canonicalize(t.path()).unwrap();
            let lib = top.join("lib");
            folder(&lib, 0o755);
            let (sbin, bin) = (top.join("sbin"), top.join("bin"));
            Machine {
                dest: lib.join("backotter"),
                new: lib.join(".backotter.new"),
                links: Links { sbin, bin },
                lib,
                top,
                _t: t,
            }
        }

        /// The backup-bin set TAG of FILES, as its tarball holds it.
        fn set(&self, tag: &str, files: &[&str]) -> Source {
            let top = self.top.join(tag);
            let sub = top.join("linux-amd64");
            fs::create_dir_all(&sub).unwrap();
            for name in files {
                fs::write(sub.join(name), program(name, tag)).unwrap();
            }
            fs::write(top.join(SUMS), sums_of(tag, files, "linux-amd64/")).unwrap();
            find(&sub, "amd64").unwrap()
        }

        /// SRC staged, its own bko-backup running.
        fn stage(&self, src: &Source) -> Result<Staged, Stop> {
            let running = read(&src.files[0].1);
            stage(src, &self.dest, Some(&self.links), running.as_bytes())
        }

        fn try_install(&self, src: &Source) -> Result<Vec<String>, Stop> {
            let running = read(&src.files[0].1);
            install(src, &self.dest, Some(&self.links), running.as_bytes())
        }

        #[track_caller]
        fn install(&self, src: &Source) -> Vec<String> {
            self.try_install(src).unwrap()
        }

        fn installed(&self) -> String {
            let dest = self.dest.display();
            format!("installed the bundle (bko-backup, bko-holt, rustic-bko) in {dest}")
        }

        fn this_one(&self) -> String {
            format!("the bundle in {} is this one", self.dest.display())
        }

        /// DEST is the bundle TAG of FILES, whole, with nothing beside it.
        #[track_caller]
        fn holds(&self, tag: &str, files: &[&str]) {
            // autorewritten
            let mut all = [&[SUMS], files].concat();
            all.sort_unstable();
            assert_eq!(names(&self.dest), all.join(" "));
            assert_eq!(names(&self.lib), "backotter");
            assert_eq!(mode(&self.dest), 0o755);
            for name in files {
                let at = self.dest.join(name);
                assert_eq!((read(&at), mode(&at)), (program(name, tag), 0o755));
            }
            let at = self.dest.join(SUMS);
            assert_eq!((read(&at), mode(&at)), (sums_of(tag, files, ""), 0o644));
        }
    }

    /// The tests here again under umasks that open and close what is made: the umask is the
    /// whole process's, so each has its own.
    #[test]
    fn under_any_umask() {
        // autorewritten
        let these = module_path!().split_once("::").unwrap().1;
        for umask in ["0002", "0077"] {
            let out = std::process::Command::new("sh")
                .args(["-c", "umask \"$0\" && exec \"$@\"", umask])
                .arg(std::env::current_exe().unwrap())
                .args([these, "--skip", "under_any_umask"])
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            let ran = said.contains("test result: ok") && !said.contains(" 0 passed");
            assert!(out.status.success() && ran, "umask {umask}: {said}");
        }
    }

    #[test]
    fn this_architecture() {
        let ours = std::env::consts::ARCH.replace("x86_64", "amd64");
        assert_eq!(arch(), ours.replace("aarch64", "arm64"));
    }

    /// TEXT with `S1` to `S4` written out as sums, 64 times the digit (`SA`, `Sg`: no sums).
    fn sums(text: &str) -> String {
        let written = |t: String, c| t.replace(&format!("S{c}"), &String::from(c).repeat(64));
        "1234Ag".chars().fold(text.into(), written)
    }

    #[test]
    fn sums_read() {
        // autorewritten
        let t = TempDir::new("bkob-install-sums");
        let (sub, at) = (t.path().join("linux-amd64"), t.path().join(SUMS));
        fs::create_dir(&sub).unwrap();
        let found = |text: &str| {
            fs::write(&at, sums(text)).unwrap();
            let found = find(&sub, "amd64");
            assert_eq!(find(t.path(), "amd64"), found, "from the top");
            found
        };
        let three =
            "S1  linux-amd64/bko-backup\nS2  linux-amd64/bko-holt\nS3  linux-amd64/rustic-bko\n";
        // Another order and separator, blanks after a name; and what is passed over: empty
        // lines, other systems' files, other names.
        let mixed = "S4 *linux-amd64/backotter-get\n\nS3 *linux-amd64/rustic-bko\n  \n\
            S1  linux-amd64/bko-backup  \r\nS4  linux-arm64/bko-holt\nS4  freebsd-amd64/bko-holt\n\
            S4  bko-holt.txt\nS4  my-backotter-get\nS4  linux-amd64/x/bko-holt\nS2  linux-amd64/bko-holt";
        for (text, order) in [(three, &[1, 2, 3][..]), (mixed, &[4, 3, 1, 2])] {
            let file = |n: &usize| {
                let name = ["", BACKUP, HOLT, RUSTIC, GET][*n];
                (name.to_string(), sub.join(name), sums(&format!("S{n}")))
            };
            let (sums, files) = (at.clone(), order.iter().map(file).collect());
            assert_eq!(found(text), Ok(Source { sums, files }));
        }
        // The first program that isn't named is said, or is twice (once plain, once not).
        let at = at.display();
        for (text, name) in [
            ("", BACKUP),
            ("S4  backotter-get\nS4  backotter-get", BACKUP),
            ("S1  bko-backup\nS3  rustic-bko", HOLT),
            ("S1  bko-backup\nS2  bko-holt", RUSTIC),
        ] {
            let missing = format!("{at} doesn't name {name} for linux-amd64");
            assert_eq!(failed(found(text)), missing);
        }
        for (more, name) in [
            ("S3  rustic-bko\nS1  bko-backup", BACKUP),
            ("S4  backotter-get\nS4  backotter-get", GET),
        ] {
            let twice = format!("{at} names {name} for linux-amd64 twice");
            assert_eq!(failed(found(&(three.to_string() + more))), twice);
        }
        // The separator, the sum's length and its digits; another system's line counts too.
        let bad = "S1|S1 x|S1\tx|1  x|S11  x|SA  x|Sg *x|S1 *x  y|1  linux-arm64/bko-holt";
        for line in bad.split('|') {
            let wrong = format!("{at}: {:?} isn't `HASH  NAME`", sums(line));
            assert_eq!(failed(found(&(three.to_string() + line))), wrong);
        }
    }

    /// The folder's own sums first, else those one folder up, and no further.
    #[test]
    fn sums_looked_for() {
        // autorewritten
        let t = TempDir::new("bkob-install-find");
        let (up, sub) = (t.path().join("a"), t.path().join("a/b"));
        fs::create_dir_all(&sub).unwrap();
        let (own, above) = (sub.join(SUMS), up.join(SUMS));
        let plain = sums("S1  bko-backup\nS2  bko-holt\nS3  rustic-bko\n");
        fs::write(t.path().join(SUMS), &plain).unwrap();
        let tried = format!("{}, {}", own.display(), above.display());
        let none = format!(
            "no bundle here: none of {tried} is there (run the bko-backup of a backup-bin set, from its tarball or a stick)"
        );
        assert_eq!(failed(find(&sub, "amd64")), none);
        fs::write(&above, &plain).unwrap();
        // (Not text: as if it weren't there.)
        for (bytes, from) in [(&b"\xff"[..], &up), (plain.as_bytes(), &sub)] {
            fs::write(&own, bytes).unwrap();
            let src = find(&sub, "amd64").unwrap();
            assert_eq!(src.sums, from.join(SUMS));
            assert_eq!(src.files[1].1, from.join(HOLT));
        }
        fs::write(&own, "junk").unwrap();
        assert!(failed(find(&sub, "amd64")).contains("junk"));
    }

    /// The first file that is wrong is the one said.
    #[test]
    fn each_file_checked() {
        // autorewritten
        let m = Machine::new("bkob-install-read");
        let mut src = m.set("1", &WITH_GET);
        // The script's sum counts too, to its last digit.
        src.files[3].2.replace_range(63.., "x");
        let checked = |running: &str| failed(read_checked(&src, running.as_bytes()));
        let damaged = |file: usize, now: &str| {
            let (_, at, sum) = &src.files[file];
            let (at, now, sums) = (at.display(), sha256_hex(now.as_bytes()), src.sums.display());
            format!("{at} has SHA-256 {now}, {sums} says {sum}: the bundle is damaged")
        };
        assert_eq!(checked("bko-backup 1"), damaged(3, "backotter-get 1"));
        let (backup, holt) = (&src.files[0].1, &src.files[1].1);
        fs::write(holt, "changed").unwrap();
        assert_eq!(checked("bko-backup 1"), damaged(1, "changed"));
        let at = backup.display();
        let another = format!("this bko-backup isn't the bundle's {at}: run that one instead");
        assert_eq!(checked("bko-backup 2"), another);
        // Damaged, whether it is the running one or not.
        fs::write(backup, "changed").unwrap();
        for running in ["changed", "bko-backup 1"] {
            assert_eq!(checked(running), damaged(0, "changed"));
        }
        fs::remove_file(backup).unwrap();
        assert_eq!(checked(""), format!("{at}: {}", os(2)));
    }

    #[test]
    fn places_checked() {
        // autorewritten
        let m = Machine::new("bkob-install-open");
        let (sbin, at) = (&m.links.sbin, &m.links.sbin.join(BACKUP));
        let check = |links| check_places(&m.dest, links);
        let open = |dir: &Path, mode: &str| {
            let dir = dir.display();
            format!(
                "{dir} can be written by other users (mode {mode}): one could replace what BackOtter uses as root: \
                 the bundle can't be installed there safely (chmod go-w, chown root, then run this again)"
            )
        };
        let both = Some(&m.links);
        check(both).unwrap();
        // DEST's folder, the link's, what is in it, in this order; without links, DEST's alone.
        folder(sbin, 0o757);
        fs::write(at, "").unwrap();
        chmod(&m.lib, 0o775);
        assert_eq!(failed(check(both)), open(&m.lib, "0775"));
        chmod(&m.lib, 0o755);
        assert_eq!(failed(check(both)), open(sbin, "0757"));
        chmod(sbin, 0o755);
        assert_eq!(failed(check(both)), in_the_way(at));
        let said = format!("{}/x: {}", at.display(), os(20));
        assert_eq!(failed(occupied(&at.join("x"))), said);
        check(None).unwrap();
        fs::remove_file(at).unwrap();
        fs::create_dir(at).unwrap();
        assert_eq!(failed(check(both)), in_the_way(at));
        // A link may be there; and the bin folder isn't asked: no link is made in an open one.
        fs::remove_dir(at).unwrap();
        symlink(NOWHERE, at).unwrap();
        folder(&m.links.bin, 0o777);
        check(both).unwrap();
        // (It is there, though it leads nowhere.)
        assert_eq!(nearest(&at.join("x")), at);
        assert_eq!(nearest(&m.dest.join("a/b")), m.lib);
        assert_eq!(nearest(Path::new("no-bko/a")), Path::new(""));
        // One further up counts too.
        chmod(&m.top, 0o775);
        assert_eq!(failed(check(None)), open(&m.top, "0775"));
    }

    #[test]
    fn others_files() {
        // autorewritten
        let t = TempDir::new("bkob-install-others");
        let (dest, at) = (t.path(), t.path().display());
        for (more, said) in [
            ("bko-holt e", "e"),
            ("bko-holt.old d c .a", ".a, bko-holt.old, c, d, e"),
            ("b", ".a, b, bko-holt.old, c, d, ..."),
        ] {
            for name in more.split(' ') {
                fs::write(dest.join(name), "").unwrap();
            }
            let others = format!(
                "{at} also has files that aren't BackOtter's, and they would be deleted with it: {said} (move them away, then run this again)"
            );
            let refused = stopped(only_ours(dest), Exit::Refused, "other_files");
            assert_eq!(refused, others);
        }
        let said = format!("{at}/e: {}", os(20));
        assert_eq!(failed(only_ours(&dest.join("e"))), said);
    }

    #[test]
    fn one_file_put() {
        // autorewritten
        let t = TempDir::new("bkob-install-put");
        let (top, at) = (t.path(), &t.path().join("n"));
        let (victim, taken) = (&top.join("victim"), &top.join("folder"));
        fs::write(victim, "victim").unwrap();
        fs::create_dir(taken).unwrap();
        // Links at both names: replaced, never written through.
        symlink(victim, at).unwrap();
        symlink(victim, top.join(".n.new")).unwrap();
        // (0666: a mode every umask takes something from.)
        for (text, bits) in [("long".repeat(50_000), 0o666), ("short".into(), 0o755)] {
            put(top, "n", text.as_bytes(), bits).unwrap();
            assert!(read(at) == text, "{} bytes", text.len());
            assert_eq!(mode(at), bits);
        }
        // It can't be renamed there: nothing is left of it.
        let said = format!("can't write {}: {}", taken.display(), os(21));
        assert_eq!(put(top, "folder", b"x", 0o644), Err(said));
        assert_eq!(names(top), "folder n victim");
        assert_eq!(read(victim), "victim");
    }

    /// Two folders to swap and `.x.old`, a stopped swap's: each holds a file of its own name.
    fn two_folders(tag: &str) -> (TempDir, PathBuf, PathBuf) {
        let t = TempDir::new(tag);
        for name in [".x.new", "x", ".x.old"] {
            fs::create_dir(t.path().join(name)).unwrap();
            fs::write(t.path().join(name).join(name), "").unwrap();
        }
        let (from, to) = (t.path().join(".x.new"), t.path().join("x"));
        (t, from, to)
    }

    #[test]
    fn swapped_in() {
        // autorewritten
        let (t, from, to) = two_folders("bkob-install-swap");
        assert!(swap_in(&from, &to).unwrap());
        assert_eq!([names(&to), names(&from)], [".x.new", "x"]);
        // Nothing there: moved.
        let (free, link) = (t.path().join("free"), t.path().join("link"));
        assert!(!swap_in(&from, &free).unwrap());
        assert_eq!(names(&free), "x");
        // A link is what is swapped, not what it leads to.
        symlink(NOWHERE, &link).unwrap();
        assert!(swap_in(&free, &link).unwrap());
        assert_eq!(names(&link), "x");
        assert_eq!(fs::read_link(&free).unwrap(), Path::new(NOWHERE));
        // Where TO can't be exchanged with FROM nor FROM moved there (here: into itself), TO
        // comes back.
        let inner = to.join("inner");
        fs::create_dir(&inner).unwrap();
        fs::write(inner.join("earlier"), "").unwrap();
        let e = swap_in(&to, &inner).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{e:?}");
        assert_eq!([names(&inner), names(&to)], ["earlier", ".x.new inner"]);
    }

    #[test]
    fn linked() {
        // autorewritten
        let t = TempDir::new("bkob-install-link");
        let (top, dir) = (t.path(), &t.path().join("a/sbin"));
        let (at, to) = (&dir.join("prog"), Path::new("/nonexistent/new/prog"));
        // The folders made; one that was there stays as it is.
        chmod(top, 0o700);
        let said = [format!("{} links to {}", at.display(), to.display())];
        assert_eq!(link(to, dir).unwrap(), said);
        assert_eq!(fs::read_link(at).unwrap(), to);
        let modes = ["", "a", "a/sbin"].map(|d| mode(&top.join(d)));
        assert_eq!(modes, [0o700, 0o755, 0o755]);
        // There already: nothing done.
        assert!(link(to, dir).unwrap().is_empty());
        // One to elsewhere, and what a stopped install left.
        fs::remove_file(at).unwrap();
        symlink(NOWHERE, at).unwrap();
        fs::write(dir.join(".prog.new"), "").unwrap();
        assert_eq!(link(to, dir).unwrap(), said);
        assert_eq!(fs::read_link(at).unwrap(), to);
        assert_eq!(names(dir), "prog");
        // A folder in the link's place, a file in the folder's.
        fs::remove_file(at).unwrap();
        fs::create_dir(at).unwrap();
        let cant = format!("can't link {} to {}", at.display(), to.display());
        assert_eq!(failed(link(to, dir)), format!("{cant}: {}", os(21)));
        let file = top.join("file");
        fs::write(&file, "").unwrap();
        let said = format!("can't make {}: {}", file.display(), os(17));
        assert_eq!(failed(link(to, &file.join("sbin"))), said);
    }

    #[test]
    fn found_and_installed() {
        // autorewritten
        let m = Machine::new("bkob-install");
        let first = m.set("1", &FILES);
        fs::remove_dir(&m.lib).unwrap();
        // Until `commit` nothing is at DEST, not even a folder.
        let staged = m.stage(&first).unwrap();
        assert_eq!(names(&m.lib), ".backotter.new");
        drop(staged);
        assert_eq!(names(&m.lib), "");
        let (at, backup) = (&m.links.sbin.join(BACKUP), &m.dest.join(BACKUP));
        let linked = format!("{} links to {}", at.display(), backup.display());
        assert_eq!(m.install(&first), [m.installed(), linked]);
        m.holds("1", &FILES);
        assert_eq!(fs::read_link(at).unwrap(), *backup);
        assert_eq!(mode(&m.lib), 0o755);
        assert!(!m.links.bin.exists());
        // Again, and from the installed folder itself: that is used, and stays when it is dropped.
        let inside = find(&m.dest, "amd64").unwrap();
        for src in [&first, &inside] {
            assert_eq!(m.stage(src).unwrap().dir(), m.dest);
            assert_eq!(m.install(src), [m.this_one()]);
        }
        // The same sums, but not a bundle that would run: from the installed folder there is
        // nothing to put right with, from another it is installed again.
        let holt = &m.dest.join(HOLT);
        chmod(holt, 0o775);
        assert!(failed(m.try_install(&inside)).contains("can be written by other users"));
        assert_eq!(m.install(&first), [m.installed()]);
        m.holds("1", &FILES);
        // One with a file of the installed is another all the same.
        let mut mixed = m.set("2", &FILES);
        mixed.files[1] = inside.files[1].clone();
        assert_eq!(m.install(&mixed), [m.installed()]);
        assert_eq!(read(holt), "bko-holt 1");
        assert_eq!(read(&m.dest.join(RUSTIC)), "rustic-bko 2");
    }

    /// Everything wrong at once, and put right one by one: each is said in its turn, and
    /// nothing is written nor cleared away before the last.
    #[test]
    fn refusals() {
        // autorewritten
        let m = Machine::new("bkob-install-bad");
        let (sbin, at) = (&m.links.sbin, &m.links.sbin.join(BACKUP));
        let (mine, src) = (&m.dest.join("mine"), m.set("1", &FILES));
        fs::write(&src.files[1].1, "changed").unwrap();
        folder(&m.dest, 0o755);
        fs::write(mine, "").unwrap();
        fs::create_dir_all(m.new.join("a stopped install's")).unwrap();
        folder(sbin, 0o755);
        fs::write(at, "#!/bin/sh\n").unwrap();
        let said = |running: &str| {
            let r = install(&src, &m.dest, Some(&m.links), running.as_bytes());
            assert_eq!(names(&m.lib), ".backotter.new backotter");
            assert_eq!(names(&m.dest), "mine");
            r.unwrap_err().text
        };
        assert_eq!(said("bko-backup 0"), in_the_way(at));
        fs::remove_file(at).unwrap();
        assert!(said("bko-backup 0").contains("isn't the bundle's"));
        assert!(said("bko-backup 1").contains("the bundle is damaged"));
        fs::write(&src.files[1].1, program(HOLT, "1")).unwrap();
        assert!(said("bko-backup 1").contains(": mine (move"));
        fs::remove_file(mine).unwrap();
        m.install(&src);
        m.holds("1", &FILES);
        // A place that is no folder's name.
        let dest = m.lib.join("..");
        let said = failed(install(&src, &dest, None, b"bko-backup 1"));
        assert_eq!(said, format!("{} names no folder", dest.display()));
        // A bundle runs would refuse: seen before it is in place, and gone.
        let mut part = m.set("2", &FILES);
        part.files.truncate(2);
        assert!(failed(m.stage(&part)).contains("doesn't name rustic-bko"));
        m.holds("1", &FILES);
    }

    /// Until `commit` the earlier bundle stays as it was, and it does if that is refused.
    #[test]
    fn staged_and_committed() {
        // autorewritten
        let m = Machine::new("bkob-install-stage");
        let (sbin, at) = (&m.links.sbin, &m.links.sbin.join(BACKUP));
        let (first, second) = (m.set("1", &FILES), m.set("2", &FILES));
        m.install(&first);
        // The text of `commit`'s refusal of what COMES between the two.
        let refused = |comes: &dyn Fn()| {
            let staged = m.stage(&second).unwrap();
            assert_eq!(staged.dir(), m.new);
            comes();
            staged.commit(Some(&m.links)).unwrap_err().text
        };
        let mine = &m.dest.join("mine");
        assert!(refused(&|| fs::write(mine, "").unwrap()).contains(": mine (move"));
        fs::remove_file(mine).unwrap();
        m.holds("1", &FILES);
        fs::remove_file(at).unwrap();
        assert_eq!(refused(&|| fs::write(at, "mine").unwrap()), in_the_way(at));
        m.holds("1", &FILES);
        // Without links, none is made nor asked about.
        let said = install(&second, &m.dest, None, b"bko-backup 2");
        assert_eq!(said.unwrap(), [m.installed()]);
        m.holds("2", &FILES);
        assert_eq!(read(at), "mine");
        fs::remove_file(at).unwrap();
        // The link can't be made.
        fs::create_dir(sbin.join(".bko-backup.new")).unwrap();
        assert!(failed(m.try_install(&second)).starts_with("can't link "));
        // Swapped in and synced, it is checked as runs check it: here a link that leads nowhere.
        let staged = m.stage(&first).unwrap();
        fs::remove_dir_all(&m.new).unwrap();
        symlink(NOWHERE, &m.new).unwrap();
        assert!(failed(staged.commit(None)).contains("SHA256SUMS: not there"));
    }

    /// A bundle with backotter-get, and a later one without it.
    #[test]
    fn with_backotter_get() {
        // autorewritten
        let m = Machine::new("bkob-install-get");
        let (get, bin) = (&m.dest.join(GET), &m.links.bin);
        let at = &bin.join(GET);
        let (with, without) = (m.set("1", &WITH_GET), m.set("2", &FILES));
        let linked = format!("{} links to {}", at.display(), get.display());
        assert_eq!(m.install(&with)[2], linked);
        m.holds("1", &WITH_GET);
        assert_eq!(fs::read_link(at).unwrap(), *get);
        // In an open folder a link that is there stays, and none is made.
        chmod(bin, 0o777);
        assert_eq!(m.install(&with), [m.this_one()]);
        fs::remove_file(at).unwrap();
        let (place, installed) = (at.display(), get.display());
        let open = format!(
            "{place} isn't made: {} can be written by other users (mode 0777): one could replace what BackOtter uses as root. The installed one is {installed}",
            bin.display()
        );
        assert_eq!(m.install(&with), [m.this_one(), open]);
        assert_eq!(names(bin), "");
        chmod(bin, 0o755);
        // One that is gone comes back.
        assert_eq!(m.install(&with), [m.this_one(), linked.clone()]);
        fs::remove_file(at).unwrap();
        // The user's own folder, or file, with a bundle that has the script and one that hasn't.
        let own = format!(
            "{place} isn't a link to the bundle's, and stays as it is: the installed one is {installed}"
        );
        fs::create_dir(at).unwrap();
        assert_eq!(m.install(&with), [m.this_one(), own.clone()]);
        fs::remove_dir(at).unwrap();
        fs::write(at, "mine").unwrap();
        assert_eq!(m.install(&with), [m.this_one(), own]);
        assert_eq!(m.install(&without), [m.installed()]);
        m.holds("2", &FILES);
        assert_eq!(read(at), "mine");
        // A link to elsewhere: taken over by the one, no matter of the other's.
        fs::remove_file(at).unwrap();
        symlink(NOWHERE, at).unwrap();
        assert_eq!(m.install(&without), [m.this_one()]);
        assert_eq!(names(bin), GET);
        assert_eq!(m.install(&with), [m.installed(), linked]);
        // An earlier bundle's link goes with it.
        let gone = format!("removed {place}: this bundle has none");
        assert_eq!(m.install(&without), [m.installed(), gone]);
        assert_eq!(names(bin), "");
        // The same programs with a script are another bundle.
        m.install(&m.set("2", &WITH_GET));
        m.holds("2", &WITH_GET);
    }

    #[test]
    fn leftovers_cleared() {
        // autorewritten
        let m = Machine::new("bkob-install-left");
        assert!(clear_leftovers(Path::new("/")).unwrap().is_empty());
        fs::create_dir(&m.dest).unwrap();
        fs::write(m.dest.join("x"), "").unwrap();
        let old = &m.lib.join(".backotter.old");
        let said = [old, &m.new].map(|p| format!("removed {}, a stopped install's", p.display()));
        // Links go, not what they lead to.
        for to in [&m.dest, Path::new(NOWHERE)] {
            symlink(to, old).unwrap();
            fs::create_dir_all(m.new.join("sub/sub")).unwrap();
            assert_eq!(clear_leftovers(&m.dest).unwrap(), said);
            assert_eq!([names(&m.lib), names(&m.dest)], ["backotter", "x"]);
            assert!(clear_leftovers(&m.dest).unwrap().is_empty());
        }
    }

    /// The package's bundle: taken as it is, nothing written, no link.
    #[test]
    fn the_packages_own() {
        // autorewritten
        let m = Machine::new("bkob-package");
        install(&m.set("1", &FILES), &m.dest, None, b"bko-backup 1").unwrap();
        let own = || in_place(&m.dest, b"bko-backup 1");
        let dest = m.dest.display();
        let staged = own().unwrap();
        assert_eq!(staged.dir(), m.dest);
        let stays = format!("the package's bundle stays in {dest}");
        assert_eq!(staged.commit(None).unwrap(), [stays]);
        drop(own().unwrap());
        m.holds("1", &FILES);
        assert_eq!(names(&m.top), "1 lib");
        // Replaced whole before this first check: put off, as `same_round`;
        // sums that name no bko-backup are no upgrade.
        stopped(in_place(&m.dest, b"another"), Exit::Deferred, "upgraded");
        let (sums, whole) = (&m.dest.join(SUMS), sums_of("1", &FILES, ""));
        fs::write(sums, sums_of("1", &[HOLT, RUSTIC], "")).unwrap();
        assert!(failed(own()).contains("doesn't name bko-backup"));
        fs::write(sums, &whole).unwrap();
        // Upgraded before `commit`: in part, then whole.
        let (part, all) = (own().unwrap(), own().unwrap());
        fs::write(m.dest.join(HOLT), "changed").unwrap();
        assert!(failed(own()).contains("isn't the one installed"));
        assert!(failed(part.commit(None)).contains("isn't the one installed"));
        let holt = sha256_hex(b"bko-holt 1");
        fs::write(sums, whole.replace(&holt, &sha256_hex(b"changed"))).unwrap();
        let upgraded = format!(
            "the package's bundle in {dest} was upgraded while setup ran: the backups from now on use the new one"
        );
        assert_eq!(all.commit(None).unwrap(), [upgraded]);
    }

    /// What would run in the package's place by name is said.
    #[test]
    fn first_by_name() {
        // autorewritten
        let t = TempDir::new("bkob-install-path");
        let (sbin, at) = (t.path(), t.path().join(BACKUP));
        fs::write(sbin.join("real"), "").unwrap();
        // (OURS by another way than the link's.)
        symlink(sbin, sbin.join("dir")).unwrap();
        let ours = &sbin.join("dir/real");
        let says = |what: &str| Some(format!("{} {what}", at.display()));
        let gone = says(
            "is a link to a program that is gone (an earlier setup from a tarball leaves one): remove it",
        );
        let another = says(
            "is another program, and typing `bko-backup` may start it instead of the package's: remove or rename it",
        );
        assert_eq!(first_on_path(sbin, ours), None);
        for (to, said) in [("real", &None), (NOWHERE, &gone), ("dir", &another)] {
            symlink(to, &at).unwrap();
            assert_eq!(first_on_path(sbin, ours), *said, "{to}");
            fs::remove_file(&at).unwrap();
        }
        fs::write(&at, "").unwrap();
        assert_eq!(first_on_path(sbin, ours), another);
        assert_eq!(first_on_path(sbin, Path::new(NOWHERE)), another);
    }

    /// What no file system does at will.
    #[cfg(all(
        target_os = "linux",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ))]
    mod kernel_answers {
        use super::*;
        use std::ffi::{c_int, c_ulong};

        // The system calls a C library may do each of these by.
        const ARM64: bool = cfg!(target_arch = "aarch64");
        const FSYNC: &[u32] = if ARM64 { &[82] } else { &[74] };
        const MKDIR: &[u32] = if ARM64 { &[34] } else { &[83, 258] };
        const UNLINK: &[u32] = if ARM64 { &[35] } else { &[87, 263] };
        const RENAME: &[u32] = if ARM64 { &[38, 276] } else { &[82, 264, 316] };
        const EXCHANGE: &[u32] = if ARM64 { &[276] } else { &[316] };
        const CHMOD: &[u32] = if ARM64 { &[52, 53] } else { &[90, 91, 268] };
        const GETDENTS: &[u32] = if ARM64 { &[61] } else { &[217] };

        /// `struct sock_filter` and `struct sock_fprog` (`linux/filter.h`).
        #[repr(C)]
        struct Op(u16, u8, u8, u32);
        #[repr(C)]
        struct Program(u16, *const Op);

        /// What WORK gives in a thread where the kernel doesn't make the system CALLS but answers
        /// ERROR (0: done).  `None`, and said, where a thread can't have such a filter (seccomp).
        fn kernel_says<T: Send>(
            calls: &[u32],
            error: i32,
            work: impl FnOnce() -> T + Send,
        ) -> Option<T> {
            // autorewritten
            const PR_SET_NO_NEW_PRIVS: c_int = 38;
            const PR_SET_SECCOMP: c_int = 22;
            const SECCOMP_MODE_FILTER: c_ulong = 2;
            // SAFETY: prctl(2) is variadic in C, its arguments unsigned longs.
            unsafe extern "C" {
                fn prctl(option: c_int, ...) -> c_int;
            }
            let mut ops = vec![Op(0x20, 0, 0, 0)]; // The call's number;
            for call in calls {
                ops.push(Op(0x15, 0, 1, *call)); // if it is this one,
                ops.push(Op(0x06, 0, 0, 0x5_0000 | error.cast_unsigned())); // it gives ERROR,
            }
            ops.push(Op(0x06, 0, 0, 0x7fff_0000)); // else it is made.
            let length = u16::try_from(ops.len()).unwrap();
            let filtered = || {
                let program = Program(length, ops.as_ptr());
                let (yes, no): (c_ulong, c_ulong) = (1, 0);
                // SAFETY: it takes numbers alone.
                let mut r = unsafe { prctl(PR_SET_NO_NEW_PRIVS, yes, no, no, no) };
                if r == 0 {
                    // SAFETY: PROGRAM is of all the OPS; the kernel copies both before it returns.
                    r = unsafe { prctl(PR_SET_SECCOMP, SECCOMP_MODE_FILTER, &raw const program) };
                }
                if r != 0 {
                    eprintln!("skipped: no seccomp filter here");
                }
                (r == 0).then(work)
            };
            std::thread::scope(|s| s.spawn(filtered).join()).unwrap()
        }

        /// EINVAL, ENOSYS, EOPNOTSUPP: in steps, with nothing left aside.  Another error,
        /// EPERM or EIO, is said.
        #[test]
        fn swapped_without_exchange() {
            // autorewritten
            let swapped = [".x.new", "x", ".x.new x"];
            let not = ["x", ".x.new", ".x.new .x.old x"];
            for (error, now) in [
                (22, swapped),
                (38, swapped),
                (95, swapped),
                (1, not),
                (5, not),
            ] {
                let (t, from, to) = two_folders("bkob-install-no-exchange");
                if let Some(r) = kernel_says(EXCHANGE, error, || swap_in(&from, &to)) {
                    let expected = if now == not {
                        Err(Some(error))
                    } else {
                        Ok(true)
                    };
                    assert_eq!(r.map_err(|e| e.raw_os_error()), expected);
                    assert_eq!([names(&to), names(&from), names(t.path())], now, "{error}");
                }
            }
        }

        #[test]
        fn what_fails_is_said() {
            // autorewritten
            let m = Machine::new("bkob-install-fails");
            let (first, second) = (m.set("1", &FILES), m.set("2", &FILES));
            m.install(&first);
            // Where CALLS give EIO, WORK says what it can't do, and the bundle and its link stay.
            let fails = |calls, said: String, work: &(dyn Fn() -> Result<_, _> + Sync)| {
                if let Some(r) = kernel_says(calls, 5, work) {
                    assert_eq!(failed(r), format!("{said}: {}", os(5)));
                    m.holds("1", &FILES);
                    let link = fs::read_link(m.links.sbin.join(BACKUP));
                    assert_eq!(link.unwrap(), m.dest.join(BACKUP));
                }
            };
            let install = || m.try_install(&second);
            let (top, dest, new) = (m.top.display(), m.dest.display(), m.new.display());
            fails(GETDENTS, format!("{dest}"), &install);
            fails(MKDIR, format!("can't make {new}"), &install);
            fails(FSYNC, format!("can't write {new}/bko-backup"), &install);
            fails(EXCHANGE, format!("can't put {dest} in place"), &install);
            let said = format!("can't link {top}/sbin/bko-backup to {top}/bko-backup");
            fails(RENAME, said, &|| link(&m.top.join(BACKUP), &m.links.sbin));
            // An earlier bundle's link, which FIRST has no script for.
            folder(&m.links.bin, 0o755);
            symlink(m.dest.join(GET), m.links.bin.join(GET)).unwrap();
            let said = format!("can't remove {top}/bin/backotter-get");
            fails(UNLINK, said, &|| m.try_install(&first));
            fs::write(m.top.join(".x.new"), "").unwrap();
            let said = format!("can't remove {top}/.x.new");
            fails(UNLINK, said, &|| clear_leftovers(&m.top.join("x")));
            // Swapped in, but maybe not on the disk: the earlier bundle stays beside it.
            let staged = m.stage(&second).unwrap();
            if let Some(r) = kernel_says(FSYNC, 5, || staged.commit(None)) {
                assert_eq!(failed(r), format!("{}: {}", m.lib.display(), os(5)));
                assert_eq!(read(&m.new.join(HOLT)), "bko-holt 1");
            }
        }

        /// What can't be written to the disk isn't put in place; nor is it written through a
        /// link at the new file's name that can't be removed.
        #[test]
        fn put_fails() {
            // autorewritten
            let t = TempDir::new("bkob-install-put-fails");
            let at = &t.path().join("n");
            fs::write(at, "earlier").unwrap();
            let fails = |calls, error| {
                let r = kernel_says(calls, 5, || put(t.path(), "n", b"new", 0o644));
                let said = format!("can't write {}: {}", at.display(), os(error));
                assert!(r.is_none_or(|r| r == Err(said)));
                assert_eq!(read(at), "earlier");
            };
            fails(FSYNC, 5);
            assert_eq!(names(t.path()), "n");
            symlink(at, t.path().join(".n.new")).unwrap();
            fails(UNLINK, 17);
        }

        /// Closed to others from the first moment, not only once its mode is set.
        #[test]
        fn never_open() {
            let m = Machine::new("bkob-install-modes");
            let src = m.set("1", &FILES);
            let unset = || (put(&m.top, "n", b"x", 0o600), m.stage(&src));
            if let Some((written, staged)) = kernel_says(CHMOD, 0, unset) {
                written.unwrap();
                assert_eq!(mode(&m.top.join("n")) & 0o077, 0);
                assert_eq!(mode(staged.unwrap().dir()) & 0o022, 0);
            }
        }
    }
}
