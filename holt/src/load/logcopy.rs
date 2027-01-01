//! `bko-holt log-copy ROOT DIR` (not in the usage: run by load's boot
//! stage, last before its tail): this restore's log, the regular files in
//! `RUN_DIR/log`, copied into DIR (`ROOT/var/log/bko-holt`) of the restored
//! system whose root is ROOT.  It runs on the rescue host, outside any
//! chroot, so the restored tree's symbolic links on the way to DIR are
//! followed as a chroot at ROOT would (`rewrite::resolve_in_target`): an
//! absolute `/var/log -> /persist/log` leads to ROOT/persist/log, a
//! relative one from its directory, and neither ever to the rescue
//! system's own files (ext-audit 003).  The directories missing on the way
//! are made, as `mkdir -p` would (under the umask); a link that leads
//! nowhere, or to what isn't a directory, is an error.
//!
//! ROOT itself is reached through the host's own resolution, and for
//! ostree (`ostree/deploy/STATEROOT`) and Ubuntu Core
//! (`run/mnt/data/system-data`) through restored directories: a ROOT with
//! a symbolic link anywhere on its way (`std::fs::canonicalize` differs) is
//! an error, so a stateroot that is a link to /etc never puts the log on
//! the rescue host.  The generic boot stage runs log-copy while the rescue
//! host's /dev, /proc, /sys and /run are bound onto ROOT's for the chroot:
//! a link that leads into one of those (`/var/log -> /run/log`) is the
//! host's, so nothing is copied there; it says so, and the log stays only
//! in `RUN_DIR/log` (exit status 0: on the restored system those are
//! filled at boot, so a copy there would be gone anyway).
//!
//! DIR itself is bko-holt's own: anything there but a directory (a link
//! included) is replaced by a new one, and it gets `RUN_DIR/log`'s mode
//! (0700), as `cp -a` gave it.  In it, each file of the log replaces
//! whatever has its name (a link, a FIFO, a directory, a file with other
//! hard links), so nothing is written through: a new file, with the log's
//! mode and times, as `cp -a` gave them.  DIR's other entries, and the
//! restored files anywhere else, are left as they are.  It prints where the
//! log went; the first failure is an error (exit status 1), but on `FreeBSD`
//! and `MidnightBSD` a warning (exit status 0: `not_copied`).

use super::RUN_DIR;
use super::rewrite::resolve_in_target;
use std::fs::{self, DirBuilder, Metadata, Permissions};
use std::io;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};

/// Where `log_dir` found DIR.
#[derive(Debug, PartialEq)]
enum Dir {
    /// The restored system's directory, there now.
    Made(PathBuf),
    /// A path in ROOT/dev, /proc, /sys or /run on the way: the rescue
    /// host's own while the boot stage binds them in; nothing made there.
    HostBind(PathBuf),
}

/// The top directories of ROOT that the generic boot stage binds the
/// rescue host's own onto for its chroot (`mount --rbind`).
pub(crate) const HOST_BINDS: [&str; 4] = ["dev", "proc", "sys", "run"];

/// Whether P (under ROOT) is in one of ROOT's `HOST_BINDS`, or is one.
fn in_host_bind(root: &Path, p: &Path) -> bool {
    HOST_BINDS.iter().any(|d| p.starts_with(root.join(d)))
}

/// Makes an I/O error at P the text that names it: "P: No such file ...".  (For
/// `copy` too.)
fn on(p: &Path) -> impl Fn(io::Error) -> String {
    move |e| format!("{}: {e}", p.display())
}

/// What is at P itself, a link not followed; None: nothing.  (For `copy` too.)
fn look(p: &Path) -> Result<Option<Metadata>, String> {
    match fs::symlink_metadata(p) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(on(p)(e)),
    }
}

/// Refuses a ROOT that isn't a directory, or has a link on its way.
fn check_root(root: &str) -> Result<(), String> {
    // autorewritten
    let top = Path::new(root);
    let leads_to = fs::canonicalize(top).map_err(on(top))?;
    if leads_to != top {
        return Err(format!(
            "{root}: a symbolic link on its way (it is {}): not the restored system's own directory",
            leads_to.display()
        ));
    }
    if !leads_to.is_dir() {
        return Err(format!("{root}: not a directory"));
    }
    Ok(())
}

/// The directory NEXT, on the way to DIR, as a chroot at ROOT would find it; made
/// if nothing is there.  The one that NEXT is in has been found so already.
fn enter(root: &str, next: PathBuf, dir: &str) -> Result<Dir, String> {
    // autorewritten
    let found = resolve_in_target(root, &next)?;
    let is_found = found.is_some();
    let at = found.unwrap_or(next);
    if in_host_bind(Path::new(root), &at) {
        return Ok(Dir::HostBind(at));
    }
    let wrong = match (is_found, fs::symlink_metadata(&at)) {
        (true, Ok(m)) if m.is_dir() => return Ok(Dir::Made(at)),
        (true, _) => "not a directory",
        // A link that leads nowhere, or through what isn't a directory.
        (false, Ok(_)) => "leads to no directory",
        (false, Err(_)) => {
            fs::create_dir(&at).map_err(on(&at))?;
            return Ok(Dir::Made(at));
        }
    };
    Err(format!(
        "{}: {wrong} in the restored system (on the way to {dir})",
        at.display()
    ))
}

/// The directory DIR (an absolute path under ROOT, without `.` or `..`)
/// as a chroot at ROOT would find it, each missing directory on the way
/// made; DIR itself made anew, with MODE, when it's anything but a
/// directory (and given MODE when it is one).  ROOT must be a directory
/// with no link on its way.
fn log_dir(root: &str, dir: &str, mode: u32) -> Result<Dir, String> {
    // autorewritten
    check_root(root)?;
    let not_under = || format!("{dir}: not under {root}");
    let rel = Path::new(dir).strip_prefix(root).map_err(|_| not_under())?;
    let names: Option<Vec<_>> = rel
        .components()
        .map(|part| match part {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect();
    let names = names.ok_or_else(|| format!("{dir}: not a plain path under {root}"))?;
    let (last, way) = names.split_last().ok_or_else(not_under)?;

    let mut at = PathBuf::from(root);
    for name in way {
        match enter(root, at.join(name), dir)? {
            Dir::Made(next) => at = next,
            bound @ Dir::HostBind(_) => return Ok(bound),
        }
    }
    at.push(last);
    if in_host_bind(Path::new(root), &at) {
        return Ok(Dir::HostBind(at));
    }
    let there = look(&at)?;
    if !there.as_ref().is_some_and(Metadata::is_dir) {
        if there.is_some() {
            fs::remove_file(&at).map_err(on(&at))?;
        }
        DirBuilder::new().mode(mode).create(&at).map_err(on(&at))?;
    }
    // For a new one too: the umask had its say in mkdir.
    fs::set_permissions(&at, Permissions::from_mode(mode)).map_err(on(&at))?;
    Ok(Dir::Made(at))
}

/// Each regular file in SRC (load's log directory) copied into DIR under
/// ROOT (`log_dir`, DIR with SRC's mode), replacing whatever has its name
/// there.  Ok with where DIR was found (nothing copied into a host bind).
fn copy(src: &Path, root: &str, dir: &str) -> Result<Dir, String> {
    // autorewritten
    let src_mode = mode_of(&fs::metadata(src).map_err(on(src))?);
    let found = log_dir(root, dir, src_mode)?;
    let Dir::Made(to) = &found else {
        return Ok(found);
    };
    let mut files: Vec<_> = fs::read_dir(src)
        .map_err(on(src))?
        .filter_map(Result::ok)
        .filter(|f| f.file_type().is_ok_and(|t| t.is_file()))
        .collect();
    files.sort_by_key(fs::DirEntry::file_name);
    for f in files {
        copy_file(&f.path(), &to.join(f.file_name()))?;
    }
    Ok(found)
}

/// The file FROM copied to TO, whatever is there: a new file, with FROM's mode
/// and times.  An error in the copying itself is said of TO.
fn copy_file(from: &Path, to: &Path) -> Result<(), String> {
    // autorewritten
    match look(to)? {
        Some(m) if m.is_dir() => fs::remove_dir_all(to).map_err(on(to))?,
        Some(_) => fs::remove_file(to).map_err(on(to))?,
        None => {}
    }
    let mut old = fs::File::open(from).map_err(on(from))?;
    let m = old.metadata().map_err(on(from))?;
    // O_EXCL: whatever got there since is refused, not written through.
    let mut new = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode_of(&m))
        .open(to)
        .map_err(on(to))?;
    io::copy(&mut old, &mut new).map_err(on(to))?;
    // The umask had its say in open.
    new.set_permissions(Permissions::from_mode(mode_of(&m)))
        .map_err(on(to))?;
    // Last, as writing sets the time.
    let times = fs::FileTimes::new()
        .set_accessed(m.accessed().map_err(on(to))?)
        .set_modified(m.modified().map_err(on(to))?);
    new.set_times(times).map_err(on(to))
}

/// The mode of M, without the kind of file.
fn mode_of(m: &Metadata) -> u32 {
    m.permissions().mode() & 0o7777
}

/// `bko-holt log-copy ROOT DIR`, with ARGS what follows the subcommand's name.
/// Gives back the exit status: 0 also when DIR leads into a host bind and
/// nothing is copied, 2 for wrong usage, `not_copied`'s for a failure.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    let [root, dir] = args else {
        eprintln!("usage: bko-holt log-copy ROOT DIR");
        return 2;
    };
    let src = format!("{RUN_DIR}/log");
    // DECISION(restore-log-on-system): the restore's log is left in the restored system's
    // /var/log/bko-holt. Alternative: leave no trace there. Default, not asked.
    match copy(Path::new(&src), root, dir) {
        Ok(Dir::Made(d)) => println!("log-copy: {src} into {}", d.display()),
        Ok(Dir::HostBind(p)) => println!(
            "log-copy: {dir} leads to {}, where the rescue host's own /dev, /proc, /sys or /run \
             is bound in for the chroot: nothing copied there \
             (the restored system fills those at boot); this restore's log stays in {src}",
            p.display()
        ),
        Err(e) => {
            let (said, code) = not_copied(&e, root, dir, &src, cfg!(target_os = "freebsd"));
            eprintln!("bko-holt log-copy: {said}");
            return code;
        }
    }
    0
}

/// What `main` says when E kept the log SRC out of ROOT's DIR, and its exit status.  FREEBSD
/// (`MidnightBSD` too): a warning, as all is restored by then, and a flag of the
/// source's (`schg` on /var/log) must not fail the restore.  The flag stays: it guards
/// that system's logs, and this one is only ours.  Elsewhere an error: a step after it
/// may need the copy (ostree.rs's label).
fn not_copied(e: &str, root: &str, dir: &str, src: &str, freebsd: bool) -> (String, u8) {
    // autorewritten
    if !freebsd {
        return (e.to_string(), 1);
    }
    // (The restored system's own path: load has unmounted ROOT when this is read.)
    let dir = dir.strip_prefix(root).unwrap_or(dir);
    let said = format!(
        "warning: this restore's log couldn't be copied whole to the restored system's {dir}: {e}. \
         The restore doesn't need it there. \
         What is there can be from an earlier restore, or a part of this one's. \
         To keep this log, copy {src} from the rescue system before you stop that"
    );
    (said, 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::TempDir;
    use std::fs::{self, Permissions};
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::process::Command;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    /// A temporary directory with a restored tree in `root`, load's log
    /// directory in `log`, and `out`, which nothing may touch.
    struct Place {
        root: String,
        log: PathBuf,
        out: PathBuf,
        _dir: TempDir,
    }

    /// Makes ENTRIES in TOP, with the directories on their way: "a/" is a directory,
    /// "a: text" a file, "a -> b" a link and "a|" a FIFO.
    fn make(top: &Path, entries: &[&str]) {
        for entry in entries {
            let name = entry.split([':', '|']).next().unwrap();
            let name = name.split(" -> ").next().unwrap();
            let at = top.join(name);
            fs::create_dir_all(at.parent().unwrap()).unwrap();
            if let Some((_, text)) = entry.split_once(": ") {
                fs::write(at, text).unwrap();
            } else if let Some((_, to)) = entry.split_once(" -> ") {
                symlink(to, at).unwrap();
            } else if entry.ends_with('|') {
                assert!(Command::new("mkfifo").arg(at).status().unwrap().success());
            } else {
                fs::create_dir_all(at).unwrap();
            }
        }
    }

    /// Everything in TOP, by name, as `make` takes it.
    fn list(top: &Path) -> Vec<String> {
        fn walk(dir: &Path, up: &str, all: &mut Vec<String>) {
            let mut names: Vec<_> = fs::read_dir(dir)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            names.sort();
            for name in names {
                let (at, name) = (dir.join(&name), format!("{up}{}", name.display()));
                let kind = fs::symlink_metadata(&at).unwrap().file_type();
                if kind.is_dir() {
                    all.push(format!("{name}/"));
                    walk(&at, &format!("{name}/"), all);
                } else if kind.is_symlink() {
                    all.push(format!(
                        "{name} -> {}",
                        fs::read_link(&at).unwrap().display()
                    ));
                } else if kind.is_file() {
                    all.push(format!("{name}: {}", fs::read_to_string(&at).unwrap()));
                } else {
                    all.push(format!("{name}|"));
                }
            }
        }
        let mut all = Vec::new();
        walk(top, "", &mut all);
        all
    }

    impl Place {
        /// With ENTRIES in the restored tree.
        fn new(entries: &[&str]) -> Self {
            let dir = TempDir::new("logcopy");
            make(
                dir.path(),
                &["root/", "log/load.log: the log\n", "out/kept: kept"],
            );
            // ROOT with no link on its way (Haiku's /tmp is one).
            let top = fs::canonicalize(dir.path()).unwrap();
            make(&top.join("root"), entries);
            Self {
                root: top.join("root").to_str().unwrap().into(),
                log: top.join("log"),
                out: top.join("out"),
                _dir: dir,
            }
        }

        fn at(&self, name: &str) -> PathBuf {
            Path::new(&self.root).join(name)
        }

        fn tree(&self) -> Vec<String> {
            list(Path::new(&self.root))
        }

        /// The path S, where a first R is the root and a first OUT is `out`.
        fn full(&self, s: &str) -> String {
            match s.strip_prefix("OUT") {
                Some(rest) => format!("{}{rest}", self.out.display()),
                None => s.replacen('R', &self.root, 1),
            }
        }

        /// What `copy` gives for the directory DIR.
        fn copy(&self, dir: &str) -> String {
            self.said(copy(&self.log, &self.root, &self.full(dir)))
        }

        /// "made P", "bound P" or the error, with R for the root.
        fn said(&self, got: Result<Dir, String>) -> String {
            let said = match got {
                Ok(Dir::Made(at)) => format!("made {}", at.display()),
                Ok(Dir::HostBind(at)) => format!("bound {}", at.display()),
                Err(e) => e,
            };
            said.replace(&self.root, "R")
        }

        #[track_caller]
        fn check_out(&self) {
            assert_eq!(list(&self.out), ["kept: kept"]);
        }
    }

    fn chmod(p: impl AsRef<Path>, mode: u32) {
        fs::set_permissions(p, Permissions::from_mode(mode)).unwrap();
    }

    fn mode(p: impl AsRef<Path>) -> u32 {
        fs::symlink_metadata(p).unwrap().mode() & 0o7777
    }

    /// A directory or file with another mode for as long as this lives, so that
    /// the temporary directory can go in the end.
    struct Shut(PathBuf);

    impl Shut {
        fn new(p: impl Into<PathBuf>, mode: u32) -> Self {
            let p = p.into();
            chmod(&p, mode);
            Self(p)
        }
    }

    impl Drop for Shut {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, Permissions::from_mode(0o755));
        }
    }

    /// Root is refused nothing: the tests of a refusal have nothing to see then.
    fn is_root() -> bool {
        crate::sys::euid() == 0
    }

    /// The text of the error EACCES.
    fn denied() -> String {
        let dir = TempDir::new("logcopy-denied");
        let _shut = Shut::new(dir.path(), 0o500);
        fs::create_dir(dir.path().join("x"))
            .unwrap_err()
            .to_string()
    }

    /// What is there and DIR; then what is said and what is there after it.
    const WHERE: &str = "
# Made, with what is missing on the way.
 => R/x
made R/x => x/
 => R/var/log/x
made R/var/log/x => var/, var/log/, var/log/x/
var/log/f: f => R//var/./log/x/
made R/var/log/x => var/, var/log/, var/log/f: f, var/log/x/

# There already: its entries stay.
var/x/f: f => R/var/x
made R/var/x => var/, var/x/, var/x/f: f

# Something else is there.
var/x: f => R/var/x
made R/var/x => var/, var/x/
var/x| => R/var/x
made R/var/x => var/, var/x/
var/x -> nowhere => R/var/x
made R/var/x => var/, var/x/
d/f: f, var/x -> ../d => R/var/x
made R/var/x => d/, d/f: f, var/, var/x/

# A link on the way is followed, and `..` of the root is the root.
persist/log/, var/log -> ../persist/log => R/var/log/x
made R/persist/log/x => persist/, persist/log/, persist/log/x/, var/, var/log -> ../persist/log
d/, var -> d => R/var/log/x
made R/d/log/x => d/, d/log/, d/log/x/, var -> d
d/, var -> ../../../d => R/var/x
made R/d/x => d/, d/x/, var -> ../../../d

# It leads to no directory.
persist/, var/log -> ../persist/log => R/var/log/x
R/var/log: leads to no directory in the restored system (on the way to R/var/log/x) => persist/, var/, var/log -> ../persist/log
f: f, log -> f/d => R/log/x
R/log: leads to no directory in the restored system (on the way to R/log/x) => f: f, log -> f/d
f: f, log -> f => R/log/x
R/f: not a directory in the restored system (on the way to R/log/x) => f: f, log -> f
var: f => R/var/log/x
R/var: not a directory in the restored system (on the way to R/var/log/x) => var: f
var| => R/var/x
R/var: not a directory in the restored system (on the way to R/var/x) => var|
log -> log => R/log/x
R/log: too many symlinks => log -> log

# The rescue host's own.
dev/ => R/dev/x
bound R/dev => dev/
proc/a/ => R/proc/a/x
bound R/proc => proc/, proc/a/
log -> sys/a, sys/a/ => R/log/x
bound R/sys/a => log -> sys/a, sys/, sys/a/
log -> run, run/ => R/log/x
bound R/run => log -> run, run/
log -> run/a, run/a: f => R/log/x
bound R/run/a => log -> run/a, run/, run/a: f
run/, var -> run => R/var/log/x
bound R/run => run/, var -> run
run/ => R/run
bound R/run => run/
d/, run -> d => R/run
bound R/run => d/, run -> d
 => R/run
bound R/run =>
 => R/run/log/x
bound R/run =>
log -> run/none, run/ => R/log/x
R/log: leads to no directory in the restored system (on the way to R/log/x) => log -> run/none, run/

# Not the rescue host's: one of those that is a link is what it leads to.
d/, run -> d => R/run/x
made R/d/x => d/, d/x/, run -> d
log -> runx, runx/ => R/log/x
made R/runx/x => log -> runx, runx/, runx/x/
a/run/ => R/a/run/x
made R/a/run/x => a/, a/run/, a/run/x/
d/, log -> run/../d, run/ => R/log/x
made R/d/x => d/, d/x/, log -> run/../d, run/

# Not a path below the root.
a/ => R
R: not under R => a/
a/ => R/
R/: not under R => a/
a/ => Rx/a/x
Rx/a/x: not under R => a/
a/ => R/../x
R/../x: not a plain path under R => a/
a/ => R/b/../x
R/b/../x: not a plain path under R => a/
a/ => R/b/c/..
R/b/c/..: not a plain path under R => a/
";

    #[test]
    fn where_the_directory_is() {
        let lines = WHERE
            .lines()
            .filter(|l| !l.is_empty() && !l.starts_with('#'));
        let halves: Vec<_> = lines
            .map(|l| {
                let (a, b) = l.split_once(" =>").unwrap();
                (a, b.trim_start())
            })
            .collect();
        for case in halves.chunks(2) {
            let [(before, dir), (said, after)] = case else {
                panic!("{case:?}");
            };
            let before: Vec<&str> = before.split(", ").filter(|e| !e.is_empty()).collect();
            let place = Place::new(&before);
            let got = log_dir(&place.root, &place.full(dir), 0o750);
            assert_eq!(place.said(got), *said, "{case:?}");
            assert_eq!(place.tree().join(", "), *after, "{case:?}");
            if let Some(at) = said.strip_prefix("made R/") {
                assert_eq!(mode(place.at(at)), 0o750, "{case:?}");
            }
            place.check_out();
        }
    }

    /// An absolute link is one from the restored system's root, also where the
    /// rescue system has a directory by that name.
    #[test]
    fn an_absolute_link_stays_in_the_tree() {
        let place = Place::new(&[]);
        let out = place.out.to_str().unwrap();
        let inside = out.trim_start_matches('/');
        make(Path::new(&place.root), &[&format!("var/log -> {out}")]);
        let nowhere =
            "R/var/log: leads to no directory in the restored system (on the way to R/var/log/x)";
        assert_eq!(place.copy("R/var/log/x"), nowhere);
        make(Path::new(&place.root), &[&format!("{inside}/")]);
        assert_eq!(place.copy("R/var/log/x"), format!("made R/{inside}/x"));
        assert_eq!(list(&place.at(inside)), ["x/", "x/load.log: the log\n"]);
        // Nor does DIR name what is outside.
        assert_eq!(place.copy("OUT/x"), format!("{out}/x: not under R"));
        place.check_out();
    }

    #[test]
    fn what_a_root_can_be() {
        let place = Place::new(&["f: f", "d/", "up -> d", "out -> ../out"]);
        let (r, out) = (&place.root, place.out.display());
        for root in [format!("{r}/"), format!("{r}/."), r.replacen('/', "//", 1)] {
            assert_eq!(
                log_dir(&root, &format!("{r}/d/x"), 0o700),
                Ok(Dir::Made(place.at("d/x"))),
                "{root}"
            );
            fs::remove_dir(place.at("d/x")).unwrap();
        }
        fs::create_dir(place.at("d/deep")).unwrap();
        let link = |to: String| {
            format!(
                ": a symbolic link on its way (it is {to}): not the restored system's own directory"
            )
        };
        let none = fs::metadata(place.at("none")).unwrap_err();
        for (root, why) in [
            ("f", ": not a directory".into()),
            ("none", format!(": {none}")),
            ("up", link(format!("{r}/d"))),
            ("up/deep", link(format!("{r}/d/deep"))),
            ("out", link(out.to_string())),
            ("d/../d", link(format!("{r}/d"))),
        ] {
            let root = format!("{r}/{root}");
            let got = log_dir(&root, &format!("{root}/var/x"), 0o700);
            assert_eq!(got, Err(format!("{root}{why}")));
        }
        // (The root is looked at before DIR.)
        assert_eq!(
            log_dir(&format!("{r}/f"), "x", 0o700),
            Err(format!("{r}/f: not a directory"))
        );
        assert_eq!(
            place.tree(),
            ["d/", "d/deep/", "f: f", "out -> ../out", "up -> d"]
        );
        place.check_out();
    }

    #[test]
    fn what_a_host_bind_is() {
        let is = |p: &str| in_host_bind(Path::new("/r/t"), Path::new(p));
        for d in ["dev", "proc", "sys", "run"] {
            assert!(
                is(&format!("/r/t/{d}")) && is(&format!("/r/t/{d}/a/b")),
                "{d}"
            );
            assert!(!is(&format!("/r/t/a/{d}")) && !is(&format!("/{d}")), "{d}");
            assert!(!is(&format!("/r/t/{d}x")) && !is(&format!("/r/{d}")), "{d}");
            assert!(
                in_host_bind(Path::new("/"), Path::new(&format!("/{d}/a"))),
                "{d}"
            );
        }
        for p in [
            "/r/t",
            "/r",
            "/",
            "",
            "run",
            "/r/t/var",
            "/r/t/../run",
            "/r/tx/run",
        ] {
            assert!(!is(p), "{p}");
        }
        assert_eq!(HOST_BINDS, ["dev", "proc", "sys", "run"]);
    }

    /// DIR has MODE whatever the umask, new or not; those on the way are as
    /// `mkdir` makes them.
    #[test]
    fn the_modes_of_directories() {
        for (before, new) in [
            (&[] as &[&str], true),
            (&["a/b/x/"], false),
            (&["a/b/x: f"], false),
        ] {
            for want in [0o700, 0o777, 0o1750, 0o500] {
                let place = Place::new(before);
                let _shut = Shut(place.at("a/b/x"));
                let got = log_dir(&place.root, &place.full("R/a/b/x"), want);
                assert_eq!(place.said(got), "made R/a/b/x");
                assert_eq!(mode(place.at("a/b/x")), want, "{before:?}");
                if new {
                    fs::create_dir(place.at("plain")).unwrap();
                    let plain = mode(place.at("plain"));
                    assert_eq!([mode(place.at("a")), mode(place.at("a/b"))], [plain; 2]);
                }
            }
        }
    }

    /// What can't be done, and what is there after it.
    #[test]
    fn a_directory_that_is_refused() {
        if is_root() {
            return;
        }
        let denied = denied();
        // What is there, the one that is shut and its mode, and the path of the error.
        let rows: &[(&[&str], &str, u32, &str)] = &[
            // Not made on the way, not made, not deleted.
            (&["a/"], "a", 0o500, "a/b"),
            (&["a/b/"], "a/b", 0o500, "a/b/x"),
            (&["a/b/x: f"], "a/b", 0o500, "a/b/x"),
            // Not looked at.
            (&["a/b/x/"], "a/b", 0o600, "a/b/x"),
            (&["a/b/x/"], "a", 0o600, "a/b"),
        ];
        for (before, name, mode, at) in rows {
            let place = Place::new(before);
            let tree = place.tree();
            let shut = Shut::new(place.at(name), *mode);
            let got = log_dir(&place.root, &place.full("R/a/b/x"), 0o700);
            assert_eq!(place.said(got), format!("R/{at}: {denied}"), "{before:?}");
            drop(shut);
            assert_eq!(place.tree(), tree);
        }
    }

    /// The regular files alone, each as it is, into a directory with the mode of
    /// theirs.
    #[test]
    fn the_files_and_their_modes_and_times() {
        let place = Place::new(&[]);
        make(
            &place.log,
            &[
                "dir/f: f",
                "link -> load.log",
                "pipe|",
                ".hidden: h",
                "a b: ",
                "z: z",
            ],
        );
        let large: Vec<u8> = (0..300_000_u32).map(|i| (i % 251) as u8).collect();
        fs::write(place.log.join("large"), &large).unwrap();
        // (Two that a usual umask would change, and two that can't be written to.)
        let files = [
            (".hidden", 0o666),
            ("a b", 0o4755),
            ("large", 0o400),
            ("load.log", 0o600),
            ("z", 0o444),
        ];
        let mut times = Vec::new();
        for (i, (name, mode)) in (1_u64..).zip(files) {
            let f = fs::File::options()
                .write(true)
                .open(place.log.join(name))
                .unwrap();
            let time = |secs: u64| UNIX_EPOCH + Duration::new(secs, 123_456_700);
            let new = fs::FileTimes::new().set_accessed(time(1_600_000_000 + i));
            f.set_times(new.set_modified(time(1_500_000_000 + i)))
                .unwrap();
            chmod(place.log.join(name), mode);
            // (As that file system keeps them.)
            times.push(times_of(&place.log.join(name)));
        }
        let _shut = Shut::new(&place.log, 0o777);
        assert_eq!(place.copy("R/var/log/x"), "made R/var/log/x");
        let to = place.at("var/log/x");
        assert_eq!(mode(&to), 0o777);
        // (Before they are read.)
        let got: Vec<_> = files
            .iter()
            .map(|(name, _)| times_of(&to.join(name)))
            .collect();
        assert_eq!(got, times);
        for (name, want) in files {
            assert_eq!(mode(to.join(name)), want, "{name}");
        }
        assert!(fs::read(to.join("large")).unwrap() == large);
        fs::remove_file(to.join("large")).unwrap();
        assert_eq!(
            list(&to),
            [".hidden: h", "a b: ", "load.log: the log\n", "z: z"]
        );
        // Again, over those that can't be written to, and into a directory with another mode.
        chmod(&to, 0o755);
        fs::write(place.log.join("load.log"), "2\n").unwrap();
        fs::remove_file(place.log.join("large")).unwrap();
        assert_eq!(place.copy("R/var/log/x"), "made R/var/log/x");
        assert_eq!(mode(&to), 0o777);
        assert_eq!(list(&to), [".hidden: h", "a b: ", "load.log: 2\n", "z: z"]);
    }

    fn times_of(p: &Path) -> [SystemTime; 2] {
        let m = fs::metadata(p).unwrap();
        [m.accessed().unwrap(), m.modified().unwrap()]
    }

    /// Whatever has a file's name goes, and nothing is written through it.
    #[test]
    fn what_is_in_a_files_place() {
        for there in [
            "load.log: a much longer text than the log's",
            "load.log|",
            "load.log/",
            "load.log/a/b: b",
            "load.log/out -> ../../../out",
            "load.log -> ../../out/kept",
            "load.log -> ../../out",
            "load.log -> ../../out/new",
            "load.log -> load.log",
        ] {
            let place = Place::new(&[&format!("x/{there}"), "x/older.log: older", "x/sub/f: f"]);
            assert_eq!(place.copy("R/x"), "made R/x", "{there}");
            let want = [
                "x/",
                "x/load.log: the log\n",
                "x/older.log: older",
                "x/sub/",
                "x/sub/f: f",
            ];
            assert_eq!(place.tree(), want, "{there}");
            place.check_out();
        }
        // A hard link to a file of the restored system.
        let place = Place::new(&["shadow: root:x", "x/"]);
        fs::hard_link(place.at("shadow"), place.at("x/load.log")).unwrap();
        assert_eq!(place.copy("R/x"), "made R/x");
        assert_eq!(
            place.tree(),
            ["shadow: root:x", "x/", "x/load.log: the log\n"]
        );
        // The directory itself is a link out.
        let place = Place::new(&["x -> ../out"]);
        assert_eq!(place.copy("R/x"), "made R/x");
        assert_eq!(place.tree(), ["x/", "x/load.log: the log\n"]);
        place.check_out();
    }

    #[test]
    fn nothing_is_copied_into_a_host_bind() {
        let place = Place::new(&["run/x/", "var/log -> ../run"]);
        let tree = place.tree();
        assert_eq!(place.copy("R/var/log/x"), "bound R/run");
        assert_eq!(place.copy("R/run/x"), "bound R/run");
        assert_eq!(place.tree(), tree);
    }

    /// A log directory that isn't one, or isn't there.
    #[test]
    fn a_log_that_isnt_there() {
        let place = Place::new(&[]);
        let none = place.log.join("none");
        let why = fs::metadata(&none).unwrap_err();
        // (It is looked at first: nothing is made, and nothing said of the root.)
        for root in [&place.root, "none"] {
            let got = copy(&none, root, &place.full("R/a/x"));
            assert_eq!(got, Err(format!("{}: {why}", none.display())));
        }
        assert_eq!(place.tree(), [""; 0]);
        // A file has a mode for the directory, and no more.
        let file = place.log.join("load.log");
        chmod(&file, 0o711);
        let why = fs::read_dir(&file).unwrap_err();
        let got = copy(&file, &place.root, &place.full("R/a/x"));
        assert_eq!(got, Err(format!("{}: {why}", file.display())));
        assert_eq!(place.tree(), ["a/", "a/x/"]);
        assert_eq!(mode(place.at("a/x")), 0o711);
        // An empty one is no error; nor is the error of `log_dir` lost.
        fs::remove_file(&file).unwrap();
        assert_eq!(place.copy("R/a/x"), "made R/a/x");
        assert_eq!(place.tree(), ["a/", "a/x/"]);
        assert_eq!(place.copy("R"), "R: not under R");
    }

    /// The first failure ends it: the files go by name, and each is replaced
    /// before the next is looked at.
    #[test]
    fn a_file_that_cant_be_copied() {
        if is_root() {
            return;
        }
        let denied = denied();
        const NAMES: [&str; 7] = ["a", "b", "c", "d", "e", "f", "load.log"];
        let setup = |more: &[&str]| {
            let place = Place::new(more);
            for name in NAMES.iter().rev() {
                fs::write(place.log.join(name), "new").unwrap();
                fs::write(place.at("x").join(name), "old").unwrap();
            }
            place
        };
        let after = |new: &[&str], gone: &str| -> Vec<String> {
            let text = |name: &&str| if new.contains(name) { "new" } else { "old" };
            let names = NAMES.iter().filter(|name| **name != gone);
            names
                .map(|name| format!("{name}: {}", text(name)))
                .collect()
        };
        // One that can't be read.
        let place = setup(&["x/"]);
        let _shut = Shut::new(place.log.join("d"), 0);
        let d = place.log.join("d");
        assert_eq!(place.copy("R/x"), format!("{}: {denied}", d.display()));
        assert_eq!(list(&place.at("x")), after(&["a", "b", "c"], "d"));

        // A directory in its place that can't be emptied.
        let place = setup(&["x/"]);
        fs::remove_file(place.at("x/c")).unwrap();
        make(&place.at("x"), &["c/deep/f: f"]);
        let shut = Shut::new(place.at("x/c/deep"), 0o500);
        assert_eq!(place.copy("R/x"), format!("R/x/c: {denied}"));
        drop(shut);
        let mut want = after(&["a", "b"], "c");
        want.splice(2..2, ["c/", "c/deep/", "c/deep/f: f"].map(String::from));
        assert_eq!(list(&place.at("x")), want);

        // The log's directory has a mode in which nothing can be made or deleted.
        let place = setup(&["x/"]);
        let shuts = (Shut::new(&place.log, 0o500), Shut(place.at("x")));
        assert_eq!(place.copy("R/x"), format!("R/x/a: {denied}"));
        assert_eq!(list(&place.at("x")), after(&[], ""));
        chmod(place.at("x"), 0o700);
        fs::remove_file(place.at("x/a")).unwrap();
        assert_eq!(place.copy("R/x"), format!("R/x/a: {denied}"));
        assert_eq!(list(&place.at("x")), after(&[], "a"));
        // Can't be listed.
        chmod(&place.log, 0o300);
        assert_eq!(
            place.copy("R/x"),
            format!("{}: {denied}", place.log.display())
        );
        assert_eq!(mode(place.at("x")), 0o300);
        // Listed, but nothing in it can be looked at, there or here.  (Elsewhere a file
        // that can't be looked at may not be known for one.)
        if cfg!(target_os = "linux") {
            chmod(&place.log, 0o600);
            assert_eq!(place.copy("R/x"), format!("R/x/a: {denied}"));
        }
        drop(shuts);
        assert_eq!(list(&place.at("x")), after(&[], "a"));
    }

    /// The process that the next test starts; in any other it does nothing.
    #[test]
    fn child() {
        if let Ok(count) = std::env::var("BKO_LOG_COPY_ARGS") {
            // (Never two: that would copy this machine's own log.)
            let args = vec![String::from("/"); count.len()];
            assert_ne!(args.len(), 2);
            std::process::exit(main(&args).into());
        }
    }

    #[test]
    fn wrong_usage() {
        let (_, module) = module_path!().split_once("::").unwrap();
        for count in ["", "1", "111"] {
            let ran = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", &format!("{module}::child"), "--nocapture"])
                .env("BKO_LOG_COPY_ARGS", count)
                .output()
                .unwrap();
            assert_eq!(ran.status.code(), Some(2), "{count}");
            let said = String::from_utf8(ran.stderr).unwrap();
            assert_eq!(said, "usage: bko-holt log-copy ROOT DIR\n", "{count}");
        }
    }

    /// A restored /var/log with the flag schg: on `FreeBSD` the restore goes on,
    /// with a warning on one line, which load shows (`Cmd::warns`).
    #[test]
    fn a_log_that_isnt_copied_fails_no_freebsd_restore() {
        let e = "/t/var/log/x: Operation not permitted (os error 1)";
        assert_eq!(
            not_copied(e, "/t", "/t/var/log/x", "/r/log", false),
            (e.into(), 1)
        );
        for (root, dir, shown) in [
            ("/t", "/t/var/log/x", "/var/log/x"),
            ("/t", "/u/var/log/x", "/u/var/log/x"),
            ("/t", "/t/t/x", "/t/x"),
        ] {
            let want = format!(
                "warning: this restore's log couldn't be copied whole to the restored system's {shown}: {e}. The restore doesn't need it there. What is there can be from an earlier restore, or a part of this one's. To keep this log, copy /r/log from the rescue system before you stop that"
            );
            assert_eq!(not_copied(e, root, dir, "/r/log", true), (want, 0));
        }
    }
}
