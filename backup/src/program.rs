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
    use super::*;
    use crate::tool;
    use std::time::Duration;

    const T: Duration = Duration::from_secs(20);

    fn sh(script: &str) -> Vec<String> {
        vec!["-c".into(), script.into()]
    }

    /// With nothing at its path, the copy is what starts, from a child too;
    /// its path is still there for it to find, it is named as itself, has no
    /// descriptor of ours, and the copy goes with it.
    #[test]
    fn the_copy_runs() {
        let shell = std::fs::read(tool::which("sh").unwrap()).unwrap();
        let t = bko_holt::testutil::TempDir::new("bkob-program");
        let tp = std::fs::canonicalize(t.path()).unwrap();
        let at = tp.join("installed/rustic-bko");
        let p = Program::copied(&at, &shell, &tp).unwrap();
        assert_eq!(p.name(), at);
        let copy = p.start().to_path_buf();
        assert_eq!(copy.file_name(), at.file_name());

        let ask = "readlink -f /proc/$$/exe; cat /proc/$$/comm; tr '\\0' '\\n' </proc/$$/cmdline | head -n 1; \
                   ls -l /proc/$$/fd | grep -c rustic-bko";
        let o = tool::run(&p, &sh(ask), T).unwrap();
        assert_eq!(
            o.stdout,
            format!("{}\nrustic-bko\n{}\n0\n", copy.display(), at.display()),
            "{o:?}"
        );
        // As bko-holt starts the archiver it is given.
        let by = format!("'{}' -c 'exit 7'; echo $?", copy.display());
        let o = tool::run(&tool::which("sh").unwrap().into(), &sh(&by), T).unwrap();
        assert_eq!(o.stdout, "7\n", "{o:?}");

        // Its folder goes with the last that has it.
        let again = p.clone();
        drop(p);
        assert!(tool::run(&again, &sh("exit 0"), T).unwrap().ok());
        drop(again);
        assert!(!copy.parent().unwrap().exists());
    }

    /// One that can't be started is named with its copy, which is what
    /// failed; one started by its path, by that alone.
    #[test]
    fn what_couldnt_start() {
        let t = bko_holt::testutil::TempDir::new("bkob-program-start");
        let at = Path::new("/usr/libexec/backotter/bko-holt");
        let p = Program::copied(at, b"#!/nonexistent/sh\n", t.path()).unwrap();
        let e = tool::run(&p, &[], T).unwrap_err();
        let copy = format!("(its checked copy, {})", p.start().display());
        assert!(
            e.contains(&copy) && e.contains("couldn't be started"),
            "{e}"
        );
        let e = tool::run(&"/nonexistent/bko-holt".into(), &[], T).unwrap_err();
        assert!(!e.contains("checked copy"), "{e}");
    }

    /// One that can't be written is an error, and nothing is left of it.
    #[test]
    fn where_it_cant() {
        let t = bko_holt::testutil::TempDir::new("bkob-program-bad");
        let e = Program::copied(Path::new("/x/sh"), b"", &t.path().join("none")).unwrap_err();
        assert!(e.contains("can't make"), "{e}");
        assert!(Program::copied(Path::new("/"), b"", t.path()).is_err());
        assert_eq!(std::fs::read_dir(t.path()).unwrap().count(), 0);
    }
}
