//! Where the bundle is installed, and which program uses which one
//! (docs/design/distribution.md, build step DI1).  It is in one of two known
//! folders, never another:
//!
//! - `/usr/local/lib/backotter`, the tarball's: `bko-backup setup` or
//!   `install`, run from an unpacked tarball, copies the bundle there.
//! - `/usr/libexec/backotter`, the package's: a `.deb` or `.rpm` owns it.
//!
//! Only one of them should hold a bundle: with two, neither is the plain
//! answer.  So:
//!
//! - A command uses the bundle its own program is in, whatever the other
//!   folder holds.  A program that runs from elsewhere (an unpacked tarball,
//!   a build under test) uses the installed bundle, and says so when that is
//!   of another version (`status` doesn't); with two installed it is refused.
//! - `setup` takes the package's bundle where it is, or puts its own in the
//!   tarball's folder.  It refuses to work with both, or to add the second.
//! - `install` only ever puts its own in the tarball's folder, and refuses as
//!   `setup` does.  `--switch` lets it do so beside the package's, which
//!   backotter-get removes next.

use super::bundle::{HOLT, RUSTIC, SUMS};
use crate::exit::{Exit, Stop};
use crate::setup::install::{BACKUP, GET};
use std::path::{Path, PathBuf};

/// The tarball's bundle (decision 4, open question 2).
pub const LOCAL: &str = "/usr/local/lib/backotter";
/// The package's bundle.
pub const PACKAGE: &str = "/usr/libexec/backotter";
/// Where the tarball's bko-backup is linked, for people to type.  (The
/// package's link is `/usr/sbin/bko-backup`.)
pub const SBIN: &str = "/usr/local/sbin";
/// Where the tarball's backotter-get is linked.  Not `SBIN`: a normal user
/// starts it, and Debian's PATH for them has no sbin.  (The package's link
/// is `/usr/bin/backotter-get`.)
// DECISION(backotter-get-in-bin): backotter-get is linked in /usr/local/bin, and in /usr/bin by
// the packages, so that a normal user can type its name.
// Alternative: in the sbin folders, beside bko-backup. Default, not asked.
pub const BIN: &str = "/usr/local/bin";

/// Whose bundle a folder holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The tarball's, which setup or `install` put there.
    Local,
    /// The package manager's.
    Package,
}

/// The two folders (a test gives its own).
#[derive(Debug, Clone)]
pub struct Places {
    pub local: PathBuf,
    pub package: PathBuf,
}

impl Default for Places {
    fn default() -> Self {
        Places {
            local: LOCAL.into(),
            package: PACKAGE.into(),
        }
    }
}

/// The folder beside DIR that a new bundle is written in.  The two then
/// change places, so it holds the earlier bundle until that is removed.
pub fn beside(dir: &Path) -> Option<PathBuf> {
    let name = dir.file_name()?.display();
    Some(dir.with_file_name(format!(".{name}.new")))
}

/// DIR with its links resolved.  DIR itself may be gone, but not the folder
/// above it.
fn resolved(dir: &Path) -> Option<PathBuf> {
    if let Ok(real) = std::fs::canonicalize(dir) {
        return Some(real);
    }
    let parent = std::fs::canonicalize(dir.parent()?).ok()?;
    Some(parent.join(dir.file_name()?))
}

/// Whether DIR holds a bundle, or a part of one.  An empty folder that a
/// package left is none.
fn holds_bundle(dir: &Path) -> bool {
    use std::io::ErrorKind::{NotADirectory, NotFound};
    let present = |name| match std::fs::symlink_metadata(dir.join(name)) {
        Ok(_) => true,
        // (NotADirectory: DIR is a file.  Any other error doesn't show that
        // it is missing.)
        Err(e) => !matches!(e.kind(), NotFound | NotADirectory),
    };
    [BACKUP, HOLT, RUSTIC, SUMS].into_iter().any(present)
}

fn refused(code: &'static str, text: String) -> Stop {
    Stop::new(Exit::Refused, code, text)
}

impl Places {
    /// Whose bundle EXE, a running program's file, is part of, by the folder
    /// it is in; None: neither's.  Links are resolved (`/usr/local` may be
    /// one).  EXE's own name isn't looked at: the file may have been replaced
    /// or removed since it started.
    pub fn kind_of(&self, exe: &Path) -> Option<Kind> {
        // autorewritten
        let folder = exe.parent()?;
        let real = resolved(folder);
        let is_in = |known: &Path| folder == known || (real.is_some() && resolved(known) == real);
        if is_in(&self.package) {
            Some(Kind::Package)
        } else if is_in(&self.local) || beside(&self.local).is_some_and(|old| is_in(&old)) {
            // (A setup that replaces the tarball's bundle moves the earlier
            // one, with the programs of it that still run, to `beside`.)
            Some(Kind::Local)
        } else {
            None
        }
    }

    /// The folder for KIND's bundle.
    pub fn folder(&self, kind: Kind) -> &Path {
        match kind {
            Kind::Local => &self.local,
            Kind::Package => &self.package,
        }
    }

    /// The folder of the bundle that a command run as EXE uses (any but
    /// `setup` and `install`), and whether EXE is that bundle's own.  With
    /// none installed, the tarball's: the check of the bundle there then says
    /// what to do.
    ///
    /// # Errors
    ///
    /// Exit 3: EXE is in neither folder, and both hold a bundle.
    pub fn for_command(&self, exe: &Path) -> Result<(PathBuf, bool), Stop> {
        // autorewritten
        if let Some(kind) = self.kind_of(exe) {
            return Ok((self.folder(kind).to_path_buf(), true));
        }
        // DECISION(bundle-from-elsewhere): a bko-backup that isn't an installed one uses the
        // one installed bundle, and says so when it is another version's; with two
        // installed it is refused.
        // Alternative: refuse it always (a build under test then needs an install).
        // Default, not asked.
        match (holds_bundle(&self.local), holds_bundle(&self.package)) {
            (true, true) => Err(refused(
                "two_bundles",
                format!(
                    "{} isn't an installed bko-backup, and two are: run {} or {}",
                    exe.display(),
                    self.local.join(BACKUP).display(),
                    self.package.join(BACKUP).display()
                ),
            )),
            (false, true) => Ok((self.package.clone(), false)),
            (_, false) => Ok((self.local.clone(), false)),
        }
    }

    /// Whose bundle setup, run as EXE, sets up: the package's when EXE is
    /// the package's own, else the tarball's.
    ///
    /// # Errors
    ///
    /// Exit 3: both folders hold a bundle; or EXE isn't the package's, and
    /// the package's is there.
    pub fn for_setup(&self, exe: &Path) -> Result<Kind, Stop> {
        // autorewritten
        let kind = self.kind_of(exe).unwrap_or(Kind::Local);
        if !holds_bundle(&self.package) {
            return Ok(kind);
        }
        // DECISION(one-bundle): setup takes neither when both are installed, nor adds the
        // second; the message says how to keep either. Alternative: remove the other one.
        // User, 2026-12-28.
        if holds_bundle(&self.local) {
            return Err(self.installed_twice());
        }
        match kind {
            Kind::Package => Ok(kind),
            Kind::Local => Err(self.would_be_second()),
        }
    }

    /// Setup's refusal with both installed.
    fn installed_twice(&self) -> Stop {
        // autorewritten
        let (local, package) = (self.local.display(), self.package.display());
        refused(
            "two_bundles",
            format!(
                "BackOtter is installed twice: a tarball's in {local}, a package's in {package}. Keep one. \
                 The package's: remove {local} and the links {SBIN}/{BACKUP} and {BIN}/{GET}, then run `{package}/{BACKUP} setup`. \
                 The tarball's: remove the package with the system's package manager, then run setup again. \
                 Setup keeps the settings, and has the daily runs start the one kept"
            ),
        )
    }

    /// Setup's refusal to add the tarball's to the package's.
    fn would_be_second(&self) -> Stop {
        // autorewritten
        let (local, package) = (self.local.display(), self.package.display());
        refused(
            "package_installed",
            format!(
                "BackOtter's package is installed, in {package}: this would add a second one in {local}. \
                 Run `{package}/{BACKUP} setup`, or remove the package first"
            ),
        )
    }

    /// Refuses unless `install`, run as EXE, may put its bundle in the
    /// tarball's folder.  True: it is the first one there.  SWITCH: the
    /// package's may be installed too.
    ///
    /// # Errors
    ///
    /// Exit 3: EXE is the package's own; or, without SWITCH, as
    /// `for_setup`.
    pub fn for_install(&self, exe: &Path, switch: bool) -> Result<bool, Stop> {
        // autorewritten
        if self.kind_of(exe) == Some(Kind::Package) {
            return Err(refused(
                "package_installed",
                format!(
                    "{} is the package's: the system's package manager puts it in its place",
                    exe.display()
                ),
            ));
        }
        if !switch {
            self.for_setup(exe)?;
        }
        Ok(!holds_bundle(&self.local))
    }
}

/// What to do about a bundle in DIR that isn't whole.
pub fn install_again(dir: &Path) -> &'static str {
    if dir == Path::new(PACKAGE) {
        "install the backotter package again"
    } else {
        "install the bundle (`bko-backup setup`, run from its unpacked tarball)"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bko_holt::testutil::TempDir;
    use std::ffi::OsStr;
    use std::fs::{canonicalize, create_dir, create_dir_all, write};
    use std::os::unix::{ffi::OsStrExt, fs::symlink};

    /// A new folder, by its real path.
    fn real_dir() -> (TempDir, PathBuf) {
        let t = TempDir::new("bkob-place");
        let d = canonicalize(t.path()).unwrap();
        (t, d)
    }

    fn put(dir: &Path, name: &str) {
        create_dir_all(dir).unwrap();
        write(dir.join(name), "").unwrap();
    }

    fn places(local: PathBuf, package: PathBuf) -> Places {
        Places { local, package }
    }

    #[test]
    fn known_folders() {
        let (local, package) = ("/usr/local/lib/backotter", "/usr/libexec/backotter");
        assert_eq!([LOCAL, PACKAGE], [local, package]);
        assert_eq!([SBIN, BIN], ["/usr/local/sbin", "/usr/local/bin"]);
        let p = Places::default();
        assert_eq!([p.local, p.package], [local, package].map(PathBuf::from));
    }

    #[test]
    fn folder_beside() {
        let odd = OsStr::from_bytes(b"/lib/b\xff");
        for (dir, new) in [
            (OsStr::new(LOCAL), Some("/usr/local/lib/.backotter.new")),
            (OsStr::new("a.b"), Some(".a.b.new")),
            (odd, Some("/lib/.b\u{fffd}.new")),
            (OsStr::new("/"), None),
        ] {
            assert_eq!(beside(Path::new(dir)), new.map(PathBuf::from), "{dir:?}");
        }
    }

    #[test]
    fn how_to_install_again() {
        let package = "install the backotter package again";
        let tarball = "install the bundle (`bko-backup setup`, run from its unpacked tarball)";
        for (dir, what) in [
            (PACKAGE, package),
            ("/usr/libexec/backotter/", package),
            (LOCAL, tarball),
            ("/usr/libexec/backotter/old", tarball),
        ] {
            assert_eq!(install_again(Path::new(dir)), what, "{dir}");
        }
    }

    /// Most of the programs aren't there: replaced or removed since they
    /// started.
    #[test]
    fn whose_program() {
        let (_t, d) = real_dir();
        // /usr/local a link, as an ostree system's.  The package's folder
        // isn't there, nor is anything named `gone`.
        put(&d.join("var/lib/backotter"), "bko-backup");
        create_dir(d.join("libexec")).unwrap();
        symlink("var", d.join("local")).unwrap();
        symlink("var/lib/backotter", d.join("alias")).unwrap();
        symlink("lib/backotter/bko-backup", d.join("var/bko")).unwrap();
        let at = |local, package| places(d.join(local), d.join(package));
        let usual = at("local/lib/backotter", "libexec/backotter");
        let gone = at("local/gone/backotter", "gone/libexec/backotter");
        let same = at("local/lib/backotter", "alias");
        let (local, package) = (Some(Kind::Local), Some(Kind::Package));
        for (p, exe, kind) in [
            (&usual, "local/lib/backotter/bko-backup", local),
            (&usual, "var/lib/backotter/bko-backup", local),
            (&usual, "alias/bko-backup", local),
            (&usual, "libexec/backotter/bko-backup (deleted)", package),
            // The earlier bundle's, which a setup has just replaced.
            (&usual, "var/lib/.backotter.new/bko-backup (deleted)", local),
            (&usual, "libexec/.backotter.new/bko-backup", None),
            // Near them, or a link to one's program.
            (&usual, "var/lib/bko-backup", None),
            (&usual, "local/lib/backotter/below/bko-backup", None),
            (&usual, "libexec/bko-backup", None),
            (&usual, "var/bko", None),
            // The folder above gone too: only the very same path will do.
            (&gone, "local/gone/backotter/bko-backup", local),
            (&gone, "var/gone/backotter/bko-backup", None),
            (&gone, "gone/libexec/backotter/bko-backup", package),
            // One folder by two names.
            (&same, "var/lib/backotter/bko-backup", package),
        ] {
            assert_eq!(p.kind_of(&d.join(exe)), kind, "{exe} of {p:?}");
        }
        for exe in ["", "/", "/bko-backup"] {
            assert_eq!(usual.kind_of(Path::new(exe)), None, "{exe:?}");
        }
    }

    /// What may be in the place of a folder, the tarball's or the package's.
    #[test]
    fn what_counts_as_installed() {
        let (_t, d) = real_dir();
        for name in ["bko-backup", "bko-holt", "rustic-bko", "SHA256SUMS"] {
            put(&d.join("only").join(name), name);
        }
        put(&d.join("only/backotter-get"), "backotter-get");
        create_dir(d.join("dead link in it")).unwrap();
        symlink("nowhere", d.join("dead link in it/bko-backup")).unwrap();
        symlink("only/bko-holt", d.join("link")).unwrap();
        symlink("loop", d.join("loop")).unwrap();
        create_dir(d.join("empty")).unwrap();
        write(d.join("file"), "").unwrap();
        let (elsewhere, none) = (d.join("unpacked/bko-backup"), d.join("none"));
        for (what, counts) in [
            ("only/bko-backup", true),
            ("only/bko-holt", true),
            ("only/rustic-bko", true),
            ("only/SHA256SUMS", true),
            ("only/backotter-get", false),
            ("dead link in it", true),
            ("link", true),
            // (Not even root can look into it.)
            ("loop", true),
            ("empty", false),
            ("file", false),
            ("not there", false),
        ] {
            let dir = d.join(what);
            let first = places(dir.clone(), none.clone()).for_install(&elsewhere, true);
            assert_eq!(first, Ok(!counts), "the tarball's: {what}");
            let used = places(none.clone(), dir.clone()).for_command(&elsewhere);
            let folder = if counts { dir } else { none.clone() };
            assert_eq!(used, Ok((folder, false)), "the package's: {what}");
        }
    }

    // The refusals, in short.
    const WHICH: &str = "run which of the two?";
    const TWICE: &str = "installed twice";
    const SECOND: &str = "would be a second one";
    const MANAGED: &str = "the package manager's to install";

    /// Each refusal that EXE may get, word for word.
    fn refusals(exe: &Path, p: &Places) -> [(&'static str, Stop); 4] {
        let (exe, local, package) = (exe.display(), p.local.display(), p.package.display());
        let which = format!(
            "{exe} isn't an installed bko-backup, and two are: \
             run {local}/bko-backup or {package}/bko-backup"
        );
        let twice = format!(
            "BackOtter is installed twice: a tarball's in {local}, a package's in {package}. \
             Keep one. The package's: remove {local} and the links /usr/local/sbin/bko-backup \
             and /usr/local/bin/backotter-get, then run `{package}/bko-backup setup`. \
             The tarball's: remove the package with the system's package manager, then run setup \
             again. Setup keeps the settings, and has the daily runs start the one kept"
        );
        let second = format!(
            "BackOtter's package is installed, in {package}: this would add a second one in \
             {local}. Run `{package}/bko-backup setup`, or remove the package first"
        );
        let managed =
            format!("{exe} is the package's: the system's package manager puts it in its place");
        let stop = |code, text| Stop::new(Exit::Refused, code, text);
        [
            (WHICH, stop("two_bundles", which)),
            (TWICE, stop("two_bundles", twice)),
            (SECOND, stop("package_installed", second)),
            (MANAGED, stop("package_installed", managed)),
        ]
    }

    #[test]
    fn what_each_program_may_do() {
        let (_t, d) = real_dir();
        // What is installed, and the folder the program is in.  Then what the
        // program gets: as a command, the folder of the bundle it uses; as
        // setup, a `Kind`; as `install`, without and with `--switch`, whether
        // its bundle is the first in `local`.  Or one of the refusals above.
        for (installed, from, command, setup, install, switch) in [
            ("none", "elsewhere", "local", "Local", "first", "first"),
            ("none", "local", "its own", "Local", "first", "first"),
            ("none", "package", "its own", "Package", MANAGED, MANAGED),
            ("local", "elsewhere", "local", "Local", "again", "again"),
            ("local", "local", "its own", "Local", "again", "again"),
            ("local", "package", "its own", "Package", MANAGED, MANAGED),
            ("package", "elsewhere", "package", SECOND, SECOND, "first"),
            ("package", "local", "its own", SECOND, SECOND, "first"),
            ("package", "package", "its own", "Package", MANAGED, MANAGED),
            ("both", "elsewhere", WHICH, TWICE, TWICE, "again"),
            ("both", "local", "its own", TWICE, TWICE, "again"),
            ("both", "package", "its own", TWICE, MANAGED, MANAGED),
        ] {
            let row = format!("installed: {installed}; run from: {from}");
            let at = d.join(&row);
            let p = places(at.join("local"), at.join("package"));
            // An empty folder is no bundle, a part of one is.
            create_dir_all(&p.local).unwrap();
            create_dir_all(&p.package).unwrap();
            if ["local", "both"].contains(&installed) {
                put(&p.local, "SHA256SUMS");
            }
            if ["package", "both"].contains(&installed) {
                put(&p.package, "bko-holt");
            }
            // Any name will do; a refusal shows an odd one as well as it can.
            let exe = at.join(from).join(OsStr::from_bytes(b"bko\xff"));
            let refused = |stop: Stop| {
                let known = refusals(&exe, &p).into_iter().find(|(_, s)| *s == stop);
                known.map_or_else(|| format!("{stop:?}"), |(short, _)| short.into())
            };
            let used = |(dir, own): (PathBuf, bool)| {
                if own {
                    assert_eq!(dir, at.join(from), "{row}");
                    return "its own".into();
                }
                dir.strip_prefix(&at).unwrap().display().to_string()
            };
            let first = |first| if first { "first" } else { "again" }.into();
            let got = [
                p.for_command(&exe).map_or_else(refused, used),
                p.for_setup(&exe).map_or_else(refused, |k| format!("{k:?}")),
                p.for_install(&exe, false).map_or_else(refused, first),
                p.for_install(&exe, true).map_or_else(refused, first),
            ];
            assert_eq!(got, [command, setup, install, switch], "{row}");
        }
    }
}
