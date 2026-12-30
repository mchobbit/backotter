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

    fn put(dir: &Path, name: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), b"").unwrap();
    }

    #[test]
    fn which_folder() {
        let t = bko_holt::testutil::TempDir::new("bkob-place");
        let d = std::fs::canonicalize(t.path()).unwrap();
        // /usr/local a link, as an ostree system's.
        std::fs::create_dir_all(d.join("var/usrlocal/lib/backotter")).unwrap();
        std::os::unix::fs::symlink("var/usrlocal", d.join("local")).unwrap();
        let p = Places {
            local: d.join("local/lib/backotter"),
            package: d.join("libexec/backotter"),
        };
        let real = d.join("var/usrlocal/lib/backotter/bko-backup");
        assert_eq!(p.kind_of(&real), Some(Kind::Local));
        assert_eq!(p.kind_of(&p.local.join("bko-backup")), Some(Kind::Local));
        // Replaced, or gone with its folder, since it started.
        let gone = p.package.join("bko-backup (deleted)");
        assert_eq!(p.kind_of(&gone), Some(Kind::Package));
        // The earlier bundle's, which a setup has just replaced.
        let old = d.join("var/usrlocal/lib/.backotter.new/bko-backup (deleted)");
        assert_eq!(p.kind_of(&old), Some(Kind::Local));
        for other in ["", "/", "/bko-backup"] {
            assert_eq!(p.kind_of(Path::new(other)), None, "{other}");
        }
        let elsewhere = d.join("unpacked/linux-amd64/bko-backup");
        put(elsewhere.parent().unwrap(), "bko-backup");
        assert_eq!(p.kind_of(&elsewhere), None);
        assert_eq!(p.kind_of(&d.join("libexec/bko-backup")), None);

        // None installed: the tarball's folder, for setup too.
        let local = || (p.local.clone(), false);
        assert_eq!(p.for_command(&elsewhere).unwrap(), local());
        assert_eq!(p.for_setup(&elsewhere).unwrap(), Kind::Local);
        assert!(p.for_install(&elsewhere, false).unwrap());
        // The tarball's alone.
        put(&p.local, SUMS);
        assert_eq!(p.for_command(&elsewhere).unwrap(), local());
        assert_eq!(p.for_command(&real).unwrap(), (p.local.clone(), true));
        assert_eq!(p.for_setup(&elsewhere).unwrap(), Kind::Local);
        assert_eq!(p.for_setup(&real).unwrap(), Kind::Local);
        assert!(!p.for_install(&elsewhere, false).unwrap());
        // An empty folder a package left is none.
        std::fs::create_dir_all(&p.package).unwrap();
        assert_eq!(p.for_setup(&elsewhere).unwrap(), Kind::Local);
        // Both, one of them in part.
        put(&p.package, "bko-holt");
        let theirs = p.package.join("bko-backup");
        for exe in [&elsewhere, &real, &theirs] {
            let e = p.for_setup(exe).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "two_bundles"));
            for part in [&p.local, &p.package] {
                assert!(e.text.contains(&part.display().to_string()), "{e:?}");
            }
        }
        let e = p.for_command(&elsewhere).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "two_bundles"));
        // An installed one's own runs go on with its own.
        assert_eq!(p.for_command(&real).unwrap(), (p.local.clone(), true));
        assert_eq!(p.for_command(&theirs).unwrap(), (p.package.clone(), true));
        // `install`: from either tarball's program, once a switch is asked for.
        for exe in [&elsewhere, &real] {
            assert_eq!(p.for_install(exe, false).unwrap_err().code, "two_bundles");
            assert!(!p.for_install(exe, true).unwrap());
        }
        for switch in [false, true] {
            let e = p.for_install(&theirs, switch).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "package_installed"));
        }
        // The package's alone.
        std::fs::remove_file(p.local.join(SUMS)).unwrap();
        assert_eq!(p.for_setup(&theirs).unwrap(), Kind::Package);
        let there = (p.package.clone(), false);
        assert_eq!(p.for_command(&elsewhere).unwrap(), there);
        for exe in [&elsewhere, &real] {
            let e = p.for_setup(exe).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Refused, "package_installed"));
            let run = format!("`{} setup`", theirs.display());
            assert!(e.text.contains(&run), "{e:?}");
            assert_eq!(
                p.for_install(exe, false).unwrap_err().code,
                "package_installed"
            );
            assert!(p.for_install(exe, true).unwrap(), "the first one there");
        }
    }
}
