//! The target tree: the checks before the first write, and the one way in
//! to it (`parent`), which can't leave it.

use crate::entry::{RelPath, show};
use crate::report::Refusal;
use crate::sys;
use std::fs::File;
use std::io::{self, Read as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// Where `bko-holt load --through mount` puts the tree.
pub const DEFAULT: &str = "/mnt/bko-target";

/// Directories the emptiness check looks into.  A new tree has a few; one
/// with more isn't new.
const DIRS_MAX: usize = 10_000;

/// Not real file systems: what is written there changes the running system
/// or goes nowhere.
const PSEUDO: [&str; 25] = [
    "autofs",
    "binder",
    "binfmt_misc",
    "bpf",
    "cgroup",
    "cgroup2",
    "configfs",
    "debugfs",
    "devpts",
    "devtmpfs",
    "efivarfs",
    "functionfs",
    "fusectl",
    "hugetlbfs",
    "mqueue",
    "nfsd",
    "nsfs",
    "proc",
    "pstore",
    "rpc_pipefs",
    "securityfs",
    "selinuxfs",
    "smackfs",
    "sysfs",
    "tracefs",
];

/// A file system mounted at or below the target.
#[derive(Debug)]
pub struct Mount {
    /// Below the target; the root for the target itself.
    pub at: RelPath,
    /// `major:minor`.  Two with the same are one file system, mounted twice.
    pub dev: Vec<u8>,
    /// Which directory of the file system it shows: `/`, or a btrfs subvolume's path.
    pub root: Vec<u8>,
    pub fstype: String,
    /// Opened before anything is written: `sys::sync_fs` on it then gives
    /// every write error of the run.
    pub dir: File,
    /// It keeps no owner and no mode, and times to two seconds.
    pub fat: bool,
    /// Its limits are on the report: once is enough.
    pub noted: bool,
}

/// The tree a restore writes to, held open.
#[derive(Debug)]
pub struct Target {
    pub path: PathBuf,
    root: Rc<File>,
    /// Never empty: the target itself is one.
    pub mounts: Vec<Mount>,
    /// The directory `parent` opened last, by its path.
    last: Option<(Vec<u8>, Rc<File>)>,
}

fn refuse(text: impl Into<String>) -> Refusal {
    Refusal::new("target", text)
}

impl Target {
    /// PATH, once it's proved to be a mounted, empty tree that nothing runs
    /// from.  MEDIA must not be below it.
    ///
    /// # Errors
    ///
    /// docs/design/mondo-unpack.md, "Refusals".
    pub fn open(path: &Path, media: &[PathBuf]) -> Result<Self, Refusal> {
        if !sys::is_root() {
            return Err(Refusal::new(
                "not_root",
                "only root can restore owners and modes",
            ));
        }
        Self::open_as_root(path, media).map_err(refuse)
    }

    /// The rest of `open`; the error is the text of its refusal.
    fn open_as_root(path: &Path, media: &[PathBuf]) -> Result<Self, String> {
        // autorewritten
        let shown = show(path.as_os_str().as_bytes());
        let fail = |e: io::Error| format!("the target {shown}: {e}");
        let path = path.canonicalize().map_err(fail)?;
        let top = path.as_os_str().as_bytes();
        if top == b"/" {
            return Err("the target is the running system's own root".into());
        }
        let table = std::fs::read("/proc/self/mountinfo")
            .map_err(|e| format!("/proc/self/mountinfo: {e}; is /proc mounted?"))?;
        let table = parse_mounts(&table);

        let medium_inside = media
            .iter()
            .map(|m| m.canonicalize().unwrap_or_else(|_| m.clone()))
            .find(|m| m.starts_with(&path));
        if let Some(medium) = medium_inside {
            let medium = show(medium.as_os_str().as_bytes());
            return Err(format!("the medium {medium} is inside the target {shown}"));
        }
        check_mounts(&table, top)?;
        if let Some(what) = in_use(&path) {
            return Err(format!("{what} is in the target {shown}"));
        }

        let root = File::open(&path).map_err(fail)?;
        let mounts = open_mounts(&root, &table, top)?;
        let target = Self {
            path,
            root: Rc::new(root),
            mounts,
            last: None,
        };
        target.check_empty()?;
        Ok(target)
    }

    /// Only directories, `lost+found` and mount points: what making and
    /// mounting the file systems leaves.
    fn check_empty(&self) -> Result<(), String> {
        // autorewritten
        let mut todo = vec![RelPath::default()];
        let mut seen = 0;
        while let Some(dir) = todo.pop() {
            seen += 1;
            if seen > DIRS_MAX {
                return Err("the target isn't empty: it is full of directories".into());
            }
            todo.extend(self.only_dirs(&dir)?);
        }
        Ok(())
    }

    /// What is in the directory AT, which must be directories only.  Not even
    /// `lost+found` may hold a file: that is e2fsck's, from an old file system.
    fn only_dirs(&self, at: &RelPath) -> Result<Vec<RelPath>, String> {
        // autorewritten
        let fail = |e: io::Error| format!("{}: {e}", at.show());
        let dir = sys::open_dir_beneath(&self.root, at.bytes()).map_err(fail)?;
        // By its number: nothing on the way is looked up again.
        let list = std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()));
        let mut dirs = Vec::new();
        for entry in list.map_err(fail)? {
            let entry = entry.map_err(fail)?;
            let path = [at.bytes(), b"/", entry.file_name().as_bytes()].concat();
            let path = RelPath::clean(&path)?;
            if !entry.file_type().map_err(fail)?.is_dir() {
                return Err(format!("the target isn't empty: it has {}", path.show()));
            }
            dirs.push(path);
        }
        Ok(dirs)
    }
}

impl Target {
    pub fn root(&self) -> &Rc<File> {
        &self.root
    }

    /// The directory PATH is in, and its name there (empty for the root).
    /// The last directory is kept open, since a set's files come in runs.
    ///
    /// # Errors
    ///
    /// A directory on the way is missing or is a symbolic link.
    pub fn parent<'p>(&mut self, path: &'p RelPath) -> io::Result<(Rc<File>, &'p [u8])> {
        // autorewritten
        let (parent, name) = path.split().unwrap_or_default();
        if parent.is_empty() {
            return Ok((self.root.clone(), name));
        }
        if let Some((kept, dir)) = &self.last
            && kept == parent
        {
            return Ok((dir.clone(), name));
        }
        let dir = Rc::new(sys::open_dir_beneath(&self.root, parent)?);
        self.last = Some((parent.to_vec(), dir.clone()));
        Ok((dir, name))
    }

    /// Forgets the kept directory: after one has been removed or replaced.
    pub fn forget(&mut self) {
        self.last = None;
    }

    /// The index in `mounts` of the file system PATH is on: of those above
    /// it, the deepest.
    pub fn mount_of(&self, path: &RelPath) -> usize {
        let at = |i: usize| self.mounts[i].at.bytes();
        (0..self.mounts.len())
            .filter(|&i| below(at(i), path.bytes()).is_some())
            .max_by_key(|&i| at(i).len())
            .unwrap_or(0)
    }

    /// Whether something is mounted at PATH itself.
    pub fn is_mount(&self, path: &RelPath) -> bool {
        self.mounts.iter().any(|m| m.at == *path)
    }

    /// A regular file of the restored system, at most MAX bytes; `None`
    /// where there is none.
    ///
    /// # Errors
    ///
    /// It's too long, or the read failed.
    pub fn read(&mut self, path: &RelPath, max: u64) -> io::Result<Option<Vec<u8>>> {
        // autorewritten
        let opened = self
            .parent(path)
            .and_then(|(dir, name)| sys::open_read(&dir, name));
        let file = match opened {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            opened => opened?,
        };
        let mut data = Vec::new();
        // One byte more than allowed tells a file that is too long.
        file.take(max.saturating_add(1)).read_to_end(&mut data)?;
        if data.len() as u64 > max {
            return Err(io::Error::other(format!("over {max} bytes long")));
        }
        Ok(Some(data))
    }

    /// Everything written to disk, on each of the file systems.
    ///
    /// # Errors
    ///
    /// Each one that failed.
    pub fn sync(&self) -> Result<(), Vec<String>> {
        // autorewritten
        let mut failed = Vec::new();
        for m in &self.mounts {
            if let Err(e) = sys::sync_fs(&m.dir) {
                failed.push(format!("the file system at {}: {e}", m.at.show()));
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(failed)
        }
    }
}

/// PATH's part below BASE, both without a trailing slash; empty where they
/// are the same.
pub(crate) fn below<'a>(base: &[u8], path: &'a [u8]) -> Option<&'a [u8]> {
    if matches!(base, b"" | b"/") {
        return Some(path.strip_prefix(b"/").unwrap_or(path));
    }
    match path.strip_prefix(base)? {
        [] => Some(&[]),
        [b'/', rest @ ..] => Some(rest),
        _ => None, // `/mnt/tx` isn't below `/mnt/t`
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    /// The mount's own number, which `/proc/self/fdinfo` has too.
    id: u64,
    /// `major:minor`, one for the whole file system: `st_dev` differs from
    /// one btrfs subvolume to the next.
    dev: Vec<u8>,
    root: Vec<u8>,
    at: Vec<u8>,
    read_only: bool,
    fstype: String,
}

/// `/proc/self/mountinfo`, in its order: of two mounts at one place the
/// later one is on top.
fn parse_mounts(table: &[u8]) -> Vec<Row> {
    table.split(|&b| b == b'\n').filter_map(parse_row).collect()
}

/// `ID PARENT DEV ROOT AT OPTIONS [TAG...] - FSTYPE SOURCE SUPER_OPTIONS`;
/// `None` for a line that isn't so.
fn parse_row(line: &[u8]) -> Option<Row> {
    // autorewritten
    let mut fields = line.split(|&b| b == b' ');
    let id = std::str::from_utf8(fields.next()?).ok()?.parse().ok()?;
    let _parent = fields.next()?;
    let dev = fields.next()?.to_vec();
    let root = unescape(fields.next()?);
    let at = unescape(fields.next()?);
    let options = fields.next()?;
    fields.find(|&f| f == b"-")?;
    let fstype = String::from_utf8_lossy(fields.next()?).into_owned();
    let _source = fields.next();
    let super_options = fields.next().unwrap_or_default();

    // The mount can be read-only, or the whole file system.
    let has_ro = |options: &[u8]| options.split(|&b| b == b',').any(|o| o == b"ro");
    Some(Row {
        id,
        dev,
        root,
        at,
        read_only: has_ro(options) || has_ro(super_options),
        fstype,
    })
}

/// The kernel writes a blank, tab, newline or backslash as `\ooo`.
fn unescape(s: &[u8]) -> Vec<u8> {
    // autorewritten
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s;
    loop {
        let (byte, tail) = match rest {
            [] => return out,
            [
                b'\\',
                x @ b'0'..=b'3',
                y @ b'0'..=b'7',
                z @ b'0'..=b'7',
                tail @ ..,
            ] => ((x - b'0') * 64 + (y - b'0') * 8 + (z - b'0'), tail),
            [byte, tail @ ..] => (*byte, tail),
        };
        out.push(byte);
        rest = tail;
    }
}

/// Whether TABLE has a mount at TOP, and at and below it only file systems
/// that are the target's own and can be written to.
fn check_mounts(table: &[Row], top: &[u8]) -> Result<(), String> {
    // autorewritten
    if !table.iter().any(|r| r.at == top) {
        return Err(format!(
            "nothing is mounted at {}: `bko-holt load --through mount` makes the target",
            show(top)
        ));
    }
    let outside = |r: &Row| below(top, &r.at).is_none();
    // Also a mount another one hides: none of them belongs there.
    for r in table {
        let Some(rel) = below(top, &r.at) else {
            continue;
        };
        let at = show(&r.at);
        if PSEUDO.contains(&r.fstype.as_str()) {
            return Err(format!(
                "{} is mounted at {at}, inside the target",
                r.fstype
            ));
        }
        if r.read_only {
            return Err(format!("{at} is mounted read-only"));
        }
        // What the running system has mounted is its own, and so is a
        // medium: what is written here would be written there.  Only the
        // target itself may be mounted elsewhere too.
        if !rel.is_empty()
            && let Some(other) = table.iter().find(|o| o.dev == r.dev && outside(o))
        {
            return Err(format!(
                "the file system mounted at {at}, inside the target, is also mounted at {}, \
                 outside it",
                show(&other.at)
            ));
        }
    }
    Ok(())
}

/// The number of the mount F is on.
fn mount_id(f: &File) -> io::Result<u64> {
    let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", f.as_raw_fd()))?;
    info.lines()
        .find_map(|l| l.strip_prefix("mnt_id:")?.trim().parse().ok())
        .ok_or_else(|| io::Error::other("/proc doesn't say which mount it is"))
}

/// The mounts of TABLE at or below TOP, which is open as ROOT.
fn open_mounts(root: &File, table: &[Row], top: &[u8]) -> Result<Vec<Mount>, String> {
    // autorewritten
    let mut mounts: Vec<Mount> = Vec::new();
    for r in table {
        let at = match below(top, &r.at) {
            None => continue,
            Some(b"") => RelPath::default(),
            Some(rel) => RelPath::clean(rel)?,
        };
        // Of two at one place, opening it gave the top one.
        if !mounts.iter().any(|m| m.at == at) {
            mounts.push(open_mount(root, table, &r.at, at)?);
        }
    }
    Ok(mounts)
}

/// The mount TABLE has at PATH, which is AT below ROOT.
fn open_mount(root: &File, table: &[Row], path: &[u8], at: RelPath) -> Result<Mount, String> {
    // autorewritten
    let shown = show(path);
    let fail = |e: io::Error| format!("the mount at {shown}: {e}");
    // The table says what is mounted by path, and a path can lead
    // elsewhere: to a mount over a directory above it.  There the rest of
    // the path is missing, or is a directory of that mount.
    let hidden = || {
        format!(
            "the file system mounted at {shown} is hidden by another mount: unmount one of them"
        )
    };
    let dir = sys::open_dir_beneath(root, at.bytes()).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => hidden(),
        _ => fail(e),
    })?;
    let dir = sys::reopen_dir(&dir).map_err(fail)?;
    let id = mount_id(&dir).map_err(fail)?;
    let row = table
        .iter()
        .find(|r| r.id == id && r.at == path)
        .ok_or_else(hidden)?;
    let kind = sys::fs_type(&dir).map_err(fail)?;
    Ok(Mount {
        at,
        dev: row.dev.clone(),
        root: row.root.clone(),
        fstype: row.fstype.clone(),
        dir,
        fat: matches!(kind, sys::MSDOS_SUPER_MAGIC | sys::EXFAT_SUPER_MAGIC),
        noted: false,
    })
}

/// A process whose root or program is below PATH.  Those that can't be
/// looked at (in a user namespace) aren't in it.
fn in_use(path: &Path) -> Option<String> {
    // autorewritten
    for process in std::fs::read_dir("/proc").ok()?.flatten() {
        let pid = process.file_name();
        if !pid.as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        for (link, what) in [("root", "the root"), ("exe", "the program")] {
            let leads_to = std::fs::read_link(process.path().join(link));
            if leads_to.is_ok_and(|to| to.starts_with(path)) {
                return Some(format!("{what} of process {}", pid.display()));
            }
        }
    }
    None
}

#[cfg(test)]
pub(crate) mod testing {
    //! What the target side's tests stand on: a directory of their own, and
    //! root in a user namespace.

    use super::{Mount, RelPath, Target};
    use std::fs::File;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::rc::Rc;

    /// Set for the copy of a test that `as_root` runs: the directory to use.
    const INSIDE: &str = "BKO_MONDO_TEST_INSIDE";

    fn given_dir() -> Option<PathBuf> {
        std::env::var_os(INSIDE).map(PathBuf::from)
    }

    /// A directory that goes when the test ends.  The copy of a test that
    /// has mounts of its own never deletes: it uses the first one's
    /// directory, and that one doesn't see the mounts.
    pub(crate) struct Tmp(pub(crate) PathBuf);

    impl Tmp {
        pub(crate) fn new(name: &str) -> Self {
            if let Some(dir) = given_dir() {
                return Self(dir);
            }
            let name = format!("bko-mondo-{name}-{}", std::process::id());
            let dir = std::env::temp_dir().join(name);
            std::fs::create_dir(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            if given_dir().is_none() {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
    }

    pub(crate) fn rel(p: &str) -> RelPath {
        RelPath::clean(p.as_bytes()).unwrap()
    }

    /// The directory for the copy of the caller that runs as root with
    /// mounts of its own.  To the first one this runs that copy, passes its
    /// failure on and gives nothing.  TEST is the test's whole name.
    ///
    /// Without root, a user namespace gives it: foreign owners, ACLs and
    /// capabilities work there, device nodes and `trusted.*` don't.
    pub(crate) fn as_root(test: &str) -> Option<Tmp> {
        // autorewritten
        if let Some(dir) = given_dir() {
            return Some(Tmp(dir));
        }
        let ns: &[&str] = if crate::sys::is_root() {
            &["-m"]
        } else {
            &["-Urm", "--map-auto"]
        };
        let unshare = || {
            let mut command = Command::new("unshare");
            command.args(ns);
            command
        };
        let probe = unshare().arg("true").stderr(Stdio::null()).status();
        if !probe.is_ok_and(|s| s.success()) {
            eprintln!("skipped: `unshare {}` doesn't work here", ns.join(" "));
            return None;
        }
        let tmp = Tmp::new(&test.replace("::", "-"));
        let copy = unshare()
            .arg(std::env::current_exe().unwrap())
            .args([test, "--exact", "--nocapture", "--test-threads=1"])
            .env(INSIDE, &tmp.0)
            .output()
            .unwrap();
        let out = String::from_utf8_lossy(&copy.stdout);
        let err = String::from_utf8_lossy(&copy.stderr);
        // A name that no test has would succeed too.
        let passed = copy.status.success() && out.contains("1 passed");
        assert!(passed, "{out}{err}");
        None
    }

    /// Runs a program that has to work.
    pub(crate) fn run(prog: &str, args: &[&str]) -> String {
        let out = Command::new(prog).args(args).output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{prog} {args:?}: {err}");
        String::from_utf8(out.stdout).unwrap()
    }

    pub(crate) fn mount_tmpfs(at: &Path, options: &str) {
        std::fs::create_dir_all(at).unwrap();
        let at = at.to_str().unwrap();
        run("mount", &["-t", "tmpfs", "-o", options, "tmpfs", at]);
    }

    /// An empty target on a tmpfs, for the inside of `as_root`.
    pub(crate) fn target(t: &Tmp) -> Target {
        let top = t.0.join("t");
        mount_tmpfs(&top, "size=16m,mode=755");
        Target::open(&top, &[]).unwrap()
    }

    /// DIR as a target of one file system, with no look at what is there: it
    /// takes no root and no mount.
    pub(crate) fn unchecked(dir: &Path) -> Target {
        Target {
            path: dir.into(),
            root: Rc::new(File::open(dir).unwrap()),
            mounts: vec![mount("/")],
            last: None,
        }
    }

    /// A mount for `Target::mounts`.  `/proc` stands in for its directory:
    /// syncing a real disk can be slow.
    pub(crate) fn mount(at: &str) -> Mount {
        // autorewritten
        Mount {
            at: rel(at),
            dev: b"8:1".to_vec(),
            root: b"/".to_vec(),
            fstype: "ext4".into(),
            dir: File::open("/proc").unwrap(),
            fat: false,
            noted: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{Tmp, as_root, mount, mount_tmpfs, rel, run, unchecked};
    use super::*;
    use std::ffi::OsStr;
    use std::fs::{
        create_dir, create_dir_all, read_dir, read_link, remove_dir, remove_file, write,
    };
    use std::os::unix::fs::symlink;
    use std::process::{Child, Command};
    use std::time::{Duration, Instant};

    // Opening.

    #[test]
    fn without_root_nothing_is_looked_at() {
        if sys::is_root() {
            eprintln!("skipped: this is root");
            return;
        }
        let e = Target::open(Path::new("/no/such"), &[]).unwrap_err();
        let want = Refusal::new("not_root", "only root can restore owners and modes");
        assert_eq!(e, want);
    }

    /// Why TOP is refused.
    fn why(top: &Path, media: &[PathBuf]) -> String {
        let e = Target::open(top, media).unwrap_err();
        assert_eq!(e.code, "target");
        e.text
    }

    fn bind(from: &Path, to: &Path) {
        let [from, to] = [from, to].map(|p| p.to_str().unwrap());
        run("mount", &["--bind", from, to]);
    }

    fn umount(at: &Path) {
        run("umount", &[at.to_str().unwrap()]);
    }

    #[test]
    fn an_opened_target_knows_its_mounts() {
        // autorewritten
        let Some(t) = as_root("target::tests::an_opened_target_knows_its_mounts") else {
            return;
        };
        let top = testing::target(&t).path;
        let [sub, boot] = ["sub", "boot"].map(|name| top.join(name));
        create_dir(&sub).unwrap();
        create_dir(&boot).unwrap();
        // Of two at one place the upper one counts.
        run("mount", &["-t", "ramfs", "ramfs", boot.to_str().unwrap()]);
        bind(&sub, &boot);
        mount_tmpfs(&top.join("home"), "size=4m");
        symlink("t", t.0.join("link")).unwrap();

        let target = Target::open(&t.0.join("link"), &[]).unwrap();
        assert_eq!(target.path, t.0.canonicalize().unwrap().join("t"));
        let own = &target.mounts[0].dev;
        let known: Vec<_> = target
            .mounts
            .iter()
            .map(|m| (m.at.show(), &m.root[..], &m.fstype[..], m.dev == *own))
            .collect();
        let want = [
            ("/".into(), &b"/"[..], "tmpfs", true),
            ("/boot".into(), b"/sub", "tmpfs", true),
            ("/home".into(), b"/", "tmpfs", false),
        ];
        assert_eq!(known, want);
        assert!(target.mounts.iter().all(|m| !m.fat && !m.noted));
        // Opened to be synced, which an `O_PATH` descriptor can't be.
        target.sync().unwrap();
    }

    #[test]
    fn the_refusals_on_real_mounts() {
        // autorewritten
        let Some(t) = as_root("target::tests::the_refusals_on_real_mounts") else {
            return;
        };
        let dir = t.0.canonicalize().unwrap();
        let [top, link, other] = ["t", "link", "other"].map(|name| dir.join(name));
        let own_root = "the target is the running system's own root";
        assert_eq!(why(Path::new("/proc/.."), &[]), own_root);
        // The target is named as it was given.
        symlink("t", &link).unwrap();
        let shown = link.display();
        let missing = format!("the target {shown}: No such file or directory (os error 2)");
        assert_eq!(why(&link, &[]), missing);
        create_dir(&top).unwrap();
        assert!(why(&link, &[]).starts_with("nothing is mounted at "));

        // The first medium inside, whether it's there or not, by its real place.
        for (medium, real) in [("t", "t"), ("t/no", "t/no"), ("link", "t")] {
            let media = [dir.clone(), dir.join(medium), top.join("last")];
            let real = dir.join(real);
            let want = format!("the medium {} is inside the target {shown}", real.display());
            assert_eq!(why(&link, &media), want);
        }
        mount_tmpfs(&top, "size=4m");
        Target::open(&top, &[dir.clone(), dir.join("tx")]).unwrap();

        let boot = top.join("boot");
        mount_tmpfs(&boot, "size=4m");
        write(boot.join("f"), "").unwrap();
        assert_eq!(why(&top, &[]), "the target isn't empty: it has /boot/f");
        run("mount", &["-o", "remount,ro", boot.to_str().unwrap()]);
        let read_only = format!("{} is mounted read-only", boot.display());
        assert_eq!(why(&top, &[]), read_only);
        umount(&boot);

        // Only a directory of another file system, but its own all the same.
        mount_tmpfs(&other, "size=4m");
        create_dir(other.join("empty")).unwrap();
        bind(&other.join("empty"), &boot);
        let shared = format!("is also mounted at {}, outside it", other.display());
        assert!(why(&top, &[]).ends_with(&shared));
        umount(&boot);
        Target::open(&top, &[]).unwrap();
    }

    #[test]
    fn an_empty_target_has_directories_only() {
        // autorewritten
        let t = Tmp::new("target-empty");
        create_dir_all(t.0.join("boot/efi")).unwrap();
        create_dir(t.0.join("lost+found")).unwrap();
        let target = unchecked(&t.0);
        target.check_empty().unwrap();
        for file in ["f", "boot/efi/f", "lost+found/#12"] {
            let place = t.0.join(file);
            let want = format!("the target isn't empty: it has /{file}");
            write(&place, "").unwrap();
            assert_eq!(target.check_empty().unwrap_err(), want);
            remove_file(&place).unwrap();
            // To a directory, but not one.
            symlink("/", &place).unwrap();
            assert_eq!(target.check_empty().unwrap_err(), want);
            remove_file(&place).unwrap();
        }
    }

    #[test]
    fn the_directory_listed_last_is_looked_into_first_and_to_its_end() {
        // autorewritten
        let t = Tmp::new("target-order");
        create_dir(t.0.join("a")).unwrap();
        create_dir(t.0.join("b")).unwrap();
        let listed = read_dir(&t.0).unwrap().map(|entry| entry.unwrap().path());
        let [first, last] = &listed.collect::<Vec<_>>()[..] else {
            panic!("not two directories");
        };
        write(first.join("f"), "").unwrap();
        create_dir(last.join("sub")).unwrap();
        write(last.join("sub/f"), "").unwrap();
        let place = last.strip_prefix(&t.0).unwrap().display();
        let want = format!("the target isn't empty: it has /{place}/sub/f");
        assert_eq!(unchecked(&t.0).check_empty().unwrap_err(), want);
    }

    #[test]
    fn a_target_full_of_directories_is_not_empty() {
        // autorewritten
        // As root for the tmpfs: a disk takes seconds for so many.
        let Some(t) = as_root("target::tests::a_target_full_of_directories_is_not_empty") else {
            return;
        };
        let target = testing::target(&t);
        // The target itself is one of them.
        for n in 1..DIRS_MAX {
            create_dir(target.path.join(n.to_string())).unwrap();
        }
        target.check_empty().unwrap();
        create_dir(target.path.join("one more")).unwrap();
        let want = "the target isn't empty: it is full of directories";
        assert_eq!(target.check_empty().unwrap_err(), want);
    }

    // The ways in.

    #[test]
    fn parent_gives_the_directory_and_the_name() {
        // autorewritten
        let t = Tmp::new("target-parent");
        create_dir_all(t.0.join("a/b")).unwrap();
        create_dir(t.0.join("c")).unwrap();
        let top = t.0.canonicalize().unwrap();
        let mut target = unchecked(&t.0);
        // None is in the directory that is kept from the one before.
        for (path, parent, name) in [
            ("/", "", ""),
            ("a", "", "a"),
            ("a/f", "a", "f"),
            ("a/b/f", "a/b", "f"),
            ("a/x", "a", "x"),
            ("c/f", "c", "f"),
        ] {
            let path = rel(path);
            let (dir, got) = target.parent(&path).unwrap();
            let place = read_link(format!("/proc/self/fd/{}", dir.as_raw_fd())).unwrap();
            assert_eq!(place, top.join(parent));
            assert_eq!(got, name.as_bytes());
            assert_eq!(Rc::ptr_eq(&dir, target.root()), parent.is_empty());
        }
    }

    #[test]
    fn parent_keeps_the_last_directory_until_told_to_forget_it() {
        // autorewritten
        let t = Tmp::new("target-kept");
        create_dir(t.0.join("a")).unwrap();
        let mut target = unchecked(&t.0);
        let mut dir_of = |path: &str| target.parent(&rel(path)).map(|(dir, _)| dir);
        let kept = dir_of("a/f").unwrap();
        remove_dir(t.0.join("a")).unwrap();
        // Neither the root nor one that can't be opened takes its place.
        dir_of("/").unwrap();
        dir_of("f").unwrap();
        dir_of("no/f").unwrap_err();
        assert!(Rc::ptr_eq(&dir_of("a/f").unwrap(), &kept));
        target.forget();
        let gone = target.parent(&rel("a/f")).unwrap_err();
        assert_eq!(gone.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn a_path_is_on_the_deepest_mount_above_it() {
        // autorewritten
        let mut target = unchecked(Path::new("/proc"));
        let more = ["boot/efi", "boot", "home", "home"].map(mount);
        target.mounts.extend(more);
        for (path, index, is_mount) in [
            ("/", 0, true),
            ("etc/fstab", 0, false),
            ("bootx", 0, false),
            ("boot", 2, true),
            ("boot/vmlinuz", 2, false),
            ("boot/efi", 1, true),
            ("boot/efi/x", 1, false),
            // Of two at one place, the later one.
            ("home/x", 4, false),
        ] {
            assert_eq!(target.mount_of(&rel(path)), index, "{path}");
            assert_eq!(target.is_mount(&rel(path)), is_mount, "{path}");
        }
        target.mounts.clear();
        assert_eq!(target.mount_of(&rel("etc")), 0);
    }

    #[test]
    fn a_file_is_read_up_to_its_limit_and_from_the_target_only() {
        // autorewritten
        let t = Tmp::new("target-read");
        create_dir(t.0.join("etc")).unwrap();
        write(t.0.join("etc/passwd"), "12345").unwrap();
        write(t.0.join("etc/empty"), "").unwrap();
        symlink("/etc/passwd", t.0.join("etc/link")).unwrap();
        symlink("/etc", t.0.join("out")).unwrap();
        let mut target = unchecked(&t.0);
        let mut read = |path: &str, max| target.read(&rel(path), max);

        for max in [5, 6, u64::MAX] {
            assert_eq!(read("etc/passwd", max).unwrap().unwrap(), b"12345");
        }
        assert_eq!(read("etc/empty", 0).unwrap().unwrap(), b"");
        let too_long = read("etc/passwd", 4).unwrap_err();
        assert_eq!(too_long.to_string(), "over 4 bytes long");
        for missing in ["etc/no", "no/no"] {
            assert!(read(missing, 9).unwrap().is_none(), "{missing}");
        }
        for not_a_file in ["etc/link", "out/passwd", "etc", "/", "etc/passwd/x"] {
            assert!(read(not_a_file, u64::MAX).is_err(), "{not_a_file}");
        }
    }

    #[test]
    fn sync_names_each_file_system_that_failed() {
        // autorewritten
        let proc = Path::new("/proc");
        let mut target = unchecked(proc);
        target.sync().unwrap();
        // The kernel doesn't sync an `O_PATH` descriptor.
        let unsyncable = |at: &str| Mount {
            dir: sys::open_top(proc).unwrap(),
            ..mount(at)
        };
        let more = [unsyncable("boot"), mount("home"), unsyncable("srv")];
        target.mounts.extend(more);
        let bad = "Bad file descriptor (os error 9)";
        let want = ["/boot", "/srv"].map(|at| format!("the file system at {at}: {bad}"));
        assert_eq!(target.sync().unwrap_err(), want);
    }

    #[test]
    fn below_goes_by_whole_components() {
        // autorewritten
        for (base, path, want) in [
            ("/mnt/t", "/mnt/t", Some("")),
            ("/mnt/t", "/mnt/t/a/b", Some("a/b")),
            ("/mnt/t", "/mnt/tx", None),
            ("/mnt/t", "/mnt", None),
            ("/mnt/t", "/", None),
            ("a", "a/b", Some("b")),
            // The root, as the running system and as a `RelPath` has it.
            ("/", "/", Some("")),
            ("/", "/a/b", Some("a/b")),
            ("", "", Some("")),
            ("", "a/b", Some("a/b")),
        ] {
            let got = below(base.as_bytes(), path.as_bytes());
            assert_eq!(got, want.map(str::as_bytes), "{path} below {base}");
        }
    }

    // The mount table.

    fn row(dev: &str, at: &str, fstype: &str) -> Row {
        Row {
            id: 1,
            dev: dev.into(),
            root: b"/".to_vec(),
            at: at.into(),
            read_only: false,
            fstype: fstype.into(),
        }
    }

    fn read_only(row: Row) -> Row {
        Row {
            read_only: true,
            ..row
        }
    }

    #[test]
    fn a_mountinfo_line_gives_its_row() {
        // autorewritten
        let table = b"\
22 1 259:6 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p6 rw,errors=remount-ro\n\
91 90 8:2 / /mnt/t/boot rw master:7 propagate_from:2 - vfat /dev/sda2 rw,rootcontext=x\n\
92 22 8:3 / /mnt/t\\040x rw,nosuid - ext4 /dev/sda3 noatime,ro\n\
94 22 8:4 / /mnt/ro ro,nosuid - ext4 /dev/sda4 rw\n\
93 22 0:40 /@a\\040b/c /mnt/u rw - btrfs /dev/sda5 rw,subvol=/@a\\040b/c\n";
        let numbered = |id, row| Row { id, ..row };
        let want = [
            numbered(22, row("259:6", "/", "ext4")),
            numbered(91, row("8:2", "/mnt/t/boot", "vfat")),
            numbered(92, read_only(row("8:3", "/mnt/t x", "ext4"))),
            numbered(94, read_only(row("8:4", "/mnt/ro", "ext4"))),
            Row {
                root: b"/@a b/c".to_vec(),
                ..numbered(93, row("0:40", "/mnt/u", "btrfs"))
            },
        ];
        assert_eq!(parse_mounts(table), want);
    }

    #[test]
    fn a_damaged_mountinfo_line_is_skipped_alone() {
        // autorewritten
        for damaged in [
            "",
            "short line",
            "x 0 8:1 / /a rw - ext4 /dev/sda1 rw",
            "\u{e9} 0 8:1 / /a rw - ext4 /dev/sda1 rw",
            "1 0 8:1 / /a rw shared:1 ext4 /dev/sda1 rw",
            "1 0 8:1 / /a rw -",
        ] {
            let table = format!("{damaged}\n1 0 8:2 / /b rw - ext4 /dev/sda2 rw");
            let rows = parse_mounts(table.as_bytes());
            assert_eq!(rows, [row("8:2", "/b", "ext4")], "{damaged}");
        }
        // Nothing past the type has to be there, and no byte has to be UTF-8.
        let want = Row {
            at: b"/\xff".to_vec(),
            ..row("8:1", "", "f\u{fffd}")
        };
        assert_eq!(parse_mounts(b"1 0 8:1 / /\xff rw - f\xff"), [want]);
    }

    #[test]
    fn only_a_whole_octal_escape_stands_for_a_byte() {
        // autorewritten
        for (escaped, want) in [
            (&b""[..], &b""[..]),
            (b"a\\040\\011b\\012", b"a \tb\n"),
            // What comes out isn't looked at again.
            (b"\\134040", b"\\040"),
            (b"\\000\\107\\377", b"\0G\xff"),
            (b"\\400\\080\\008\\\\040", b"\\400\\080\\008\\ "),
            (b"\\", b"\\"),
            (b"\\04", b"\\04"),
            (b"\xff\\0", b"\xff\\0"),
        ] {
            assert_eq!(unescape(escaped), want, "{}", show(escaped));
        }
    }

    /// Whether a target at `/mnt/t` may have ROWS next to what a system
    /// always has.
    fn check(rows: &[Row]) -> Result<(), String> {
        let system = [
            row("259:6", "/", "ext4"),
            row("0:21", "/proc", "proc"),
            row("0:26", "/run", "tmpfs"),
        ];
        check_mounts(&[&system, rows].concat(), b"/mnt/t")
    }

    #[test]
    fn mounts_of_the_targets_own_are_accepted() {
        // autorewritten
        let top = row("8:1", "/mnt/t", "ext4");
        check(std::slice::from_ref(&top)).unwrap();
        check(&[
            top.clone(),
            row("8:2", "/mnt/t/boot", "vfat"),
            // Twice, but nowhere else.
            row("8:2", "/mnt/t/efi", "vfat"),
            // What is only named like the target isn't in it.
            row("0:5", "/mnt/tx", "devtmpfs"),
        ])
        .unwrap();
        // The target alone may be mounted elsewhere.
        check(&[row("8:1", "/media/x", "ext4"), top]).unwrap();
    }

    #[test]
    fn a_place_where_nothing_is_mounted_is_refused() {
        for at in ["/mnt", "/mnt/t/boot", "/mnt/tx"] {
            assert_eq!(
                check(&[row("8:1", at, "proc")]).unwrap_err(),
                "nothing is mounted at /mnt/t: `bko-holt load --through mount` makes the target"
            );
        }
    }

    #[test]
    fn a_mount_that_does_not_belong_in_the_target_is_refused() {
        // autorewritten
        let top = row("8:1", "/mnt/t", "ext4");
        let proc = row("0:21", "/mnt/t/p", "proc");
        let shared = row("0:26", "/mnt/t/s", "tmpfs");
        let shared_again = row("0:26", "/media/x", "tmpfs");
        let over_shared = row("8:2", "/mnt/t/s", "ext4");
        let proc_text = "proc is mounted at /mnt/t/p, inside the target";
        let shared_text = "the file system mounted at /mnt/t/s, inside the target, \
                           is also mounted at /run, outside it";
        let read_only_text = "/mnt/t/s is mounted read-only";
        for (rows, want) in [
            (vec![&top, &proc], proc_text),
            (vec![&top, &shared], shared_text),
            (vec![&read_only(top.clone())], "/mnt/t is mounted read-only"),
            // The table's first is the one named.
            (vec![&top, &proc, &shared], proc_text),
            (vec![&shared, &proc, &top], shared_text),
            // So is the first place outside.
            (vec![&top, &shared, &shared_again], shared_text),
            // Of two faults of one mount, too, one comes first.
            (vec![&top, &read_only(proc.clone())], proc_text),
            (vec![&top, &read_only(shared.clone())], read_only_text),
            // One that another mount hides counts as well.
            (vec![&top, &shared, &over_shared], shared_text),
        ] {
            let rows: Vec<Row> = rows.into_iter().cloned().collect();
            assert_eq!(check(&rows).unwrap_err(), want);
        }
        for fstype in ["devtmpfs", "sysfs", "efivarfs", "cgroup2"] {
            let e = check(&[row("0:99", "/mnt/t", fstype)]).unwrap_err();
            let want = format!("{fstype} is mounted at /mnt/t, inside the target");
            assert_eq!(e, want);
        }
    }

    // The mounts themselves.

    #[test]
    fn a_mounts_number_is_the_tables() {
        let table = parse_mounts(&std::fs::read("/proc/self/mountinfo").unwrap());
        let proc = table.iter().rfind(|r| r.at == b"/proc").unwrap();
        assert_eq!(mount_id(&File::open("/proc").unwrap()).unwrap(), proc.id);
    }

    fn hidden(at: &Path) -> String {
        let at = at.display();
        format!("the file system mounted at {at} is hidden by another mount: unmount one of them")
    }

    #[test]
    fn a_path_that_does_not_lead_to_its_mount_is_an_error() {
        // autorewritten
        let t = Tmp::new("target-astray");
        create_dir(t.0.join("dir")).unwrap();
        symlink("dir", t.0.join("link")).unwrap();
        let root = File::open(&t.0).unwrap();
        let open = |at: &Path| {
            // No mount has this number.
            let row = Row {
                id: u64::MAX,
                ..row("8:1", at.to_str().unwrap(), "ext4")
            };
            open_mounts(&root, &[row], t.0.as_os_str().as_bytes())
        };

        assert!(open(Path::new("/elsewhere")).unwrap().is_empty());
        for name in ["dir", "gone"] {
            let at = t.0.join(name);
            assert_eq!(open(&at).unwrap_err(), hidden(&at));
        }
        let link = t.0.join("link");
        let e = open(&link).unwrap_err();
        let want = format!("the mount at {}: ", link.display());
        assert!(e.starts_with(&want), "{e}");
    }

    #[test]
    fn a_mount_that_another_one_hides_is_refused() {
        // autorewritten
        let Some(t) = as_root("target::tests::a_mount_that_another_one_hides_is_refused") else {
            return;
        };
        let up = t.0.canonicalize().unwrap().join("up");
        let top = up.join("t");
        let [upper, lower] = ["a", "a/b"].map(|name| top.join(name));
        mount_tmpfs(&top, "size=4m");
        mount_tmpfs(&lower, "size=4m");
        Target::open(&top, &[]).unwrap();

        // Below the target: its path leads nowhere, then to a directory of
        // the mount that hides it.
        mount_tmpfs(&upper, "size=4m");
        assert_eq!(why(&top, &[]), hidden(&lower));
        create_dir(&lower).unwrap();
        assert_eq!(why(&top, &[]), hidden(&lower));
        umount(&upper);

        // The target itself, by one above it: its row is still in the table,
        // and the path leads to a directory of `up`'s file system.
        mount_tmpfs(&up, "size=4m");
        create_dir(&top).unwrap();
        assert_eq!(why(&top, &[]), hidden(&top));
    }

    /// A user namespace can't mount FAT, so this looks at what the machine
    /// has: mostly its EFI partition.
    #[test]
    fn a_fat_file_system_is_known() {
        // autorewritten
        let table = parse_mounts(&std::fs::read("/proc/self/mountinfo").unwrap());
        let is_fat = |r: &&Row| ["vfat", "msdos", "exfat"].contains(&r.fstype.as_str());
        for row in table.iter().filter(is_fat) {
            // Not everyone may look into it, and another mount can hide it.
            let opened = File::open(OsStr::from_bytes(&row.at))
                .map_err(|e| e.to_string())
                .and_then(|root| open_mounts(&root, std::slice::from_ref(row), &row.at));
            match opened {
                Ok(mounts) => assert!(mounts[0].fat, "{row:?}"),
                Err(e) => eprintln!("skipped: {e}"),
            }
        }
    }

    #[test]
    fn a_process_is_named_for_its_root_before_its_program() {
        // Each has both below `/`.
        let what = in_use(Path::new("/")).unwrap();
        assert!(what.starts_with("the root of process "), "{what}");
        let t = Tmp::new("target-in-use");
        assert_eq!(in_use(&t.0), None);
    }

    /// `sleep`, until the test ends, however it ends.
    struct Sleeper(Child);

    impl Sleeper {
        /// PROGRAM is `sleep` or a copy of it.
        fn start(program: &Path, dir: &Path) -> Self {
            // autorewritten
            let mut command = Command::new(program);
            let sleeper = Self(command.arg("30").current_dir(dir).spawn().unwrap());
            // The kernel wakes the starter a moment before /proc/PID/exe
            // names the new program.
            let exe = format!("/proc/{}/exe", sleeper.0.id());
            let own = std::env::current_exe().unwrap();
            let begun = Instant::now();
            while read_link(&exe).unwrap() == own {
                assert!(begun.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(1));
            }
            sleeper
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn a_program_that_runs_from_the_target_is_named() {
        // autorewritten
        let Some(t) = as_root("target::tests::a_program_that_runs_from_the_target_is_named") else {
            return;
        };
        let top = testing::target(&t).path;
        // One that only stands in the tree is no reason.
        let standing = Sleeper::start(Path::new("/bin/sleep"), &top);
        Target::open(&top, &[]).unwrap();
        drop(standing);

        let program = top.join("sleep");
        std::fs::copy("/bin/sleep", &program).unwrap();
        let running = Sleeper::start(&program, Path::new("/"));
        let (pid, shown) = (running.0.id(), top.display());
        // Before the file it runs from, which is no part of a new tree either.
        let want = format!("the program of process {pid} is in the target {shown}");
        assert_eq!(why(&top, &[]), want);
    }
}
