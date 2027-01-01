//! The bundle (docs/design/bko-backup.md, decision 4 and Run step 1):
//! `bko-backup`, `bko-holt` and `rustic-bko` of one image round, installed
//! together in one of two folders (place.rs) with one `SHA256SUMS`.  Each
//! command checks every file the sums name still has its sum, and that the
//! two it runs are named.  The sums' form is the `backup-bin` set's
//! (`HASH  linux-<arch>/NAME`, BB13), or the installed one (`HASH  NAME`):
//! the `linux-<arch>/` before a name is taken off.  The folder, the folders
//! above it, the sums and each file must be root's and closed to other
//! users' writes (lock.rs and state.rs hold their own files so).
//!
//! `open` copies the checked bytes of bko-holt and rustic-bko into the
//! command's folder in RAM, and the command starts those copies to its end
//! (program.rs), so a bundle replaced meanwhile never mixes versions.  One
//! replaced in part when it is checked fails: a file has another's sum.

use super::place::install_again;
use crate::exit::{Exit, Stop};
use crate::program::Program;
use crate::setup::install::BACKUP;
use std::path::{Path, PathBuf};

pub const SUMS: &str = "SHA256SUMS";
pub const RUSTIC: &str = "rustic-bko";
pub const HOLT: &str = "bko-holt";

/// The files SUMS' text names, each with its sum.
///
/// # Errors
///
/// A line that isn't `HASH  NAME` (64 lower-case hex digits, a plain
/// name), or a name twice.
pub fn parse(text: &str) -> Result<Vec<(String, String)>, String> {
    // autorewritten
    let mut sums: Vec<(String, String)> = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let (name, hash) = name_and_hash(line)
            .ok_or_else(|| format!("{SUMS} line {}: {line:?} isn't `HASH  NAME`", i + 1))?;
        if sums.iter().any(|(n, _)| n == name) {
            return Err(format!("{SUMS}: {name} is named twice"));
        }
        sums.push((name.to_string(), hash.to_string()));
    }
    Ok(sums)
}

/// The name in LINE, without a `linux-<arch>/` before it, and its hash
/// (`sha256sum --binary` puts ` *` between the two).  None: LINE isn't
/// `HASH  NAME`.
fn name_and_hash(line: &str) -> Option<(&str, &str)> {
    let (hash, path) = line.split_once("  ").or_else(|| line.split_once(" *"))?;
    let path = path.trim_end();
    let name = match path.split_once('/') {
        Some((dir, rest)) if dir.starts_with("linux-") => rest,
        _ => path,
    };
    let plain = !name.is_empty() && !name.starts_with('.') && !name.contains('/');
    (plain && crate::rustic::parse::is_id(hash)).then_some((name, hash))
}

/// Whether P, whose metadata is M, may be trusted as root runs it: it is
/// the tool's user's or root's, and no one else can write it.  A folder
/// above the bundle's (`sticky_ok`) that is root's and sticky, such as /tmp,
/// will do too: others can't rename what isn't theirs in it.
fn closed(p: &Path, m: &std::fs::Metadata, sticky_ok: bool) -> Result<(), String> {
    // autorewritten
    use std::os::unix::fs::MetadataExt;
    let (p, owner, mode) = (p.display(), m.uid(), m.mode() & 0o7777);
    if ![0, bko_holt::sys::euid()].contains(&owner) {
        return Err(format!(
            "{p} belongs to user {owner}: only root may own what BackOtter uses as root"
        ));
    }
    let sticky = owner == 0 && mode & 0o1000 != 0;
    if mode & 0o022 != 0 && !(sticky_ok && sticky) {
        return Err(format!(
            "{p} can be written by other users (mode {mode:04o}): one could replace what BackOtter uses as root"
        ));
    }
    Ok(())
}

/// An error's text, after the path P it is about.
fn error_at(p: &Path) -> impl Fn(std::io::Error) -> String {
    move |e| format!("{}: {e}", p.display())
}

/// DIR and every folder above it: `closed`.  Its real path, whose folders
/// were checked: those that hold a link on the way to it weren't.  The
/// callers here name fixed folders; where DIR is the user's word, it must be
/// that real path (release/mod.rs).
pub(crate) fn closed_dir(dir: &Path) -> Result<PathBuf, String> {
    // autorewritten
    let real = std::fs::canonicalize(dir).map_err(error_at(dir))?;
    for d in real.ancestors() {
        let m = std::fs::symlink_metadata(d).map_err(error_at(d))?;
        if !m.is_dir() {
            return Err(format!("{} isn't a directory", d.display()));
        }
        closed(d, &m, d != real)?;
    }
    Ok(real)
}

/// The plain file NAME in DIR (never through a link), `closed`, opened.
pub(crate) fn open_closed(dir: &Path, name: &str) -> Result<std::fs::File, String> {
    // autorewritten
    use std::os::unix::fs::OpenOptionsExt;
    let p = dir.join(name);
    let f = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(O_NOFOLLOW | O_NONBLOCK)
        .open(&p)
        .map_err(error_at(&p))?;
    let m = f.metadata().map_err(error_at(&p))?;
    if !m.is_file() {
        return Err(format!("{} isn't a plain file", p.display()));
    }
    closed(&p, &m, false)?;
    Ok(f)
}

/// `open_closed`'s file, read.
fn read_closed(dir: &Path, name: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = Vec::new();
    open_closed(dir, name)?
        .read_to_end(&mut bytes)
        .map_err(error_at(&dir.join(name)))?;
    Ok(bytes)
}

// open(2)'s flags, by number: std has no names for them.

/// Opening a link fails.  (These four architectures have a number of their
/// own.)
const O_NOFOLLOW: i32 = cfg_select! {
    all(
        target_os = "linux",
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc",
            target_arch = "powerpc64"
        )
    ) => 0o100_000,
    target_os = "linux" => 0o400_000,
    // (macOS and the BSDs.)
    _ => 0x100,
};

/// Opening a FIFO doesn't wait for its writer: it is then refused.
const O_NONBLOCK: i32 = cfg_select! {
    target_os = "linux" => 0o4000,
    // (macOS and the BSDs.)
    _ => 0x4,
};

/// The bundle's two programs a command starts, copied when their sums were
/// checked (`open`).
#[derive(Debug, Clone)]
pub struct Programs {
    pub holt: Program,
    pub rustic: Program,
    /// The sum of the bundle's bko-backup, when the sums name it.
    pub backup: Option<String>,
    /// The bundle's folder.
    pub dir: PathBuf,
}

fn fail(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Failed, "bundle", text)
}

/// What `check` gives each checked file to: its name and what it holds.
type Keep<'a> = dyn FnMut(&str, &[u8]) -> Result<(), Stop> + 'a;

/// Run step 1's check of the bundle in DIR: the folder and the folders
/// above it, SHA256SUMS and every file it names root's (or the tool's
/// user's) and closed to others' writes, plain files reached without
/// following a link, each with its sum.  Each file checked is given to KEEP
/// by its name and what it holds, one at a time, before the next is read:
/// the bundle is only good when this returns.  Its sums.
fn check(dir: &Path, keep: &mut Keep<'_>) -> Result<Vec<(String, String)>, Stop> {
    // autorewritten
    let again = install_again(dir);
    let list = closed_sums(dir, again)?;
    let retry = format!("if it is being upgraded now, try again once that has ended; else {again}");
    for (name, want) in &list {
        let file = dir.join(name);
        let bytes = read_closed(dir, name).map_err(|e| {
            // (One that is there but open to others: no upgrade's doing.)
            if file.exists() {
                fail(format!("the bundle's {e}"))
            } else {
                fail(format!("the bundle's {e}: {retry}"))
            }
        })?;
        let got = bko_holt::bytes::sha256_hex(&bytes);
        if got != *want {
            return Err(fail(format!(
                "the bundle's {} isn't the one installed (SHA-256 {got}, {SUMS} says {want}): {retry}",
                file.display()
            )));
        }
        keep(name, &bytes)?;
    }
    Ok(list)
}

/// The sums of the bundle in DIR, once DIR is found closed (`closed_dir`);
/// they name both programs a command runs.  AGAIN: what to do when the
/// bundle or its sums can't be read.
fn closed_sums(dir: &Path, again: &str) -> Result<Vec<(String, String)>, Stop> {
    // autorewritten
    let path = dir.join(SUMS);
    let sums = path.display();
    if !path.exists() && !dir.is_dir() {
        return Err(fail(format!("the bundle's {sums}: not there: {again}")));
    }
    closed_dir(dir).map_err(|e| fail(format!("the bundle: {e}")))?;
    let bytes = read_closed(dir, SUMS).map_err(|e| fail(format!("the bundle's {e}: {again}")))?;
    let text = String::from_utf8(bytes).map_err(|_| fail(format!("{sums} isn't text")))?;
    let list = parse(&text).map_err(|e| fail(format!("{sums}: {e}")))?;
    for need in [RUSTIC, HOLT] {
        if !list.iter().any(|(name, _)| name == need) {
            return Err(fail(format!("{sums} doesn't name {need}")));
        }
    }
    Ok(list)
}

/// `check`, with nothing kept: the sums.
///
/// # Errors
///
/// Exit 1: no sums (the bundle isn't installed), the sums don't name
/// rustic-bko and bko-holt, a file isn't there or has another sum, or the
/// folder or a file isn't closed to other users.
pub fn verify(dir: &Path) -> Result<Vec<(String, String)>, Stop> {
    check(dir, &mut |_, _| Ok(()))
}

/// The bundle in DIR checked, and its bko-holt and rustic-bko copied, as
/// checked, into RUN, the command's private folder (made when it isn't
/// there; its parent must be).  Neither can be started before the whole
/// bundle is checked: when a file isn't the one installed, the copies made
/// until then are removed.
///
/// # Errors
///
/// As `verify`; or a copy can't be written.
pub fn open(dir: &Path, run: &Path) -> Result<Programs, Stop> {
    // autoreviewed: original kept
    crate::state::ensure_dir(run).map_err(fail)?;
    let (mut holt, mut rustic) = (None, None);
    let sums = check(dir, &mut |name, bytes| {
        let copy = match name {
            HOLT => &mut holt,
            RUSTIC => &mut rustic,
            _ => return Ok(()),
        };
        *copy = Some(Program::copied(&dir.join(name), bytes, run).map_err(fail)?);
        Ok(())
    })?;
    // (`check` lets no sums pass that don't name both.)
    let unnamed = |name: &str| fail(format!("{SUMS} doesn't name {name}"));
    Ok(Programs {
        holt: holt.ok_or_else(|| unnamed(HOLT))?,
        rustic: rustic.ok_or_else(|| unnamed(RUSTIC))?,
        backup: sums.into_iter().find(|(n, _)| n == BACKUP).map(|(_, h)| h),
        dir: dir.to_path_buf(),
    })
}

/// Whether PROGRAMS are of the bko-backup that runs, whose own bytes' sum
/// is RUNNING.  They aren't when the whole bundle was replaced between its
/// start and the check.
///
/// # Errors
///
/// Exit 4, for the next run to go on with the new ones; exit 1 when the
/// sums name no bko-backup.
pub fn same_round(programs: &Programs, running: &str) -> Result<(), Stop> {
    same_sum(&programs.dir, programs.backup.as_deref(), running)
}

/// `same_round`, of the bundle in DIR whose sums give its bko-backup NAMED.
pub(crate) fn same_sum(dir: &Path, named: Option<&str>, running: &str) -> Result<(), Stop> {
    // autoreviewed: original kept
    match named {
        Some(b) if b == running => Ok(()),
        Some(_) => Err(Stop::new(
            Exit::Deferred,
            "upgraded",
            format!(
                "the BackOtter in {} was replaced just after this command started: start it again",
                dir.display()
            ),
        )),
        None => Err(fail(format!(
            "{} doesn't name bko-backup: {}",
            dir.join(SUMS).display(),
            install_again(dir)
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::place::PACKAGE;
    use bko_holt::{bytes::sha256_hex, sys::euid, testutil::TempDir};
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, chown, symlink};

    /// The bundle's files as its sums name them: `open` copies the first
    /// two alone.
    const NAMES: [&str; 4] = [HOLT, RUSTIC, "bko-backup-proof", BACKUP];
    const INSTALL: &str = "install the bundle (`bko-backup setup`, run from its unpacked tarball)";
    const PACKAGED: &str = "install the backotter package again";
    const RETRY: &str = "if it is being upgraded now, try again once that has ended; else";
    const OWNED: &str = "only root may own what BackOtter uses as root";

    fn sum(text: &str) -> String {
        sha256_hex(text.as_bytes())
    }

    /// The sums of the round WHO, whose files hold `WHO NAME`.
    fn sums(who: &str, names: &[&str]) -> String {
        let line = |n: &&str| format!("{}  {n}\n", sum(&format!("{who} {n}")));
        names.iter().map(line).collect()
    }

    /// HASH with another digit at AT.
    fn mistyped(hash: &str, at: usize) -> String {
        let digit = if &hash[at..=at] == "0" { "1" } else { "0" };
        format!("{}{digit}{}", &hash[..at], &hash[at + 1..])
    }

    /// The system's own words for ERROR.
    fn os(error: i32) -> String {
        std::io::Error::from_raw_os_error(error).to_string()
    }

    /// Whatever the umask.
    fn mode(p: &Path, m: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
    }

    /// As a package manager does: written beside, then renamed.
    fn put(dir: &Path, name: &str, bytes: impl AsRef<[u8]>) {
        let new = dir.join(".new");
        fs::write(&new, bytes).unwrap();
        mode(&new, 0o644);
        fs::rename(&new, dir.join(name)).unwrap();
    }

    /// A whole bundle, of the round "old", two folders down in a new one:
    /// that one, and the bundle's real path.
    fn bundle(tag: &str) -> (TempDir, PathBuf) {
        // autorewritten
        let t = TempDir::new(tag);
        let above = fs::canonicalize(t.path()).unwrap().join("above");
        let d = above.join("bundle");
        fs::create_dir_all(&d).unwrap();
        mode(&above, 0o755);
        mode(&d, 0o755);
        for n in NAMES {
            put(&d, n, format!("old {n}"));
        }
        put(&d, SUMS, sums("old", &NAMES));
        (t, d)
    }

    /// What `fail` must give for TEXT, whose `@` is D.
    fn failed(d: &Path, text: &str) -> Stop {
        let text = text.replace('@', d.to_str().unwrap());
        Stop::new(Exit::Failed, "bundle", text)
    }

    #[track_caller]
    fn refused(d: &Path, text: &str) {
        assert_eq!(verify(d).err(), Some(failed(d, text)));
    }

    #[test]
    fn sums_read() {
        // autorewritten
        let (a, b) = (&*sum("a"), &*sum("b"));
        let good = format!(
            "\n{a}  linux-amd64/bko-holt\r\n{b} *rustic-bko \n \t\n{a}  linux-x.y\n{b}  a *b\n{a}   c\n{b}  A *b"
        );
        let (names, hashes): (Vec<_>, Vec<_>) = parse(&good).unwrap().into_iter().unzip();
        assert_eq!(names, [HOLT, RUSTIC, "linux-x.y", "a *b", " c", "A *b"]);
        assert_eq!(hashes, [a, b, a, b, a, b]);
        assert_eq!(parse("").unwrap(), []);
        // (H: a sum.)
        let bad = "x|#|H|H x| H  x|H0  x|H   |H  .x|H  ../x|H  /x|H  a/b|H  my-linux-amd64/x|\
                   H  linux/x|H  linux-amd64/|H  linux-amd64/.x|H  linux-amd64/a/b";
        let bad = bad.split('|').map(|l| l.replace('H', a));
        let sums = [&a[1..], &a.to_uppercase()].map(|h| format!("{h}  x"));
        for bad in bad.chain(sums) {
            let e = format!("SHA256SUMS line 3: {bad:?} isn't `HASH  NAME`");
            assert_eq!(parse(&format!("{a}  x\n\n{bad}\n?")).unwrap_err(), e);
        }
        let twice = format!("{a}  x\n{a}  y\n{b} *linux-arm64/x\n?");
        assert_eq!(parse(&twice).unwrap_err(), "SHA256SUMS: x is named twice");
    }

    /// Every file named is checked; which fault is told, and how.
    #[test]
    fn bundle_checked() {
        // autorewritten
        let (_t, d) = bundle("bkob-bundle");
        let good = sums("old", &NAMES);
        assert_eq!(verify(&d).unwrap(), parse(&good).unwrap());
        let (gone, retry) = (os(2), format!("{RETRY} {INSTALL}"));
        let wrong = |n: &str, got: &str, want: &str| {
            let e = format!("isn't the one installed (SHA-256 {got}, SHA256SUMS says {want})");
            refused(&d, &format!("the bundle's @/{n} {e}: {retry}"));
        };
        for n in NAMES {
            let old = format!("old {n}");
            let others = format!("old {}", if n == HOLT { RUSTIC } else { HOLT });
            for new in ["new", "", &format!("{old}\n"), &others] {
                put(&d, n, new);
                wrong(n, &sum(new), &sum(&old));
            }
            fs::remove_file(d.join(n)).unwrap();
            refused(&d, &format!("the bundle's @/{n}: {gone}: {retry}"));
            put(&d, n, &old);
            for at in [0, 31, 63] {
                let (got, want) = (sum(&old), mistyped(&sum(&old), at));
                put(&d, SUMS, good.replace(&got, &want));
                wrong(n, &got, &want);
            }
            put(&d, SUMS, &good);
        }
        // The sums are looked at before any file: HOLT isn't there.
        fs::remove_file(d.join(HOLT)).unwrap();
        let holt = sums("old", &[HOLT, "rustic-bko-old"]);
        let rustic = sums("old", &[RUSTIC, "bko-holt-old"]);
        for (text, e) in [
            (&b"\xff"[..], " isn't text"),
            (b"?", ": SHA256SUMS line 1: \"?\" isn't `HASH  NAME`"),
            (b"", " doesn't name rustic-bko"),
            (holt.as_bytes(), " doesn't name rustic-bko"),
            (rustic.as_bytes(), " doesn't name bko-holt"),
        ] {
            put(&d, SUMS, text);
            refused(&d, &format!("@/SHA256SUMS{e}"));
        }
        fs::remove_file(d.join(SUMS)).unwrap();
        let e = format!("the bundle's @/SHA256SUMS: {gone}: {INSTALL}");
        refused(&d, &e);
        // The folder comes before them.
        mode(&d, 0o777);
        assert!(verify(&d).unwrap_err().text.starts_with("the bundle: "));
    }

    /// A file is given on as soon as it is checked, before the next is read.
    #[test]
    fn one_at_a_time() {
        // autorewritten
        let (_t, d) = bundle("bkob-bundle-keep");
        let mut kept = Vec::new();
        let e = check(&d, &mut |name, bytes| {
            kept.push((name.to_string(), bytes.to_vec()));
            put(&d, RUSTIC, "changed");
            Ok(())
        });
        assert!(e.unwrap_err().text.contains("rustic-bko isn't the one"));
        assert_eq!(kept, [(HOLT.to_string(), b"old bko-holt".to_vec())]);
        let full = Stop::new(Exit::Deferred, "full", "no room");
        assert_eq!(check(&d, &mut |_, _| Err(full.clone())), Err(full));
    }

    /// Half replaced, a bundle is refused; the programs of one opened whole
    /// stay, whatever takes its place, and are told from the bko-backup of
    /// another round.
    #[test]
    fn open_to_the_end() {
        // autorewritten
        let (t, d) = bundle("bkob-bundle-open");
        let run = t.path().join("run");
        let copies = || fs::read_dir(&run).unwrap().count();
        let old = open(&d, &run).unwrap();
        // One file after another, the last named first: the copies of those
        // before it were made, and only OLD's two are left.
        for n in NAMES.iter().rev() {
            put(&d, n, format!("new {n}"));
            let e = open(&d, &run).unwrap_err();
            assert!(e.text.contains(&format!("{n} isn't the one")), "{e:?}");
            assert_eq!(copies(), 2);
        }
        put(&d, SUMS, sums("new", &NAMES));
        let new = open(&d, &run).unwrap();
        // A copy that can't be written: not even root makes a folder here.
        if cfg!(target_os = "linux") {
            let e = open(&d, Path::new("/proc/self/fd")).unwrap_err();
            assert!(e.text.starts_with("can't make /proc/self/fd/"), "{e:?}");
            assert_eq!(e, failed(&d, &e.text));
        }
        // Sums without a bko-backup make a bundle, but of no round.
        put(&d, SUMS, sums("new", &[RUSTIC, HOLT]));
        let unnamed = open(&d, &run).unwrap();
        fs::remove_dir_all(&d).unwrap();
        let [was, now] = ["old", "new"].map(|who| sum(&format!("{who} bko-backup")));
        for (p, who, backup) in [
            (&old, "old", Some(&was)),
            (&new, "new", Some(&now)),
            (&unnamed, "new", None),
        ] {
            assert_eq!((&p.dir, p.backup.as_ref()), (&d, backup));
            for (program, n) in [(&p.holt, HOLT), (&p.rustic, RUSTIC)] {
                assert_eq!(program.name(), d.join(n));
                let copy = fs::read_to_string(program.start()).unwrap();
                assert_eq!(copy, format!("{who} {n}"));
            }
        }
        assert_eq!(same_round(&new, &now), Ok(()));
        let e = "was replaced just after this command started: start it again";
        let e = format!("the BackOtter in {} {e}", d.display());
        let upgraded = Err(Stop::new(Exit::Deferred, "upgraded", e));
        assert_eq!(same_round(&new, &was), upgraded);
        for (named, running) in [("", &*now), (&now, ""), (&now, &mistyped(&now, 31))] {
            assert_eq!(same_sum(&d, Some(named), running), upgraded);
        }
        // What to do is said by whose folder it is.
        for (dir, again) in [(&*d, INSTALL), (Path::new(PACKAGE), PACKAGED)] {
            let e = format!("@/SHA256SUMS doesn't name bko-backup: {again}");
            assert_eq!(same_sum(dir, None, ""), Err(failed(dir, &e)));
            let e = format!("the bundle's @/SHA256SUMS: not there: {again}");
            assert!(dir.exists() || verify(dir) == Err(failed(dir, &e)));
        }
        assert!(same_round(&unnamed, "").is_err());
        drop((old, new, unnamed));
        assert_eq!(copies(), 0);
        // RUN comes before the bundle: that is gone, and RUN was to be in it.
        let e = failed(&d, &format!("can't make @/run: {}", os(2)));
        assert_eq!(open(&d, &d.join("run")).unwrap_err(), e);
    }

    /// What root runs must be closed to other users' writes, as must every
    /// folder above it.
    #[test]
    fn bundle_closed_to_others() {
        // autorewritten
        let (_t, d) = bundle("bkob-bundle-closed");
        let install = format!(": {INSTALL}");
        for (at, before, after) in [
            ("@/bko-holt", "the bundle's ", ""),
            ("@/SHA256SUMS", "the bundle's ", &*install),
            ("@", "the bundle: ", ""),
            ("@/..", "the bundle: ", ""),
            ("@/../..", "the bundle: ", ""),
        ] {
            let p = fs::canonicalize(at.replace('@', d.to_str().unwrap())).unwrap();
            for m in [0o775, 0o757, 0o1777] {
                mode(&p, m);
                // As /tmp: nobody can rename another's folder there.
                if euid() == 0 && at.ends_with("..") && m == 0o1777 {
                    verify(&d).unwrap();
                    continue;
                }
                let who = format!("{} can be written by other users", p.display());
                let why = "one could replace what BackOtter uses as root";
                refused(&d, &format!("{before}{who} (mode {m:04o}): {why}{after}"));
            }
            mode(&p, 0o700);
            verify(&d).unwrap();
        }
        // Another user's file, where we may give ours away: as root.
        let other = euid() + 1;
        if chown(d.join(HOLT), Some(other), None).is_ok() {
            let e = format!("the bundle's @/bko-holt belongs to user {other}: {OWNED}");
            refused(&d, &e);
        }
    }

    /// Another user's folder is refused: one that is there, a process's in
    /// /proc, or in a container /usr.
    #[test]
    fn anothers_folder() {
        // autorewritten
        let other = |p: &Path| {
            let m = fs::symlink_metadata(p).ok()?;
            (m.is_dir() && ![0, euid()].contains(&m.uid())).then(|| m.uid())
        };
        let proc = fs::read_dir("/proc").into_iter().flatten().flatten();
        for p in proc.map(|e| e.path()).chain(["/usr".into()]) {
            let Some(owner) = other(&p) else { continue };
            let e = closed_dir(&p).err();
            // (Else its process has ended meanwhile.)
            if other(&p) == Some(owner) {
                let text = format!("{} belongs to user {owner}: {OWNED}", p.display());
                return assert_eq!(e, Some(text));
            }
        }
        eprintln!("not tested: no folder here is another user's");
    }

    /// Plain files alone, never reached through a link; the folder may be.
    #[test]
    fn plain_files_only() {
        // autorewritten
        let (_t, d) = bundle("bkob-bundle-plain");
        let link = d.with_file_name("link");
        symlink("bundle", &link).unwrap();
        verify(&link).unwrap();
        assert_eq!(closed_dir(&link).unwrap(), d);
        let holt = d.join(HOLT);
        let e = format!("{} isn't a directory", holt.display());
        assert_eq!(closed_dir(&holt).unwrap_err(), e);
        let e = format!("{}/.none: {}", d.display(), os(2));
        assert_eq!(closed_dir(&d.join(".none")).unwrap_err(), e);
        assert_eq!(read_closed(&d, ".none").unwrap_err(), e);
        let big = vec![b'x'; (1 << 20) + 1];
        put(&d, "big", &big);
        assert!(read_closed(&d, "big").unwrap() == big);
        // One that opens but can't be read: a process's memory, at 0.
        if cfg!(target_os = "linux") {
            let e = read_closed(Path::new("/proc/self"), "mem").unwrap_err();
            assert_eq!(e, format!("/proc/self/mem: {}", os(5)));
        }

        let eloop = os(if cfg!(target_os = "linux") { 40 } else { 62 });
        for (to, hint) in [(RUSTIC, ""), ("none", &*format!(": {RETRY} {INSTALL}"))] {
            fs::remove_file(&holt).unwrap();
            symlink(to, &holt).unwrap();
            refused(&d, &format!("the bundle's @/bko-holt: {eloop}{hint}"));
        }
        for make in ["mkdir", "mkfifo"] {
            fs::rename(&holt, d.join(make)).unwrap();
            let made = std::process::Command::new(make).arg(&holt).status();
            assert!(made.unwrap().success());
            // In a thread: an open that waits for the FIFO's writer never ends.
            let (tell, told) = std::sync::mpsc::channel();
            let dir = d.clone();
            std::thread::spawn(move || tell.send(verify(&dir)));
            let said = told.recv_timeout(std::time::Duration::from_secs(10));
            let e = failed(&d, "the bundle's @/bko-holt isn't a plain file");
            assert_eq!(said.expect("no answer: it waits for a writer"), Err(e));
        }
    }
}
