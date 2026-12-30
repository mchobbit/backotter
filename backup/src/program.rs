//! A program bko-backup starts (docs/design/distribution.md, "Upgrade
//! during a backup"; build step DI1).  The bundle's bko-holt and rustic-bko
//! are read once, their sums checked (run/bundle.rs), and those very bytes
//! written into the command's private folder (RAM, 0700).  The copy is what
//! the command starts throughout its run: a package manager or setup may put
//! another file at the installed path meanwhile, and what was checked is
//! still what runs.
//!
//! Not the installed file itself, held open (`/proc/PID/fd/N`): rustic-bko
//! looks up the path of the file it runs from as it starts (`abscissa`),
//! and aborts when that file has been replaced.  A copy also has a path for
//! bko-holt to start it by (`--archiver`), leaves no descriptor open in
//! either, keeps the program's name in `ps`, and isn't changed when the
//! installed file is written over.  It costs their size in RAM (about 45 MB).
//!
//! The system's own tools are started by their path (`From`).

use std::fs::{DirBuilder, File};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// A program to start: by its path, or its checked copy.
#[derive(Debug, Clone)]
pub struct Program {
    /// Its path, as messages, logs and its `argv[0]` say it.
    name: PathBuf,
    copy: Option<Arc<Copy>>,
}

/// The copy, alone in a folder of its own.  Both are removed when the last
/// `Program` that has it goes.
#[derive(Debug)]
struct Copy {
    at: PathBuf,
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.at);
        if let Some(folder) = self.at.parent() {
            let _ = std::fs::remove_dir(folder);
        }
    }
}

impl Program {
    /// NAME, whose checked bytes are BYTES, to be started from a copy of
    /// them in a new folder in RUN, under NAME's last component: the kernel
    /// names the process by it, and bko-holt tells restic from rustic.
    ///
    /// # Errors
    ///
    /// NAME has no last component, or the copy can't be written.  Nothing is
    /// left of it then.
    pub fn copied(name: &Path, bytes: &[u8], run: &Path) -> Result<Self, String> {
        // autorewritten
        let shown = name.display();
        let base = name
            .file_name()
            .ok_or_else(|| format!("{shown} names no program"))?;
        // Before the file is made, so that an error removes the folder too.
        let copy = Copy {
            at: new_folder(run)?.join(base),
        };
        write_program(&copy.at, bytes)
            .map_err(|e| format!("can't copy {shown} to {}: {e}", copy.at.display()))?;
        Ok(Self {
            name: name.to_path_buf(),
            copy: Some(Arc::new(copy)),
        })
    }

    /// Its path, to be shown.
    pub fn name(&self) -> &Path {
        &self.name
    }

    /// What starts it, for as long as this lives: also what to give
    /// another program that starts it (`--archiver`).
    pub fn start(&self) -> &Path {
        self.copy.as_ref().map_or(&self.name, |copy| &copy.at)
    }
}

impl From<PathBuf> for Program {
    fn from(name: PathBuf) -> Self {
        Self { name, copy: None }
    }
}

impl From<&Path> for Program {
    fn from(name: &Path) -> Self {
        name.to_path_buf().into()
    }
}

impl From<&PathBuf> for Program {
    fn from(name: &PathBuf) -> Self {
        name.clone().into()
    }
}

impl From<&str> for Program {
    fn from(name: &str) -> Self {
        PathBuf::from(name).into()
    }
}

/// A new folder, 0700, in RUN: never one that was there.
fn new_folder(run: &Path) -> Result<PathBuf, String> {
    // autorewritten
    static NEXT: AtomicU32 = AtomicU32::new(0);
    loop {
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = run.join(format!("program-{n}"));
        match DirBuilder::new().mode(0o700).create(&folder) {
            Ok(()) => return Ok(folder),
            // Left by a process that was killed.
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("can't make {}: {e}", folder.display())),
        }
    }
}

/// Writes BYTES as a new program at AT, closed again when this returns: one
/// still open for writing can't be started ("Text file busy").  A child that
/// another thread forked meanwhile can have it open a moment longer:
/// rustic/exec.rs's `spawn` tries again.
fn write_program(at: &Path, bytes: &[u8]) -> std::io::Result<()> {
    File::options()
        .write(true)
        .create_new(true)
        .mode(0o500)
        .open(at)?
        .write_all(bytes)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::Program;
    use crate::tool;
    use bko_holt::testutil::TempDir;
    use std::ffi::{OsStr, OsString};
    use std::fs;
    use std::io::Error;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    const T: Duration = Duration::from_secs(20);
    const NAME: &str = "/usr/libexec/backotter/rustic-bko";
    const NOTHING: [&str; 0] = [];

    /// In a process that `alone` started: the folder its test works in.
    const ALONE: &str = "BKOB_PROGRAM_TEST_RUN";

    fn sh(script: &str) -> Vec<String> {
        vec!["-c".into(), script.into()]
    }

    /// The names in FOLDER.
    fn names(folder: &Path) -> Vec<OsString> {
        let entries = fs::read_dir(folder).unwrap();
        let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names
    }

    fn mode(at: &Path) -> u32 {
        fs::symlink_metadata(at).unwrap().permissions().mode() & 0o7777
    }

    /// What this process has open in FOLDER, a removed file too.
    fn open_in(folder: &Path) -> Vec<OsString> {
        let fds = fs::read_dir("/proc/self/fd").unwrap();
        fds.filter_map(|fd| fs::read_link(fd.unwrap().path()).ok())
            .filter(|at| at.starts_with(folder))
            .map(PathBuf::into_os_string)
            .collect()
    }

    /// Runs INSIDE, given an empty folder, as the only test of a new process,
    /// one for each of SETUPS: no other test moves the number of the next
    /// folder there, and the setup (shell) can change its umask and limits.
    /// TEST is the calling test's name, by which that process gets back here.
    fn alone(test: &str, setups: &[&str], inside: fn(&Path)) {
        // autorewritten
        if let Some(run) = std::env::var_os(ALONE) {
            return inside(Path::new(&run));
        }
        let (_crate, module) = module_path!().split_once("::").unwrap();
        let exe = std::env::current_exe().unwrap();
        for setup in setups {
            let t = TempDir::new("bkob-program-alone");
            // As /proc/self/fd says it.
            let run = fs::canonicalize(t.path()).unwrap();
            let mut args = sh(&format!("{setup}\nexec \"$0\" --exact \"$1\""));
            args.extend([exe.to_str().unwrap().into(), format!("{module}::{test}")]);
            let env = [(ALONE, run.to_str().unwrap())];
            let o = tool::run_stoppable(&"/bin/sh".into(), &args, &env, T, None).unwrap();
            // A wrong TEST would run none, and end well.
            let passed = o.ok() && o.stdout.contains(" 1 passed;");
            assert!(passed, "{setup}: {}\n{}\n{}", o.end, o.stdout, o.stderr);
        }
    }

    /// With nothing at its path, the copy is what starts, from a child too;
    /// its path is still there for it to find, it is named as itself and has
    /// no descriptor of ours.
    #[test]
    fn the_copy_runs() {
        // autorewritten
        let shell = tool::which("sh").unwrap();
        let t = TempDir::new("bkob-program");
        // As readlink says it.
        let run = fs::canonicalize(t.path()).unwrap();
        let at = run.join("installed/rustic-bko");
        let p = Program::copied(&at, &fs::read(&shell).unwrap(), &run).unwrap();
        let copy = p.start().display();

        let ask = "readlink -f /proc/$$/exe; cat /proc/$$/comm; tr '\\0' '\\n' </proc/$$/cmdline | head -n 1; \
                   ls -l /proc/$$/fd | grep -c rustic-bko";
        let o = tool::run(&p, &sh(ask), T).unwrap();
        let want = format!("{copy}\nrustic-bko\n{}\n0\n", at.display());
        assert_eq!(o.stdout, want, "{o:?}");

        // As bko-holt starts the archiver it is given.
        let by = format!("'{copy}' -c 'exit 7'; echo $?");
        let o = tool::run(&shell.into(), &sh(&by), T).unwrap();
        assert_eq!(o.stdout, "7\n", "{o:?}");
    }

    /// One that can't be started is named with its copy, which is what
    /// failed; one started by its path, by that alone.
    #[test]
    fn what_couldnt_start() {
        // autorewritten
        let t = TempDir::new("bkob-program-start");
        let p = Program::copied(Path::new(NAME), b"#!/nonexistent/sh\n", t.path()).unwrap();
        let copy = format!("{NAME} (its checked copy, {})", p.start().display());
        let path = "/nonexistent/bko-holt";
        for (p, shown) in [(p, &*copy), (path.into(), path)] {
            let e = tool::run(&p, &[], T).unwrap_err();
            assert!(e.contains(&format!("{shown} couldn't be started")), "{e}");
        }
    }

    /// The copy has all the bytes, and its name and path are NAME's to the
    /// byte, whatever they are.
    #[test]
    fn the_copy_is_exact() {
        // autorewritten
        let t = TempDir::new("bkob-program-exact");
        let long: Vec<u8> = (0..=u8::MAX).cycle().take(3_000_001).collect();
        for (name, base, bytes) in [
            (&b"/x/rustic-bko"[..], &b"rustic-bko"[..], &long[..]),
            (b"/x/ a\n'\"\xff\\", b" a\n'\"\xff\\", b"\0\xff\r\n"),
            (b"no-folder", b"no-folder", b""),
            (b"/x//y.1/", b"y.1", b"y"),
        ] {
            let name = OsStr::from_bytes(name);
            let p = Program::copied(Path::new(name), bytes, t.path()).unwrap();
            // As `OsStr`s: two `Path`s are equal with a slash more or less.
            assert_eq!(p.name().as_os_str(), name);
            assert_eq!(p.start().file_name().unwrap().as_bytes(), base);
            assert!(fs::read(p.start()).unwrap() == bytes, "{name:?}");
        }
    }

    /// The folder is made 0700 and the file 0500, less the umask, and no
    /// descriptor of either is left open.
    #[test]
    fn modes_and_descriptors() {
        // autorewritten
        let setups = ["umask 0", "umask 0400"];
        alone("modes_and_descriptors", &setups, |run| {
            let status = fs::read_to_string("/proc/self/status").unwrap();
            let umask = status.lines().find_map(|l| l.strip_prefix("Umask:"));
            let umask = u32::from_str_radix(umask.unwrap().trim(), 8).unwrap();
            let p = Program::copied(Path::new(NAME), b"x", run).unwrap();
            assert_eq!(mode(p.start().parent().unwrap()), 0o700 & !umask);
            assert_eq!(mode(p.start()), 0o500 & !umask);
            assert_eq!(open_in(run), NOTHING);
        });
    }

    /// Each try takes the next number.  A name that is taken, by whatever it
    /// is, is passed over and left as it was.
    #[test]
    fn a_taken_name() {
        // autorewritten
        alone("a_taken_name", &[""], |run| {
            let at = |n: u32| run.join(format!("program-{n}"));
            let copied = || Program::copied(Path::new(NAME), b"new", run).unwrap();
            fs::write(at(0), "a file").unwrap();
            symlink("nowhere", at(1)).unwrap();
            symlink("program-3", at(2)).unwrap();
            fs::create_dir(at(3)).unwrap();
            fs::write(at(3).join("rustic-bko"), "old").unwrap();
            fs::set_permissions(at(3), fs::Permissions::from_mode(0o751)).unwrap();
            fs::create_dir(at(4)).unwrap();
            let taken = names(run);

            assert_eq!(copied().start(), at(5).join("rustic-bko"));
            // That one is gone, but its number isn't used again.
            assert_eq!(copied().start(), at(6).join("rustic-bko"));

            assert_eq!(names(run), taken);
            assert_eq!(fs::read(at(0)).unwrap(), b"a file");
            assert_eq!(fs::read_link(at(1)).unwrap(), Path::new("nowhere"));
            assert_eq!(fs::read_link(at(2)).unwrap(), Path::new("program-3"));
            assert_eq!(mode(&at(3)), 0o751);
            assert_eq!(names(&at(3)), ["rustic-bko"]);
            assert_eq!(fs::read(at(3).join("rustic-bko")).unwrap(), b"old");
            assert_eq!(names(&at(4)), NOTHING);
        });
    }

    /// A NAME without a last component is refused before RUN is looked at.
    #[test]
    fn no_program_named() {
        let run = Path::new("/nonexistent/run");
        for (name, shown) in [
            (&b"/"[..], "/"),
            (b"", ""),
            (b"/x/\xff/..", "/x/\u{fffd}/.."),
        ] {
            let e = Program::copied(Path::new(OsStr::from_bytes(name)), b"", run).unwrap_err();
            assert_eq!(e, format!("{shown} names no program"));
        }
    }

    /// A RUN that isn't there isn't made, and one that is a file stays one.
    /// A relative one is said as it was given.
    #[test]
    fn no_folder_to_be_had() {
        // autorewritten
        alone("no_folder_to_be_had", &[""], |t| {
            std::env::set_current_dir(t).unwrap();
            fs::write("file", "x").unwrap();
            for (n, run, errno) in [(0, "none", 2), (1, "file", 20)] {
                let e = Program::copied(Path::new(NAME), b"x", Path::new(run)).unwrap_err();
                let why = Error::from_raw_os_error(errno);
                assert_eq!(e, format!("can't make {run}/program-{n}: {why}"));
            }
            assert_eq!(names(t), ["file"]);
            assert_eq!(fs::read("file").unwrap(), b"x");
        });
    }

    /// Nothing is left, on disk or open, of a copy whose file can't be made,
    /// nor of one that can't be written to its end.
    #[test]
    fn where_it_cant() {
        // autorewritten
        // The signal would kill it; ignored, the write fails.
        let small_files = "trap '' XFSZ; ulimit -f 1";
        alone("where_it_cant", &[small_files], |run| {
            for (n, base, errno) in [(0, &*"n".repeat(256), 36), (1, "sh", 27)] {
                let name = format!("/x/{base}");
                let e = Program::copied(Path::new(&name), &[7; 10_000], run).unwrap_err();
                let to = run.join(format!("program-{n}/{base}"));
                let (to, why) = (to.display(), Error::from_raw_os_error(errno));
                assert_eq!(e, format!("can't copy {name} to {to}: {why}"));
                assert_eq!(names(run), NOTHING);
                assert_eq!(open_in(run), NOTHING);
            }
        });
    }

    /// The copy stays until the last that has it goes, in whatever thread.
    #[test]
    fn the_last_clone() {
        // autorewritten
        let t = TempDir::new("bkob-program-clone");
        let p = Program::copied(Path::new(NAME), b"x", t.path()).unwrap();
        let _: &(dyn Send + Sync) = &p;
        let again = p.clone();
        let copy = p.start().to_path_buf();
        assert_eq!((again.name(), again.start()), (p.name(), p.start()));
        drop(p);
        assert_eq!(fs::read(&copy).unwrap(), b"x");
        std::thread::spawn(move || drop(again)).join().unwrap();
        assert_eq!(names(t.path()), NOTHING);
    }

    /// Only the copy and its folder are removed: what else is in the folder
    /// stays, and a copy that is gone already is no matter.
    #[test]
    fn what_goes_with_it() {
        // autorewritten
        let t = TempDir::new("bkob-program-drop");
        let copied = || Program::copied(Path::new(NAME), b"x", t.path()).unwrap();
        let p = copied();
        fs::remove_file(p.start()).unwrap();
        drop(p);
        assert_eq!(names(t.path()), NOTHING);

        let p = copied();
        let folder = p.start().parent().unwrap().to_path_buf();
        fs::write(folder.join("other"), "").unwrap();
        drop(p);
        assert_eq!(names(&folder), ["other"]);
    }

    /// One given by its path is started by it, to the byte, and never removed.
    #[test]
    fn by_its_path() {
        // autorewritten
        let t = TempDir::new("bkob-program-path");
        let link = t.path().join("link");
        fs::write(t.path().join("tool"), "x").unwrap();
        symlink("tool", &link).unwrap();
        let odd = [&b" /x "[..], b"/x//y/", b"sh", b"/x/\xff"].map(OsStr::from_bytes);
        for name in odd.into_iter().chain([link.as_os_str()]) {
            let path = PathBuf::from(name);
            let mut programs = vec![Program::from(path.as_path()), Program::from(&path)];
            programs.extend(name.to_str().map(Program::from));
            programs.push(Program::from(path));
            for p in programs {
                assert_eq!([p.name(), p.start()].map(Path::as_os_str), [name; 2]);
            }
        }
        assert_eq!(names(t.path()), ["link", "tool"]);
    }
}
