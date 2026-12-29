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

    use super::{RelPath, Target};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    const INSIDE: &str = "BKO_MONDO_TEST_INSIDE";

    /// A directory that goes when the test ends.  The copy of a test that
    /// has mounts of its own never deletes: it uses the first one's
    /// directory, and that one doesn't see the mounts.
    pub(crate) struct Tmp(pub(crate) PathBuf);

    impl Tmp {
        pub(crate) fn new(name: &str) -> Self {
            if let Some(p) = std::env::var_os(INSIDE) {
                return Self(p.into());
            }
            let dir = format!("bko-mondo-{name}-{}", std::process::id());
            let p = std::env::temp_dir().join(dir);
            std::fs::create_dir(&p).unwrap();
            Self(p)
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            if std::env::var_os(INSIDE).is_none() {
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
        if std::env::var_os(INSIDE).is_some() {
            return Some(Tmp::new(""));
        }
        let ns: &[&str] = if crate::sys::is_root() {
            &["-m"]
        } else {
            &["-Urm", "--map-auto"]
        };
        let probe = Command::new("unshare")
            .args(ns)
            .arg("true")
            .stderr(Stdio::null())
            .status();
        if !probe.is_ok_and(|s| s.success()) {
            eprintln!("skipped: `unshare {}` doesn't work here", ns.join(" "));
            return None;
        }
        let tmp = Tmp::new(&test.replace("::", "-"));
        let out = Command::new("unshare")
            .args(ns)
            .arg(std::env::current_exe().unwrap())
            .args([test, "--exact", "--nocapture", "--test-threads=1"])
            .env(INSIDE, &tmp.0)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && text.contains("1 passed"),
            "{text}{}",
            String::from_utf8_lossy(&out.stderr)
        );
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
        mount_tmpfs(&t.0.join("t"), "size=16m,mode=755");
        Target::open(&t.0.join("t"), &[]).unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::{as_root, mount_tmpfs, rel, run};
    use super::*;
    use std::os::unix::fs::symlink;
    use std::time::{Duration, Instant};

    const TABLE: &[u8] = b"\
22 1 259:6 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p6 rw,errors=remount-ro\n\
30 22 0:26 / /run rw,nosuid - tmpfs tmpfs rw\n\
90 22 8:1 / /mnt/t rw - ext4 /dev/sda1 rw\n\
91 90 8:2 / /mnt/t/boot rw master:7 propagate_from:2 - ext4 /dev/sda2 rw\n\
92 22 8:3 / /mnt/t\\040x rw - ext4 /dev/sda3 ro,relatime\n\
93 22 0:40 /@a\\040b/c /mnt/u rw - btrfs /dev/sda4 rw,subvolid=257,subvol=/@a\\040b/c\n\
short line\n";

    #[test]
    fn mountinfo_is_read_with_its_escapes_and_optional_fields() {
        let t = parse_mounts(TABLE);
        assert_eq!(t.len(), 6);
        let row = |i: usize| (t[i].at.as_slice(), t[i].read_only);
        assert_eq!(row(3), (&b"/mnt/t/boot"[..], false));
        assert_eq!(row(4), (&b"/mnt/t x"[..], true));
        assert_eq!((t[3].id, &t[3].dev[..]), (91, &b"8:2"[..]));
        assert_eq!(
            (&t[3].root[..], &t[5].root[..]),
            (&b"/"[..], &b"/@a b/c"[..])
        );
        assert_eq!(unescape(b"a\\134b\\0\\777"), b"a\\b\\0\\777");
    }

    #[test]
    fn a_target_that_is_not_a_clean_mounted_tree_is_refused() {
        let t = parse_mounts(TABLE);
        let check = |t: &[Row], at: &str| check_mounts(t, at.as_bytes());
        check(&t, "/mnt/t").unwrap();
        let not_mounted = check(&t, "/mnt/t/etc").unwrap_err();
        assert!(not_mounted.contains("nothing is mounted"), "{not_mounted}");
        assert!(check(&t, "/mnt/t x").unwrap_err().contains("read-only"));
        for (dev, fstype, want) in [
            (&b"0:5"[..], "devtmpfs", "devtmpfs"),
            (b"0:21", "proc", "proc"),
            (b"259:6", "ext4", "also mounted at /,"),
            // Not only the places every system has.
            (b"0:26", "tmpfs", "also mounted at /run,"),
        ] {
            let mut t = t.clone();
            t.push(Row {
                id: 99,
                dev: dev.to_vec(),
                root: b"/".to_vec(),
                at: b"/mnt/t/x".to_vec(),
                read_only: false,
                fstype: fstype.into(),
            });
            let e = check(&t, "/mnt/t").unwrap_err();
            assert!(e.contains(want), "{e}");
        }
    }

    #[test]
    fn without_root_nothing_is_opened() {
        if sys::is_root() {
            eprintln!("skipped: this is root");
            return;
        }
        let e = Target::open(Path::new("/tmp"), &[]).unwrap_err();
        assert_eq!(e.code, "not_root");
    }

    #[test]
    fn the_refusals_on_real_mounts() {
        let Some(t) = as_root("target::tests::the_refusals_on_real_mounts") else {
            return;
        };
        let top = t.0.join("t");
        let why = |media: &[PathBuf]| Target::open(&top, media).unwrap_err().text;
        std::fs::create_dir(&top).unwrap();
        assert!(why(&[]).contains("nothing is mounted"));
        let e = Target::open(Path::new("/"), &[]).unwrap_err();
        assert!(e.text.contains("own root"), "{}", e.text);

        mount_tmpfs(&top, "size=4m");
        std::fs::create_dir(top.join("lost+found")).unwrap();
        mount_tmpfs(&top.join("boot"), "size=4m");
        std::fs::create_dir(top.join("boot/efi")).unwrap();
        let ok = Target::open(&top, &[]).unwrap();
        assert_eq!(ok.mounts.len(), 2);
        assert!(ok.is_mount(&rel("boot")) && !ok.is_mount(&rel("boot/efi")));
        assert_eq!(ok.mount_of(&rel("boot/vmlinuz")), 1);
        assert_eq!(ok.mount_of(&rel("bootx")), 0);
        ok.sync().unwrap();
        drop(ok);

        std::fs::create_dir(top.join("m")).unwrap();
        assert!(why(&[top.join("m")]).contains("inside the target"));
        std::fs::write(top.join("boot/efi/f"), b"x").unwrap();
        assert!(why(&[]).contains("/boot/efi/f"));
        std::fs::remove_file(top.join("boot/efi/f")).unwrap();
        symlink("x", top.join("m/l")).unwrap();
        assert!(why(&[]).contains("/m/l"));
        std::fs::remove_file(top.join("m/l")).unwrap();

        // A program that runs from the tree; one that only stands in it is
        // no reason.
        std::fs::copy("/bin/sleep", top.join("sleep")).unwrap();
        let started = |c: &mut std::process::Command| c.arg("30").spawn().unwrap();
        let mut child = started(&mut std::process::Command::new(top.join("sleep")));
        // The kernel wakes the starter a moment before /proc/PID/exe names
        // the new program, so the first look can come too early.
        let begun = Instant::now();
        let e = loop {
            let e = Target::open(&top, &[]).map_or_else(|e| e.text, |_| "opened".into());
            if e.contains("the program of process") || begun.elapsed() > Duration::from_secs(10) {
                break e;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        child.kill().unwrap();
        child.wait().unwrap();
        std::fs::remove_file(top.join("sleep")).unwrap();
        assert!(e.contains("the program of process"), "{e}");
        let mut child = started(std::process::Command::new("sleep").current_dir(&top));
        let r = Target::open(&top, &[]);
        child.kill().unwrap();
        child.wait().unwrap();
        r.unwrap();

        let boot = top.join("boot");
        run("mount", &["-o", "remount,ro", boot.to_str().unwrap()]);
        assert!(why(&[]).contains("read-only"));
        run("umount", &[boot.to_str().unwrap()]);

        // Another file system's directory, wherever it is mounted.
        let bind = |from: &Path, to: &Path| {
            run(
                "mount",
                &["--bind", from.to_str().unwrap(), to.to_str().unwrap()],
            );
        };
        let other = t.0.join("other");
        mount_tmpfs(&other, "size=4m");
        std::fs::create_dir(other.join("empty")).unwrap();
        bind(&other.join("empty"), &boot);
        let e = why(&[]);
        assert!(e.contains("also mounted at") && e.contains("/other"), "{e}");
        run("umount", &[boot.to_str().unwrap()]);
        Target::open(&top, &[]).unwrap();
    }

    #[test]
    fn a_mount_that_another_one_hides_is_not_the_target() {
        let name = "target::tests::a_mount_that_another_one_hides_is_not_the_target";
        let Some(t) = as_root(name) else {
            return;
        };
        let up = t.0.join("up");
        let top = up.join("t");
        mount_tmpfs(&top, "size=4m");
        // Two at one place: the upper one counts, with its own kind.
        mount_tmpfs(&top, "size=4m");
        mount_tmpfs(&top.join("a/b"), "size=4m");
        assert_eq!(Target::open(&top, &[]).unwrap().mounts.len(), 2);
        // One below the target, hidden.
        mount_tmpfs(&top.join("a"), "size=4m");
        std::fs::create_dir(top.join("a/b")).unwrap();
        let e = Target::open(&top, &[]).unwrap_err().text;
        assert!(e.contains("/t/a/b") && e.contains("hidden"), "{e}");
        run("umount", &[top.join("a").to_str().unwrap()]);
        // The target itself, by one above it: its row is still in the table,
        // and the path leads to a directory of `up`'s file system.
        mount_tmpfs(&up, "size=4m");
        std::fs::create_dir(&top).unwrap();
        let e = Target::open(&top, &[]).unwrap_err().text;
        assert!(e.contains("hidden"), "{e}");
    }

    #[test]
    fn a_file_of_the_restored_system_is_read_from_the_target_only() {
        let name = "target::tests::a_file_of_the_restored_system_is_read_from_the_target_only";
        let Some(t) = as_root(name) else {
            return;
        };
        let mut target = testing::target(&t);
        let top = target.path.clone();
        std::fs::create_dir(top.join("etc")).unwrap();
        std::fs::write(top.join("etc/passwd"), b"12345").unwrap();
        symlink("/etc/passwd", top.join("etc/group")).unwrap();
        let passwd = target.read(&rel("etc/passwd"), 5).unwrap();
        assert_eq!(passwd.unwrap(), b"12345");
        assert!(target.read(&rel("etc/passwd"), 4).is_err());
        assert!(target.read(&rel("etc/group"), 99).is_err());
        assert!(target.read(&rel("etc/no"), 9).unwrap().is_none());
        assert!(target.read(&rel("no/no"), 9).unwrap().is_none());
    }
}
