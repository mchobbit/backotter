//! `source open` and `close` on fake machines: every command answered from
//! tables (lsblk's JSON, mdadm, cryptsetup, LVM, zpool, btrfs), mounts and
//! device nodes modelled so that what one step makes, the next sees.

#![allow(clippy::many_single_char_names)]

mod deepin;

use super::LOG;
use super::host::{Host, Out};
use super::open::Opts;
use super::parse::LSBLK_COLUMNS;
use crate::json::{Obj, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

const ALT: &str = "/mnt/bko-src";
const STATE: &str = "/run/bko-holt/source.json";
const WORK: &str = "/run/bko-holt/source";
const SECRET: &str = "correct horse battery staple";

#[derive(Clone)]
enum Effect {
    /// The answer of the command with this exact key from now on.
    Answer(String, Out),
    /// In that answer, a text put in another's place.
    Edit(String, String, String),
    /// A path that is there now (a device node).
    Node(String),
    Gone(String),
    /// A mount that is there now: its source and target.
    Mount(String, String),
}

#[derive(Clone)]
struct MountRec {
    source: String,
    target: String,
    fstype: String,
    /// The subvolume's path (btrfs), "" for the top level or none.
    sub: String,
}

/// A machine in tables (hooks fire when every word is in the command line).
/// Commands: an exact answer, else one whose words
/// all appear (the last added first), else the built-in ones (mount,
/// umount, the closing commands, blockdev...), else exit 1.
#[derive(Default)]
struct Fake {
    exact: RefCell<BTreeMap<String, Out>>,
    words: RefCell<Vec<(Vec<String>, Out)>>,
    hooks: Vec<(Vec<String>, Vec<Effect>)>,
    /// The same for a command that fails: what it leaves behind.
    leaves: Vec<(Vec<String>, Vec<Effect>)>,
    files: RefCell<BTreeMap<String, String>>,
    dirs: RefCell<BTreeSet<String>>,
    nodes: RefCell<BTreeSet<String>>,
    links: BTreeMap<String, String>,
    real: BTreeMap<String, String>,
    /// A filesystem's files, by its source device (btrfs: paths start
    /// with the subvolume's).
    content: BTreeMap<String, BTreeMap<String, String>>,
    /// The LUKS device under each open mapping, whose files the mapping has
    /// when `content` has none of its own.
    luks: RefCell<BTreeMap<String, String>>,
    /// btrfs: the subvolume a mount without subvol= gets, and each ID's path.
    default_sub: BTreeMap<String, String>,
    subvol_ids: BTreeMap<u64, String>,
    /// ZFS: each dataset's mount point (under the altroot).
    zfs_mp: BTreeMap<String, String>,
    mounts: RefCell<Vec<MountRec>>,
    calls: RefCell<Vec<String>>,
    /// Mounts that refuse to go: their targets.
    stuck: RefCell<BTreeSet<String>>,
    /// sysfs holders directories: what each lists.
    holders: RefCell<BTreeMap<String, Vec<String>>>,
    /// Devices' first bytes (`read_dev`).
    dev_bytes: BTreeMap<String, Vec<u8>>,
    /// Devices that can't be opened (`direct`).
    unopenable: BTreeSet<String>,
    /// Another `source open` or `close` holds the lock.
    lock_held: bool,
    /// Pools whose `zpool export` answers "pool is busy" this many more
    /// times (the moment after their last dataset's unmount).
    busy_exports: RefCell<BTreeMap<String, u32>>,
    /// Loop devices `losetup --find` gave out (/dev/loop9 the first).
    loops: RefCell<u32>,
    /// Files that are there and can't be read: why.
    bad: BTreeMap<String, String>,
}

fn key(argv: &[&str]) -> String {
    argv.join(" ")
}

/// PATH as the kernel's mount table has it, whatever slashes and dots
/// mount(8) was given.
fn as_mounted(path: &str) -> String {
    let p: std::path::PathBuf = std::path::Path::new(path).components().collect();
    p.to_string_lossy().into_owned()
}

/// The node of the mapping cryptsetup's ARGV names last, as device-mapper
/// names it.
fn mapping_node(argv: &[&str]) -> String {
    format!(
        "/dev/mapper/{}",
        crate::sys::dm_escaped(argv[argv.len() - 1])
    )
}

fn lsblk_key(paths: &[&str]) -> String {
    let mut v = vec!["lsblk", "-J", "-p", "-o", LSBLK_COLUMNS];
    v.extend(paths);
    key(&v)
}

/// `zfs list` of rpool's file systems with COLS.
fn zfs_list_argv(cols: &str) -> [&str; 9] {
    ["zfs", "list", "-r", "-H", "-o", cols, "-t", "filesystem", "rpool"]
}

impl Fake {
    fn new() -> Self {
        let f = Self::default();
        f.files.borrow_mut().insert("/run/k".into(), SECRET.into());
        f
    }
    fn exact(self, k: &str, out: Out) -> Self {
        self.exact.borrow_mut().insert(k.to_string(), out);
        self
    }
    fn text(self, argv: &[&str], t: &str) -> Self {
        self.exact(&key(argv), Out::text(t))
    }
    /// rpool's file systems: ROWS, a line each of its columns COLS (the
    /// name first), as `Opener::zfs_rows` asks for them, the free-text
    /// columns apart from the others.
    fn zfs_list(mut self, cols: &str, rows: &str) -> Self {
        let cols: Vec<&str> = cols.split(',').collect();
        for free in [false, true] {
            let mine = |i: &usize| *i == 0 || crate::zfs_text::free_text(cols[*i]) == free;
            let pick = |of: &[&str], by: &str| {
                (0..cols.len()).filter(mine).map(|i| of[i]).collect::<Vec<_>>().join(by)
            };
            let text: String = rows
                .lines()
                .map(|l| pick(&l.split('\t').collect::<Vec<_>>(), "\t") + "\n")
                .collect();
            self = self.text(&zfs_list_argv(&pick(&cols, ",")), &text);
        }
        self
    }
    /// DS's mountpoint and org.zfsbootmenu:active, each asked for alone.
    fn zfs_values(self, ds: &str, mp: &str, active: &str) -> Self {
        let get = |prop| ["zfs", "get", "-H", "-o", "value", prop, ds];
        self.text(&get("mountpoint"), &format!("{mp}\n"))
            .text(&get("org.zfsbootmenu:active"), &format!("{active}\n"))
    }
    fn words(self, w: &[&str], out: Out) -> Self {
        self.words
            .borrow_mut()
            .push((w.iter().map(ToString::to_string).collect(), out));
        self
    }
    fn on(mut self, w: &[&str], e: Vec<Effect>) -> Self {
        self.hooks
            .push((w.iter().map(ToString::to_string).collect(), e));
        self
    }
    fn leaves(mut self, w: &[&str], e: Vec<Effect>) -> Self {
        self.leaves
            .push((w.iter().map(ToString::to_string).collect(), e));
        self
    }
    fn file(self, p: &str, t: &str) -> Self {
        self.files.borrow_mut().insert(p.into(), t.into());
        self
    }
    fn content(mut self, src: &str, files: &[(&str, &str)]) -> Self {
        let m = self.content.entry(src.to_string()).or_default();
        for (p, t) in files {
            m.insert((*p).to_string(), (*t).to_string());
        }
        self
    }
    fn real(mut self, a: &str, b: &str) -> Self {
        self.real.insert(a.into(), b.into());
        self
    }
    fn called(&self, w: &str) -> bool {
        self.calls.borrow().iter().any(|c| c.contains(w))
    }
    fn index(&self, w: &str) -> usize {
        self.calls
            .borrow()
            .iter()
            .position(|c| c.contains(w))
            .unwrap_or_else(|| panic!("never ran {w:?}: {:#?}", self.calls.borrow()))
    }
    fn mounted(&self) -> Vec<String> {
        self.mounts
            .borrow()
            .iter()
            .map(|m| m.target.clone())
            .collect()
    }

    fn mount_rec(&self, argv: &[&str]) -> Option<MountRec> {
        let n = argv.len();
        if argv.first() == Some(&"zfs") {
            let ds = argv[n - 1];
            return Some(MountRec {
                source: ds.into(),
                target: as_mounted(self.zfs_mp.get(ds)?),
                fstype: "zfs".into(),
                sub: String::new(),
            });
        }
        let ty = argv
            .iter()
            .position(|a| *a == "-t")
            .map_or("", |i| argv[i + 1]);
        let opts = argv
            .iter()
            .position(|a| *a == "-o")
            .map_or("", |i| argv[i + 1]);
        let source = argv[n - 2].to_string();
        let mut sub = String::new();
        if ty == "btrfs" {
            sub = self.default_sub.get(&source).cloned().unwrap_or_default();
            for o in opts.split(',') {
                if let Some(s) = o.strip_prefix("subvol=") {
                    sub = s.trim_start_matches('/').to_string();
                }
                if let Some(id) = o
                    .strip_prefix("subvolid=")
                    .and_then(|i| i.parse::<u64>().ok())
                {
                    sub = if id == 5 {
                        String::new()
                    } else {
                        self.subvol_ids.get(&id).cloned().unwrap_or_default()
                    };
                }
            }
        }
        Some(MountRec {
            source,
            target: as_mounted(argv[n - 1]),
            fstype: ty.to_string(),
            sub,
        })
    }

    fn builtin(&self, argv: &[&str]) -> Out {
        let w = |s: &str| argv.contains(&s);
        match argv[0] {
            "mount" => match self.mount_rec(argv) {
                Some(m) if self.files_on(&m.source).is_some() || m.fstype == "zfs" => {
                    self.mounts.borrow_mut().push(m);
                    Out::text("")
                }
                _ => Out::fail(32, "mount: wrong fs type"),
            },
            "zfs" if w("mount") => match self.mount_rec(argv) {
                Some(m) => {
                    self.mounts.borrow_mut().push(m);
                    Out::text("")
                }
                None => Out::fail(1, "cannot mount"),
            },
            "umount" => {
                let t = as_mounted(argv[argv.len() - 1]);
                let busy = Out::fail(32, "umount: target is busy");
                if self.stuck.borrow().contains(&t) {
                    return busy;
                }
                let mut m = self.mounts.borrow_mut();
                let on_it = format!("{t}/");
                match m.iter().rposition(|x| x.target == t) {
                    // What was mounted on it since holds it.
                    Some(i) if m[i + 1..].iter().any(|x| x.target.starts_with(&on_it)) => busy,
                    Some(i) => {
                        m.remove(i);
                        Out::text("")
                    }
                    None => Out::fail(32, "not mounted"),
                }
            }
            "zpool" if w("export") => {
                let p = argv[argv.len() - 1];
                if let Some(n) = self
                    .busy_exports
                    .borrow_mut()
                    .get_mut(p)
                    .filter(|n| **n > 0)
                {
                    *n -= 1;
                    return Out::fail(1, &format!("cannot export '{p}': pool is busy"));
                }
                self.mounts.borrow_mut().retain(|m| {
                    m.fstype != "zfs" || !(m.source == p || m.source.starts_with(&format!("{p}/")))
                });
                Out::text("")
            }
            "blockdev" if w("--getro") => {
                let d = argv[argv.len() - 1];
                if d.starts_with("/dev/mapper/") && !self.nodes.borrow().contains(d) {
                    return Out::fail(
                        1,
                        &format!("blockdev: cannot open {d}: No such file or directory"),
                    );
                }
                Out::text("1\n")
            }
            // Each PV the filter takes, in no VG LVM passes over.
            "pvs" if w("--foreign") => {
                // LVM prints a `\xNN` of the node's name as it is.
                let cfg = argv
                    .join(" ")
                    .replace(r"\\\\x", "\0")
                    .replace('\\', "")
                    .replace('\0', r"\x");
                let rows: Vec<String> = cfg
                    .split("\"a|^")
                    .skip(1)
                    .filter_map(|x| x.split("$|").next())
                    .map(|p| format!(r#"{{"pv_name":"{p}","pv_uuid":"","vg_name":""}}"#))
                    .collect();
                Out::text(&format!(r#"{{"report":[{{"pv":[{}]}}]}}"#, rows.join(",")))
            }
            "blockdev" if w("--getsz") => Out::text("2048\n"),
            "losetup" if w("--find") => {
                let mut n = self.loops.borrow_mut();
                *n += 1;
                Out::text(&format!("/dev/loop{}\n", 8 + *n))
            }
            "losetup" | "truncate" => Out::text(""),
            "blockdev" | "udevadm" | "nsenter" => Out::text(""),
            "btrfs" if w("scan") => Out::text(""),
            "dmsetup" if w("mknodes") => Out::text(""),
            "dmsetup" if w("create") => {
                let i = argv.iter().position(|a| *a == "create").unwrap_or(0);
                let name = argv[i + 1..]
                    .iter()
                    .find(|a| !a.starts_with("--"))
                    .copied()
                    .unwrap_or("");
                self.nodes
                    .borrow_mut()
                    .insert(format!("/dev/mapper/{name}"));
                Out::text("")
            }
            "dmsetup" if w("remove") => {
                self.nodes
                    .borrow_mut()
                    .remove(&format!("/dev/mapper/{}", argv[argv.len() - 1]));
                Out::text("")
            }
            "cryptsetup" if w("close") => {
                self.nodes.borrow_mut().remove(&mapping_node(argv));
                Out::text("")
            }
            "mdadm" if w("--stop") => {
                let d = argv[argv.len() - 1];
                let real = self.real.get(d).map_or(d, String::as_str);
                let k = real.rsplit('/').next().unwrap_or(real).to_string();
                if self
                    .mounts
                    .borrow()
                    .iter()
                    .any(|m| m.source == d || m.source == real)
                {
                    return Out::fail(
                        1,
                        &format!(
                            "mdadm: Cannot get exclusive access to {d}: Device or resource busy"
                        ),
                    );
                }
                self.nodes.borrow_mut().remove(d);
                for v in self.holders.borrow_mut().values_mut() {
                    v.retain(|x| *x != k);
                }
                Out::text("")
            }
            "vgchange" if w("-an") => Out::text(""),
            _ => Out::fail(1, &format!("fake: no answer for {}", key(argv))),
        }
    }

    /// Where PATH falls in a mount: the mount's files and PATH's part
    /// below its target (with the subvolume's path in front).
    fn in_mount(&self, path: &str) -> Option<(BTreeMap<String, String>, String)> {
        let mounts = self.mounts.borrow();
        let m = mounts
            .iter()
            .rev()
            .filter(|m| path == m.target || path.starts_with(&format!("{}/", m.target)))
            .max_by_key(|m| m.target.len())?;
        let rel = path[m.target.len()..].trim_start_matches('/');
        let rel = if m.sub.is_empty() {
            rel.to_string()
        } else if rel.is_empty() {
            m.sub.clone()
        } else {
            format!("{}/{rel}", m.sub)
        };
        Some((self.files_on(&m.source).unwrap_or_default(), rel))
    }

    fn files_on(&self, dev: &str) -> Option<BTreeMap<String, String>> {
        let luks = self.luks.borrow();
        let under = luks.get(dev).and_then(|d| self.content.get(d));
        self.content.get(dev).or(under).cloned()
    }
}

impl Host for Fake {
    fn run(&self, argv: &[&str]) -> Out {
        let k = key(argv);
        self.calls.borrow_mut().push(k.clone());
        let out = if let Some(o) = self.exact.borrow().get(&k) {
            o.clone()
        } else if let Some((_, o)) = self
            .words
            .borrow()
            .iter()
            .rev()
            .find(|(w, _)| w.iter().all(|x| argv.contains(&x.as_str())))
        {
            o.clone()
        } else {
            self.builtin(argv)
        };
        if out.ok() && argv[0] == "cryptsetup" && argv.contains(&"open") {
            let map = mapping_node(argv);
            self.nodes.borrow_mut().insert(map.clone());
            self.luks
                .borrow_mut()
                .insert(map, argv[argv.len() - 2].to_string());
        }
        // An assembly holds its members as md127.  udev makes the
        // /dev/md/NAME link only for an array that started: one mdadm
        // can't start is left inactive, with no link.
        if (out.ok() || out.code == Some(1)) && argv[0] == "mdadm" && argv.contains(&"--assemble") {
            let i = argv
                .iter()
                .position(|a| a.starts_with("/dev/md"))
                .unwrap_or(0);
            if out.ok() && i > 0 {
                self.nodes.borrow_mut().insert(argv[i].to_string());
            }
            self.nodes.borrow_mut().insert("/dev/md127".into());
            for m in argv[i + 1..].iter().filter(|a| a.starts_with("/dev/")) {
                let k = m.rsplit('/').next().unwrap_or(m);
                self.holders
                    .borrow_mut()
                    .entry(format!("/sys/class/block/{k}/holders"))
                    .or_default()
                    .push("md127".into());
            }
        }
        let hooks = if out.ok() { &self.hooks } else { &self.leaves };
        for (w, effects) in hooks {
            if w.iter().all(|x| k.contains(x.as_str())) {
                for e in effects {
                    match e {
                        Effect::Answer(k, o) => {
                            self.exact.borrow_mut().insert(k.clone(), o.clone());
                        }
                        Effect::Edit(k, from, to) => {
                            if let Some(o) = self.exact.borrow_mut().get_mut(k) {
                                o.stdout = o.stdout.replace(from, to);
                            }
                        }
                        Effect::Node(p) => {
                            self.nodes.borrow_mut().insert(p.clone());
                        }
                        Effect::Gone(p) => {
                            self.nodes.borrow_mut().remove(p);
                        }
                        Effect::Mount(source, target) => {
                            self.mounts.borrow_mut().push(MountRec {
                                source: source.clone(),
                                target: target.clone(),
                                fstype: "ext4".into(),
                                sub: String::new(),
                            });
                        }
                    }
                }
            }
        }
        out
    }

    fn read(&self, path: &str) -> Option<String> {
        if path == "/proc/self/mountinfo" {
            return Some(self.mounts.borrow().iter().enumerate().fold(
                String::new(),
                |mut s, (i, m)| {
                    let _ = writeln!(
                        s,
                        "{} 1 0:{} /{} {} ro - {} {} ro",
                        i + 30,
                        i + 30,
                        m.sub,
                        m.target,
                        m.fstype,
                        m.source
                    );
                    s
                },
            ));
        }
        if self.unreadable(path).is_some() {
            return None;
        }
        if let Some(t) = self.files.borrow().get(path) {
            return Some(t.clone());
        }
        let (files, rel) = self.in_mount(path)?;
        files.get(&rel).cloned()
    }

    fn unreadable(&self, path: &str) -> Option<String> {
        self.bad.get(path).cloned()
    }

    fn read_dev(&self, path: &str, len: usize) -> Option<Vec<u8>> {
        self.dev_bytes
            .get(path)
            .map(|b| b[..len.min(b.len())].to_vec())
    }

    fn direct(&self, path: &str) -> Option<Box<dyn crate::bytes::ByteSource>> {
        if self.unopenable.contains(path) {
            return None;
        }
        // (Zeros where nothing is said.)
        let b = self.dev_bytes.get(path).cloned();
        let b = b.unwrap_or_else(|| vec![0; 1 << 20]);
        Some(Box::new(crate::bytes::MemSource(b)))
    }

    fn lexists(&self, path: &str) -> bool {
        if self.files.borrow().contains_key(path)
            || self.nodes.borrow().contains(path)
            || self.links.contains_key(path)
        {
            return true;
        }
        self.in_mount(path).is_some_and(|(f, rel)| {
            rel.is_empty()
                || f.contains_key(&rel)
                || f.keys().any(|k| k.starts_with(&format!("{rel}/")))
        })
    }

    fn is_real_dir(&self, path: &str) -> bool {
        if self.dirs.borrow().contains(path)
            || self.mounts.borrow().iter().any(|m| m.target == path)
        {
            return true;
        }
        self.in_mount(path).is_some_and(|(f, rel)| {
            rel.is_empty() || f.keys().any(|k| k.starts_with(&format!("{rel}/")))
        })
    }

    fn readlink(&self, path: &str) -> Option<String> {
        self.links.get(path).cloned()
    }

    fn realpath(&self, path: &str) -> Option<String> {
        self.real.get(path).cloned()
    }

    fn list(&self, path: &str) -> Vec<String> {
        if let Some(v) = self.holders.borrow().get(path) {
            return v.clone();
        }
        let Some((files, rel)) = self.in_mount(path) else {
            return Vec::new();
        };
        let pre = if rel.is_empty() {
            String::new()
        } else {
            format!("{rel}/")
        };
        let mut v: Vec<String> = files
            .keys()
            .filter_map(|k| k.strip_prefix(&pre))
            .filter_map(|k| k.split('/').next())
            .filter(|k| !k.is_empty())
            .map(str::to_string)
            .collect();
        v.sort();
        v.dedup();
        v
    }

    fn mkdir(&self, path: &str) -> Result<(), String> {
        self.dirs.borrow_mut().insert(path.to_string());
        Ok(())
    }

    fn write_private(&self, path: &str, text: &str, new: bool) -> Result<(), String> {
        let mut f = self.files.borrow_mut();
        if new && f.contains_key(path) {
            return Err(format!("{path}: File exists"));
        }
        f.insert(path.to_string(), text.to_string());
        Ok(())
    }

    fn remove(&self, path: &str) {
        self.files.borrow_mut().remove(path);
    }

    fn lock(&self, _path: &str) -> Result<Option<Box<dyn std::any::Any>>, String> {
        if self.lock_held {
            Ok(None)
        } else {
            Ok(Some(Box::new(())))
        }
    }

    fn key_problem(&self, _path: &str) -> Option<String> {
        None
    }

    fn sleep(&self, _secs: u64) {}

    fn log(&self, _line: &str) {}
}

// ---- lsblk trees ------------------------------------------------------------

#[derive(Clone, Default)]
struct N {
    o: Vec<(String, Value)>,
    kids: Vec<N>,
}

/// A device as `lsblk -J -p` prints it: NAME and KNAME both paths.
fn n(name: &str, ty: &str, fstype: &str) -> N {
    let kname = format!("/dev/{}", name.rsplit('/').next().unwrap_or(name));
    let mut o = N::default();
    o.o.push(("name".into(), Value::from(name)));
    o.o.push(("kname".into(), Value::from(kname)));
    o.o.push(("type".into(), Value::from(ty)));
    o.o.push((
        "fstype".into(),
        if fstype.is_empty() {
            Value::Null
        } else {
            Value::from(fstype)
        },
    ));
    o.o.push(("ro".into(), Value::Bool(false)));
    o.o.push(("mountpoints".into(), Value::Arr(vec![Value::Null])));
    o
}

impl N {
    fn set(mut self, k: &str, v: impl Into<Value>) -> Self {
        let v = v.into();
        match self.o.iter_mut().find(|(x, _)| x == k) {
            Some(s) => s.1 = v,
            None => self.o.push((k.into(), v)),
        }
        self
    }
    fn uuid(self, u: &str) -> Self {
        self.set("uuid", u)
    }
    fn kid(mut self, k: N) -> Self {
        self.kids.push(k);
        self
    }
    fn kname(self, k: &str) -> Self {
        self.set("kname", format!("/dev/{k}"))
    }
    fn json(&self) -> Value {
        let mut o = Obj(self.o.clone());
        if !self.kids.is_empty() {
            o.put(
                "children",
                self.kids.iter().map(N::json).collect::<Vec<_>>(),
            );
        }
        o.build()
    }
}

fn tree(roots: &[N]) -> String {
    Obj::new()
        .set(
            "blockdevices",
            roots.iter().map(N::json).collect::<Vec<_>>(),
        )
        .build()
        .compact()
}

fn stick() -> N {
    n("/dev/sda", "disk", "")
        .set("serial", "STICK")
        .kid(n("/dev/sda1", "part", "iso9660").set("mountpoints", vec![Value::from("/cdrom")]))
        .kid(n("/dev/sda3", "part", "vfat").set("label", "BACKOTTER"))
}

fn opts(disks: &[&str], keys: &[(&str, &str)]) -> Opts {
    Opts {
        disks: disks.iter().map(ToString::to_string).collect(),
        keys: keys
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect(),
        altroot: ALT.into(),
        allow_uncovered: false,
        state_path: STATE.into(),
        work: WORK.into(),
    }
}

fn open(f: &Fake, o: &Opts) -> (u8, Value) {
    let (c, v) = super::open(f, o);
    // Never a key's contents, in the document or any command.
    assert!(!v.compact().contains(SECRET), "{}", v.pretty());
    assert!(!f.calls.borrow().iter().any(|c| c.contains(SECRET)));
    (c, v)
}

fn refusal(v: &Value) -> (String, String) {
    let r = &v.get_arr("refused").unwrap()[0];
    (
        r.get_str("code").unwrap().into(),
        r.get_str("text").unwrap().into(),
    )
}

fn ok_or_show(c: u8, v: &Value, f: &Fake) {
    assert_eq!(c, 0, "{}\n{:#?}", v.pretty(), f.calls.borrow());
}

/// Nothing left: no mount, no state file, every disk set read-write again
/// after every other close.
fn all_closed(f: &Fake, disks: &[&str]) {
    assert!(f.mounted().is_empty(), "{:?}", f.mounted());
    assert!(!f.files.borrow().contains_key(STATE));
    let calls = f.calls.borrow();
    for d in disks {
        let rw = calls
            .iter()
            .rposition(|c| *c == format!("blockdev --setrw {d}"))
            .unwrap_or_else(|| panic!("{d} never set rw: {calls:#?}"));
        let ro = calls
            .iter()
            .position(|c| *c == format!("blockdev --setro {d}"))
            .unwrap();
        // Read-only before any tool read the disk; read-write after the rest.
        for (i, c) in calls.iter().enumerate() {
            let tool = [
                "cryptsetup",
                "mdadm",
                "vgchange",
                "lvchange",
                "zpool",
                "btrfs",
                "mount ",
                "dumpe2fs",
                "xfs_logprint",
                "pvs",
                "vgs",
                "lvs",
            ]
            .iter()
            .any(|t| c.starts_with(t));
            if tool {
                assert!(i > ro && i < rw, "{c} outside the guard: {calls:#?}");
            }
        }
    }
}

// ---- LUKS and LVM -------------------------------------------------------------

const L1: &str = "1b2c3d4e-0000-4000-8000-00000000000a";

fn luks_tree(map: &str, lvs: bool) -> String {
    let mut crypt = n(&format!("/dev/mapper/{map}"), "crypt", "LVM2_member").kname("dm-0");
    if lvs {
        crypt = crypt
            .kid(
                n("/dev/mapper/vg0-root", "lvm", "ext4")
                    .kname("dm-1")
                    .uuid("R1")
                    .set("maj:min", "253:1"),
            )
            .kid(n("/dev/mapper/vg0-swap", "lvm", "swap").kname("dm-2"));
    }
    tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "vfat").uuid("E1"))
        .kid(n("/dev/vda2", "part", "ext4").uuid("B1"))
        .kid(
            n("/dev/vda3", "part", "crypto_LUKS")
                .uuid(L1)
                .set("fsver", "2")
                .kid(crypt),
        )])
}

fn luks_json() -> &'static str {
    r#"{"keyslots":{"0":{"type":"luks2"}},"tokens":{},"segments":{}}"#
}

fn lvm_vgs() -> String {
    r#"{"report":[{"vg":[{"vg_name":"vg0","vg_uuid":"AAAA-BBBB","vg_attr":"wz--n-"}]}]}"#.into()
}

fn lvm_lvs() -> String {
    r#"{"report":[{"lv":[{"vg_name":"vg0","lv_name":"root","segtype":"linear","lv_attr":"-wi-------","lv_uuid":"r1","pool_lv":"","thin_id":"","lv_size":"100","chunk_size":"0","lv_health_status":""},
    {"vg_name":"vg0","lv_name":"swap","segtype":"linear","lv_attr":"-wi-------","lv_uuid":"s1","pool_lv":"","thin_id":"","lv_size":"10","chunk_size":"0","lv_health_status":""}]}]}"#.into()
}

const FSTAB: &str = "/dev/mapper/vg0-root / ext4 errors=remount-ro 0 1\nUUID=B1 /boot ext4 defaults 0 2\nUUID=E1 /boot/efi vfat umask=0077 0 1\n/dev/mapper/vg0-swap none swap sw 0 0\n";

fn root_files() -> Vec<(&'static str, &'static str)> {
    vec![
        ("etc/fstab", FSTAB),
        (
            "etc/os-release",
            "ID=ubuntu\nVERSION_ID=\"26.04\"\nPRETTY_NAME=\"Ubuntu 26.04\"\n",
        ),
        (
            "etc/crypttab",
            "dm_crypt-0 UUID=1b2c3d4e-0000-4000-8000-00000000000a none luks,discard\n",
        ),
        ("boot/.keep", ""),
        ("boot/efi/.keep", ""),
    ]
}

fn clean_ext(f: Fake, devs: &[&str]) -> Fake {
    let mut f = f;
    for d in devs {
        f = f.text(
            &["dumpe2fs", "-h", d],
            "Filesystem features:      has_journal ext_attr\n",
        );
    }
    f
}

/// ubuntu26-luks, as S1 found it: LUKS2 holding a VG; crypttab names the
/// mapping dm_crypt-0, so it is opened as luks-UUID, then again under that.
/// lsblk's tree follows: the bare mapping once open, its LVs once the VG
/// is active (under whichever name the mapping has then).
#[allow(clippy::too_many_lines)]
fn luks_lvm() -> Fake {
    let none = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "vfat").uuid("E1"))
        .kid(n("/dev/vda2", "part", "ext4").uuid("B1"))
        .kid(
            n("/dev/vda3", "part", "crypto_LUKS")
                .uuid(L1)
                .set("fsver", "2"),
        )]);
    let vda = lsblk_key(&["/dev/vda"]);
    let mut f = Fake::new()
        .exact(
            &lsblk_key(&[]),
            Out::text(&tree(&[
                stick(),
                n("/dev/vda", "disk", "").set("serial", "QM001"),
            ])),
        )
        .exact(&vda, Out::text(&none))
        .text(
            &[
                "cryptsetup",
                "luksDump",
                "--dump-json-metadata",
                "/dev/vda3",
            ],
            luks_json(),
        )
        .words(&["vgs", "--reportformat"], Out::text(&lvm_vgs()))
        .words(&["lvs", "--reportformat"], Out::text(&lvm_lvs()))
        .words(&["vgchange", "-ay"], Out::text(""))
        .words(
            &[
                "cryptsetup",
                "open",
                "--readonly",
                "--key-file",
                "/run/k",
                "/dev/vda3",
            ],
            Out::text(""),
        )
        .content("/dev/mapper/vg0-root", &root_files())
        .content("/dev/vda2", &[("grub/grub.cfg", ""), ("efi/.keep", "")])
        .content("/dev/vda1", &[("EFI/x", "")])
        .on(
            &["cryptsetup", "close"],
            vec![Effect::Answer(vda.clone(), Out::text(&none))],
        )
        .on(
            &["vgchange", "-an"],
            vec![
                Effect::Gone("/dev/mapper/vg0-root".into()),
                Effect::Gone("/dev/mapper/vg0-swap".into()),
            ],
        )
        .text(
            &[
                "lsblk",
                "-J",
                "-s",
                "-p",
                "-o",
                "NAME,KNAME,TYPE",
                "/dev/vda2",
            ],
            &tree(&[n("/dev/vda2", "part", "").kid(n("/dev/vda", "disk", ""))]),
        )
        .text(
            &[
                "lsblk",
                "-J",
                "-s",
                "-p",
                "-o",
                "NAME,KNAME,TYPE",
                "/dev/vda1",
            ],
            &tree(&[n("/dev/vda1", "part", "").kid(n("/dev/vda", "disk", ""))]),
        )
        .text(
            &[
                "lsblk",
                "-J",
                "-s",
                "-p",
                "-o",
                "NAME,KNAME,TYPE",
                "/dev/mapper/vg0-root",
            ],
            &tree(&[n("/dev/mapper/vg0-root", "lvm", "")
                .kid(n("/dev/vda3", "part", "").kid(n("/dev/vda", "disk", "")))]),
        );
    for name in [format!("luks-{L1}"), "dm_crypt-0".to_string()] {
        f = f
            .on(
                &["cryptsetup", "open", &name],
                vec![Effect::Answer(
                    vda.clone(),
                    Out::text(&luks_tree(&name, false)),
                )],
            )
            .on(
                &["vgchange", "-ay", &format!("/dev/mapper/{name}$")],
                vec![
                    Effect::Answer(vda.clone(), Out::text(&luks_tree(&name, true))),
                    Effect::Node("/dev/mapper/vg0-root".into()),
                    Effect::Node("/dev/mapper/vg0-swap".into()),
                ],
            );
    }
    clean_ext(f, &["/dev/vda2", "/dev/mapper/vg0-root"])
}

#[test]
fn luks_lvm_opens_reopens_under_crypttab_names_and_closes() {
    let f = luks_lvm();
    let o = opts(&["QM001"], &[("any", "/run/k")]);
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    // Opened first as luks-UUID, closed, opened again as crypttab's name.
    let first = f.index(&format!(
        "cryptsetup open --readonly --key-file /run/k /dev/vda3 luks-{L1}"
    ));
    let closed = f.index(&format!("cryptsetup close luks-{L1}"));
    let again = f.index("cryptsetup open --readonly --key-file /run/k /dev/vda3 dm_crypt-0");
    assert!(first < closed && closed < again);
    assert!(f.index("blockdev --setro /dev/vda") < first);
    // crypttab has it by its UUID: the ESP isn't searched for a name.
    assert!(!f.called(&format!("/dev/vda1 {WORK}/probe")));
    // LVM: no devices file, only the mapping's PV, read-only, no archive.
    let vgc = f
        .calls
        .borrow()
        .iter()
        .rfind(|c| c.starts_with("vgchange --devicesfile") && c.contains("-ay"))
        .unwrap()
        .clone();
    for w in [
        "metadata_read_only=1",
        "archive=0",
        "read_only_volume_list=[ \"vg0/root\", \"vg0/swap\" ]",
        "\"a|^/dev/mapper/dm_crypt-0$|\"",
        "\"r|.*|\"",
        "-ay --ignoremonitoring --poll n vg0",
    ] {
        assert!(vgc.contains(w), "{w} not in {vgc}");
    }
    // Mounted by fstab: root, /boot, /boot/efi, read-only, no replay.
    assert_eq!(
        f.mounted(),
        [
            ALT.to_string(),
            format!("{ALT}/boot"),
            format!("{ALT}/boot/efi")
        ]
    );
    assert!(f.called(&format!(
        "mount -t ext4 -o ro,noload /dev/mapper/vg0-root {ALT}"
    )));
    // fstab's own options where they shape the tree or its mount (S3): /
    // mounted again with its errors=, the ESP with its umask and utf8.
    let again = f.index(&format!(
        "mount -t ext4 -o ro,noload,errors=remount-ro /dev/mapper/vg0-root {ALT}"
    ));
    assert!(f.index(&format!("umount {ALT}")) < again);
    assert!(f.called(&format!("mount -t ext4 -o ro,noload /dev/vda2 {ALT}/boot")));
    assert!(f.called(&format!(
        "mount -t vfat -o ro,umask=0077,utf8 /dev/vda1 {ALT}/boot/efi"
    )));
    let opts = |t: &str| {
        v.get_arr("mounts")
            .unwrap()
            .iter()
            .find(|m| m.get_str("target") == Some(t))
            .and_then(|m| m.get_str("options"))
            .map(str::to_string)
    };
    assert_eq!(opts("/").as_deref(), Some("ro,noload,errors=remount-ro"));
    assert_eq!(opts("/boot/efi").as_deref(), Some("ro,umask=0077,utf8"));
    assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/mapper/vg0-root"));
    assert_eq!(v.str_at(&["root", "os", "id"]), Some("ubuntu"));
    let swap: Vec<&str> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter_map(|u| u.get_str("kind"))
        .collect();
    assert_eq!(swap, ["swap"]);
    let kinds: Vec<&str> = v
        .get_arr("opened")
        .unwrap()
        .iter()
        .filter_map(|u| u.get_str("kind"))
        .collect();
    assert_eq!(kinds, ["set_ro", "luks", "vg"]);
    assert_eq!(
        v.at(&["opened"]).unwrap().as_array().unwrap()[1].get_str("name"),
        Some("dm_crypt-0")
    );
    assert_eq!(
        v.get_arr("disks").unwrap()[0].get_str("serial"),
        Some("QM001")
    );
    // The state, in order.
    let st = super::state::State::load(&f, STATE).unwrap().unwrap();
    let kinds: Vec<String> = st
        .steps
        .iter()
        .map(|s| s.to_json().get_str("kind").unwrap().to_string())
        .collect();
    assert_eq!(kinds, ["set_ro", "luks", "vg", "mount", "mount", "mount"]);
    // Close: last first, the guard last of all; then nothing to do.
    let n0 = f.calls.borrow().len();
    let (c, d) = super::close(&f, STATE);
    assert_eq!(c, 0, "{}", d.pretty());
    let after: Vec<String> = f.calls.borrow()[n0..]
        .iter()
        .filter(|c| !c.starts_with("zpool list"))
        .cloned()
        .collect();
    let order: Vec<&str> = after.iter().map(|c| c.split(' ').next().unwrap()).collect();
    assert_eq!(
        order,
        [
            "umount",
            "umount",
            "umount",
            "vgchange",
            "cryptsetup",
            "blockdev"
        ]
    );
    all_closed(&f, &["/dev/vda"]);
    let (c, d) = super::close(&f, STATE);
    assert_eq!((c, d.get_bool("nothing_open")), (0, Some(true)));
}

/// The name that the volume of the Void Handbook's full disk encryption is
/// opened under: crypttab has it by the kernel's name, with a key file, and
/// the command line in FILE opens it by `rd.luks.uuid=`.
pub(crate) fn void_handbook_name(file: &str) -> String {
    let line = format!("GRUB_CMDLINE_LINUX_DEFAULT=\"rd.lvm.vg=vg0 rd.luks.uuid={L1}\"\n");
    let tab = "dm_crypt-0   /dev/vda3   /boot/volume.key   luks\n";
    let files = [("etc/crypttab", tab), (file, &line)];
    let f = luks_lvm().content("/dev/mapper/vg0-root", &files);
    let (c, v) = open(&f, &opts(&["QM001"], &[("any", "/run/k")]));
    ok_or_show(c, &v, &f);
    let opened = v.get_arr("opened").unwrap();
    let luks = opened.iter().find(|o| o.get_str("kind") == Some("luks"));
    luks.unwrap().get_str("name").unwrap().to_string()
}

/// QA 24: fstab may write a mount point with slashes and dots the kernel's
/// mount table never has (`/boot/`).  It is mounted, named and unmounted
/// as any other, at the close and when the open stops after it.
#[test]
fn a_mount_point_fstab_writes_with_slashes_and_dots_closes() {
    let o = opts(&["QM001"], &[("any", "/run/k")]);
    for (root, boot, esp) in [
        ("/", "/boot/", "/boot/efi/"),
        ("//", "//boot", "/boot//efi"),
        ("/.", "/./boot", "/boot/./efi/."),
    ] {
        let fstab = FSTAB
            .replace(" /boot/efi ", &format!(" {esp} "))
            .replace(" /boot ", &format!(" {boot} "))
            .replace(" / ", &format!(" {root} "));
        let f = luks_lvm().content("/dev/mapper/vg0-root", &[("etc/fstab", &fstab)]);
        let (c, v) = open(&f, &o);
        ok_or_show(c, &v, &f);
        let targets = |v: &Value| -> Vec<String> {
            let m = v.get_arr("mounts").unwrap().iter();
            m.filter_map(|m| m.get_str("target").map(str::to_string))
                .collect()
        };
        let (c, d) = super::close(&f, STATE);
        assert_eq!(c, 0, "{fstab}{}\n{:?}", d.pretty(), f.mounted());
        all_closed(&f, &["/dev/vda"]);
        assert_eq!(targets(&v), ["/", "/boot", "/boot/efi"]);
        // The root's line is found too: its errors=.
        assert!(f.called(&format!(
            "mount -t ext4 -o ro,noload,errors=remount-ro /dev/mapper/vg0-root {ALT}"
        )));

        let gone = format!("{fstab}UUID=GONE /srv ext4 defaults 0 2\n");
        let f = luks_lvm().content("/dev/mapper/vg0-root", &[("etc/fstab", &gone)]);
        let (c, v) = open(&f, &o);
        assert_eq!((c, refusal(&v).0.as_str()), (1, "fstab_device_missing"));
        all_closed(&f, &["/dev/vda"]);
    }
    // A state file with one as written.
    let f = luks_lvm();
    let target = format!("{ALT}/boot/");
    let argv = ["mount", "-t", "ext4", "/dev/vda2", &target];
    assert!(f.run(&argv).ok() && f.mounted().len() == 1);
    let step = super::state::Step::Mount { target };
    assert_eq!(super::close::undo(&f, &step), Ok(()));
    assert!(f.mounted().is_empty());
}

/// A crypttab name with a byte device-mapper writes as `\xNN` (a letter
/// beyond ASCII, a parenthesis): cryptsetup is given crypttab's name, and
/// the mapping is looked for, given to LVM and closed under the name its
/// node has.
#[test]
fn a_crypttab_name_device_mapper_escapes_opens_and_closes() {
    for (name, node, filter) in [
        ("crypt.root+1", "crypt.root+1", r"crypt\.root\+1"),
        ("donn\u{e9}es", r"donn\xc3\xa9es", r"donn\\\\xc3\\\\xa9es"),
        ("data(1)", r"data\x281\x29", r"data\\\\x281\\\\x29"),
    ] {
        let vda = lsblk_key(&["/dev/vda"]);
        let f = luks_lvm()
            .content(
                "/dev/mapper/vg0-root",
                &[("etc/crypttab", &format!("{name} UUID={L1} none luks\n"))],
            )
            .on(
                &["cryptsetup", "open", name],
                vec![Effect::Answer(
                    vda.clone(),
                    Out::text(&luks_tree(node, false)),
                )],
            )
            .on(
                &["vgchange", "-ay", &format!("\"a|^/dev/mapper/{filter}$|\"")],
                vec![
                    Effect::Answer(vda.clone(), Out::text(&luks_tree(node, true))),
                    Effect::Node("/dev/mapper/vg0-root".into()),
                    Effect::Node("/dev/mapper/vg0-swap".into()),
                ],
            );
        let (c, v) = open(&f, &opts(&["QM001"], &[("any", "/run/k")]));
        ok_or_show(c, &v, &f);
        assert!(f.called(&format!("--key-file /run/k /dev/vda3 {name}")));
        assert!(f.called(&format!("blockdev --getro /dev/mapper/{node}")));
        assert_eq!(
            v.get_arr("opened")
                .unwrap()
                .iter()
                .find(|o| o.get_str("kind") == Some("luks"))
                .and_then(|o| o.get_str("name")),
            Some(name)
        );
        assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/mapper/vg0-root"));
        let (c, d) = super::close(&f, STATE);
        assert_eq!(c, 0, "{name}: {}", d.pretty());
        assert!(f.called(&format!("cryptsetup close {name}")));
        assert!(
            !f.nodes
                .borrow()
                .iter()
                .any(|n| n.starts_with("/dev/mapper/")),
            "{name}: {:?}",
            f.nodes.borrow()
        );
        all_closed(&f, &["/dev/vda"]);
    }
}

/// A name of crypttab's, or of the kernel command line's, that cryptsetup
/// doesn't open a container under (the installed system never did either):
/// passed over, and the container stays open as luks-UUID.
#[test]
fn a_mapping_name_cryptsetup_refuses_is_passed_over() {
    // 26 bytes, and 104 once escaped.
    let long = "\u{437}".repeat(13);
    for (name, why) in [
        (long.as_str(), "Mangled form of the UUID too long for"),
        (
            r"a\x20b(c)",
            "contains mixed mangled and unmangled characters",
        ),
    ] {
        let tab = format!("{name} UUID={L1} none luks\n");
        let entry = format!("options rd.luks.name={L1}={name} root=/dev/mapper/vg0-root rw\n");
        for (tab, entry) in [(tab.as_str(), ""), ("", entry.as_str())] {
            let f = luks_lvm()
                .content("/dev/mapper/vg0-root", &[("etc/crypttab", tab)])
                .content("/dev/vda1", &[("loader/entries/arch.conf", entry)])
                .words(&["cryptsetup", "open", name], Out::fail(1, why));
            let (c, v) = open(&f, &opts(&["QM001"], &[("any", "/run/k")]));
            ok_or_show(c, &v, &f);
            assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/mapper/vg0-root"));
            assert!(f.called(&format!("/dev/vda3 luks-{L1}")));
            assert!(!f.called(&format!("/dev/vda3 {name}")));
            let noted = v.get_arr("notes").unwrap().iter().any(|n| {
                n.as_str()
                    == Some(&format!(
                        "crypttab names a mapping {name:?}, which can't be used"
                    ))
            });
            assert_eq!(noted, !tab.is_empty(), "{}", v.pretty());
            let (c, d) = super::close(&f, STATE);
            assert_eq!(c, 0, "{name}: {}", d.pretty());
            all_closed(&f, &["/dev/vda"]);
        }
    }
}

/// Nor is it used where fstab has it for `/`, or for a volume that `/` isn't
/// on.
#[test]
fn a_name_that_cannot_be_used_is_passed_over_for_every_volume() {
    let long = "\u{437}".repeat(13);
    let map = "UUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n";
    let slash = crate::sys::dm_escaped(&long);
    let fstab = format!("/dev/mapper/{slash} / ext4 defaults 0 1\n{map}");
    assert_eq!(two_luks(&[("etc/fstab", &fstab)], &[]), "luks-L1, luks-L2");
    let grub = format!("GRUB_CMDLINE_LINUX=\"rd.luks.name={L2}={long}\"\n");
    let files = [("etc/default/grub", grub.as_str())];
    assert_eq!(two_luks(&files, &[]), "cryptroot, luks-L2");
}

/// The installed system's crypttab and mdadm.conf are read though a byte in
/// them isn't UTF-8: a Latin-1 comment costs no line, and a name that has
/// one is passed over.
#[test]
fn a_latin_1_byte_costs_no_line_of_crypttab_or_mdadm_conf() {
    let t = crate::testutil::Tree::new("source-latin1");
    let real = super::host::RealHost {
        log_path: t.p("/log").to_string_lossy().into_owned(),
    };
    let read = |parts: &[&[u8]]| {
        t.file("/f", parts.concat());
        real.read(&t.p("/f").to_string_lossy()).expect("not read")
    };
    let noted = |v: &Value, note: &str| {
        let mut notes = v.get_arr("notes").unwrap().iter();
        notes.any(|n| n.as_str() == Some(note))
    };
    for (name, used) in [(&b"dm_crypt-0"[..], true), (b"donn\xe9es", false)] {
        let end = b" none luks # \xe0 garder\n";
        let tab = read(&[b"# cl\xe9 USB\n", name, b" UUID=", L1.as_bytes(), end]);
        let f = luks_lvm().content("/dev/mapper/vg0-root", &[("etc/crypttab", &tab)]);
        let (c, v) = open(&f, &opts(&["QM001"], &[("any", "/run/k")]));
        ok_or_show(c, &v, &f);
        assert_eq!(f.called("/dev/vda3 dm_crypt-0"), used, "{tab}");
        let note = "crypttab names a mapping \"donn\u{fffd}es\", which can't be used";
        assert_eq!(noted(&v, note), !used, "{}", v.pretty());
    }
    for (name, used) in [(&b"/dev/md0"[..], true), (b"/dev/md/donn\xe9es", false)] {
        let end = b" UUID=aaaaaaaa:bbbbbbbb:cccccccc:dddddddd\n";
        let conf = read(&[b"# cl\xe9 USB\nARRAY ", name, end]);
        let f = md_fake(&[("/dev/vda1", 40), ("/dev/vdb1", 40)], 2, Out::text(""))
            .content("/dev/md127", &[("etc/mdadm/mdadm.conf", &conf)])
            .real("/dev/md0", "/dev/md127");
        let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(f.called("--run /dev/md0 "), used, "{conf}");
        let note = "mdadm.conf names an array \"/dev/md/donn\u{fffd}es\", which isn't used";
        assert_eq!(noted(&v, note), !used, "{}", v.pretty());
    }
}

#[test]
fn the_stick_and_disks_in_use_are_refused() {
    let f = luks_lvm();
    let (c, v) = open(&f, &opts(&["sda"], &[]));
    assert_eq!(c, 1);
    assert_eq!(refusal(&v).0, "is_stick");
    assert!(!f.called("blockdev"));
    assert!(!f.files.borrow().contains_key(STATE));
    // A disk with a mount on it.
    let f = Fake::new().exact(
        &lsblk_key(&[]),
        Out::text(&tree(&[n("/dev/vdb", "disk", "").kid(
            n("/dev/vdb1", "part", "ext4").set("mountpoints", vec![Value::from("/media/x")]),
        )])),
    );
    let (_, v) = open(&f, &opts(&["/dev/vdb"], &[]));
    assert_eq!(refusal(&v).0, "in_use");
    // Something open on it already, a partition, a disk not here.
    let f = Fake::new().exact(
        &lsblk_key(&[]),
        Out::text(&tree(&[n("/dev/vdb", "disk", "").kid(
            n("/dev/vdb1", "part", "crypto_LUKS").kid(n("/dev/mapper/x", "crypt", "")),
        )])),
    );
    assert_eq!(refusal(&open(&f, &opts(&["vdb"], &[])).1).0, "in_use");
    assert_eq!(refusal(&open(&f, &opts(&["vdb1"], &[])).1).0, "not_a_disk");
    assert_eq!(
        refusal(&open(&f, &opts(&["SERIAL9"], &[])).1).0,
        "no_such_disk"
    );
    assert!(!f.called("blockdev"));
}

#[test]
fn a_second_open_is_refused_and_leaves_the_first_alone() {
    let f = luks_lvm().file(STATE, "{\"format\": \"bko-holt-source-state\"}");
    let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "already_open"));
    assert_eq!(
        f.files.borrow().get(STATE).map(String::as_str),
        Some("{\"format\": \"bko-holt-source-state\"}")
    );
    assert!(!f.called("blockdev"));
}

#[test]
fn luks_without_a_typable_keyslot_stops_d5() {
    let f = luks_lvm().text(
        &[
            "cryptsetup",
            "luksDump",
            "--dump-json-metadata",
            "/dev/vda3",
        ],
        r#"{"keyslots":{"1":{}},"tokens":{"0":{"type":"systemd-tpm2","keyslots":["1"]}}}"#,
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
    assert_eq!(c, 1);
    let (code, text) = refusal(&v);
    assert_eq!(code, "luks_machine_only");
    assert!(
        text.contains("systemd-tpm2") && text.contains("D5"),
        "{text}"
    );
    assert!(!f.called("cryptsetup open"));
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn luks_with_no_key_that_opens_it_closes_everything() {
    let f = luks_lvm().words(
        &["cryptsetup", "open"],
        Out::fail(2, "No key available with this passphrase."),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("a", "/run/k"), ("b", "/run/k2")]));
    assert_eq!(c, 1);
    let (code, text) = refusal(&v);
    assert_eq!(code, "no_key");
    assert!(text.contains("No key available"), "{text}");
    // Both files tried; no mapping left.
    assert!(f.called("--key-file /run/k /dev/vda3") && f.called("--key-file /run/k2 /dev/vda3"));
    all_closed(&f, &["/dev/vda"]);
    // No key file at all.
    let f = luks_lvm();
    assert_eq!(refusal(&open(&f, &opts(&["vda"], &[])).1).0, "no_key");
}

#[test]
fn the_key_named_for_a_volume_is_tried_first() {
    let mut f = luks_lvm();
    f.hooks
        .retain(|(w, _)| !w.contains(&"vgchange".to_string()));
    let o = opts(&["vda"], &[("other", "/run/k2"), (L1, "/run/k")]);
    let f = f.words(
        &["cryptsetup", "open", "/run/k2"],
        Out::fail(2, "No key available"),
    );
    let _ = open(&f, &o);
    let calls = f.calls.borrow();
    let first = calls
        .iter()
        .find(|c| c.starts_with("cryptsetup open"))
        .unwrap();
    assert!(first.contains("/run/k /dev/vda3"), "{first}");
}

// ---- md -------------------------------------------------------------------------

const MD_U: &str = "aaaaaaaa:bbbbbbbb:cccccccc:dddddddd";

fn md_fake(members: &[(&str, u64)], ndev: u32, assemble: Out) -> Fake {
    let disks: Vec<N> = members
        .iter()
        .map(|(p, _)| {
            let d = p.trim_end_matches('1');
            n(d, "disk", "").kid(n(p, "part", "linux_raid_member").uuid(MD_U))
        })
        .collect();
    let with_md: Vec<N> = members
        .iter()
        .map(|(p, _)| {
            let d = p.trim_end_matches('1');
            n(d, "disk", "").kid(
                n(p, "part", "linux_raid_member").kid(
                    n("/dev/md127", "raid1", "ext4")
                        .uuid("M1")
                        .set("maj:min", "9:127"),
                ),
            )
        })
        .collect();
    let paths: Vec<&str> = members
        .iter()
        .map(|(p, _)| p.trim_end_matches('1'))
        .collect();
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&tree(&disks)))
        .exact(&lsblk_key(&paths), Out::text(&tree(&disks)))
        .words(&["mdadm", "--assemble"], assemble)
        .on(
            &["mdadm", "--assemble"],
            vec![Effect::Answer(
                lsblk_key(&paths),
                Out::text(&tree(&with_md)),
            )],
        )
        .on(
            &["mdadm", "--stop"],
            vec![Effect::Answer(lsblk_key(&paths), Out::text(&tree(&disks)))],
        )
        .real("/dev/md/root", "/dev/md127")
        .file("/sys/block/md127/md/array_state", "readonly\n")
        .file("/sys/block/md127/md/sync_action", "idle\n")
        .content(
            "/dev/md127",
            &[
                ("etc/fstab", "UUID=M1 / ext4 defaults 0 1\n"),
                ("usr/lib/os-release", "ID=debian\n"),
                (
                    "etc/mdadm/mdadm.conf",
                    "ARRAY /dev/md/root metadata=1.2 UUID=aaaaaaaa:bbbbbbbb:cccccccc:dddddddd\n",
                ),
            ],
        )
        .text(
            &["dumpe2fs", "-h", "/dev/md127"],
            "Filesystem features:      has_journal\n",
        )
        .text(
            &[
                "lsblk",
                "-J",
                "-s",
                "-p",
                "-o",
                "NAME,KNAME,TYPE",
                "/dev/md127",
            ],
            &tree(&[n("/dev/md127", "raid1", "")]),
        );
    for (p, ev) in members {
        f = f.text(
            &["mdadm", "--examine", "--export", p],
            &format!("MD_LEVEL=raid1\nMD_DEVICES={ndev}\nMD_NAME=host:root\nMD_UUID={MD_U}\nMD_EVENTS={ev}\n"),
        );
    }
    f
}

/// The GPT in an array, damaged: judged as a disk's is.
#[test]
fn an_array_whose_gpt_the_kernel_refuses_is_named() {
    use crate::parttable::build::{GptSpec, write_gpt};
    let mut img = vec![0u8; 4 << 20];
    let part = (
        "0fc63daf-8483-4772-8e79-3d69d8477de4",
        "cafe0000-0000-4000-8000-000000000001",
        2048,
        2057,
        0,
        "",
    );
    let spec = GptSpec {
        disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
        parts: vec![part],
    };
    write_gpt(&mut img, 512, &spec);
    let mut bad = img.clone();
    bad[512..1024].fill(0);
    let mut lost = bad.clone();
    lost[(4 << 20) - 512..].fill(0);
    let fake = |bytes: &[u8], line: &str| {
        let root = || n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "ext4").uuid("R1"));
        let m = || n("/dev/vdb", "disk", "linux_raid_member").uuid(MD_U);
        let array = n("/dev/md127", "raid1", "").set("maj:min", "9:127");
        let (alone, with) = (tree(&[root(), m()]), tree(&[root(), m().kid(array)]));
        let paths = ["/dev/vda", "/dev/vdb"];
        let tab = format!("UUID=R1 / ext4 defaults 0 1\n{line}");
        let export =
            format!("MD_LEVEL=raid1\nMD_DEVICES=1\nMD_NAME=host:0\nMD_UUID={MD_U}\nMD_EVENTS=4\n");
        let mut f = clean_ext(Fake::new(), &["/dev/vda1"])
            .exact(&lsblk_key(&[]), Out::text(&alone))
            .exact(&lsblk_key(&paths), Out::text(&alone))
            .words(&["mdadm", "--assemble"], Out::text(""))
            .on(
                &["mdadm", "--assemble"],
                vec![Effect::Answer(lsblk_key(&paths), Out::text(&with))],
            )
            .on(
                &["mdadm", "--stop"],
                vec![Effect::Answer(lsblk_key(&paths), Out::text(&alone))],
            )
            .text(&["mdadm", "--examine", "--export", "/dev/vdb"], &export)
            .real("/dev/md/0", "/dev/md127")
            .file("/sys/block/md127/md/array_state", "readonly\n")
            .file("/sys/block/md127/md/sync_action", "idle\n")
            .file("/sys/block/md127/size", "8192\n")
            .file("/sys/block/vdb/size", "8192\n")
            .content(
                "/dev/vda1",
                &[("etc/fstab", &tab), ("etc/os-release", "ID=debian\n")],
            );
        f.dev_bytes.insert("/dev/md127".into(), bytes.to_vec());
        f
    };
    let o = opts(&["vda", "vdb"], &[]);
    let allow = Opts {
        allow_uncovered: true,
        ..opts(&["vda", "vdb"], &[])
    };
    let what = "/dev/md127: the primary copy of its GPT is damaged";
    let (c, v) = open(&fake(&bad, ""), &o);
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "partitions_unread"), "{text}");
    for w in [
        what,
        "assemble the array by hand",
        "leave the array's disks out",
        "--allow-uncovered",
    ] {
        assert!(text.contains(w), "{w}: {text}");
    }
    for (bytes, o, what) in [
        (&bad, &allow, what),
        (&lost, &o, "no copy of its GPT can be read"),
    ] {
        let f = fake(bytes, "");
        let (c, v) = open(&f, o);
        ok_or_show(c, &v, &f);
        let notes = v.get_arr("notes").unwrap();
        let said = |n: &&Value| n.as_str().is_some_and(|n| n.contains(what));
        assert_eq!(notes.iter().filter(said).count(), 1, "{notes:?}");
        let listed = |u: &&Value| u.get_str("name") == Some("/dev/md127");
        assert_eq!(
            v.get_arr("unmounted")
                .unwrap()
                .iter()
                .filter(listed)
                .count(),
            1
        );
        let (_, v) = open(&fake(bytes, "UUID=D1 /srv ext4 defaults 0 2\n"), o);
        let (code, text) = refusal(&v);
        assert_eq!(code, "fstab_device_missing", "{text}");
        assert!(
            text.contains("; it may be on /dev/md127: ")
                && text.contains(what.trim_start_matches("/dev/md127: ")),
            "{text}"
        );
    }
    // One with nothing in it.
    let f = fake(&vec![0u8; 4 << 20], "");
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    assert!(!v.compact().contains("GPT"), "{}", v.pretty());
}

/// What `mdadm --examine --export` says of DEV, in a RAID1 of two.
fn md_export(dev: &str, events: u64) -> String {
    format!(
        "MD_LEVEL=raid1\nMD_DEVICES=2\nMD_NAME=host:0\nMD_UUID={MD_U}\nMD_DEV_UUID={dev}\nMD_EVENTS={events}\n"
    )
}

/// The whole disk D, with an md superblock.
fn md_disk(d: &str) -> N {
    n(d, "disk", "linux_raid_member").uuid(MD_U)
}

/// DISK, or an array, with `md_half`'s partitions: STEM and their numbers.
fn md_parts(disk: N, stem: &str) -> N {
    disk.kid(n(&format!("{stem}1"), "part", "vfat").uuid("E1"))
        .kid(n(&format!("{stem}2"), "part", "ext4").uuid("R1"))
}

/// The member DISK, `source open`'s snapshot of it and ARRAY on that.
fn md_holds(disk: N, array: &N) -> N {
    let name = disk.o[0].1.as_str().unwrap();
    let snap = name.replace("/dev/", "/dev/mapper/bko-src-md-");
    disk.kid(n(&snap, "dm", "linux_raid_member").kid(array.clone()))
}

/// Whole DISKS as lsblk shows them, each with its bytes and `md_export`'s
/// words; RUNS: as it shows them while an array runs.
fn md_rig(disks: &[(N, Vec<u8>, String)], runs: &[N]) -> Fake {
    md_rig_on(Fake::new(), disks, runs)
}

/// `md_rig` with the rest of the machine F.
fn md_rig_on(f: Fake, disks: &[(N, Vec<u8>, String)], runs: &[N]) -> Fake {
    let nodes: Vec<N> = disks.iter().map(|d| d.0.clone()).collect();
    let paths: Vec<&str> = nodes.iter().map(|d| d.o[0].1.as_str().unwrap()).collect();
    let (off, on) = (Out::text(&tree(&nodes)), Out::text(&tree(runs)));
    let key = lsblk_key(&paths);
    let mut f = f
        .exact(&lsblk_key(&[]), off.clone())
        .exact(&key, off.clone())
        .words(&["mdadm", "--assemble"], Out::text(""))
        .on(
            &["mdadm", "--assemble"],
            vec![Effect::Answer(key.clone(), on)],
        )
        .on(&["mdadm", "--stop"], vec![Effect::Answer(key.clone(), off)])
        .real("/dev/md/0", "/dev/md127")
        .real("/dev/md0", "/dev/md127")
        .file("/sys/block/md127/md/array_state", "readonly\n")
        .file("/sys/block/md127/md/sync_action", "idle\n");
    for (d, (_, bytes, export)) in paths.iter().zip(disks) {
        f = f.text(&["mdadm", "--examine", "--export", d], export);
        f.dev_bytes.insert((*d).into(), bytes.clone());
    }
    f
}

/// An installed system on DEV, an ext4 with UUID, with the LINES its fstab
/// has besides its own.
fn md_os(f: Fake, dev: &str, uuid: &str, lines: &str) -> Fake {
    let fstab = format!("UUID={uuid} / ext4 defaults 0 1\n{lines}");
    clean_ext(f, &[dev]).content(
        dev,
        &[
            ("etc/fstab", &fstab),
            ("etc/os-release", "ID=debian\nVERSION_ID=13\n"),
            ("boot/efi/.k", ""),
            ("srv/.k", ""),
        ],
    )
}

/// Whole disks (each with its bytes) of a RAID1 that is partitioned inside: an
/// ESP and a root.  With metadata 1.0 and 0.90 the kernel shows them on each
/// disk (QA 25).  FSTYPE is what blkid makes of the disks.
fn md_of_disks(disks: &[(&str, Vec<u8>)], fstype: &str) -> Fake {
    let node = |d: &str| md_parts(n(d, "disk", fstype).uuid(MD_U), d);
    let rig: Vec<_> = (disks.iter())
        .map(|(d, bytes)| (node(d), bytes.clone(), String::new()))
        .collect();
    let mut f = md_rig(&rig, &[]);
    for (d, _) in disks {
        let esp = "UUID=E1 /boot/efi vfat defaults 0 1\n";
        f = md_os(f, &format!("{d}2"), "R1", esp)
            .content(&format!("{d}1"), &[("EFI/debian/shimx64.efi", "x")]);
        f = on_disk(f, &format!("{d}1"), d);
    }
    f
}

/// When `md_half`'s root was last written, 5 seconds before the array:
/// 2026-11-04T21:44:00Z.
const MD_WROTE: u32 = 1_793_828_640;

/// Makes AT the time the ext4 in IMG's second partition was last written.
fn md_wrote(img: &mut [u8], at: u32) {
    img[4096 * 512 + 1024 + 48..][..4].copy_from_slice(&at.to_le_bytes());
}

/// A whole disk of 16384 sectors, the array's device NO of a RAID1 of two
/// with metadata VERSION, which takes 16128 of them: a GPT with
/// `md_of_disks`' partitions, and what is on them.
fn md_half(version: &str, no: u32) -> Vec<u8> {
    use crate::parttable::build::{GptSpec, write_gpt};
    use crate::probe::{ext, fat, md::sample};
    let mut img = sample::disk(version, 16384, 1, 16128);
    let spec = GptSpec {
        disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
        parts: vec![
            (
                crate::parttable::ESP,
                "cafe0000-0000-4000-8000-000000000001",
                2048,
                4095,
                0,
                "",
            ),
            (
                "0fc63daf-8483-4772-8e79-3d69d8477de4",
                "cafe0000-0000-4000-8000-000000000002",
                4096,
                14335,
                0,
                "",
            ),
        ],
    };
    write_gpt(&mut img[..16128 * 512], 512, &spec);
    for (at, fs) in [
        (2048, fat::sample::fat32(2048, 7, "EFI")),
        (4096, ext::sample::image(0x4, 0x40, 0, "root")),
    ] {
        img[at * 512..][..fs.len()].copy_from_slice(&fs);
    }
    md_wrote(&mut img, MD_WROTE);
    sample::mark(&mut img, version, no, &[0, 1], 40, sample::UPDATED);
    img
}

/// A disk with an MBR of its own, made since it was the device NO of an
/// array whose disks had ROLES: two partitions, in what that array took.
fn md_own_mbr(version: &str, level: i32, no: u32, roles: &[u16], events: u64) -> Vec<u8> {
    use crate::probe::md::sample;
    let mut img = sample::disk(version, 16384, level, 16128);
    for (slot, start, n) in [(0, 2048, 2048), (1, 4096, 10240)] {
        crate::parttable::build::mbr_entry(&mut img[..512], slot, 0, 0x83, start, n);
    }
    sample::mark(&mut img, version, no, roles, events, sample::UPDATED);
    img
}

/// `md_half`'s array with metadata VERSION, for people.
fn md_array(version: &str) -> String {
    let (name, uuid) = match version {
        "1.0" => (" host:0", "30313233:34353637:38393a3b:3c3d3e3f"),
        _ => ("", "30313233:00000000:00000000:00000000"),
    };
    format!("RAID1 (md array{name}, metadata {version}, UUID {uuid}")
}

/// What the refusal of two halves says to do, where DEV was written to last.
fn md_without(dev: &str, other: &str) -> String {
    format!(
        "{dev} was written to last: back up from {dev} without {other} (no --disk for it, or disconnect it): make sure that this machine runs on that one (lsblk in the running system shows which), or back up the running system"
    )
}

/// The same where that can't be told, and where they are the same in all that
/// tells.
const MD_UNTOLD: &str = "which was written to last can't be told: back up from the one this machine runs on now (lsblk in the running system shows which) without the other (no --disk for it, or disconnect it), or back up the running system";
const MD_EITHER: &str = "nothing tells them apart: back up from /dev/vda or /dev/vdb without the other (no --disk for it, or disconnect it): either will do if this machine runs on that array, else take the one it runs on (lsblk in the running system shows which), or back up the running system";

/// Opens the disk D, whose bytes are IMG, alone: as a plain disk, with all
/// that is on it, and a note that it is a half.
fn md_opens_alone(d: &str, img: &[u8], fstype: &str) {
    let f = md_of_disks(&[(d, img.to_vec())], fstype);
    let (c, v) = open(&f, &opts(&[&d[5..]], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "dev"]), Some(&*format!("{d}2")));
    assert_eq!(f.mounted(), [ALT, &format!("{ALT}/boot/efi")]);
    for none in ["degraded", "unmounted"] {
        assert_eq!(v.get_arr(none).unwrap().len(), 0, "{}", v.pretty());
    }
    assert!(!f.called("mdadm"));
    let notes = v.get("notes").unwrap().compact();
    let half = ", but opened as a disk of its own; if this machine runs on that array, the backup is of one half of it, maybe an old one, which bko-holt load restores as a plain disk";
    assert_eq!(notes.matches(half).count(), 1, "{notes}");
}

/// QA 25: each disk of a RAID1 whose data starts where the disk does shows the
/// partitions that are inside.  Each was opened as an ordinary disk: "two
/// installed systems", and with one of the two left out, as that said to, the
/// other half, stale or not.  Load makes no partitions in an array, but those
/// of one disk: more than one is refused, however alike they are.
#[test]
fn the_disks_of_a_raid1_that_is_partitioned_inside_are_refused() {
    // (Without a type: udev's blkid didn't run, or failed.)
    for (version, fstype) in [
        ("1.0", "linux_raid_member"),
        ("0.90", "linux_raid_member"),
        ("1.0", ""),
        ("0.90", ""),
    ] {
        let disks = [
            ("/dev/vda", md_half(version, 0)),
            ("/dev/vdb", md_half(version, 1)),
        ];
        let f = md_of_disks(&disks, fstype);
        let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
        assert_eq!(c, 1, "{version}: opened {}", v.pretty());
        let (code, text) = refusal(&v);
        assert_eq!(code, "md_unhandled", "{version}: {text}");
        let why = format!(
            "/dev/vda and /dev/vdb are marked as disks of one {}) with partitions inside, a layout bko-holt load can't restore, but one disk has everything; {MD_EITHER}",
            md_array(version)
        );
        assert_eq!(text, why);
        assert!(!f.called("mdadm") && !f.called("mount "), "{version}");
        all_closed(&f, &["/dev/vda", "/dev/vdb"]);
        for (d, img) in &disks {
            md_opens_alone(d, img, fstype);
        }
    }
}

/// One that lost its table shows no partitions, but has all that the other
/// one has, and may be the newer: that other one was opened, as if it were all.
#[test]
fn a_half_that_lost_its_table_is_refused_with_the_other() {
    for version in ["1.0", "0.90"] {
        let mut lost = md_half(version, 0);
        lost[..2048 * 512].fill(0);
        let vdb = || md_parts(md_disk("/dev/vdb"), "/dev/vdb");
        let rig = [
            (md_disk("/dev/vda"), lost, md_export("/dev/vda", 40)),
            (vdb(), md_half(version, 1), String::new()),
        ];
        let array = n("/dev/md127", "raid1", "").uuid("");
        let runs = [md_holds(md_disk("/dev/vda"), &array), vdb()];
        let f = md_rig(&rig, &runs).content("/dev/vdb1", &[("EFI/debian/shimx64.efi", "x")]);
        let f = md_os(
            f,
            "/dev/vdb2",
            "R1",
            "UUID=E1 /boot/efi vfat defaults 0 1\n",
        );
        let f = on_disk(f, "/dev/vdb1", "/dev/vdb");
        let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
        assert_eq!(c, 1, "{version}: opened {}", v.pretty());
        let (code, text) = refusal(&v);
        assert_eq!(code, "md_unhandled", "{version}: {text}");
        let says = "/dev/vda and /dev/vdb are marked as disks of one RAID1";
        assert!(text.starts_with(says), "{text}");
        assert!(!f.called("mdadm"), "{version}");
    }
}

/// --allow-uncovered lists what the installed system doesn't mount: not the
/// other half of what it is on, which may be the one that is up to date.
#[test]
fn allow_uncovered_opens_no_half_of_the_systems_own_array() {
    let disks = ["/dev/vda", "/dev/vdb"].map(|d| (d, md_half("1.0", u32::from(d != "/dev/vda"))));
    let o = Opts {
        allow_uncovered: true,
        ..opts(&["vda", "vdb"], &[])
    };
    let refused = |f: &Fake, code: &str| {
        let (is, text) = refusal(&open(f, &o).1);
        assert_eq!(is, code, "{text}");
        assert!(text.contains("are marked as disks of one RAID1"), "{text}");
        let (_, way) = MD_EITHER.split_once(": ").unwrap();
        assert!(text.ends_with(way), "{text}");
        all_closed(f, &["/dev/vda", "/dev/vdb"]);
    };
    let mut f = md_of_disks(&disks, "linux_raid_member");
    refused(&f, "two_roots");
    // An XFS's twin doesn't mount beside it.
    f.content.remove("/dev/vdb2");
    refused(&f, "md_unhandled");
}

/// Machines with a device of their root on /dev/vdb: the second of a btrfs, of
/// the PVs of an LV and of a pool, and `ABRoot`'s present root.
fn roots_on_vdb() -> Vec<(&'static str, Fake, Vec<N>)> {
    let part = |d: &str, fstype: &str, uuid: &str| n(d, "part", fstype).uuid(uuid);
    let on_two = |a: N, b: N| {
        let vda = n("/dev/vda", "disk", "").kid(a);
        vec![vda, md_disk("/dev/vdb").kid(b)]
    };
    let release = ("etc/os-release", "ID=debian\n");
    let mut rigs = Vec::new();

    let names = ["/dev/vda2", "/dev/vdb2"];
    let both = &[(1, "FS1"), (2, "FS1")][..];
    let devs = [
        (names[0], "FS1", 1, 23, both),
        (names[1], "FS1", 2, 23, both),
    ];
    let top = format!("{WORK}/top-FS1");
    let f = seeded_devs(Fake::new(), &names, &devs)
        .text(
            &["btrfs", "subvolume", "get-default", &top],
            "ID 5 (FS_TREE)\n",
        )
        .text(&["btrfs", "subvolume", "list", "-q", &top], "")
        .text(&["btrfs", "inspect-internal", "rootid", ALT], "5\n")
        .content(
            names[0],
            &[("etc/fstab", "UUID=FS1 / btrfs defaults 0 0\n"), release],
        );
    let [a, b] = names.map(|d| part(d, "btrfs", "FS1"));
    rigs.push(("btrfs", f, on_two(a, b)));

    let lv = "/dev/mapper/vg0-root";
    let pvs = names.map(|d| part(d, "LVM2_member", ""));
    let disks = lsblk_key(&["/dev/vda", "/dev/vdb", "/dev/vdc"]);
    let mut active = vec![Effect::Node(lv.into())];
    active.extend(pvs.iter().map(|pv| {
        let with = pv.clone().kid(n(lv, "lvm", "ext4").uuid("R1"));
        let [is, with] = [pv, &with].map(|n| n.json().compact());
        Effect::Edit(disks.clone(), is, with)
    }));
    let lvs = DATA_LV.replace("data", "root");
    let f = clean_ext(Fake::new(), &[lv])
        .words(&["vgs", "--reportformat"], Out::text(&lvm_vgs()))
        .words(&["lvs", "--reportformat"], Out::text(&lvs))
        .words(&["vgchange", "-ay"], Out::text(""))
        .on(&["vgchange", "-ay"], active)
        .content(
            lv,
            &[("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n"), release],
        );
    let [a, b] = pvs;
    rigs.push(("LVM", f, on_two(a, b)));

    let f = zfs_fake("ONLINE");
    for (k, o) in f.exact.take() {
        let k = k.replace("-d /dev/vda3", "-d /dev/vda3 -d /dev/vdb2");
        f.exact.borrow_mut().insert(k, o);
    }
    let [a, b] =
        ["/dev/vda3", "/dev/vdb2"].map(|d| n(d, "part", "zfs_member").set("label", "rpool"));
    let mut disks = on_two(part("/dev/vda1", "vfat", "EF"), b);
    disks[0] = disks[0].clone().kid(a);
    rigs.push(("ZFS", f, disks));

    let root = [
        ("etc/fstab", "LABEL=vos-boot /boot ext4 defaults 0 2\n"),
        release,
        ("boot/.k", ""),
        ("var/.k", ""),
    ];
    let grub = "menuentry 'Vanilla OS' {\n  configfile \"/abroot/vos-b/grub.cfg\"\n}\n";
    let mut f = Fake::new();
    let mut disk = md_disk("/dev/vdb");
    for (d, label, files) in [
        ("/dev/vdb1", "vos-boot", &[("grub/grub.cfg", grub)][..]),
        ("/dev/vdb2", "vos-a", &root),
        ("/dev/vdb3", "vos-b", &root),
        ("/dev/vdb4", "vos-var", &[("lib/x", "")]),
    ] {
        disk = disk.kid(part(d, "ext4", label).set("label", label));
        f = on_disk(clean_ext(f, &[d]), d, "/dev/vdb").content(d, files);
    }
    rigs.push(("ABRoot", f, vec![disk]));
    rigs
}

/// The system is on each disk that a device of its root is on, not on the first
/// alone.  With one of those a half of a RAID1, --allow-uncovered opened it,
/// though the other half (vdc), which had only lost its table, was here too.
#[test]
fn allow_uncovered_opens_no_system_with_a_device_on_a_half() {
    let mut opened = Vec::new();
    for (what, f, nodes) in roots_on_vdb() {
        let (half, mut lost) = (md_half("1.0", 0), md_half("1.0", 1));
        lost[..2048 * 512].fill(0);
        let mut rig: Vec<_> = (nodes.iter())
            .map(|d| match d.o[0].1.as_str() {
                Some("/dev/vdb") => (d.clone(), half.clone(), String::new()),
                _ => (d.clone(), vec![0; 512], String::new()),
            })
            .collect();
        let vdc = md_disk("/dev/vdc");
        let array = n("/dev/md127", "raid1", "").uuid("");
        let runs = [&nodes[..], &[md_holds(vdc.clone(), &array)]].concat();
        rig.push((vdc, lost, md_export("/dev/vdc", 40)));
        let f = md_rig_on(f, &rig, &runs);
        let disks: Vec<&str> = (rig.iter())
            .map(|d| &d.0.o[0].1.as_str().unwrap()[5..])
            .collect();
        let o = Opts {
            allow_uncovered: true,
            ..opts(&disks, &[("rpool/ROOT", "/run/k")])
        };
        let (c, v) = open(&f, &o);
        if c == 0 {
            opened.push(what);
            continue;
        }
        let (code, text) = refusal(&v);
        assert_eq!(code, "md_unhandled", "{what}: {text}");
        let says = "/dev/vdb and /dev/vdc are marked as disks of one RAID1 (";
        assert!(text.starts_with(says), "{what}: {text}");
        all_closed(&f, &["/dev/vdb", "/dev/vdc"]);
    }
    assert_eq!(opened, [""; 0], "opened");
}

/// A btrfs built on a seed device has files of the system on that one's disk
/// as well (QA 66).  Of a seed on a RAID1 that is partitioned inside, the array
/// is looked at first: its disks' seeds are no copies to disconnect, nor is the
/// seed away where its disk shows no partitions.  And --allow-uncovered opened
/// the system with one disk's seed, though the other had only lost its table.
#[test]
fn a_seed_device_on_a_raid1_is_the_arrays_first() {
    let marked = "/dev/vdb and /dev/vdc are marked as disks of one RAID1";
    let disk = |d: &str| {
        let mut img = md_own_mbr("1.0", 1, u32::from(d != "/dev/vdb"), &[0, 1], 40);
        let seed = crate::probe::btrfs::sample::image("", 0);
        img[4096 * 512..][..seed.len()].copy_from_slice(&seed);
        (md_disk(d), img, md_export(d, 40))
    };
    let shows = |d: &str| {
        let (node, img, export) = disk(d);
        let seed = n(&format!("{d}2"), "part", "btrfs").uuid("SEED");
        (node.kid(seed), img, export)
    };
    let lost = |d: &str| {
        let (node, mut img, export) = disk(d);
        img[..512].fill(0);
        (node, img, export)
    };
    let both = || vec![shows("/dev/vdb"), shows("/dev/vdc")];
    for (seeds, allow_uncovered, code, says) in [
        (both(), false, "md_unhandled", marked),
        (both(), true, "btrfs_copies", marked),
        (
            vec![shows("/dev/vdb"), lost("/dev/vdc")],
            true,
            "md_unhandled",
            marked,
        ),
        (
            vec![disk("/dev/vdb")],
            false,
            "partitions_unread",
            "blockdev --rereadpt /dev/vdb",
        ),
        (vec![shows("/dev/vdb")], false, "", ""),
    ] {
        let vda = n("/dev/vda", "disk", "").kid(n("/dev/vda2", "part", "btrfs").uuid("FS1"));
        let mut rig = vec![(vda, vec![0; 512], String::new())];
        rig.extend(seeds);
        let names: Vec<String> = (rig.iter())
            .flat_map(|d| d.0.kids.iter())
            .map(|k| k.o[0].1.as_str().unwrap().to_string())
            .collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let devs: Vec<SeededDev<'_>> = (names.iter())
            .map(|d| match *d {
                "/dev/vda2" => (*d, "FS1", 2, 23, &[(1, "SEED"), (2, "FS1")][..]),
                _ => (*d, "SEED", 1, 10, &[(1, "SEED")][..]),
            })
            .collect();
        let array = n("/dev/md127", "raid1", "").uuid("");
        let runs: Vec<N> = (rig.iter())
            .map(|d| match d.0.kids.len() {
                0 => md_holds(d.0.clone(), &array),
                _ => d.0.clone(),
            })
            .collect();
        let top = format!("{WORK}/top-FS1");
        let f = md_rig(&rig, &runs)
            .text(
                &["btrfs", "subvolume", "get-default", &top],
                "ID 5 (FS_TREE)\n",
            )
            .text(&["btrfs", "subvolume", "list", "-q", &top], "")
            .text(&["btrfs", "inspect-internal", "rootid", ALT], "5\n")
            .content(
                "/dev/vda2",
                &[
                    ("etc/fstab", "UUID=FS1 / btrfs defaults 0 0\n"),
                    ("etc/os-release", "ID=debian\n"),
                ],
            );
        let f = seeded_devs(on_disk(f, "/dev/vda2", "/dev/vda"), &names, &devs);
        let disks: Vec<&str> = (rig.iter())
            .map(|d| &d.0.o[0].1.as_str().unwrap()[5..])
            .collect();
        let o = Opts {
            allow_uncovered,
            ..opts(&disks, &[])
        };
        let (c, v) = open(&f, &o);
        if code.is_empty() {
            ok_or_show(c, &v, &f);
            assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda2"));
            let notes = v.get("notes").unwrap().compact();
            assert!(
                notes.contains("/dev/vdb is marked as a disk of a RAID1 ("),
                "{notes}"
            );
            continue;
        }
        assert_eq!(c, 1, "{code}: opened {}", v.pretty());
        let (is, text) = refusal(&v);
        assert_eq!(is, code, "{text}");
        assert!(text.contains(says), "{says}: {text}");
        all_closed(&f, &["/dev/vda", "/dev/vdb"]);
    }
}

/// mdadm takes the partitions away from a disk whose array it assembles, and
/// to stop it doesn't bring them back.
#[test]
fn a_half_whose_partitions_arent_shown_is_no_array() {
    for version in ["1.0", "0.90"] {
        let rig = ["/dev/vda", "/dev/vdb"].map(|d| {
            let img = md_half(version, u32::from(d != "/dev/vda"));
            (md_disk(d), img, md_export(d, 40))
        });
        for (disks, code, says) in [
            (&["vda", "vdb"][..], "md_unhandled", MD_EITHER),
            (
                &["vda"],
                "partitions_unread",
                "blockdev --rereadpt /dev/vda",
            ),
        ] {
            let f = md_rig(&rig[..disks.len()], &[]);
            let (is, text) = refusal(&open(&f, &opts(disks, &[])).1);
            assert_eq!(is, code, "{text}");
            assert!(text.contains(says), "{text}");
            assert!(!f.called("mdadm"), "{version}");
        }
    }
}

/// A whole-disk RAID1 whose data starts further in, and one of another level:
/// their disks show nothing of what is inside, so there is no other way to back
/// them up.  A note says that load makes no partitions in them.
#[test]
fn an_array_whose_disks_show_no_partitions_is_opened() {
    for (version, level, kind) in [
        ("1.1", 1, "raid1"),
        ("1.2", 1, "raid1"),
        ("1.2", 10, "raid10"),
    ] {
        let rig = ["/dev/vda", "/dev/vdb"].map(|d| {
            let img = crate::probe::md::sample::disk(version, 16384, level, 14080);
            (md_disk(d), img, md_export(d, 40).replace("raid1", kind))
        });
        let array = n("/dev/md127", kind, "").set("maj:min", "9:127");
        let array = md_parts(array, "/dev/md127p");
        let runs = ["/dev/vda", "/dev/vdb"].map(|d| md_holds(md_disk(d), &array));
        let f = md_rig(&rig, &runs).content("/dev/md127p1", &[("EFI/debian/shimx64.efi", "x")]);
        let esp = "UUID=E1 /boot/efi vfat defaults 0 1\n";
        let f = md_os(f, "/dev/md127p2", "R1", esp);
        let f = on_disk(f, "/dev/md127p1", "/dev/vda");
        let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/md127p2"));
        assert_eq!(
            v.get("notes").unwrap().compact(),
            r#"["WARNING: /dev/md127 has a partition table: its files are backed up, but bko-holt load makes no partitions inside an md array, so it won't restore this disk layout"]"#,
            "{kind}, {version}"
        );
    }
}

/// An old array's superblock on an ordinary disk, and one half of a RAID1 by
/// itself, can't be told apart: opened as the disk it is, and said.
#[test]
fn a_disk_with_an_old_raid1_superblock_opens_as_the_disk_it_is() {
    let half = "if this machine runs on that array, the backup is of one half of it, maybe an old one, which bko-holt load restores as a plain disk";
    for version in ["1.0", "0.90"] {
        let own = |no, roles| md_own_mbr(version, 1, no, roles, 40);
        // The kernel takes none whose checksum is wrong.
        let mut bad = own(0, &[0, 1]);
        bad[if version == "1.0" { 16368 } else { 16256 } * 512 + 200] ^= 1;
        let mut left = md_half(version, 0);
        crate::probe::md::sample::mark(&mut left, version, 0, &[0, 0xffff], 40, 9);
        // The kernel cuts that short on the array.
        let mut past = own(0, &[0, 1]);
        crate::parttable::build::mbr_entry(&mut past[..512], 1, 0, 0x83, 4096, 12288);
        for (what, bytes, marked, may_be_half) in [
            ("its own MBR since", own(0, &[0, 1]), true, true),
            ("to the end of the disk", past, true, true),
            ("once a spare", own(2, &[0, 1, 0xffff]), true, false),
            ("a wrong checksum", bad, false, false),
            ("the half that is left", left, true, true),
        ] {
            let what = format!("{what}, {version}");
            let f = md_of_disks(&[("/dev/vda", bytes)], "linux_raid_member");
            let (c, v) = open(&f, &opts(&["vda"], &[]));
            ok_or_show(c, &v, &f);
            assert!(!f.called("mdadm --assemble"), "{what}");
            assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda2"), "{what}");
            assert_eq!(v.get_arr("degraded").unwrap().len(), 0, "{what}");
            let notes = v.get("notes").unwrap().compact();
            let said = notes.matches("/dev/vda is marked as").count();
            assert_eq!(said, usize::from(marked), "{what}: {notes}");
            assert_eq!(notes.contains(half), may_be_half, "{what}: {notes}");
        }
        let f = md_of_disks(&[("/dev/vda", own(0, &[0, 1]))], "");
        let notes = open(&f, &opts(&["vda"], &[])).1;
        let notes = notes.get("notes").unwrap().compact();
        let says = format!("{}, last updated 2026-11-04T21:44:05Z)", md_array(version));
        assert!(notes.contains(&says), "{says}: {notes}");
    }
}

/// The refusal says which disk to back up from, and that one alone opens: to
/// start the array and shut it down again, as it said before, changed nothing
/// on a good one.  By the clock alone it named an old one.
#[test]
fn the_half_to_back_up_from_is_the_one_written_to_last() {
    use crate::probe::md::sample;
    let on: &[u16] = &[0, 1];
    let (old, new) = (MD_WROTE, MD_WROTE + 86400);
    let last = [
        md_without("/dev/vda", "/dev/vdb"),
        md_without("/dev/vdb", "/dev/vda"),
    ];
    for version in ["1.0", "0.90"] {
        for (what, a, b, named) in [
            (
                "vda left the array",
                (on, 31, old),
                (&[0xffff, 1][..], 40, new),
                Some(1),
            ),
            (
                "the same, with the clock behind since",
                (on, 31, new),
                (&[0xffff, 1][..], 40, old),
                None,
            ),
            (
                "the system ran off vda, and mdadm started vdb alone",
                (on, 40, new),
                (&[0xffff, 1][..], 44, old),
                None,
            ),
            (
                "the system ran off vda, and no array was started",
                (on, 40, new),
                (on, 40, old),
                None,
            ),
        ] {
            let half = |no: u32, (roles, events, at): (&[u16], u64, u32)| {
                let mut img = md_half(version, no);
                md_wrote(&mut img, at);
                sample::mark(&mut img, version, no, roles, events, sample::UPDATED);
                img
            };
            let disks = [("/dev/vda", half(0, a)), ("/dev/vdb", half(1, b))];
            let f = md_of_disks(&disks, "linux_raid_member");
            let (code, text) = refusal(&open(&f, &opts(&["vda", "vdb"], &[])).1);
            let what = format!("{what}, {version}: {text}");
            assert_eq!(code, "md_unhandled", "{what}");
            let way = named.map_or(MD_UNTOLD, |i: usize| &last[i]);
            assert!(text.ends_with(&format!("; {way}")), "{way}: {what}");
            for (i, (d, img)) in disks.iter().enumerate() {
                if named.is_none_or(|n| n == i) {
                    md_opens_alone(d, img, "linux_raid_member");
                }
            }
        }
        // One half lost its superblock, or that is damaged: by itself it
        // opens with nothing said.
        for (from, n) in [(0, 4096), (200, 1)] {
            let mut lost = md_half(version, 1);
            let at = if version == "1.0" { 16368 } else { 16256 } * 512;
            lost[at + from..][..n].iter_mut().for_each(|b| *b ^= 0x40);
            let mut half = md_half(version, 0);
            md_wrote(&mut half, new);
            for (half_is, lost_is) in [("/dev/vda", "/dev/vdb"), ("/dev/vdb", "/dev/vda")] {
                let mut disks = [(half_is, half.clone()), (lost_is, lost.clone())];
                disks.sort();
                let f = md_of_disks(&disks, "");
                let (code, text) = refusal(&open(&f, &opts(&["vda", "vdb"], &[])).1);
                assert_eq!(code, "two_roots", "{version}: {text}");
                let (untold, way) = MD_UNTOLD.split_once(": ").unwrap();
                let why = format!(
                    "{half_is} is marked as a disk of a {}), but {lost_is} isn't, or its md superblock is damaged; {untold})",
                    md_array(version)
                );
                assert!(text.contains(&why), "{why}: {text}");
                assert!(text.ends_with(way), "{way}: {version}: {text}");
            }
        }
    }
}

/// A disk that lists bad blocks, where a write failed and it has old data, and
/// one that is still being rebuilt: either would do, the refusal said, or
/// nothing, and alone their notes were those of a whole one, or of an old use.
#[test]
fn a_half_that_lacks_something_is_said_to() {
    use crate::probe::md::sample;
    let on: &[u16] = &[0, 1];
    // (As metadata 0.90 has it, a spare; an array's first sync, from its first
    // disk, that was stopped.)
    let spare: &[u16] = &[0, 0xffff];
    let half = "opened as a disk of its own; if this machine runs on that array, the backup is of one half of it, maybe an old or incomplete one, which";
    let own = "the partitions it shows are taken as its own";
    for (version, roles, at, bits, is, note) in [
        ("1.0", on, 8, 8, "a disk with bad blocks", half),
        ("1.0", on, 8, 2, "an unfinished copy", half),
        ("1.0", on, 209, 0, "an unfinished copy", half),
        ("0.90", spare, 0, 0, "a spare or an unfinished copy", own),
    ] {
        let img = |no: u32| {
            let mut img = md_half(version, no);
            sample::mark(&mut img, version, no, roles, 40, sample::UPDATED);
            if at == 209 {
                sample::edit(&mut img, version, |sb| sb[at..216].fill(0));
            } else if no == 1 {
                sample::edit(&mut img, version, |sb| sb[at] |= bits);
            }
            img
        };
        let disks = [("/dev/vda", img(0)), ("/dev/vdb", img(1))];
        let f = md_of_disks(&disks, "linux_raid_member");
        let (code, text) = refusal(&open(&f, &opts(&["vda", "vdb"], &[])).1);
        assert_eq!(code, "md_unhandled", "{text}");
        let way = md_without("/dev/vda", "/dev/vdb");
        let (_, way) = way.split_once(": ").unwrap();
        let says = format!("; /dev/vdb is {is}: {way}");
        assert!(text.ends_with(&says), "{says}: {text}");
        let f = md_of_disks(&disks[1..], "linux_raid_member");
        let (c, v) = open(&f, &opts(&["vdb"], &[]));
        ok_or_show(c, &v, &f);
        let notes = v.get("notes").unwrap().compact();
        let says = format!("/dev/vdb is marked as {is} of a RAID1 (");
        assert!(notes.contains(&says), "{says}: {notes}");
        assert!(notes.contains(note), "{note}: {notes}");
    }
}

/// The halves of an array of data beside an ordinary disk: its other half was
/// what "the installed system doesn't mount", with no way out but to leave
/// that unread.
#[test]
fn the_halves_of_a_data_array_are_refused_too() {
    let node = |d: &str| {
        md_disk(d)
            .kid(n(&format!("{d}1"), "part", "vfat").uuid("E2"))
            .kid(n(&format!("{d}2"), "part", "ext4").uuid("D1"))
    };
    for version in ["1.0", "0.90"] {
        let vda = md_parts(n("/dev/vda", "disk", ""), "/dev/vda");
        let (mut runs, mut old) = (md_half(version, 0), md_half(version, 1));
        crate::probe::md::sample::mark(&mut runs, version, 0, &[0, 0xffff], 47, 9);
        md_wrote(&mut old, MD_WROTE - 86400);
        let rig = [
            (vda, vec![0; 16384 * 512], String::new()),
            (node("/dev/vdb"), runs, String::new()),
            (node("/dev/vdc"), old, String::new()),
        ];
        let fake = |rig: &[(N, Vec<u8>, String)]| {
            let mut f = clean_ext(md_rig(rig, &[]), &["/dev/vdb2", "/dev/vdc2"])
                .content("/dev/vda1", &[("EFI/debian/shimx64.efi", "x")]);
            for d in ["/dev/vdb", "/dev/vdc"] {
                f = f
                    .content(&format!("{d}1"), &[("EFI/x", "x")])
                    .content(&format!("{d}2"), &[("efi/.k", ""), ("data", "x")]);
                f = on_disk(on_disk(f, &format!("{d}1"), d), &format!("{d}2"), d);
            }
            let lines = "UUID=E1 /boot/efi vfat defaults 0 1\nUUID=D1 /srv ext4 defaults 0 2\nUUID=E2 /srv/efi vfat defaults 0 2\n";
            on_disk(md_os(f, "/dev/vda2", "R1", lines), "/dev/vda1", "/dev/vda")
        };
        let all = opts(&["vda", "vdb", "vdc"], &[]);
        let (code, text) = refusal(&open(&fake(&rig), &all).1);
        assert_eq!(code, "md_unhandled", "{text}");
        let says = "/dev/vdb and /dev/vdc are marked as disks of one RAID1 (md array";
        assert!(text.starts_with(says), "{text}");
        let way = md_without("/dev/vdb", "/dev/vdc");
        assert!(text.ends_with(&format!("; {way}")), "{version}: {text}");
        // That one opens, and with the flag the other is listed.
        let listed = Opts {
            allow_uncovered: true,
            ..all
        };
        for (n, o) in [(2, &opts(&["vda", "vdb"], &[])), (3, &listed)] {
            let f = fake(&rig[..n]);
            let (c, v) = open(&f, o);
            ok_or_show(c, &v, &f);
            assert!(f.mounted().contains(&format!("{ALT}/srv")));
            let left = v.get_arr("unmounted").unwrap();
            assert_eq!(left.len(), if n == 2 { 0 } else { 2 }, "{}", v.pretty());
            for (no, u) in (1..).zip(left) {
                assert_eq!(u.get_str("name"), Some(&*format!("/dev/vdc{no}")));
                let why = u.get_str("why").unwrap();
                let twin = format!(", with /dev/vdb{no}'s UUID: {says}");
                assert!(why.contains(&twin), "{why}");
            }
        }
    }
}

/// An array that is named in fstab isn't there where one half is opened: to
/// back up from both says to take one, and that is no way out by itself.
#[test]
fn a_half_whose_fstab_names_the_array_says_what_to_do() {
    let half = "; it may be a partition of the RAID1 that /dev/vda is a disk of, which isn't opened as that: in the installed system, name it by its UUID in /etc/fstab, shut down and try again";
    for (spec, bytes, says) in [
        ("/dev/md0p1", md_half("1.0", 0), half),
        ("/dev/md/0p1", md_half("0.90", 0), half),
        (
            "/dev/disk/by-id/md-name-host:0-part1",
            md_half("1.0", 0),
            half,
        ),
        ("/dev/sdb1", md_half("1.0", 0), ""),
        ("/dev/md0p1", vec![0; 16384 * 512], ""),
    ] {
        let fstab = format!("UUID=R1 / ext4 defaults 0 1\n{spec} /boot/efi vfat defaults 0 1\n");
        let f =
            md_of_disks(&[("/dev/vda", bytes)], "").content("/dev/vda2", &[("etc/fstab", &fstab)]);
        let (code, text) = refusal(&open(&f, &opts(&["vda"], &[])).1);
        assert_eq!(code, "fstab_device_missing", "{text}");
        let why = format!("fstab: /boot/efi ({spec}) isn't on the internal disks{says}");
        assert_eq!(text, why);
    }
}

/// A disk that left an array (its superblock says it is in it, at an older
/// count) and got a system of its own: its table was taken for the array's.
#[test]
fn a_disk_that_left_an_array_keeps_its_own_system() {
    use crate::probe::md::sample;
    for version in ["1.0", "0.90"] {
        // vda is what the array runs on; it holds data, and no table.
        let own = || md_own_mbr(version, 1, 1, &[0, 1], 31);
        let mut data = sample::disk(version, 16384, 1, 16128);
        sample::mark(&mut data, version, 0, &[0, 0xffff], 40, sample::UPDATED);
        let vdb = || md_parts(md_disk("/dev/vdb"), "/dev/vdb");
        let array = n("/dev/md127", "raid1", "ext4").uuid("D1");
        let runs = [md_holds(md_disk("/dev/vda"), &array), vdb()];
        let rig = [
            (md_disk("/dev/vda"), data, md_export("/dev/vda", 40)),
            (vdb(), own(), md_export("/dev/vdb", 31)),
        ];
        let f = clean_ext(md_rig(&rig, &runs), &["/dev/md127"])
            .content("/dev/md127", &[("data", "x")])
            .content("/dev/vdb1", &[("EFI/debian/shimx64.efi", "x")]);
        let lines = "UUID=E1 /boot/efi vfat defaults 0 1\nUUID=D1 /srv ext4 defaults 0 2\n";
        let f = md_os(f, "/dev/vdb2", "R1", lines);
        let f = on_disk(f, "/dev/vdb1", "/dev/vdb");
        let f = on_disk(f, "/dev/md127", "/dev/vda");
        let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vdb2"));
        assert!(!f.called("bko-src-md-vdb"));
        assert!(f.mounted().contains(&format!("{ALT}/srv")));
        let notes = v.get("notes").unwrap().compact();
        assert!(notes.contains("/dev/vdb is marked as"), "{notes}");
        let left = "), which went on without it, but opened as a disk of its own;";
        assert!(notes.contains(left), "{notes}");
        // The array has the old system inside: two systems, as before.
        let mut old = md_half(version, 0);
        sample::mark(&mut old, version, 0, &[0, 0xffff], 40, sample::UPDATED);
        let vda = md_parts(md_disk("/dev/vda"), "/dev/vda");
        let own2 = md_disk("/dev/vdb")
            .kid(n("/dev/vdb1", "part", "vfat").uuid("E2"))
            .kid(n("/dev/vdb2", "part", "ext4").uuid("R2"));
        let rig = [(vda, old, String::new()), (own2, own(), String::new())];
        let mut f = md_rig(&rig, &[]);
        for (dev, uuid) in [("/dev/vda2", "R1"), ("/dev/vdb2", "R2")] {
            f = md_os(f, dev, uuid, "");
        }
        let (code, text) = refusal(&open(&f, &opts(&["vda", "vdb"], &[])).1);
        assert_eq!(code, "two_roots", "{text}");
        assert!(!f.called("mdadm --assemble"));
        let says = format!(
            "found 2: /dev/vda2 (ext4), /dev/vdb2 (ext4); /dev/vda and /dev/vdb are marked as disks of one {}); {MD_UNTOLD}",
            md_array(version)
        );
        assert!(text.ends_with(&says), "{says}: {text}");
    }
}

/// A RAID1 on partitions, the second disk's table copied from the first's,
/// on disks an older array had whole: its superblock is still on them.
#[test]
fn a_raid1_on_partitions_isnt_an_old_one_of_the_whole_disks() {
    use crate::probe::md::sample;
    let new = "11111111:22222222:33333333:44444444";
    for (version, old) in [("1.0", 2), ("0.90", 2), ("0.90", 1)] {
        let part = |d: &str| n(&format!("{d}1"), "part", "linux_raid_member").uuid("N1");
        let array = n("/dev/md127", "raid1", "ext4").uuid("R1");
        let disks = ["/dev/vda", "/dev/vdb"];
        let bytes = |no: u32| {
            let mut img = vec![0; 16384 * 512];
            if no < old {
                img = sample::disk(version, 16384, 1, 16128);
                sample::mark(&mut img, version, no, &[0, 1], 40, sample::UPDATED);
            }
            crate::parttable::build::mbr_entry(&mut img[..512], 0, 0, 0xfd, 2048, 12000);
            let mut own = sample::disk("1.2", 12000, 1, 8000);
            sample::mark(&mut own, "1.2", no, &[0, 1], 17, sample::UPDATED);
            img[2048 * 512..][..own.len()].copy_from_slice(&own);
            img
        };
        let rig: Vec<_> = (0..2)
            .zip(disks)
            .map(|(no, d)| (md_disk(d).kid(part(d)), bytes(no), md_export(d, 40)))
            .collect();
        let runs = disks.map(|d| md_disk(d).kid(md_holds(part(d), &array)));
        let mut f = md_os(md_rig(&rig, &runs), "/dev/md127", "R1", "");
        for d in disks {
            let p = format!("{d}1");
            let export = md_export(&p, 17).replace(MD_U, new);
            f = f.text(&["mdadm", "--examine", "--export", &p], &export);
        }
        let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/md127"));
        assert!(f.called("bko-src-md-vda1") && f.called("bko-src-md-vdb1"));
        for d in ["bko-src-md-vda ", "bko-src-md-vdb "] {
            assert!(!f.called(d), "{d}{:#?}", f.calls.borrow());
        }
        let notes = v.get("notes").unwrap().compact();
        assert!(!notes.contains("one half"), "{notes}");
    }
}

/// The disks of an old array, partitioned since: with no table on the other
/// one, or of a level whose disks hold a part of it each.
#[test]
fn disks_partitioned_since_arent_an_array_any_more() {
    use crate::probe::md::sample;
    let vda = || md_parts(md_disk("/dev/vda"), "/dev/vda");
    for version in ["1.0", "0.90"] {
        // vdb: what the array held, on the array itself.
        let mut bare = sample::disk(version, 16384, 1, 16128);
        sample::mark(&mut bare, version, 1, &[0, 1], 40, sample::UPDATED);
        let own = |level, no| {
            let roles: &[u16] = if level == 1 { &[0, 1] } else { &[0, 1, 2] };
            md_own_mbr(version, level, no, roles, 40)
        };
        let array = n("/dev/md127", "raid1", "ext4").uuid("D1");
        let rig = [
            (vda(), own(1, 0), String::new()),
            (md_disk("/dev/vdb"), bare, md_export("/dev/vdb", 40)),
        ];
        let runs = [vda(), md_holds(md_disk("/dev/vdb"), &array)];
        let f = clean_ext(md_rig(&rig, &runs), &["/dev/md127"])
            .content("/dev/md127", &[("data", "x")])
            .content("/dev/vda1", &[("EFI/debian/shimx64.efi", "x")]);
        let esp = "UUID=E1 /boot/efi vfat defaults 0 1\n";
        let f = on_disk(md_os(f, "/dev/vda2", "R1", esp), "/dev/vda1", "/dev/vda");
        let o = Opts {
            allow_uncovered: true,
            ..opts(&["vda", "vdb"], &[])
        };
        let (c, v) = open(&f, &o);
        ok_or_show(c, &v, &f);
        assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda2"));
        assert!(!f.called("bko-src-md-vda"));
        // Two of a RAID5's three disks: a system on one, its data on the other.
        let vdb = md_disk("/dev/vdb").kid(n("/dev/vdb2", "part", "ext4").uuid("D1"));
        let rig = [
            (vda(), own(5, 0), String::new()),
            (vdb, own(5, 1), String::new()),
        ];
        let f = clean_ext(md_rig(&rig, &[]), &["/dev/vdb2"])
            .content("/dev/vdb2", &[("data", "x")])
            .content("/dev/vda1", &[("EFI/debian/shimx64.efi", "x")]);
        let lines = format!("{esp}UUID=D1 /srv ext4 defaults 0 2\n");
        let f = md_os(f, "/dev/vda2", "R1", &lines);
        let f = on_disk(on_disk(f, "/dev/vda1", "/dev/vda"), "/dev/vdb2", "/dev/vdb");
        let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda2"));
        assert!(!f.called("mdadm --assemble"));
        assert_eq!(v.get_arr("notes").unwrap().len(), 0, "{}", v.pretty());
    }
}

/// An array's spare is no copy of its disks, whatever an older use left on it:
/// what to do is said of the halves, though it was written to last of all.
#[test]
fn a_spare_with_a_system_of_its_own_is_no_half() {
    use crate::probe::md::sample;
    for version in ["1.0", "0.90"] {
        let roles = &[0, 1, 0xffff];
        let img = |no: u32, at: u32| {
            let mut img = md_half(version, no);
            md_wrote(&mut img, at);
            sample::mark(&mut img, version, no, roles, 40, sample::UPDATED);
            img
        };
        let mut spare = md_own_mbr(version, 1, 2, roles, 40);
        let parts = 2048 * 512..14336 * 512;
        spare[parts.clone()].copy_from_slice(&img(2, MD_WROTE + 86400)[parts]);
        // (The UUID of its ext4, and its FAT's serial number.)
        spare[4096 * 512 + 1024 + 104] ^= 0xff;
        spare[2048 * 512 + 67] ^= 0xff;
        let disks = [
            ("/dev/vda", img(0, MD_WROTE - 3600)),
            ("/dev/vdb", img(1, MD_WROTE)),
            ("/dev/vdc", spare),
        ];
        let f = md_of_disks(&disks, "linux_raid_member");
        let (code, text) = refusal(&open(&f, &opts(&["vda", "vdb", "vdc"], &[])).1);
        assert_eq!(code, "md_unhandled", "{text}");
        assert!(!text.contains("/dev/vdc"), "{text}");
        assert!(text.ends_with(&format!("; {MD_UNTOLD}")), "{text}");
    }
}

/// The old superblocks whose array the disk's partitions can't be of.
#[test]
fn partitions_that_cant_be_the_arrays_are_the_disks_own() {
    use crate::parttable::build::mbr_entry;
    let mbr = |version: &str, component: u64, sectors: u32| {
        let mut img = crate::probe::md::sample::disk(version, 16384, 1, component);
        for (slot, start, n) in [(0, 2048, 2048), (1, 4096, sectors)] {
            mbr_entry(&mut img[..512], slot, 0, 0x83, start, n);
        }
        img
    };
    for (bytes, fstype, said) in [
        // One starts past the array's end; its data starts further in.
        (mbr("1.0", 4000, 10240), "linux_raid_member", 1),
        (mbr("1.2", 16128, 10240), "linux_raid_member", 0),
        // The last partition's own, which blkid doesn't give the disk.
        (mbr("0.90", 12160, 12288), "", 0),
    ] {
        let f = md_of_disks(&[("/dev/vda", bytes)], fstype);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        assert!(!f.called("mdadm --assemble"));
        assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda2"));
        let notes = v.get("notes").unwrap().compact();
        let marked = notes.matches("/dev/vda is marked as").count();
        assert_eq!(marked, said, "{notes}");
        assert!(!notes.contains("one half"), "{notes}");
    }
}

/// An offline SCSI disk is still in lsblk's list, and takes no command.
#[test]
fn a_disk_that_doesnt_answer_may_be_left_out() {
    let t = tree(&[
        n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "ext4").uuid("R1")),
        n("/dev/vdb", "disk", ""),
    ]);
    for allow_uncovered in [false, true] {
        let f = Fake::new()
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda", "/dev/vdb"]), Out::text(&t))
            .exact(
                "blockdev --setro /dev/vdb",
                Out::fail(
                    1,
                    "blockdev: cannot open /dev/vdb: No such device or address",
                ),
            );
        let o = Opts {
            allow_uncovered,
            ..opts(&["vda", "vdb"], &[])
        };
        let (_, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!(code, "guard_failed", "{text}");
        assert!(
            text.contains("/dev/vdb: ")
                && text.contains("leave it out: give --disk for the others only"),
            "{text}"
        );
    }
}

#[test]
fn a_degraded_array_is_assembled_read_only_with_run_never_force() {
    let f = md_fake(&[("/dev/vda1", 40)], 2, Out::text(""));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(f.called(&format!(
        "mdadm --assemble --readonly --config=none --run /dev/md/root --uuid={MD_U} /dev/mapper/bko-src-md-vda1"
    )));
    assert!(!f.called("--force"));
    let d = &v.get_arr("degraded").unwrap()[0];
    assert_eq!(d.get_str("kind"), Some("md"));
    assert_eq!(d.get_u64("missing"), Some(1));
    assert_eq!(d.get_u64("raid_devices"), Some(2));
    assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/md127"));
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    assert!(f.called("mdadm --stop /dev/md/root"));
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn a_stale_member_is_left_out() {
    let f = md_fake(&[("/dev/vda1", 40), ("/dev/vdb1", 31)], 2, Out::text(""));
    let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
    ok_or_show(c, &v, &f);
    let a = f.calls.borrow()[f.index("mdadm --assemble")].clone();
    assert!(a.contains("--run") && a.ends_with("/dev/mapper/bko-src-md-vda1"), "{a}");
    // The stale member gets no snapshot: only what is assembled does.
    assert!(!f.called("bko-src-md-vdb1"));
    let d = &v.get_arr("degraded").unwrap()[0];
    assert!(
        d.get_arr("stale").unwrap()[0]
            .as_str()
            .unwrap()
            .starts_with("/dev/vdb1")
    );
}

#[test]
fn an_array_that_needs_force_stops_the_run() {
    let f = md_fake(
        &[("/dev/vda1", 40)],
        3,
        Out::fail(
            1,
            "mdadm: /dev/md/root assembled from 1 drive - not enough to start the array.",
        ),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!(c, 1);
    let (code, text) = refusal(&v);
    assert_eq!(code, "needs_force");
    assert!(
        text.contains("never used") && text.contains("not enough"),
        "{text}"
    );
    // The inactive leftover (no /dev/md/root link: udev makes none for an
    // inactive array) stopped by its member's holder; the guard lifted.
    assert!(f.called("mdadm --stop /dev/md127"));
    assert!(f.index("mdadm --stop /dev/md127") < f.index("blockdev --setrw /dev/vda"));
    assert!(f.holders.borrow().values().all(Vec::is_empty));
    all_closed(&f, &["/dev/vda"]);
}

/// An array left over under a name, not a number (`CREATE names=yes` in
/// mdadm.conf), or an old partitionable one, is found by its member's
/// holders too (QA 26).
#[test]
fn a_named_array_is_stopped_by_its_members_holder() {
    for k in ["md127", "md_home", "md_d0"] {
        let f = Fake::new();
        f.holders.borrow_mut().insert(
            "/sys/class/block/vda1/holders".into(),
            vec!["dm-1".into(), k.into()],
        );
        let step = super::state::Step::Md {
            dev: "/dev/md/home".into(),
            members: vec!["/dev/vda1".into()],
        };
        assert_eq!(super::close::undo(&f, &step), Ok(()));
        assert!(f.called(&format!("mdadm --stop /dev/{k}")), "{k}");
        assert!(f.holders.borrow().values().all(|v| *v == ["dm-1"]), "{k}");
    }
}

#[test]
fn an_array_is_assembled_over_throwaway_snapshots_of_its_members_e1() {
    // md rewrites its write-intent bitmap even on a read-only start and
    // stop (F2): the array is assembled from device-mapper snapshots of its
    // members, their copy-on-write in RAM, so nothing reaches the disks;
    // the document names the members themselves.
    let f = md_fake(&[("/dev/vda1", 40), ("/dev/vdb1", 40)], 2, Out::text(""));
    let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.get_arr("notes").unwrap().len(), 0, "{}", v.pretty());
    for (m, k, lo) in [("/dev/vda1", "vda1", "/dev/loop9"), ("/dev/vdb1", "vdb1", "/dev/loop10")] {
        let cow = format!("{WORK}/bko-src-md-{k}.cow");
        assert!(f.called(&format!("blockdev --getsz {m}")));
        assert!(f.called(&format!("truncate -s 1048576 {cow}")));
        assert!(f.called(&format!("losetup --find --show {cow}")));
        let create = format!(
            "dmsetup create bko-src-md-{k} --uuid BKO-SRC-MD-{k} --table 0 2048 snapshot {m} {lo} N 8"
        );
        assert!(f.called(&create));
        assert!(f.index(&create) < f.index("mdadm --assemble"));
        // The loop device and its file let go once device-mapper has them.
        assert!(f.index(&format!("losetup -d {lo}")) > f.index(&create));
        assert!(!f.files.borrow().contains_key(&cow));
    }
    assert!(f.called(&format!(
        "mdadm --assemble --readonly --config=none --run /dev/md/root --uuid={MD_U} /dev/mapper/bko-src-md-vda1 /dev/mapper/bko-src-md-vdb1"
    )));
    let md = v
        .get_arr("opened")
        .unwrap()
        .iter()
        .find(|o| o.get_str("kind") == Some("md"))
        .unwrap();
    let members: Vec<&str> = md
        .get_arr("members")
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(members, ["/dev/vda1", "/dev/vdb1"]);
    // Close: the array, then the snapshots (last made first), then the
    // guards.
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    let stop = f.index("mdadm --stop /dev/md/root");
    let b = f.index("dmsetup remove bko-src-md-vdb1");
    let a = f.index("dmsetup remove bko-src-md-vda1");
    assert!(stop < b && b < a && a < f.index("blockdev --setrw /dev/vda"));
    assert!(!f.nodes.borrow().iter().any(|n| n.contains("bko-src-md-")));
    all_closed(&f, &["/dev/vda", "/dev/vdb"]);
}

#[test]
fn no_snapshot_for_a_member_stops_the_run_before_any_assembly_e1() {
    let f = md_fake(&[("/dev/vda1", 40)], 2, Out::text("")).words(
        &["dmsetup", "create", "bko-src-md-vda1"],
        Out::fail(
            1,
            "device-mapper: reload ioctl on bko-src-md-vda1 (253:3) failed: No such device or address",
        ),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!(c, 1);
    let (code, text) = refusal(&v);
    assert_eq!(code, "md_snapshot_failed");
    assert!(text.contains("/dev/vda1") && text.contains("reload ioctl"), "{text}");
    assert!(!f.called("mdadm --assemble"));
    assert!(f.called("losetup -d /dev/loop9"));
    assert!(!f.files.borrow().keys().any(|k| k.ends_with(".cow")));
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn mdadm_conf_names_the_array() {
    let f = md_fake(&[("/dev/vda1", 40), ("/dev/vdb1", 40)], 2, Out::text(""));
    let f = f
        .content(
            "/dev/md127",
            &[(
                "etc/mdadm/mdadm.conf",
                "ARRAY /dev/md0 UUID=aaaaaaaa:bbbbbbbb:cccccccc:dddddddd\n",
            )],
        )
        .real("/dev/md0", "/dev/md127");
    let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
    ok_or_show(c, &v, &f);
    assert!(
        f.index("mdadm --stop /dev/md/root")
            < f.index("--assemble --readonly --config=none --run /dev/md0")
    );
    assert_eq!(v.get_arr("degraded").unwrap().len(), 0);
}

#[test]
fn a_degraded_array_renamed_by_mdadm_conf_is_noted_once_by_its_name() {
    // ubuntu26-raid drop 1 (S2's QEMU check): the first pass's degraded
    // note named /dev/md/root, the second pass's /dev/md0; only the latter.
    let f = md_fake(&[("/dev/vda1", 40)], 2, Out::text(""));
    let f = f
        .content(
            "/dev/md127",
            &[(
                "etc/mdadm/mdadm.conf",
                "ARRAY /dev/md0 UUID=aaaaaaaa:bbbbbbbb:cccccccc:dddddddd\n",
            )],
        )
        .real("/dev/md0", "/dev/md127");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    let notes: Vec<&str> = v
        .get_arr("notes")
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let deg: Vec<&&str> = notes.iter().filter(|n| n.contains("degraded")).collect();
    assert_eq!(deg.len(), 1, "{notes:?}");
    assert!(deg[0].contains("/dev/md0"), "{notes:?}");
    assert_eq!(v.get_arr("degraded").unwrap().len(), 1);
}

// ---- thin LVM ---------------------------------------------------------------

fn thin_sb(needs_check: bool) -> Vec<u8> {
    let mut sb = vec![0u8; 4096];
    sb[32..40].copy_from_slice(&27_022_010u64.to_le_bytes());
    sb[4] = u8::from(needs_check);
    sb
}

fn thin_fake(health: &str) -> Fake {
    thin_fake_with(health, "")
}

/// `thin_fake` with EXTRA rows (each starting with a comma) in lvs's report.
fn thin_fake_with(health: &str, extra: &str) -> Fake {
    let bare = tree(&[n("/dev/vda", "disk", "").kid(n("/dev/vda2", "part", "LVM2_member"))]);
    let open = tree(&[n("/dev/vda", "disk", "").kid(
        n("/dev/vda2", "part", "LVM2_member")
            .kid(n("/dev/mapper/vg-boot", "lvm", "ext4").uuid("VB"))
            .kid(n("/dev/mapper/vg-root", "lvm", "ext4").uuid("VR")),
    )]);
    let lvs = format!(
        r#"{{"report":[{{"lv":[
 {{"vg_name":"vg","lv_name":"boot","segtype":"linear","lv_attr":"-wi-------","lv_uuid":"b-1","pool_lv":"","thin_id":"","lv_size":"2048","chunk_size":"0","lv_health_status":""}},
 {{"vg_name":"vg","lv_name":"pool","segtype":"thin-pool","lv_attr":"twi---tz--","lv_uuid":"p-1","pool_lv":"","thin_id":"","lv_size":"8192","chunk_size":"128","lv_health_status":"{health}"}},
 {{"vg_name":"vg","lv_name":"[pool_tmeta]","segtype":"linear","lv_attr":"ewi-------","lv_uuid":"m-1","pool_lv":"","thin_id":"","lv_size":"64","chunk_size":"0","lv_health_status":""}},
 {{"vg_name":"vg","lv_name":"[pool_tdata]","segtype":"linear","lv_attr":"Twi-------","lv_uuid":"d-1","pool_lv":"","thin_id":"","lv_size":"8192","chunk_size":"0","lv_health_status":""}},
 {{"vg_name":"vg","lv_name":"root","segtype":"thin","lv_attr":"Vwi---tz--","lv_uuid":"r-1","pool_lv":"pool","thin_id":"1","lv_size":"4096","chunk_size":"0","lv_health_status":""}}{extra}]}}]}}"#
    );
    let mut f = Fake::new();
    f.dev_bytes
        .insert("/dev/mapper/vg-pool_tmeta".into(), thin_sb(false));
    f.exact(&lsblk_key(&[]), Out::text(&bare))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&bare))
        .words(&["thin_check", "-q"], Out::text(""))
        .words(
            &["vgs", "--reportformat"],
            Out::text(
                r#"{"report":[{"vg":[{"vg_name":"vg","vg_uuid":"V-G","vg_attr":"wz--n-"}]}]}"#,
            ),
        )
        .words(&["lvs", "--reportformat"], Out::text(&lvs))
        .words(&["lvchange", "-ay"], Out::text(""))
        .text(
            &["blockdev", "--getsz", "/dev/mapper/vg-pool_tdata"],
            "8192\n",
        )
        .on(
            &["dmsetup", "create", "vg-root"],
            vec![Effect::Answer(lsblk_key(&["/dev/vda"]), Out::text(&open))],
        )
        .on(
            &["lvchange", "vg/boot"],
            vec![Effect::Node("/dev/mapper/vg-boot".into())],
        )
        .content(
            "/dev/mapper/vg-root",
            &[
                ("etc/fstab", "UUID=VB /boot ext4 defaults 0 2\n"),
                ("etc/os-release", "ID=vanilla\n"),
                ("boot/x", ""),
            ],
        )
        .content("/dev/mapper/vg-boot", &[("vmlinuz", "")])
        .text(
            &[
                "lsblk",
                "-J",
                "-s",
                "-p",
                "-o",
                "NAME,KNAME,TYPE",
                "/dev/mapper/vg-boot",
            ],
            &tree(&[n("/dev/mapper/vg-boot", "lvm", "")
                .kid(n("/dev/vda2", "part", "").kid(n("/dev/vda", "disk", "")))]),
        )
        .text(
            &["dumpe2fs", "-h", "/dev/mapper/vg-boot"],
            "Filesystem features: has_journal\n",
        )
        .text(
            &["dumpe2fs", "-h", "/dev/mapper/vg-root"],
            "Filesystem features: has_journal\n",
        )
}

#[test]
fn thin_lvs_are_made_by_hand_read_only() {
    let f = thin_fake("");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    let l = f.calls.borrow()[f.index("lvchange --devicesfile")].clone();
    assert!(
        l.contains("read_only_volume_list=[ \"vg/boot\" ]")
            && l.contains("use_lvmpolld=0")
            && l.ends_with("-ay --ignoremonitoring --poll n vg/boot"),
        "{l}"
    );
    assert!(f.called("-ay -y --ignoremonitoring --poll n vg/pool_tmeta"));
    assert!(f.index("thin_check -q /dev/mapper/vg-pool_tmeta") < f.index("dmsetup create"));
    assert!(f.called("dmsetup create vg-pool-tpool --uuid LVM-VGp1-tpool --table 0 8192 thin-pool /dev/mapper/vg-pool_tmeta /dev/mapper/vg-pool_tdata 128 0 1 read_only"));
    assert!(f.called("dmsetup create --readonly vg-root --uuid LVM-VGr1 --table 0 4096 thin /dev/mapper/vg-pool-tpool 1"));
    assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/mapper/vg-root"));
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    // The thin LV, then the pool, then the VG.
    let a = f.index("dmsetup remove vg-root");
    let b = f.index("dmsetup remove vg-pool-tpool");
    let c = f.index(" -an ");
    assert!(a < b && b < c);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn a_thin_pool_that_needs_repair_stops_the_run() {
    // Offline, lvs gives no health for an inactive pool: the metadata
    // superblock's needs_check flag tells.
    let mut f = thin_fake("");
    f.dev_bytes
        .insert("/dev/mapper/vg-pool_tmeta".into(), thin_sb(true));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "thin_pool_unhealthy"));
    assert!(text.contains("needs_check"), "{text}");
    assert!(!f.called("dmsetup create"));
    all_closed(&f, &["/dev/vda"]);
    // thin_check finding damage stops it too.
    let f = thin_fake("").words(
        &["thin_check", "-q"],
        Out::fail(1, "bad checksum in metadata index block"),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "thin_pool_unhealthy"));
    assert!(text.contains("bad checksum"), "{text}");
    assert!(!f.called("dmsetup create"));
    all_closed(&f, &["/dev/vda"]);
    // No superblock there at all: refused, never guessed.
    let mut f = thin_fake("");
    f.dev_bytes.clear();
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "thin_pool_unhealthy"));
    all_closed(&f, &["/dev/vda"]);
}

// ---- ZFS --------------------------------------------------------------------------

fn zfs_fake(health: &str) -> Fake {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "vfat").uuid("EF"))
        .kid(n("/dev/vda3", "part", "zfs_member"))]);
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .text(&["zpool", "import", "-d", "/dev/vda3"], &format!("   pool: rpool\n     id: 777\n  state: {health}\n status: One or more devices are missing.\n action: The pool can be imported.\n"))
        .text(&["zpool", "import", "-f", "-N", "-o", "readonly=on", "-R", ALT, "-d", "/dev/vda3", "777"], "")
        .text(&["zpool", "get", "-H", "-o", "value", "readonly", "rpool"], "on\n")
        .text(&["zpool", "list", "-H", "-o", "health", "rpool"], &format!("{health}\n"))
        .text(&["zpool", "list", "-H", "-o", "name"], "")
        .text(&["zpool", "list", "-H", "-o", "name", "rpool"], "rpool\n")
        .text(&["zpool", "list", "-H", "-o", "guid", "rpool"], "777\n")
        .text(&["zpool", "status", "-P", "rpool"], "config:\n\tNAME STATE\n\trpool DEGRADED\n\t  mirror-0 DEGRADED\n\t    /dev/vda3 ONLINE\n\t    9988 UNAVAIL\nerrors: none\n")
        .text(&["zpool", "get", "-H", "-o", "value", "bootfs", "rpool"], "-\n")
        .text(
            &["zfs", "get", "-r", "-H", "-p", "-o", "name,property,value", "encryptionroot,keystatus", "-t", "filesystem,volume", "rpool"],
            "rpool\tencryptionroot\t-\nrpool/ROOT/void\tencryptionroot\trpool/ROOT\nrpool/ROOT\tencryptionroot\trpool/ROOT\nrpool/ROOT\tkeystatus\tunavailable\n",
        )
        .text(&["zfs", "get", "-H", "-o", "value", "keylocation", "rpool/ROOT"], "file:///etc/zfs/zroot.key\n")
        .zfs_list(
            "name,mountpoint,canmount,org.zfsbootmenu:active",
            &format!("rpool\tnone\toff\t-\nrpool/ROOT\tnone\toff\t-\nrpool/ROOT/void\t{ALT}\tnoauto\ton\nrpool/ROOT/old\t{ALT}\tnoauto\toff\nrpool/home\t{ALT}/home\ton\t-\n"),
        )
        .text(&["zfs", "get", "-H", "-o", "value", "mountpoint", "rpool/ROOT/void"], "/\n")
        .zfs_list(
            "name,canmount,mountpoint,keystatus,mounted",
            &format!("rpool\toff\tnone\t-\tno\nrpool/ROOT/void\tnoauto\t{ALT}\tavailable\tyes\nrpool/ROOT/old\tnoauto\t{ALT}\tavailable\tno\nrpool/home\ton\t{ALT}/home\tavailable\tno\n"),
        )
        .words(&["zfs", "load-key", "-L", "file:///run/k", "rpool/ROOT"], Out::text(""))
        .content("rpool/ROOT/void", &[("etc/fstab", "UUID=EF /boot/efi vfat defaults 0 0\n"), ("etc/os-release", "ID=void\n"), ("boot/efi/.k", ""), ("home/.k", "")])
        .content("rpool/home", &[("m/x", "")])
        .content("/dev/vda1", &[("EFI/x", "")])
        .text(&["lsblk", "-J", "-s", "-p", "-o", "NAME,KNAME,TYPE", "/dev/vda1"], &tree(&[n("/dev/vda1", "part", "").kid(n("/dev/vda", "disk", ""))]));
    f.zfs_mp.insert("rpool/ROOT/void".into(), ALT.into());
    f.zfs_mp.insert("rpool/home".into(), format!("{ALT}/home"));
    f
}

#[test]
fn a_degraded_encrypted_pool_is_imported_read_only_and_mounted() {
    let f = zfs_fake("DEGRADED");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert!(f.called(&format!(
        "zpool import -f -N -o readonly=on -R {ALT} -d /dev/vda3 777"
    )));
    assert!(f.called("zfs load-key -L file:///run/k rpool/ROOT"));
    assert!(
        !["scrub", "resilver", "clear", "replace", "online"]
            .iter()
            .any(|w| f.called(&format!("zpool {w}")))
    );
    let d = &v.get_arr("degraded").unwrap()[0];
    assert_eq!(
        (d.get_str("kind"), d.get_str("health")),
        (Some("zfs"), Some("DEGRADED"))
    );
    assert_eq!(d.get_arr("vdevs").unwrap().len(), 2);
    // The root by mountpoint / (no bootfs), ZBM's inactive one passed over.
    assert_eq!(v.str_at(&["root", "dataset"]), Some("rpool/ROOT/void"));
    // Datasets and fstab's lines in one list, in path order (audit open-4).
    assert_eq!(
        f.mounted(),
        [
            ALT.to_string(),
            format!("{ALT}/boot/efi"),
            format!("{ALT}/home")
        ]
    );
    let un: Vec<&str> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter_map(|u| u.get_str("name"))
        .collect();
    assert_eq!(un, ["rpool/ROOT/old"]);
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    assert!(f.called("zpool export rpool"));
    all_closed(&f, &["/dev/vda"]);
}

/// QA 24: `zfs set mountpoint=/home/` is taken as it is, and the kernel
/// mounts it at /home.
#[test]
fn a_dataset_whose_mountpoint_ends_in_a_slash_closes() {
    let list = key(&zfs_list_argv("name,mountpoint"));
    let mut f = zfs_fake("ONLINE");
    let home = format!("{ALT}/home");
    let rows = f.exact.borrow()[&list]
        .stdout
        .replace(&home, &format!("{home}/"));
    f = f.exact(&list, Out::text(&rows));
    f.zfs_mp.insert("rpool/home".into(), format!("{home}/"));
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert!(f.mounted().contains(&home), "{:?}", f.mounted());
    let (c, d) = super::close(&f, STATE);
    assert_eq!(c, 0, "{}\n{:?}", d.pretty(), f.mounted());
    all_closed(&f, &["/dev/vda"]);
    let mounts = v.get_arr("mounts").unwrap().iter();
    let at: Vec<&str> = mounts
        .filter(|m| m.get_str("source") == Some("rpool/home"))
        .filter_map(|m| m.get_str("target"))
        .collect();
    assert_eq!(at, ["/home"]);
}

/// A boot environment whose mountpoint is // is one at / (`dataset_plan`
/// takes it for one): found as the root, not left out as another's.
#[test]
fn a_zfs_root_with_a_slash_too_many_is_found() {
    let mut f = zfs_fake("ONLINE")
        .zfs_list(
            "name,mountpoint,canmount,org.zfsbootmenu:active",
            &format!("rpool\tnone\toff\t-\nrpool/ROOT\tnone\toff\t-\nrpool/ROOT/void\t{ALT}//\ton\t-\nrpool/ROOT/old\t{ALT}\tnoauto\t-\nrpool/home\t{ALT}/home\ton\t-\n"),
        )
        .zfs_list(
            "name,canmount,mountpoint,keystatus,mounted",
            &format!("rpool\toff\tnone\t-\tno\nrpool/ROOT/void\ton\t{ALT}//\tavailable\tyes\nrpool/ROOT/old\tnoauto\t{ALT}\tavailable\tno\nrpool/home\ton\t{ALT}/home\tavailable\tno\n"),
        );
    f.zfs_mp
        .insert("rpool/ROOT/void".into(), format!("{ALT}//"));
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "dataset"]), Some("rpool/ROOT/void"));
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// `zfs_fake` with rpool/home/eve, whose free-text columns read ACTIVE
/// (org.zfsbootmenu:active, where the root is looked for) and MP (the
/// mountpoint, where the datasets to mount are): eve may set them on her
/// own dataset (`zfs allow`), and nothing on another.
fn eves_zfs(active: &str, mp: &str) -> Fake {
    let own = format!("{ALT}/home/eve");
    let mut f = zfs_fake("ONLINE")
        .text(
            &zfs_list_argv("name,canmount"),
            "rpool\toff\nrpool/ROOT\toff\nrpool/ROOT/void\tnoauto\nrpool/ROOT/old\tnoauto\nrpool/home\ton\nrpool/home/eve\ton\n",
        )
        .text(
            &zfs_list_argv("name,mountpoint,org.zfsbootmenu:active"),
            &format!("rpool\tnone\t-\nrpool/ROOT\tnone\t-\nrpool/ROOT/void\t{ALT}\ton\nrpool/ROOT/old\t{ALT}\toff\nrpool/home\t{ALT}/home\t-\nrpool/home/eve\t{own}\t{active}\n"),
        )
        .text(
            &zfs_list_argv("name,canmount,keystatus,mounted"),
            "rpool\toff\t-\tno\nrpool/ROOT/void\tnoauto\tavailable\tyes\nrpool/ROOT/old\tnoauto\tavailable\tno\nrpool/home\ton\tavailable\tno\nrpool/home/eve\ton\tavailable\tno\n",
        )
        .text(
            &zfs_list_argv("name,mountpoint"),
            &format!("rpool\tnone\nrpool/ROOT/void\t{ALT}\nrpool/ROOT/old\t{ALT}\nrpool/home\t{ALT}/home\nrpool/home/eve\t{mp}\n"),
        )
        .content("rpool/ROOT/void", &[("srv/.k", "")])
        .content("rpool/home", &[("eve/.k", "")])
        .content("rpool/home/eve", &[("etc/fstab", ""), ("etc/os-release", "ID=evil\n")]);
    for (ds, at, act) in [
        ("rpool", "none", "-"),
        ("rpool/ROOT", "none", "-"),
        ("rpool/ROOT/void", ALT, "on"),
        ("rpool/ROOT/old", ALT, "off"),
        ("rpool/home", &format!("{ALT}/home"), "-"),
        ("rpool/home/eve", mp, active),
    ] {
        f = f.zfs_values(ds, at, act);
    }
    f.zfs_mp.insert("rpool/home/eve".into(), own);
    f
}

/// Review F7 of audit r2names-2 (2026-12-23): a user property's text may
/// read as rows of `zfs list`.  Where no pool has a bootfs, eve's dataset
/// isn't taken for one at /, nor the root for one elsewhere, nor an inactive
/// boot environment for an active one: the source opens as it does without.
/// The same of a mountpoint, which names no other dataset's place.
#[test]
fn zfs_rows_a_users_text_makes_up_move_no_dataset() {
    let own = format!("{ALT}/home/eve");
    let opened = |active: &str, mp: &str| {
        let f = eves_zfs(active, mp);
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        assert_eq!(v.str_at(&["root", "dataset"]), Some("rpool/ROOT/void"), "{active:?} {mp:?}");
        let mounted = f.mounted();
        assert_eq!(super::close(&f, STATE).0, 0);
        mounted
    };
    let as_it_is = opened("off", &own);
    assert_eq!(as_it_is, [ALT, &format!("{ALT}/boot/efi"), &format!("{ALT}/home"), &own]);
    for active in [
        "off\nrpool/home/eve\t/\ton",
        "off\nrpool/ROOT/void\tnone\toff",
        "off\nrpool/ROOT/old\t/\ton",
        "off\nrpool/home\t/\ton\n",
        "a\tb",
    ] {
        assert_eq!(opened(active, &own), as_it_is, "{active:?}");
    }
    // rpool/home isn't at /srv because eve's mountpoint says so; hers, not
    // under the altroot, isn't mounted.
    for more in ["", "\n", "\tb"] {
        let mp = format!("/x\nrpool/home\t{ALT}/srv{more}");
        assert_eq!(opened("off", &mp), as_it_is[..3], "{mp:?}");
    }
}

/// A `zfs list` that fails while the root is looked for is the refusal, not
/// "no installed system here"; and so is a value zfs doesn't give alone.
#[test]
fn a_zfs_that_doesnt_answer_is_said_when_the_root_is_looked_for() {
    let free = zfs_list_argv("name,mountpoint,org.zfsbootmenu:active");
    let active = ["zfs", "get", "-H", "-o", "value", "org.zfsbootmenu:active", "rpool/home/eve"];
    for argv in [&zfs_list_argv("name,canmount")[..], &free, &active] {
        let f = eves_zfs("off\nx", "/x").exact(&key(argv), Out::fail(1, "I/O error"));
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        assert_eq!(c, 1, "{}", v.pretty());
        let (code, text) = refusal(&v);
        assert_eq!(code, "zfs_failed");
        assert!(text.contains("I/O error") && text.contains(argv[1]), "{text}");
        all_closed(&f, &["/dev/vda"]);
    }
}

/// Review F6 (the same): `keylocation` is free text, so it isn't asked for
/// among the other datasets' key status, where it could say that a locked
/// dataset's key is loaded.  Read alone, it still says where an Ubuntu
/// keystore's key is.
#[test]
fn a_keylocation_says_nothing_of_another_datasets_key() {
    let status = ["zfs", "get", "-r", "-H", "-p", "-o", "name,property,value", "encryptionroot,keystatus", "-t", "filesystem,volume", "rpool"];
    let f = zfs_fake("ONLINE")
        .text(
            &status,
            "rpool/ROOT\tencryptionroot\trpool/ROOT\nrpool/ROOT\tkeystatus\tunavailable\nrpool/home/eve\tencryptionroot\trpool/home/eve\nrpool/home/eve\tkeystatus\tunavailable\n",
        )
        .text(
            &["zfs", "get", "-H", "-o", "value", "keylocation", "rpool/home/eve"],
            "file:///x\nrpool/ROOT\tkeystatus\tavailable\n",
        )
        .words(&["zfs", "load-key", "-L", "file:///run/k", "rpool/home/eve"], Out::text(""));
    let keys = [("rpool/ROOT", "/run/k"), ("rpool/home/eve", "/run/k")];
    let (c, v) = open(&f, &opts(&["vda"], &keys));
    ok_or_show(c, &v, &f);
    for (ds, _) in keys {
        assert!(f.called(&format!("zfs load-key -L file:///run/k {ds}")), "{ds}");
    }
    assert!(!f.calls.borrow().iter().any(|c| c.starts_with("zfs get -r") && c.contains("keylocation")));

    let f = zfs_fake("ONLINE")
        .file("/run/keystore/rpool/system.key", "")
        .text(
            &["zfs", "get", "-H", "-o", "value", "keylocation", "rpool/ROOT"],
            "file:///run/keystore/rpool/system.key\n",
        )
        .text(&["zfs", "load-key", "rpool/ROOT"], "");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(f.called("zfs load-key rpool/ROOT") && !f.called("zfs load-key -L"));
}

/// The ZBM machine of `zfs_fake` with bootfs rpool/ROOT/void and an
/// inactive boot environment rpool/ROOT/old (no `active=off`) holding a
/// child at /var; ROOT_FILES more in the root.
fn be_fake(root_files: &[(&str, &str)], old_key: &str) -> Fake {
    be_fake_kids(root_files, old_key, &[("rpool/ROOT/old/var", "/var", &[("log/x", "")])])
}

/// `be_fake` with KIDS for rpool/ROOT/old's children: each a dataset, its
/// mount point in the boot environment and its files.
fn be_fake_kids(root_files: &[(&str, &str)], old_key: &str, kids: &[(&str, &str, &[(&str, &str)])]) -> Fake {
    be_fake_more(root_files, old_key, kids, &[])
}

/// `be_fake_kids` with more inactive boot environments, BES: each a
/// dataset (canmount=noauto, mountpoint /, its key loaded) and its files.
fn be_fake_more(
    root_files: &[(&str, &str)],
    old_key: &str,
    kids: &[(&str, &str, &[(&str, &str)])],
    bes: &[(&str, &[(&str, &str)])],
) -> Fake {
    let (mut a, mut b) = (String::new(), String::new());
    for (ds, at, _) in kids {
        a += &format!("{ds}\ton\t{ALT}{at}\t{old_key}\tno\n");
        b += &format!("{ds}\t{ALT}{at}\ton\tno\t{old_key}\t-\n");
    }
    for (ds, _) in bes {
        a += &format!("{ds}\tnoauto\t{ALT}\tavailable\tno\n");
        b += &format!("{ds}\t{ALT}\tnoauto\tno\tavailable\t-\n");
    }
    let mut f = zfs_fake("ONLINE")
        .text(&["zpool", "get", "-H", "-o", "value", "bootfs", "rpool"], "rpool/ROOT/void\n")
        .zfs_list(
            "name,canmount,mountpoint,keystatus,mounted",
            &format!("rpool\toff\tnone\t-\tno\nrpool/ROOT/void\tnoauto\t{ALT}\tavailable\tyes\nrpool/ROOT/old\tnoauto\t{ALT}\t{old_key}\tno\n{a}rpool/home\ton\t{ALT}/home\tavailable\tno\n"),
        )
        .zfs_list(
            "name,mountpoint,canmount,mounted,keystatus,org.zfsbootmenu:active",
            &format!("rpool\tnone\toff\tno\t-\t-\nrpool/ROOT\tnone\toff\tno\tavailable\t-\nrpool/ROOT/void\t{ALT}\tnoauto\tyes\tavailable\ton\nrpool/ROOT/old\t{ALT}\tnoauto\tno\t{old_key}\t-\n{b}rpool/home\t{ALT}/home\ton\tyes\tavailable\t-\n"),
        )
        .content("rpool/ROOT/void", root_files)
        .content("rpool/ROOT/old", &[("etc/os-release", "ID=void\n"), ("var/.k", "")]);
    for (ds, _, files) in kids {
        f = f.content(ds, files);
    }
    for (ds, files) in bes {
        f = f.content(ds, files);
    }
    f.content("bko-be", &[])
}

/// F6 (the user's decision of 2026-12-16): an inactive ZFS boot environment
/// and its child, as the dump lists them (`crate::zfs_be`), are mounted
/// read-only on the stick, outside the tree, under our own tmpfs at their
/// paths below /run/bko-be, named in `extra` and the state's `tree_bes`, no
/// longer in `unmounted`; nothing over the root's /run, nothing written;
/// close unmounts them before the tmpfs.
#[test]
fn an_inactive_boot_environment_is_mounted_on_the_stick_for_the_backup() {
    let f = be_fake(&[("run/.k", "")], "available");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "dataset"]), Some("rpool/ROOT/void"));
    let dir = format!("{WORK}/be");
    let (old, var) = (format!("{dir}/old"), format!("{dir}/old/var"));
    let tmpfs = f.index(&format!("mount -t tmpfs -o size=1m,nr_inodes=4096,mode=0700 bko-be {dir}"));
    let ro = "ro,zfsutil,nodev,nosuid,noexec";
    let m_old = f.index(&format!("mount -t zfs -o {ro} rpool/ROOT/old {old}"));
    let m_var = f.index(&format!("mount -t zfs -o {ro} rpool/ROOT/old/var {var}"));
    assert!(tmpfs < m_old && m_old < m_var);
    assert!(!f.called("zfs mount rpool/ROOT/old"));
    assert!(!f.mounted().iter().any(|m| m.starts_with(&format!("{ALT}/run"))));
    let ex: Vec<(&str, &str, &str, &str)> = v
        .get_arr("extra")
        .unwrap()
        .iter()
        .map(|e| {
            (
                e.get_str("kind").unwrap(),
                e.get_str("dev").unwrap(),
                e.get_str("target").unwrap(),
                e.get_str("at").unwrap(),
            )
        })
        .collect();
    assert_eq!(
        ex,
        [
            ("zfs_be", "rpool/ROOT/old", "/run/bko-be/old", old.as_str()),
            ("zfs_be", "rpool/ROOT/old/var", "/run/bko-be/old/var", var.as_str())
        ]
    );
    // Not the tree's mounts; not unmounted any more.  (The tree's in one
    // path order, datasets and fstab lines together: audit open-4.)
    let targets: Vec<&str> = v
        .get_arr("mounts")
        .unwrap()
        .iter()
        .filter_map(|m| m.get_str("target"))
        .collect();
    assert_eq!(targets, ["/", "/boot/efi", "/home"]);
    assert!(
        !v.get_arr("unmounted")
            .unwrap()
            .iter()
            .any(|u| u.get_str("name").is_some_and(|n| n.starts_with("rpool/ROOT/old"))),
        "{}",
        v.pretty()
    );
    let st = super::state::State::load(&f, STATE).unwrap().unwrap();
    assert_eq!(
        st.tree_bes
            .iter()
            .map(|b| (b.dataset.as_str(), b.path.as_str(), b.at.as_str(), b.options.as_str()))
            .collect::<Vec<_>>(),
        [
            ("rpool/ROOT/old", "/run/bko-be/old", old.as_str(), ro),
            ("rpool/ROOT/old/var", "/run/bko-be/old/var", var.as_str(), ro)
        ]
    );
    for w in ["zfs set", "zfs inherit", "zpool set", "touch", "setfattr"] {
        assert!(!f.called(w), "ran {w}");
    }
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
    let calls = f.calls.borrow();
    let off = |t: &str| calls.iter().rposition(|c| *c == format!("umount {t}")).unwrap();
    assert!(off(&var) < off(&old) && off(&old) < off(&dir));
}

/// A user property of a dataset under rpool/home that reads as rows makes
/// no boot environment and unmakes none (review F7 of audit r2names-2,
/// 2026-12-23): the ones mounted for the backup are as they are without.
#[test]
fn rows_a_users_text_makes_up_are_no_boot_environments() {
    let bes = |active: &str| {
        let f = be_fake(&[("run/.k", "")], "available")
            .text(
                &zfs_list_argv("name,canmount,mounted,keystatus"),
                "rpool\toff\tno\t-\nrpool/ROOT\toff\tno\tavailable\nrpool/ROOT/void\tnoauto\tyes\tavailable\nrpool/ROOT/old\tnoauto\tno\tavailable\nrpool/ROOT/old/var\ton\tno\tavailable\nrpool/home\ton\tyes\tavailable\n",
            )
            .text(
                &zfs_list_argv("name,mountpoint,org.zfsbootmenu:active"),
                &format!("rpool\tnone\t-\nrpool/ROOT\tnone\t-\nrpool/ROOT/void\t{ALT}\ton\nrpool/ROOT/old\t{ALT}\t-\nrpool/ROOT/old/var\t{ALT}/var\t-\nrpool/home\t{ALT}/home\t{active}\n"),
            )
            .zfs_values("rpool/ROOT/void", ALT, "on")
            .zfs_values("rpool/ROOT/old", ALT, "-")
            .zfs_values("rpool/ROOT/old/var", &format!("{ALT}/var"), "-")
            .zfs_values("rpool/home", &format!("{ALT}/home"), active);
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        let st = super::state::State::load(&f, STATE).unwrap().unwrap();
        assert_eq!(super::close(&f, STATE).0, 0);
        st.tree_bes.iter().map(|b| b.dataset.clone()).collect::<Vec<_>>()
    };
    let as_they_are = ["rpool/ROOT/old", "rpool/ROOT/old/var"];
    assert_eq!(bes("-"), as_they_are);
    for active in [
        "-\nrpool/ROOT/old\tnone\toff",
        "-\nrpool/ROOT/old\tnone\toff\n",
        "-\nrpool/home\t/\ton",
        "on\tb",
    ] {
        assert_eq!(bes(active), as_they_are, "{active:?}");
    }
}

/// F6: no root /run directory, or a /run/bko-be of the root's own (the
/// backup's would mix with it), or a boot environment whose key isn't
/// loaded: nothing of it is mounted, and it stays in `unmounted`, as before.
#[test]
fn inactive_boot_environments_left_as_before() {
    for (files, key, why) in [
        (&[][..], "available", "no /run that is a real directory"),
        (&[("run/bko-be/x", "")][..], "available", "its own /run/bko-be"),
        (&[("run/.k", "")][..], "unavailable", "its key isn't loaded"),
    ] {
        let f = be_fake(files, key);
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        assert!(!f.called("rpool/ROOT/old /run"), "{why}");
        assert!(
            v.get_arr("notes").unwrap().iter().any(|n| n.as_str().is_some_and(|n| n.contains(why))),
            "{why}: {}",
            v.pretty()
        );
        let un: Vec<&str> = v
            .get_arr("unmounted")
            .unwrap()
            .iter()
            .filter_map(|u| u.get_str("name"))
            .collect();
        assert_eq!(un, ["rpool/ROOT/old", "rpool/ROOT/old/var"], "{why}");
        assert!(super::state::State::load(&f, STATE).unwrap().unwrap().tree_bes.is_empty());
        let (c, _) = super::close(&f, STATE);
        assert_eq!(c, 0);
        all_closed(&f, &["/dev/vda"]);
    }
}

/// The review of F6 (2026-12-16): a boot environment's children are
/// mounted by path, parents first, as load mounts them: old/a at /var/lib
/// after old/b at /var, where a's mount point is (in name order, a's went
/// first, b's hid it, and a's files were lost).
#[test]
fn inactive_boot_environment_children_mounted_parents_first() {
    let f = be_fake_kids(
        &[("run/.k", "")],
        "available",
        &[
            ("rpool/ROOT/old/a", "/var/lib", &[("x", "")]),
            ("rpool/ROOT/old/b", "/var", &[("lib/.k", ""), ("log/y", "")]),
        ],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let dir = format!("{WORK}/be");
    let ro = "ro,zfsutil,nodev,nosuid,noexec";
    let m = |ds: &str, at: &str| f.index(&format!("mount -t zfs -o {ro} {ds} {dir}/{at}"));
    let (old, b, a) = (m("rpool/ROOT/old", "old"), m("rpool/ROOT/old/b", "old/var"), m("rpool/ROOT/old/a", "old/var/lib"));
    assert!(old < b && b < a, "{old} {b} {a}");
    let st = super::state::State::load(&f, STATE).unwrap().unwrap();
    assert_eq!(
        st.tree_bes.iter().map(|b| b.path.as_str()).collect::<Vec<_>>(),
        ["/run/bko-be/old", "/run/bko-be/old/var", "/run/bko-be/old/var/lib"]
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// The review of F6: source open mounts only what its state can read back
/// (`state::tree_be_kept`), its dataset name, mount point and place alike,
/// so the dump's `extra` and the state's `tree_bes` agree.  A child with a
/// space in its mount point stays in `unmounted`, with a note, as before;
/// the boot environment's others are taken.
#[test]
fn inactive_boot_environment_child_the_state_cant_keep_left_as_before() {
    let f = be_fake_kids(
        &[("run/.k", "")],
        "available",
        &[
            ("rpool/ROOT/old/var", "/var", &[("log/x", ""), ("my data/.k", "")]),
            ("rpool/ROOT/old/data", "/var/my data", &[("z", "")]),
        ],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert!(!f.called("rpool/ROOT/old/data /"), "{:?}", f.calls.borrow());
    assert!(
        v.get_arr("notes").unwrap().iter().any(|n| n
            .as_str()
            .is_some_and(|n| n.contains("ZFS rpool/ROOT/old/data: its name or mount point (/run/bko-be/old/var/my data) has a space"))),
        "{}",
        v.pretty()
    );
    let ex: Vec<&str> = v
        .get_arr("extra")
        .unwrap()
        .iter()
        .filter_map(|e| e.get_str("dev"))
        .collect();
    assert_eq!(ex, ["rpool/ROOT/old", "rpool/ROOT/old/var"]);
    let st = super::state::State::load(&f, STATE).unwrap().unwrap();
    assert_eq!(
        st.tree_bes.iter().map(|b| b.dataset.as_str()).collect::<Vec<_>>(),
        ex
    );
    let un: Vec<&str> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter_map(|u| u.get_str("name"))
        .collect();
    assert_eq!(un, ["rpool/ROOT/old/data"]);
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// The review of F6, BE paths nesting: rpool/ROOT/old and rpool/BE2/old
/// share a name in one pool, and rpool/ROOT/rpool's short place,
/// /run/bko-be/rpool, would be around theirs (/run/bko-be/rpool/ROOT/old,
/// …), so every boot environment is at its whole name (`zfs_be::build`):
/// all four are mounted, none inside another, and none is in `unmounted`.
#[test]
fn inactive_boot_environments_whose_places_would_nest_taken_at_their_whole_names() {
    let f = be_fake_more(
        &[("run/.k", "")],
        "available",
        &[],
        &[
            ("rpool/BE2/old", &[("etc/os-release", "ID=void\n")]),
            ("rpool/ROOT/rpool", &[("etc/os-release", "ID=void\n")]),
            ("rpool/ROOT/new", &[("etc/os-release", "ID=void\n")]),
        ],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let st = super::state::State::load(&f, STATE).unwrap().unwrap();
    assert_eq!(
        st.tree_bes.iter().map(|b| (b.dataset.as_str(), b.path.as_str())).collect::<Vec<_>>(),
        [
            ("rpool/BE2/old", "/run/bko-be/rpool/BE2/old"),
            ("rpool/ROOT/new", "/run/bko-be/rpool/ROOT/new"),
            ("rpool/ROOT/old", "/run/bko-be/rpool/ROOT/old"),
            ("rpool/ROOT/rpool", "/run/bko-be/rpool/ROOT/rpool"),
        ]
    );
    let un: Vec<&str> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter_map(|u| u.get_str("name"))
        .collect();
    assert!(un.is_empty(), "{un:?}");
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// The review of F6: two of a boot environment's children at one place (a
/// legacy one at its name, var, and one whose mountpoint is /var): the one
/// mounted on top (by path, then name) is taken, the hidden one isn't
/// mounted for nothing (`zfs_be::shadowed`), with a note.
#[test]
fn inactive_boot_environment_child_hidden_by_another_not_mounted() {
    let f = be_fake_kids(
        &[("run/.k", "")],
        "available",
        &[
            ("rpool/ROOT/old/a", "/var", &[("x", "")]),
            ("rpool/ROOT/old/b", "/var", &[("y", "")]),
        ],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert!(!f.called(&format!("rpool/ROOT/old/a {WORK}")), "{:?}", f.calls.borrow());
    assert!(f.called(&format!("rpool/ROOT/old/b {WORK}/be/old/var")));
    assert!(
        v.get_arr("notes").unwrap().iter().any(|n| n.as_str().is_some_and(|n| n
            .contains("ZFS rpool/ROOT/old/a: rpool/ROOT/old/b is mounted at its place (/run/bko-be/old/var) on top of it"))),
        "{}",
        v.pretty()
    );
    let st = super::state::State::load(&f, STATE).unwrap().unwrap();
    assert_eq!(
        st.tree_bes.iter().map(|b| b.dataset.as_str()).collect::<Vec<_>>(),
        ["rpool/ROOT/old", "rpool/ROOT/old/b"]
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn a_pool_busy_for_a_moment_after_its_unmounts_is_exported_on_a_retry() {
    // stick-stacks 2026-12-10 (Q35, Q40): ubuntu26-zfs and void-zbm-enc,
    // where the export follows the last unmount at once, got "pool is
    // busy" every time; a second close a second later exported the pool.
    let f = zfs_fake("ONLINE");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    f.busy_exports.borrow_mut().insert("rpool".into(), 2);
    let (c, v) = super::close(&f, STATE);
    assert_eq!(c, 0, "{}", v.compact());
    let exports = f
        .calls
        .borrow()
        .iter()
        .filter(|c| *c == "zpool export rpool")
        .count();
    assert_eq!(exports, 3);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn a_pool_that_stays_busy_is_a_problem_and_its_disk_stays_read_only() {
    let f = zfs_fake("ONLINE");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    f.busy_exports.borrow_mut().insert("rpool".into(), 1000);
    let (c, v) = super::close(&f, STATE);
    assert_eq!(c, 1);
    let text = v.compact();
    assert!(text.contains("pool is busy"), "{text}");
    assert!(!f.called("blockdev --setrw /dev/vda"));
    let exports = f
        .calls
        .borrow()
        .iter()
        .filter(|c| *c == "zpool export rpool")
        .count();
    assert!((2..=10).contains(&exports), "{exports}");
}

#[test]
fn a_pool_that_wont_import_stops_the_run() {
    let f = zfs_fake("UNAVAIL");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "pool_import_failed"));
    assert!(!f.called("zpool import -f"));
    all_closed(&f, &["/dev/vda"]);
}

/// `zpool import`'s listing of the pool NAME of `zfs_fake`, with the lines
/// ID (its `id:` line, or none) and MORE.
fn zfs_listing(name: &str, id: &str, more: &str) -> String {
    format!("   pool: {name}\n{id}  state: ONLINE\n action: The pool can be imported.\n{more}")
}

/// A pool whose name ZFS wouldn't give, or whose ID isn't a number, is
/// never handed to zpool (or, as part of a path, to mount).
#[test]
fn a_pool_with_an_unsafe_name_or_id_is_not_imported() {
    for (name, id) in [
        ("..", "     id: 777\n"),
        ("-x", "     id: 777\n"),
        ("a/b", "     id: 777\n"),
        ("rpool", "     id: -x\n"),
        ("rpool", "     id: 77a\n"),
        ("rpool", ""),
    ] {
        let f = zfs_fake("ONLINE").text(
            &["zpool", "import", "-d", "/dev/vda3"],
            &zfs_listing(name, id, ""),
        );
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        assert_eq!((c, refusal(&v).0.as_str()), (1, "name_unsafe"), "{name} {id}");
        assert!(!f.called("zpool import -f") && !f.called("zpool export"), "{name} {id}");
        all_closed(&f, &["/dev/vda"]);
    }
}

/// The ID is the line zpool prints under the pool's name: lines like it
/// further down (a comment's text) change nothing.
#[test]
fn a_pools_id_is_the_first_line_of_its_record() {
    let f = zfs_fake("ONLINE").text(
        &["zpool", "import", "-d", "/dev/vda3"],
        &zfs_listing("rpool", "     id: 777\n", "comment: my pool\nid: 5\nstate: FAULTED\n"),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert!(f.called("-d /dev/vda3 777"));
    let two = super::parse::import_scan(&format!(
        "{}\n{}",
        zfs_listing("a", "     id: 1\n", "id: 3\n"),
        zfs_listing("my pool", "     id: 18446744073709551615\n", "")
    ));
    let ids: Vec<(&str, &str)> = two
        .iter()
        .map(|p| (p.name.as_str(), p.id.as_str()))
        .collect();
    assert_eq!(ids, [("a", "1"), ("my pool", "18446744073709551615")]);
    // ZFS takes a name that ends in a blank: asked for without it, the pool
    // would seem to be gone when it's to be exported.
    let blank = super::parse::import_scan(&zfs_listing("z ", "     id: 1\n", ""));
    assert_eq!((blank[0].name.as_str(), blank[0].state.as_str()), ("z ", "ONLINE"));
}

/// A root dataset whose mount point has a `..` part isn't mounted to look
/// into: it would come up outside the altroot.
#[test]
fn a_root_dataset_that_mounts_outside_the_altroot_is_passed_over() {
    let f = zfs_fake("ONLINE").text(
        &["zfs", "get", "-H", "-o", "value", "mountpoint", "rpool/ROOT/void"],
        &format!("{ALT}/../../x\n"),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "no_root"));
    assert!(!f.called("zfs mount rpool/ROOT/void"));
    assert!(f.called("zpool export rpool"));
    all_closed(&f, &["/dev/vda"]);
}

/// A pool of this system's own with the name of the disks' pool: the open
/// stops before it imports anything, and that pool is never exported.
#[test]
fn a_pool_of_the_same_name_here_stops_the_run_and_stays() {
    let f = zfs_fake("ONLINE").text(&["zpool", "list", "-H", "-o", "name"], "tank\nrpool\n");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "pool_import_failed"));
    assert!(text.contains("a pool named rpool is imported on this system already"), "{text}");
    assert!(!f.called("zpool import -f") && !f.called("zpool export"));
    all_closed(&f, &["/dev/vda"]);
    // Another one's name is no matter; no answer is a refusal.
    let f = zfs_fake("ONLINE").text(&["zpool", "list", "-H", "-o", "name"], "tank\n");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let f = zfs_fake("ONLINE").exact(
        "zpool list -H -o name",
        Out::fail(1, "internal error: failed to initialize ZFS library"),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "pool_import_failed"));
    assert!(!f.called("zpool import -f"));
}

/// `zpool export` takes a name, so the undo asks for that pool's ID first:
/// a failed import exports the pool it left, not another of its name.
#[test]
fn a_failed_import_never_exports_another_pool_of_the_name() {
    for (guid, exported) in [("888\n", false), ("777\n", true)] {
        let f = zfs_fake("ONLINE")
            .exact(
                &format!("zpool import -f -N -o readonly=on -R {ALT} -d /dev/vda3 777"),
                Out::fail(1, "cannot import 'rpool': a pool with that name already exists"),
            )
            .text(&["zpool", "list", "-H", "-o", "guid", "rpool"], guid);
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        assert_eq!((c, refusal(&v).0.as_str()), (1, "pool_import_failed"));
        assert_eq!(f.called("zpool export rpool"), exported, "{guid}");
        all_closed(&f, &["/dev/vda"]);
    }
}

/// What a failed step leaves and the undo can't close is still recorded:
/// the disk stays read-only, and the next close tries again.
#[test]
fn a_failed_step_that_cant_be_undone_is_left_for_the_close() {
    let import = format!("zpool import -f -N -o readonly=on -R {ALT} -d /dev/vda3 777");
    let zfs = |busy: u32| {
        let f = zfs_fake("ONLINE")
            .exact(&import, Out::fail(1, "cannot import 'rpool': I/O error"))
            .text(&["zpool", "list", "-H", "-o", "guid", "rpool"], "777\n");
        f.busy_exports.borrow_mut().insert("rpool".into(), busy);
        f
    };
    let map = format!("/dev/mapper/luks-{L1}");
    let shut = format!("cryptsetup close luks-{L1}");
    let luks = luks_lvm()
        .words(
            &["cryptsetup", "open"],
            Out::fail(1, "Device or resource busy"),
        )
        .leaves(&["cryptsetup open"], vec![Effect::Node(map)])
        .exact(&shut, Out::fail(5, "is still in use"));
    let md = || {
        md_fake(
            &[("/dev/vda1", 40)],
            2,
            Out::fail(1, "mdadm: failed to RUN_ARRAY"),
        )
        .exact(
            "mdadm --stop /dev/md127",
            Out::fail(1, "Cannot get exclusive access"),
        )
    };
    // The name another array's: ours goes by its members.
    let md_named = md();
    md_named.nodes.borrow_mut().insert("/dev/md/root".into());
    let by_members = "mdadm --stop (the array on /dev/mapper/bko-src-md-vda1)";
    let keys = [("rpool/ROOT", "/run/k")];
    for (f, code, undo, kind) in [
        (zfs(99), "pool_import_failed", "zpool export rpool", "pool"),
        (luks, "no_key", shut.as_str(), "luks"),
        (md(), "needs_force", "mdadm --stop /dev/md/root", "md"),
        (md_named, "needs_force", by_members, "md"),
    ] {
        let (c, v) = open(&f, &opts(&["vda"], &keys));
        assert_eq!((c, refusal(&v).0.as_str()), (1, code));
        let steps: Vec<&str> = v
            .get_arr("close_problems")
            .unwrap()
            .iter()
            .filter_map(|p| p.get_str("step"))
            .collect();
        assert!(steps.contains(&undo), "{steps:?}");
        assert!(steps.contains(&"blockdev --setrw /dev/vda"), "{steps:?}");
        assert!(!f.called("blockdev --setrw") && !f.called("--stop /dev/md/root"));
        let state = f.files.borrow().get(STATE).cloned().unwrap();
        assert!(state.contains(&format!(r#""kind": "{kind}""#)), "{state}");
        // It lets go: the next close has it, and only then the disk.
        f.busy_exports.borrow_mut().clear();
        f.exact.borrow_mut().remove(&shut);
        f.exact.borrow_mut().remove("mdadm --stop /dev/md127");
        let (c, v) = super::close(&f, STATE);
        assert_eq!(c, 0, "{}", v.pretty());
        all_closed(&f, &["/dev/vda"]);
    }
    // Busy only for the undo's own tries: the refused open's close has it.
    let f = zfs(5);
    let (c, v) = open(&f, &opts(&["vda"], &keys));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "pool_import_failed"));
    assert_eq!(v.get_arr("close_problems").map(Vec::len), Some(0));
    assert_eq!(
        v.get_arr("closed").unwrap()[0].as_str(),
        Some("zpool export rpool")
    );
    all_closed(&f, &["/dev/vda"]);
}

/// A mapping or an array that had the name before the open is the rescue
/// system's own: neither undone nor left for a close.
#[test]
fn a_name_in_use_here_already_is_never_undone() {
    let host = |f: Fake, node: &str| {
        f.nodes.borrow_mut().insert(node.into());
        f
    };
    let luks = luks_lvm();
    let dm = md_fake(&[("/dev/vda1", 40)], 2, Out::text(""));
    let md = md_fake(&[("/dev/vda1", 40)], 2, Out::fail(1, "is already in use"));
    for (f, node, code, undo) in [
        (
            luks,
            format!("/dev/mapper/luks-{L1}"),
            "in_use",
            "cryptsetup close",
        ),
        (
            dm,
            "/dev/mapper/bko-src-md-vda1".into(),
            "md_snapshot_failed",
            "dmsetup",
        ),
        (
            md,
            "/dev/md/root".into(),
            "needs_force",
            "mdadm --stop /dev/md/root",
        ),
    ] {
        let f = host(f, &node);
        let (c, v) = open(&f, &opts(&["vda"], &[("a", "/run/k")]));
        assert_eq!((c, refusal(&v).0.as_str()), (1, code));
        assert!(!f.called(undo), "{undo}");
        assert!(f.nodes.borrow().contains(&node), "{node}");
        assert_eq!(v.get_arr("close_problems").map(Vec::len), Some(0));
        // (An array of ours is still found, by its members.)
        assert!(f.holders.borrow().values().all(Vec::is_empty));
        all_closed(&f, &["/dev/vda"]);
    }
}

/// `luks_lvm` with a second LUKS volume of UUID, /dev/vda4; what is on the
/// first is found under NAME too.
fn luks_twice(uuid: &str, name: &str) -> Fake {
    let vda2 = n("/dev/vda2", "part", "ext4").uuid("B1").json().compact();
    let vda4 = n("/dev/vda4", "part", "crypto_LUKS")
        .uuid(uuid)
        .set("fsver", "2");
    let both = format!("{vda2},{}", vda4.json().compact());
    let mut f = luks_lvm()
        .text(
            &[
                "cryptsetup",
                "luksDump",
                "--dump-json-metadata",
                "/dev/vda4",
            ],
            luks_json(),
        )
        .words(
            &["cryptsetup", "open", "--readonly", "/dev/vda4"],
            Out::text(""),
        )
        .on(
            &["cryptsetup", "open", "/dev/vda3", name],
            vec![Effect::Answer(
                lsblk_key(&["/dev/vda"]),
                Out::text(&luks_tree(name, false)),
            )],
        )
        .on(
            &["vgchange", "-ay", &format!("/dev/mapper/{name}$")],
            vec![
                Effect::Answer(
                    lsblk_key(&["/dev/vda"]),
                    Out::text(&luks_tree(name, true)),
                ),
                Effect::Node("/dev/mapper/vg0-root".into()),
                Effect::Node("/dev/mapper/vg0-swap".into()),
            ],
        );
    for out in f.exact.borrow_mut().values_mut() {
        out.stdout = out.stdout.replace(&vda2, &both);
    }
    for e in f.hooks.iter_mut().flat_map(|(_, e)| e) {
        if let Effect::Answer(_, out) = e {
            out.stdout = out.stdout.replace(&vda2, &both);
        }
    }
    f
}

/// Two volumes with one LUKS UUID (a copy of a disk, or one by two paths)
/// would have one name: refused by both devices' names before a key is asked
/// for, not as a mapping of this system's to be closed first.
#[test]
fn two_volumes_with_one_luks_uuid_are_refused_by_name() {
    for keys in [&[][..], &[("a", "/run/k")]] {
        let f = luks_twice(&L1.to_uppercase(), "none");
        let (c, v) = open(&f, &opts(&["vda"], keys));
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "luks_unhandled"), "{text}");
        assert!(
            text.contains("/dev/vda4 and /dev/vda3 hold the same LUKS volume ("),
            "{text}"
        );
        assert!(!f.called("cryptsetup open"));
        all_closed(&f, &["/dev/vda"]);
    }
}

/// One in the other: the LV vg0-swap, on a volume that is open by then, has
/// its UUID.  Refused the same, and no key is asked for it.
#[test]
fn a_luks_volume_inside_one_of_its_uuid_is_refused_by_name() {
    let lv = |ty: &str| n("/dev/mapper/vg0-swap", "lvm", ty).kname("dm-2");
    let inner = lv("crypto_LUKS").uuid(L1).set("fsver", "2");
    let (swap, inner) = (lv("swap").json().compact(), inner.json().compact());
    let dump = "cryptsetup luksDump --dump-json-metadata /dev/mapper/vg0-swap";
    let dump: Vec<&str> = dump.split(' ').collect();
    let mut f = luks_lvm().text(&dump, luks_json());
    for e in f.hooks.iter_mut().flat_map(|(_, e)| e) {
        if let Effect::Answer(_, out) = e {
            out.stdout = out.stdout.replace(&swap, &inner);
        }
    }
    let (c, v) = open(&f, &opts(&["vda"], &[("a", "/run/k")]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "luks_unhandled"), "{text}");
    assert!(
        text.starts_with("/dev/vda3 and /dev/mapper/vg0-swap hold the same LUKS volume ("),
        "{text}"
    );
    assert!(f.called("cryptsetup open --readonly --key-file /run/k /dev/vda3"));
    assert!(!f.called("--key-file /run/k /dev/mapper/vg0-swap"));
    all_closed(&f, &["/dev/vda"]);
}

/// Two UUIDs and one name: a copied disk was given a new UUID, and its
/// crypttab still names the mapping by the old one.  That volume has the
/// name, and the old disk's one of bko-holt's.
#[test]
fn two_luks_volumes_that_would_have_one_name_have_one_each() {
    let old = "1b2c3d4e-0000-4000-8000-00000000000b";
    let name = format!("luks-{old}");
    let f = luks_twice(old, &name).content(
        "/dev/mapper/vg0-root",
        &[("etc/crypttab", &format!("{name} UUID={L1} none luks\n"))],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("a", "/run/k")]));
    ok_or_show(c, &v, &f);
    for (dev, name) in [("vda3", name.clone()), ("vda4", format!("bko-{name}"))] {
        let open = format!("cryptsetup open --readonly --key-file /run/k /dev/{dev} {name}");
        assert_eq!(f.calls.borrow().iter().filter(|c| **c == open).count(), 1, "{open}");
    }
    assert_eq!(super::close(&f, STATE).0, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// A guard that can't be set, or a scan that can't be forgotten, leaves
/// nothing: no state file that would stop the next open.
#[test]
fn a_guard_or_scan_that_fails_leaves_no_step() {
    let forget = "btrfs device scan --forget";
    for (f, cmds, code) in [
        (
            luks_lvm(),
            ["blockdev --setro /dev/vda", "blockdev --setrw /dev/vda"],
            "guard_failed",
        ),
        (btrfs_fake(0), [forget, forget], "command_failed"),
    ] {
        let f = cmds.iter().fold(f, |f, c| {
            f.exact(c, Out::fail(1, "Inappropriate ioctl for device"))
        });
        let (c, v) = open(&f, &opts(&["vda"], &[("a", "/run/k")]));
        assert_eq!((c, refusal(&v).0.as_str()), (1, code));
        assert_eq!(v.get_arr("close_problems").map(Vec::len), Some(0));
        assert!(!f.files.borrow().contains_key(STATE));
    }
}

/// A disk with an ext4 root and an ext4 whose fstab line says DATA.
fn root_and_data(data: &str) -> Fake {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "ext4").uuid("R1"))
        .kid(n("/dev/vda2", "part", "ext4").uuid("D1"))]);
    let fstab = format!("UUID=R1 / ext4 defaults 0 1\nUUID=D1 {data} ext4 defaults 0 2\n");
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .content(
            "/dev/vda1",
            &[
                ("etc/fstab", fstab.as_str()),
                ("etc/os-release", "ID=debian\n"),
                ("data/.k", ""),
            ],
        )
        .content("/dev/vda2", &[("x", "")]);
    for d in ["/dev/vda1", "/dev/vda2"] {
        let (argv, out) = lsblk_s(d, "/dev/vda");
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        f = f.text(&a, &out);
    }
    clean_ext(f, &["/dev/vda1", "/dev/vda2"])
}

/// A filesystem that won't mount to be looked at doesn't stop the open;
/// a mount it left all the same is closed with the rest.
#[test]
fn a_look_that_leaves_a_mount_is_closed_with_the_rest() {
    let probe = format!("{WORK}/probe");
    let umount = format!("umount {probe}");
    let f = root_and_data("/data")
        .words(
            &["mount", "/dev/vda2", &probe],
            Out::fail(32, "mount: interrupted"),
        )
        .leaves(
            &["mount ", "/dev/vda2", &probe],
            vec![
                Effect::Mount("/dev/vda2".into(), probe.clone()),
                Effect::Answer(umount.clone(), Out::fail(32, "umount: target is busy")),
            ],
        );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(
        v.compact().contains("a failed step left something open"),
        "{}",
        v.pretty()
    );
    let (c, v) = super::close(&f, STATE);
    assert_eq!(c, 1);
    assert_eq!(v.get_arr("left").map(Vec::len), Some(2), "{}", v.pretty());
    assert!(!f.called("blockdev --setrw"));
    f.exact.borrow_mut().remove(&umount);
    let (c, v) = super::close(&f, STATE);
    assert_eq!(c, 0, "{}", v.pretty());
    all_closed(&f, &["/dev/vda"]);
}

/// The kernel lists a mount without the slash too many that its fstab line
/// has: it's taken away, and the mount is found and unmounted.
#[test]
fn a_mount_point_with_a_slash_too_many_is_unmounted() {
    for data in ["/data", "/data/", "//data"] {
        let f = root_and_data(data);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(f.mounted(), [ALT.to_string(), format!("{ALT}/data")]);
        let (c, v) = super::close(&f, STATE);
        assert_eq!(c, 0, "{data}: {}", v.pretty());
        all_closed(&f, &["/dev/vda"]);
    }
    // A step an older version recorded, or a dataset's.
    let f = root_and_data("/data");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    let target = format!("{ALT}/data/");
    super::close::undo(&f, &super::state::Step::Mount { target }).unwrap();
    assert_eq!(f.mounted(), [ALT]);
    // A parent comes before what is below it, however it is written.
    let mut files: Vec<String> =
        crate::mounts::parse_fstab("a //srv/data ext4\nb /srv/ ext4\nc none swap\nd / ext4\n")
            .into_iter()
            .map(|e| e.file)
            .collect();
    files.sort();
    assert_eq!(files, ["/", "/srv", "/srv/data", "none"]);
}

/// A mount point that is a link in the installed system, to a place where
/// the rescue system has a mount: refused, not taken for mounted already.
#[test]
fn a_mount_point_that_links_to_a_mount_here_is_refused() {
    let f = root_and_data("/lnk").real(&format!("{ALT}/lnk"), "/tmp");
    f.mounts.borrow_mut().push(MountRec {
        source: "tmpfs".into(),
        target: "/tmp".into(),
        fstype: "tmpfs".into(),
        sub: String::new(),
    });
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "target_unsafe"));
    assert_eq!(f.mounted(), ["/tmp"]);
}

/// An altroot that isn't its own real path is refused before anything is
/// touched: its mounts couldn't be told from none.
#[test]
fn an_altroot_by_another_path_is_refused() {
    for (at, real) in [("/mnt//src", "/mnt/src"), ("/lnk/src", "/var/mnt/src")] {
        let f = root_and_data("/data").real(at, real);
        let mut o = opts(&["vda"], &[]);
        o.altroot = at.into();
        let (c, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "altroot_unsafe"));
        assert!(text.contains(&format!("give --altroot {real}")), "{text}");
        assert!(!f.called("blockdev") && !f.called("mount"));
        assert!(!f.files.borrow().contains_key(STATE));
    }
}

/// The close, too, exports only the pool the open imported: after a crash
/// or an export by hand, one of its name may be this system's own.  A state
/// file from before the ID was in it is closed by the name.
#[test]
fn the_close_exports_only_the_pool_it_opened() {
    let own = &["zpool", "list", "-H", "-o", "guid", "rpool"];
    let f = zfs_fake("ONLINE");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let state = f.files.borrow().get(STATE).cloned().unwrap();
    assert_eq!(state.matches(r#""id": "777""#).count(), 1, "{state}");
    // (No answer: the pool stays, and its step for the next close.)
    let f = f.text(own, "-\n");
    let (c, v) = super::close(&f, STATE);
    assert_eq!(c, 1);
    assert!(v.compact().contains("gives no ID for the pool rpool"), "{}", v.pretty());
    assert!(!f.called("zpool export") && !f.called("blockdev --setrw"));
    let f = f.text(own, "888\n");
    let (c, v) = super::close(&f, STATE);
    assert_eq!(c, 0, "{}", v.pretty());
    assert!(!f.called("zpool export"));

    let f = zfs_fake("ONLINE");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let old = crate::json::parse(&state).unwrap();
    let step = super::state::Step::from_json(
        old.get_arr("steps")
            .unwrap()
            .iter()
            .find(|s| s.get_str("kind") == Some("pool"))
            .unwrap(),
    );
    assert_eq!(
        step,
        Some(super::state::Step::Pool { pool: "rpool".into(), id: "777".into() })
    );
    let before = crate::json::parse(r#"{"kind": "pool", "pool": "rpool"}"#).unwrap();
    let step = super::state::Step::from_json(&before).unwrap();
    assert_eq!(step, super::state::Step::Pool { pool: "rpool".into(), id: String::new() });
    super::close::undo(&f, &step).unwrap();
    assert!(f.called("zpool export rpool"));
}

#[test]
fn an_encrypted_dataset_without_a_key_stops_the_run() {
    let f = zfs_fake("ONLINE").words(
        &["zfs", "load-key"],
        Out::fail(255, "Key load error: Incorrect key provided"),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("x", "/run/k")]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "no_key"));
    assert!(f.called("zpool export rpool"));
    all_closed(&f, &["/dev/vda"]);
}

// ---- btrfs and D3 -----------------------------------------------------------------

fn btrfs_fake(log_root: u64) -> Fake {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "ext4").uuid("BOOT"))
        .kid(n("/dev/vda2", "part", "btrfs").uuid("FS1"))]);
    let fstab = "UUID=FS1 / btrfs subvol=root,compress=zstd:1,defaults 0 0\nUUID=BOOT /boot ext4 defaults 1 2\nUUID=FS1 /home btrfs subvol=home,compress=zstd:1 0 0\n";
    let top = format!("{WORK}/top-FS1");
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .text(&["btrfs", "inspect-internal", "dump-super", "/dev/vda2"], &format!("csum_type\t0 (crc32c)\nmagic\t\t_BHRfS_M [match]\nfsid\t\tFS1\nlog_root\t{log_root}\nnum_devices\t1\n"))
        .text(&["btrfs", "subvolume", "get-default", &top], "ID 5 (FS_TREE)\n")
        .text(&["btrfs", "subvolume", "list", "-q", &top], "ID 256 gen 9 top level 5 parent_uuid - path root\nID 257 gen 9 top level 5 parent_uuid - path home\nID 258 gen 9 top level 5 parent_uuid 1-2 path snap\nID 259 gen 9 top level 256 parent_uuid - path root/var/lib/machines\n")
        .text(&["btrfs", "inspect-internal", "rootid", ALT], "256\n")
        .text(&["dumpe2fs", "-h", "/dev/vda1"], "Filesystem features: has_journal\n")
        .content("/dev/vda2", &[("root/etc/fstab", fstab), ("root/etc/os-release", "ID=fedora\n"), ("root/boot/.k", ""), ("root/home/.k", ""), ("home/m/x", ""), ("snap/etc/fstab", fstab), ("snap/etc/os-release", "ID=fedora\n")])
        .content("/dev/vda1", &[("vmlinuz", "")])
        .text(&["lsblk", "-J", "-s", "-p", "-o", "NAME,KNAME,TYPE", "/dev/vda1"], &tree(&[n("/dev/vda1", "part", "").kid(n("/dev/vda", "disk", ""))]))
        .text(&["lsblk", "-J", "-s", "-p", "-o", "NAME,KNAME,TYPE", "/dev/vda2"], &tree(&[n("/dev/vda2", "part", "").kid(n("/dev/vda", "disk", ""))]));
    f.subvol_ids.insert(256, "root".into());
    f
}

#[test]
fn btrfs_subvolumes_mount_by_fstab_and_unmounted_ones_are_named() {
    let f = btrfs_fake(0);
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    // The internal devices only, after forgetting the rest.
    assert!(f.index("btrfs device scan --forget") < f.index("btrfs device scan /dev/vda2"));
    assert!(f.called(&format!(
        "mount -t btrfs -o ro,rescue=nologreplay,subvolid=5 /dev/vda2 {WORK}/top-FS1"
    )));
    assert!(f.called(&format!(
        "mount -t btrfs -o subvol=root,compress=zstd:1,ro,rescue=nologreplay /dev/vda2 {ALT}"
    )));
    assert!(f.called(&format!(
        "mount -t btrfs -o subvol=home,compress=zstd:1,ro,rescue=nologreplay /dev/vda2 {ALT}/home"
    )));
    // The top level is gone before the dump; the snapshot is named (D8),
    // the nested subvolume isn't.
    assert_eq!(
        f.mounted(),
        [
            ALT.to_string(),
            format!("{ALT}/boot"),
            format!("{ALT}/home")
        ]
    );
    let un: Vec<&str> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter_map(|u| u.get_str("name"))
        .collect();
    assert_eq!(un, ["snap"]);
    assert_eq!(v.str_at(&["root", "subvol"]), Some("root"));
    // The top level's unmount (our own, in WORK) leaves the root's "/" in
    // the document (S2's QEMU check: fedora44 and leap16 had lost it).
    let targets: Vec<&str> = v
        .get_arr("mounts")
        .unwrap()
        .iter()
        .filter_map(|m| m.get_str("target"))
        .collect();
    assert_eq!(targets.first(), Some(&"/"), "{targets:?}");
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
    assert!(
        f.calls
            .borrow()
            .iter()
            .rev()
            .take(3)
            .any(|c| c == "btrfs device scan --forget")
    );
}

/// The superblock of device ID of the btrfs FSID, which counts DEVS, as
/// `btrfs inspect-internal dump-super` prints it.
fn seeded_superblock(fsid: &str, devs: u32, id: u32) -> String {
    format!(
        "magic\t\t_BHRfS_M [match]\nfsid\t\t{fsid}\nchunk_root_generation\t8\nchunk_root\t\t22036480\nchunk_root_level\t0\nlog_root\t0\nnum_devices\t{devs}\ndev_item.devid\t\t{id}\n"
    )
}

/// FS1's chunk tree: its devices' IDs and the filesystem each is of.
fn seeded_chunk_tree(devs: &[(u32, &str)]) -> String {
    let mut t = "btrfs-progs v6.17\nchunk tree\nleaf 22036480 items 3 free space 15626 generation 8 owner CHUNK_TREE\nfs uuid FS1\nchunk uuid C1\n".to_string();
    for (id, fsid) in devs {
        let _ = write!(
            t,
            "\titem 0 key (DEV_ITEMS DEV_ITEM {id}) itemoff 16185 itemsize 98\n\t\tdevid {id} total_bytes 1073741824 bytes_used 134217728\n\t\tio_align 4096 io_width 4096 sector_size 4096 type 0\n\t\tuuid D{id}\n\t\tfsid {fsid}\n"
        );
    }
    t + "\titem 2 key (FIRST_CHUNK_TREE CHUNK_ITEM 22020096) itemoff 15975 itemsize 112\n\t\tnum_stripes 1 sub_stripes 0\n\t\t\tstripe 0 devid 2 offset 1048576\n\t\t\tdev_uuid D2\n"
}

/// What `dump-super` has of a seed device's flags (btrfs-progs 7.3).
const SEED_FLAGS: &str = "flags\t\t\t0x100000001\n\t\t\t( WRITTEN |\n\t\t\t  SEEDING )\n";

/// The notes of V that call something a seed device.
fn seed_notes(v: &Value) -> Vec<String> {
    v.get_arr("notes")
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|n| n.contains("seed device"))
        .map(str::to_string)
        .collect()
}

/// `btrfstune -S 1 /dev/vda3`, then `btrfs device add /dev/vda2` on its
/// mount: a btrfs of its own, FS1, which counts the seed as a device, shows
/// its files and has its label.  With the seed here it opens, by its own
/// device, which that label means too; the seed is mounted by nothing, and
/// left out of nothing.  A seed under the seed is as well.
#[test]
fn a_btrfs_built_on_a_seed_device_is_opened() {
    for deep in [false, true] {
        let mut disk = n("/dev/vda", "disk", "")
            .kid(n("/dev/vda1", "part", "ext4").uuid("BOOT"))
            .kid(
                n("/dev/vda3", "part", "btrfs")
                    .uuid("SEED")
                    .set("label", "L"),
            )
            .kid(
                n("/dev/vda2", "part", "btrfs")
                    .uuid("FS1")
                    .set("label", "L"),
            );
        let mut devs = vec![(1, "SEED"), (2, "FS1")];
        let mut names = vec!["/dev/vda3", "/dev/vda2"];
        if deep {
            disk = disk.kid(n("/dev/vda4", "part", "btrfs").uuid("SEED2"));
            devs = vec![(1, "SEED"), (2, "SEED2"), (3, "FS1")];
            names.push("/dev/vda4");
        }
        let count = u32::try_from(devs.len()).unwrap();
        let t = tree(&[disk]);
        let fstab = "LABEL=L / btrfs subvol=root 0 0\nUUID=BOOT /boot ext4 defaults 1 2\nLABEL=L /home btrfs subvol=home 0 0\n";
        let mut f = btrfs_fake(0)
            .content("/dev/vda2", &[("root/etc/fstab", fstab)])
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t));
        for (dev, uuid, on, flags) in [
            ("/dev/vda2", "FS1", count, ""),
            ("/dev/vda3", "SEED", 1, SEED_FLAGS),
            ("/dev/vda4", "SEED2", 2, SEED_FLAGS),
        ] {
            let mut argv = vec!["btrfs", "inspect-internal", "dump-tree", "--noscan"];
            argv.extend(["--follow", "-b", "22036480", dev]);
            argv.extend(names.iter().copied().filter(|d| *d != dev));
            f = f
                .text(
                    &["btrfs", "inspect-internal", "dump-super", dev],
                    &(flags.to_string() + &seeded_superblock(uuid, on, on)),
                )
                .text(&argv, &seeded_chunk_tree(&devs[..on as usize]));
        }
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        for d in &names {
            assert!(f.called(&format!("btrfs device scan {d}")), "{d}");
        }
        assert!(!f.called("top-SEED"));
        assert_eq!(seed_notes(&v), [""; 0]);
        for on in ["", "/home"] {
            let from = |c: &String| {
                c.starts_with("mount ") && c.ends_with(&format!(" /dev/vda2 {ALT}{on}"))
            };
            assert!(f.calls.borrow().iter().any(from), "{on}");
        }
        let un: Vec<&str> = v
            .get_arr("unmounted")
            .unwrap()
            .iter()
            .filter_map(|u| u.get_str("name"))
            .collect();
        assert_eq!(un, ["snap"]);
        assert_eq!(super::close(&f, STATE).0, 0);
        all_closed(&f, &["/dev/vda"]);
    }
}

/// A seed device with nothing here that is built on it opens, with a
/// warning: what is built on it, on another disk, has the newer files.  A
/// seed under it needs none of its own, nor does a btrfs that is no seed.
#[test]
fn a_seed_device_with_nothing_built_on_it_here_is_opened_with_a_warning() {
    let on_seed = [(1, "SEED"), (2, "FS1")];
    for (flags, deep) in [("", false), (SEED_FLAGS, false), (SEED_FLAGS, true)] {
        let mut f = btrfs_fake(0);
        let count = if deep { 2 } else { 1 };
        if deep {
            let t = tree(&[n("/dev/vda", "disk", "")
                .kid(n("/dev/vda1", "part", "ext4").uuid("BOOT"))
                .kid(n("/dev/vda2", "part", "btrfs").uuid("FS1"))
                .kid(n("/dev/vda3", "part", "btrfs").uuid("SEED"))]);
            let mut argv = vec!["btrfs", "inspect-internal", "dump-tree", "--noscan"];
            argv.extend(["--follow", "-b", "22036480", "/dev/vda2", "/dev/vda3"]);
            f = f
                .exact(&lsblk_key(&[]), Out::text(&t))
                .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
                .text(&argv, &seeded_chunk_tree(&on_seed))
                .text(
                    &["btrfs", "inspect-internal", "dump-super", "/dev/vda3"],
                    &(SEED_FLAGS.to_string() + &seeded_superblock("SEED", 1, 1)),
                );
        }
        let f = f.text(
            &["btrfs", "inspect-internal", "dump-super", "/dev/vda2"],
            &(flags.to_string() + &seeded_superblock("FS1", count, count)),
        );
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        let notes = seed_notes(&v);
        if flags.is_empty() {
            assert_eq!(notes, [""; 0]);
            continue;
        }
        let [note] = notes.as_slice() else {
            panic!("{notes:#?}");
        };
        assert!(
            note.starts_with("WARNING: btrfs FS1 (/dev/vda2) is a seed device,")
                && note.contains("newer files")
                && note.contains("the seed's own state"),
            "{note}"
        );
    }
}

/// The kernel mounts one of two btrfs on one seed at a time (7.2: the other
/// is "already mounted or mount point busy").
#[test]
fn two_btrfs_built_on_one_seed_device_are_refused_for_that() {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "btrfs").uuid("SEED"))
        .kid(n("/dev/vda2", "part", "btrfs").uuid("FS1"))
        .kid(n("/dev/vda3", "part", "btrfs").uuid("FS2"))]);
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .text(
            &["btrfs", "inspect-internal", "dump-super", "/dev/vda1"],
            &seeded_superblock("SEED", 1, 1),
        );
    for (dev, uuid, other) in [
        ("/dev/vda2", "FS1", "/dev/vda3"),
        ("/dev/vda3", "FS2", "/dev/vda2"),
    ] {
        let mut argv = vec!["btrfs", "inspect-internal", "dump-tree", "--noscan"];
        argv.extend(["--follow", "-b", "22036480", dev, "/dev/vda1", other]);
        f = f
            .text(
                &["btrfs", "inspect-internal", "dump-super", dev],
                &seeded_superblock(uuid, 2, 2),
            )
            .text(&argv, &seeded_chunk_tree(&[(1, "SEED"), (2, uuid)]));
    }
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!(c, 1, "{}", v.pretty());
    let (code, text) = refusal(&v);
    assert_eq!(code, "btrfs_unhandled", "{text}");
    assert!(
        text.starts_with("btrfs FS1 (/dev/vda2) and btrfs FS2 (/dev/vda3) are built on one seed device (/dev/vda1)"),
        "{text}"
    );
    assert!(!f.called("mount "));
    all_closed(&f, &["/dev/vda"]);
}

/// `btrfs_fake` with FS1 built on the seed on /dev/vda3, and FSTAB in it.  The seed's superblock and its device in FS1's
/// chunk tree are of generation 10.
fn seeded_fake(fstab: &str) -> Fake {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "ext4").uuid("BOOT"))
        .kid(
            n("/dev/vda3", "part", "btrfs")
                .uuid("SEED")
                .set("label", "L"),
        )
        .kid(
            n("/dev/vda2", "part", "btrfs")
                .uuid("FS1")
                .set("label", "L"),
        )]);
    let above = tree(&[n("/dev/vda3", "part", "").kid(n("/dev/vda", "disk", ""))]);
    let of = [
        "lsblk",
        "-J",
        "-s",
        "-p",
        "-o",
        "NAME,KNAME,TYPE",
        "/dev/vda3",
    ];
    let f = btrfs_fake(0)
        .content("/dev/vda2", &[("root/etc/fstab", fstab)])
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .text(&of, &above);
    seeded_devs(
        f,
        &["/dev/vda3", "/dev/vda2"],
        &[
            ("/dev/vda2", "FS1", 2, 23, &[(1, "SEED"), (2, "FS1")]),
            ("/dev/vda3", "SEED", 1, 10, &[(1, "SEED")]),
        ],
    )
}

/// A device: its name, its btrfs, its ID there, its superblock's generation
/// and its chunk tree's devices.
type SeededDev<'a> = (&'a str, &'a str, u32, u32, &'a [(u32, &'a str)]);

/// F with the superblocks and chunk trees of DEVS, those of SEED with the
/// flag of one.  NAMES: every btrfs device on the disk, in its order.
fn seeded_devs(mut f: Fake, names: &[&str], devs: &[SeededDev<'_>]) -> Fake {
    for (dev, uuid, id, generation, on) in devs {
        let flags = match *uuid {
            "SEED" => SEED_FLAGS,
            _ => "flags\t\t\t0x1\n\t\t\t( WRITTEN )\n",
        };
        let count = u32::try_from(on.len()).unwrap();
        let of_seed = "\t\tgeneration 10 start_offset 0 dev_group 0\n\t\tuuid D1\n";
        f = f
            .text(
                &["btrfs", "inspect-internal", "dump-super", dev],
                &format!(
                    "{flags}generation\t\t{generation}\n{}",
                    seeded_superblock(uuid, count, *id)
                ),
            )
            .text(
                &tree_of(dev, names),
                &seeded_chunk_tree(on).replace("\t\tuuid D1\n", of_seed),
            );
    }
    f
}

/// The command that prints the chunk tree of DEV, one of NAMES.
fn tree_of<'a>(dev: &'a str, names: &[&'a str]) -> Vec<&'a str> {
    let mut argv = vec!["btrfs", "inspect-internal", "dump-tree", "--noscan"];
    argv.extend(["--follow", "-b", "22036480", dev]);
    argv.extend(names.iter().filter(|d| **d != dev));
    argv
}

/// `opts` of the disk vda with --allow-uncovered.
fn any_uncovered() -> Opts {
    let mut o = opts(&["vda"], &[]);
    o.allow_uncovered = true;
    o
}

/// The boot entries' root= and fstab's line for / say which of a seed and
/// the btrfs built on it is the installed system: where they name the seed
/// and nothing names the other, the running system is not the one that
/// would be opened.
#[test]
fn a_seed_that_boots_beside_a_btrfs_built_on_it_is_two_roots() {
    let grub = |root: &str| format!("linux /vmlinuz root={root} rootflags=subvol=root ro\n");
    for (fstab, entry, by) in [
        ("UUID=SEED", grub("UUID=SEED"), "the boot entries name"),
        ("UUID=SEED", String::new(), "its fstab mounts / from"),
        ("LABEL=L", grub("UUID=SEED"), "the boot entries name"),
        ("LABEL=L", grub("/dev/vda3"), "the boot entries name"),
        ("UUID=SEED", grub("UUID=FS1"), ""),
        // (The label is both's.)
        ("UUID=SEED", grub("LABEL=L"), "its fstab mounts / from"),
        ("UUID=FS1", grub("UUID=SEED"), ""),
        ("LABEL=L", String::new(), ""),
        ("UUID=FS1", grub("UUID=OTHER"), ""),
        // (Not a line that is commented out.)
        ("LABEL=L", format!("# {}", grub("UUID=SEED")), ""),
    ] {
        let what = format!("{fstab}, {entry:?}");
        let lines = format!("{fstab} / btrfs subvol=root 0 0\nUUID=BOOT /boot ext4 defaults 1 2\n");
        for at in ["/dev/vda1", "/dev/vda2"] {
            let file = if at == "/dev/vda1" {
                "grub2/grub.cfg"
            } else {
                "root/etc/kernel/cmdline"
            };
            let f = seeded_fake(&lines).content(at, &[(file, &entry)]);
            let (c, v) = open(&f, &any_uncovered());
            if by.is_empty() {
                ok_or_show(c, &v, &f);
                assert_eq!(super::close(&f, STATE).0, 0, "{what}");
                continue;
            }
            assert_eq!(c, 1, "{what}: {}", v.pretty());
            let (code, text) = refusal(&v);
            assert_eq!(code, "two_roots", "{what}: {text}");
            assert!(
                text.starts_with(&format!(
                    "btrfs FS1 (/dev/vda2) is built on the seed device /dev/vda3 (btrfs SEED), and each may be the installed system: {by} btrfs SEED, and nothing names btrfs FS1"
                )),
                "{what}: {text}"
            );
            all_closed(&f, &["/dev/vda"]);
        }
    }
}

/// Linux doesn't mount a seed beside the btrfs built on it: an fstab line
/// for it is refused before it is tried, by what is the matter.
#[test]
fn an_fstab_line_for_the_seed_itself_is_refused_for_that() {
    // The other is the root, whose machine never mounts both.
    let lines = "UUID=FS1 / btrfs subvol=root 0 0\nUUID=BOOT /boot ext4 defaults 1 2\nUUID=SEED /home btrfs ro,noauto,nofail 0 0\n";
    // The other is nothing's.
    let data = "UUID=BOOT / ext4 defaults 0 1\nUUID=SEED /data btrfs ro 0 0\n";
    for (at, way) in [
        (
            "/home",
            "take that line out of fstab in the installed system",
        ),
        (
            "/data",
            "leave the disk of btrfs FS1 out (--disk with the others only), or disconnect it",
        ),
    ] {
        let go = |o: &Opts| {
            let mut f = seeded_fake(lines);
            if at == "/data" {
                let root = [
                    ("etc/fstab", data),
                    ("etc/os-release", "ID=debian\n"),
                    ("data/.k", ""),
                ];
                f = f.content("/dev/vda1", &root);
                let its = f.content.get_mut("/dev/vda2").unwrap();
                its.retain(|p, _| !p.contains("/etc/"));
            }
            let (c, v) = open(&f, o);
            (f, c, v)
        };
        let (f, c, v) = go(&opts(&["vda"], &[]));
        assert_eq!(c, 1, "{at}: {}", v.pretty());
        let (code, text) = refusal(&v);
        assert_eq!(code, "btrfs_unhandled", "{at}: {text}");
        assert_eq!(
            text,
            format!(
                "fstab: {at} is btrfs SEED (/dev/vda3), the seed device that btrfs FS1 (/dev/vda2) is built on, and Linux mounts only one of the two at a time: not opened; {way}, or go on without what is on {at} (--allow-uncovered), and try again"
            )
        );
        assert!(!f.called(&format!("/dev/vda3 {ALT}{at}")), "{at}");
        all_closed(&f, &["/dev/vda"]);

        let (f, c, v) = go(&any_uncovered());
        ok_or_show(c, &v, &f);
        let un = v.get_arr("unmounted").unwrap();
        let one = un.iter().find(|u| u.get_str("name") == Some("/dev/vda3"));
        let why = one.and_then(|u| u.get_str("why")).unwrap_or_default();
        assert!(
            why.starts_with(&format!("fstab: {at} is btrfs SEED"))
                && why.ends_with("not backed up"),
            "{at}: {}",
            v.pretty()
        );
        assert_eq!(super::close(&f, STATE).0, 0);
    }
}

/// A device taken out of a btrfs that is built on a seed, back in the
/// machine: the kernel goes by the newest and passes it over, whichever
/// comes first.
#[test]
fn a_device_taken_out_of_a_btrfs_on_a_seed_is_passed_over() {
    let lines = "UUID=FS1 / btrfs subvol=root 0 0\nUUID=BOOT /boot ext4 defaults 1 2\n";
    let three: &[(u32, &str)] = &[(1, "SEED"), (2, "FS1"), (3, "FS1")];
    // (/dev/vda0 comes first, and its own tree may be overwritten.)
    for (dev, tree_read) in [
        ("/dev/vda4", true),
        ("/dev/vda4", false),
        ("/dev/vda0", true),
        ("/dev/vda0", false),
    ] {
        let mut names = vec![dev, "/dev/vda2", "/dev/vda3"];
        names.sort_unstable();
        let mut disk = n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "ext4").uuid("BOOT"));
        for d in &names {
            let of = if *d == "/dev/vda3" { "SEED" } else { "FS1" };
            disk = disk.kid(n(d, "part", "btrfs").uuid(of));
        }
        let t = tree(&[disk]);
        let two = &three[..2];
        let mut f = seeded_devs(
            seeded_fake(lines),
            &names,
            &[
                (dev, "FS1", 3, 19, three),
                ("/dev/vda2", "FS1", 2, 23, two),
                ("/dev/vda3", "SEED", 1, 10, &three[..1]),
            ],
        )
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t));
        if !tree_read {
            f = f.text(&tree_of(dev, &names), "");
        }
        let (c, v) = open(&f, &any_uncovered());
        ok_or_show(c, &v, &f);
        assert!(!f.called("top-SEED"), "{dev}");
        assert!(
            f.called(&format!("subvolid=5 /dev/vda2 {WORK}/top-FS1")),
            "{dev}"
        );
        assert_eq!(super::close(&f, STATE).0, 0);
    }
}

/// Linux doesn't mount a btrfs whose seed was changed since it was built on
/// it: said before it is tried.
#[test]
fn a_seed_changed_since_a_btrfs_was_built_on_it_is_refused_for_that() {
    let lines = "UUID=FS1 / btrfs subvol=root 0 0\nUUID=BOOT /boot ext4 defaults 1 2\n";
    for (flags, generation, why) in [
        ("flags\t\t\t0x1\n", 11, "it is no seed any more"),
        ("flags\t\t\t0x1\n", 10, "it is no seed any more"),
        (SEED_FLAGS, 14, "it was written to"),
        (SEED_FLAGS, 10, ""),
        // (No flags line: nothing to go by.)
        ("", 10, ""),
    ] {
        let f = seeded_fake(lines).text(
            &["btrfs", "inspect-internal", "dump-super", "/dev/vda3"],
            &format!(
                "{flags}generation\t\t{generation}\n{}",
                seeded_superblock("SEED", 1, 1)
            ),
        );
        let (c, v) = open(&f, &any_uncovered());
        if why.is_empty() {
            ok_or_show(c, &v, &f);
            assert_eq!(super::close(&f, STATE).0, 0);
            continue;
        }
        assert_eq!(c, 1, "{}", v.pretty());
        let (code, text) = refusal(&v);
        assert_eq!(code, "btrfs_unhandled", "{text}");
        assert_eq!(
            text,
            format!(
                "btrfs FS1 (/dev/vda2) is built on the seed device /dev/vda3 (btrfs SEED), which was changed since ({why}), so Linux can't mount btrfs FS1 any more: not opened; to open btrfs SEED, leave the disk of btrfs FS1 out (--disk with the others only), or disconnect it, and try again"
            )
        );
        assert!(!f.called("mount "));
        all_closed(&f, &["/dev/vda"]);
    }
}

#[test]
fn a_btrfs_built_on_a_seed_device_that_isnt_here_is_refused_for_that() {
    // FS1 on /dev/vda3 with DEVS in its chunk tree, the first HERE of them
    // plugged in too: seeds, each built on those before it.
    let refused = |devs: &[(u32, &str)], here: usize, chunks: bool| {
        let mut all = Vec::new();
        for (i, dev) in ["/dev/vda1", "/dev/vda2"].iter().take(here).enumerate() {
            all.push((*dev, devs[i].1, &devs[..=i]));
        }
        all.push(("/dev/vda3", "FS1", devs));
        let mut disk = n("/dev/vda", "disk", "").set("serial", "S1");
        let mut f = Fake::new();
        for (dev, uuid, devs) in &all {
            disk = disk.kid(n(dev, "part", "btrfs").uuid(uuid));
            let count = u32::try_from(devs.len()).unwrap();
            f = f.text(
                &["btrfs", "inspect-internal", "dump-super", dev],
                &seeded_superblock(uuid, count, count),
            );
            // By its root block: `-t chunk` opens the other trees too, which
            // may be on a seed that isn't here, and then shows nothing.
            let mut argv = vec!["btrfs", "inspect-internal", "dump-tree", "--noscan"];
            argv.extend(["--follow", "-b", "22036480", dev]);
            argv.extend(all.iter().map(|x| x.0).filter(|d| d != dev));
            if chunks {
                f = f.text(&argv, &seeded_chunk_tree(devs));
            }
        }
        let t = tree(&[disk]);
        let f = f
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t));
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        assert_eq!(c, 1, "{}", v.pretty());
        assert!(!f.called("mount "));
        all_closed(&f, &["/dev/vda"]);
        let r = &v.get_arr("refused").unwrap()[0];
        assert_eq!(r.get_str("dev"), Some("/dev/vda3"), "{}", v.pretty());
        refusal(&v)
    };
    // Those that aren't here are named, all at once, for the btrfs the
    // installed system mounts; it has no use for the stick's device names.
    let one = [(1, "SEED"), (2, "FS1")];
    let two = [(1, "SEED"), (2, "SEED2"), (3, "FS1")];
    for (devs, here, seeds, ids) in [
        (
            &one[..],
            0,
            "a seed device that isn't here (devid 1, btrfs SEED)",
            "1",
        ),
        (
            &two,
            0,
            "seed devices that aren't here (devid 1, btrfs SEED; devid 2, btrfs SEED2)",
            "1 2",
        ),
        (
            &two,
            1,
            "a seed device that isn't here (devid 2, btrfs SEED2)",
            "2",
        ),
    ] {
        let (code, text) = refused(devs, here, true);
        assert_eq!(code, "btrfs_missing_device", "{text}");
        assert!(
            text.starts_with(&format!("btrfs FS1 is built on {seeds}:"))
                && text.contains(&format!("(btrfs device remove {ids} MOUNTPOINT)")),
            "{text}"
        );
        assert!(!text.contains("/dev/"), "{text}");
    }
    // A device of its own that isn't here (each is of the UUID it was made
    // with, M1, when btrfstune changed it since), and a tree not read.
    for (devs, chunks) in [
        ([(1, "FS1"), (2, "FS1")], true),
        ([(1, "M1"), (2, "M1")], true),
        ([(1, "SEED"), (2, "FS1")], false),
    ] {
        let (code, text) = refused(&devs, 0, chunks);
        assert_eq!(code, "btrfs_missing_device", "{text}");
        assert!(text.contains("has 2 devices and 1 are here"), "{text}");
    }
}

/// A real file with a Latin-1 comment is read whole, not taken as absent:
/// its /home line was lost, and /home with it.
#[test]
fn a_text_file_with_a_byte_that_isnt_utf8_is_read() {
    let dir = crate::testutil::TempDir::new("source-read");
    let at = |n: &str| dir.path().join(n).to_str().unwrap().to_string();
    let h = super::host::RealHost {
        log_path: at("log"),
    };
    std::fs::write(
        at("fstab"),
        b"UUID=A / btrfs subvol=root 0 0\n# donn\xe9es\nUUID=A /home btrfs subvol=home 0 0\n",
    )
    .unwrap();
    let text = h.read(&at("fstab")).expect("read");
    let files: Vec<String> = crate::mounts::parse_fstab(&text)
        .into_iter()
        .map(|e| e.file)
        .collect();
    assert_eq!(files, ["/", "/home"]);
    assert_eq!(h.unreadable(&at("fstab")), None);
    // Not there: absent, no error.
    std::os::unix::fs::symlink("nowhere", at("dangling")).unwrap();
    for p in ["none", "dangling", "fstab/x"] {
        assert_eq!(h.read(&at(p)), None, "{p}");
        assert_eq!(h.unreadable(&at(p)), None, "{p}");
    }
    // There, and not to be read: a directory, a file over the limit.
    std::fs::create_dir(at("dir")).unwrap();
    std::fs::File::create(at("big"))
        .unwrap()
        .set_len((16 << 20) + 1)
        .unwrap();
    for p in ["dir", "big"] {
        assert_eq!(h.read(&at(p)), None, "{p}");
        assert!(h.unreadable(&at(p)).is_some(), "{p}");
    }
    // A layer's whiteout: deleted in the installed system.
    let made = std::process::Command::new("mknod")
        .args([&at("gone"), "c", "0", "0"])
        .output()
        .is_ok_and(|o| o.status.success());
    if made {
        assert_eq!(h.read(&at("gone")), None);
        assert_eq!(h.unreadable(&at("gone")), None);
    } else {
        eprintln!("SKIP: mknod of a whiteout needs CAP_MKNOD");
    }
}

/// An fstab, crypttab or mdadm.conf that is there but can't be read stops
/// the open: as an empty fstab, /home would only be listed.
#[test]
fn a_config_that_cant_be_read_stops_the_run() {
    const WHY: &str = "Input/output error (os error 5)";
    let bad = |rel: &str| {
        let mut f = btrfs_fake(0);
        f.bad.insert(format!("{ALT}/{rel}"), WHY.into());
        f
    };
    for (rel, what) in [
        ("etc/fstab", "what it mounts"),
        ("etc/crypttab", "the names of its encrypted volumes"),
        ("etc/mdadm/mdadm.conf", "the names of its RAID arrays"),
        ("etc/mdadm.conf", "the names of its RAID arrays"),
    ] {
        let f = bad(rel);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        assert_eq!(c, 1, "{rel}");
        assert_eq!(
            refusal(&v),
            (
                "config_unreadable".to_string(),
                format!("/{rel} of the installed system can't be read ({WHY}), so {what} can't be told (--allow-uncovered goes on without it)")
            )
        );
        all_closed(&f, &["/dev/vda"]);
    }
    // With --allow-uncovered: on without it, said once.
    let mut allow = opts(&["vda"], &[]);
    allow.allow_uncovered = true;
    let f = bad("etc/fstab");
    let (c, v) = open(&f, &allow);
    ok_or_show(c, &v, &f);
    let said = v
        .get_arr("notes")
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .filter(|n| n.starts_with("WARNING: /etc/fstab of the installed system can't be read"))
        .count();
    assert_eq!(said, 1, "{}", v.pretty());
    assert!(!f.mounted().contains(&format!("{ALT}/home")));
    // /etc/mdadm.conf isn't read where Debian's is there: no reason to stop.
    let f = bad("etc/mdadm.conf").content("/dev/vda2", &[("root/etc/mdadm/mdadm.conf", "")]);
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
}

/// `ABRoot`'s own fstab is on /var, mounted after the root: checked then.
#[test]
fn abroots_fstab_that_cant_be_read_stops_the_run() {
    let part = |i: u32, label: &str| {
        n(&format!("/dev/vda{i}"), "part", "ext4")
            .set("label", label)
            .uuid(label)
    };
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(part(2, "vos-boot"))
        .kid(part(3, "vos-a"))
        .kid(part(4, "vos-b"))
        .kid(part(5, "vos-var"))]);
    let fstab = "LABEL=vos-boot /boot ext4 defaults 0 2\nLABEL=vos-var /var ext4 defaults 0 2\n";
    let root = [
        ("etc/fstab", fstab),
        ("etc/os-release", "ID=vanilla\n"),
        ("boot/.k", ""),
        ("var/.k", ""),
    ];
    let own = "var/lib/abroot/etc/vos-b/fstab";
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .content("/dev/vda2", &[("grub/grub.cfg", "set default=0\nmenuentry 'Vanilla OS' {\n  configfile \"/abroot/vos-b/grub.cfg\"\n}\n")])
        .content("/dev/vda3", &root)
        .content("/dev/vda4", &root)
        .content("/dev/vda5", &[(&own[4..], fstab)]);
    let (argv, out) = lsblk_s("/dev/vda2", "/dev/vda");
    let a: Vec<&str> = argv.iter().map(String::as_str).collect();
    f = f.text(&a, &out);
    let mut f = clean_ext(f, &["/dev/vda2", "/dev/vda3", "/dev/vda4", "/dev/vda5"]);
    f.bad
        .insert(format!("{ALT}/{own}"), "Input/output error".into());
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "config_unreadable"), "{text}");
    assert!(text.starts_with(&format!("/{own} of the")), "{text}");
    all_closed(&f, &["/dev/vda"]);
}

/// A mount point whose name isn't UTF-8 (U+FFFD in what `read` gives) is
/// refused as that, not as one that isn't there.
#[test]
fn a_mount_point_that_isnt_utf8_is_named_as_one() {
    let f = btrfs_fake(0).content(
        "/dev/vda2",
        &[(
            "root/etc/fstab",
            "UUID=FS1 / btrfs subvol=root 0 0\nUUID=FS1 /donn\u{fffd}es btrfs subvol=home 0 0\n",
        )],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "target_unsafe"), "{text}");
    assert!(text.contains("name isn't UTF-8"), "{text}");
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn logs_that_need_replaying_stop_the_run_d3() {
    let f = btrfs_fake(30_408_704);
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "log_replay"));
    assert!(!f.called("mount "));
    all_closed(&f, &["/dev/vda"]);
    let f = btrfs_fake(0).text(
        &["dumpe2fs", "-h", "/dev/vda1"],
        "Filesystem features: has_journal needs_recovery\n",
    );
    let (_, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!(refusal(&v).0, "log_replay");
    all_closed(&f, &["/dev/vda"]);
    let t = tree(&[n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "xfs"))]);
    let f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .text(
            &["xfs_logprint", "-t", "/dev/vda1"],
            "    log tail: 2 head: 9 state: <DIRTY>\n",
        );
    let (_, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!(refusal(&v).0, "log_replay");
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn a_filesystem_nothing_mounts_stops_the_run_or_is_listed() {
    let f = btrfs_fake(0);
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "ext4").uuid("BOOT"))
        .kid(n("/dev/vda2", "part", "btrfs").uuid("FS1"))
        .kid(n("/dev/vda3", "part", "vfat").uuid("OLD"))]);
    let f = f
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .exact(&lsblk_key(&[]), Out::text(&t));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "uncovered"));
    assert!(text.contains("/dev/vda3 (vfat)"), "{text}");
    all_closed(&f, &["/dev/vda"]);
    let mut o = opts(&["vda"], &[]);
    o.allow_uncovered = true;
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    assert!(
        v.get_arr("unmounted")
            .unwrap()
            .iter()
            .any(|u| u.get_str("name") == Some("/dev/vda3"))
    );
}

// ---- review fixes (f676ca61) ------------------------------------------------------

#[test]
fn disk_paths_and_links_resolve_to_bare_kernel_names() {
    // lsblk -p prints KNAME as /dev/vda: the disk is still "vda", and its
    // /dev path is /dev/vda, by path, link or kernel name.
    for spec in ["/dev/vda", "/dev/disk/by-id/virtio-QM001", "vda", "QM001"] {
        let f = luks_lvm().real("/dev/disk/by-id/virtio-QM001", "/dev/vda");
        let (c, v) = open(&f, &opts(&[spec], &[("any", "/run/k")]));
        ok_or_show(c, &v, &f);
        let d = &v.get_arr("disks").unwrap()[0];
        assert_eq!(
            (d.get_str("name"), d.get_str("dev")),
            (Some("vda"), Some("/dev/vda")),
            "{spec}"
        );
        assert!(f.called("blockdev --setro /dev/vda"));
        assert!(!f.called("/dev//dev/"));
    }
}

#[test]
fn the_kernels_count_of_missing_members_tells_degraded() {
    // Two members found for two raid devices, one of them a spare: the
    // kernel says one is missing.
    let f = md_fake(&[("/dev/vda1", 40), ("/dev/vdb1", 40)], 2, Out::text(""))
        .file("/sys/block/md127/md/degraded", "1\n");
    let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
    ok_or_show(c, &v, &f);
    assert!(f.called(&format!(
        "mdadm --assemble --readonly --config=none --run /dev/md/root --uuid={MD_U} /dev/mapper/bko-src-md-vda1 /dev/mapper/bko-src-md-vdb1"
    )));
    let d = &v.get_arr("degraded").unwrap()[0];
    assert_eq!(d.get_u64("missing"), Some(1));
    // The link gone by close time: the array is found by its members.
    f.nodes.borrow_mut().remove("/dev/md/root");
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    assert!(f.called("mdadm --stop /dev/md127"));
    all_closed(&f, &["/dev/vda", "/dev/vdb"]);
}

#[test]
fn lvm_kinds_lvm_keeps_writable_stop_the_run() {
    let row = |name: &str, seg: &str, attr: &str| {
        format!(
            r#",{{"vg_name":"vg","lv_name":"{name}","segtype":"{seg}","lv_attr":"{attr}","lv_uuid":"x-1","pool_lv":"","thin_id":"","lv_size":"10","chunk_size":"0","lv_health_status":""}}"#
        )
    };
    for (name, seg, attr) in [
        ("data", "raid1", "rwi---r---"),
        ("[pvmove0]", "mirror", "p-C---m---"),
        ("[data_rimage_0]", "linear", "iwi---r---"),
        ("snap", "snapshot", "swi---s---"),
        ("cached", "cache", "Cwi---C---"),
        ("vpool", "vdo-pool", "dwi-------"),
    ] {
        let f = thin_fake_with("", &row(name, seg, attr));
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "lvm_unhandled"), "{name}");
        assert!(text.contains(seg), "{text}");
        assert!(!f.called(" -ay "), "{name}");
        assert!(!f.called("dmsetup create"));
        all_closed(&f, &["/dev/vda"]);
    }
}

#[test]
fn lvs_lvm_skips_are_left_closed() {
    // A thin snapshot (activation skip, 'k'): never made, and named.
    let f = thin_fake_with(
        "",
        r#",{"vg_name":"vg","lv_name":"root_snap","segtype":"thin","lv_attr":"Vwi---tz-k","lv_uuid":"s-1","pool_lv":"pool","thin_id":"2","lv_size":"4096","chunk_size":"0","lv_health_status":""}"#,
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(!f.called("vg-root_snap"));
    assert!(f.called("dmsetup create --readonly vg-root "));
    let u = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .find(|u| u.get_str("kind") == Some("lv"))
        .unwrap();
    assert_eq!(u.get_str("name"), Some("vg/root_snap"));
}

#[test]
fn filesystems_without_a_write_free_mount_stop_the_run_or_are_listed() {
    let f = thin_fake("").content(
        "/dev/mapper/vg-root",
        &[("etc/fstab", "UUID=VB /boot bcachefs defaults 0 2\n")],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "fs_unhandled"));
    assert!(text.contains("bcachefs"), "{text}");
    assert!(!f.called("-t bcachefs"));
    all_closed(&f, &["/dev/vda"]);
    let mut o = opts(&["vda"], &[]);
    o.allow_uncovered = true;
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    assert!(!f.called("-t bcachefs"));
    let named: Vec<&Value> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter(|u| u.get_str("name") == Some("/dev/mapper/vg-boot"))
        .collect();
    assert_eq!(named.len(), 1);
    assert_eq!(named[0].get_str("fstype"), Some("bcachefs"));
}

#[test]
fn a_missing_noauto_device_is_listed() {
    let f = thin_fake("").content(
        "/dev/mapper/vg-root",
        &[(
            "etc/fstab",
            "UUID=VB /boot ext4 defaults 0 2\nUUID=USB1 /mnt/usb ext4 noauto,user 0 0\n",
        )],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    let u = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .find(|u| u.get_str("kind") == Some("missing"))
        .unwrap();
    assert_eq!(u.get_str("name"), Some("/mnt/usb"));
    assert!(u.get_str("why").unwrap().contains("noauto"));
}

#[test]
fn an_fstab_line_for_no_disk_is_passed_over() {
    let fake = |line: &str| {
        let mut f = thin_fake("")
            .content(
                "/dev/mapper/vg-root",
                &[
                    (
                        "etc/fstab",
                        &format!("{line}\nUUID=VB /boot ext4 defaults 0 2\n"),
                    ),
                    ("a/.k", ""),
                    ("srv/tools/x", ""),
                ],
            )
            .content("/dev/mapper/vg-boot", &[("x.iso", "")]);
        // An absolute link in the tree is the tree's, never the stick's.
        f.links.insert(format!("{ALT}/images"), "/boot".into());
        f
    };
    let opened = |line: &str| {
        let f = fake(line);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(f.mounted(), [ALT.to_string(), format!("{ALT}/boot")]);
        v
    };
    let notes = |v: &Value| v.get("notes").unwrap().compact();
    let missing = |v: &Value| -> Vec<String> {
        let un = v.get_arr("unmounted").unwrap().iter();
        un.filter(|u| u.get_str("kind") == Some("missing"))
            .map(Value::compact)
            .collect()
    };
    // An image file or a directory of the installed system, in the tree as
    // it is (on a filesystem mounted after the line's place, too).
    for (line, what) in [
        ("/boot/x.iso /a iso9660 loop,ro 0 0", "the file /boot/x.iso"),
        ("/images/x.iso /a udf ro 0 0", "the file /images/x.iso"),
        (
            "/srv/tools /a ecryptfs noauto 0 0",
            "the directory /srv/tools",
        ),
        // mergerfs pools several, and takes a pattern.
        (
            "/srv/tools:/boot=RO,4G /a mergerfs defaults 0 0",
            "the directories /srv/tools:/boot=RO,4G",
        ),
        ("/srv/* /a mergerfs nofail 0 0", "the directories /srv/*"),
        ("/srv/tools /a mergerfs ro 0 0", "the directory /srv/tools"),
    ] {
        let v = opened(line);
        let n = notes(&v);
        assert!(
            n.contains("fstab: /a is") && n.contains(what) && n.contains("in the tree"),
            "{line}: {n}"
        );
        assert_eq!(missing(&v), Vec::<String>::new(), "{line}");
    }
    // One the tree hasn't (on a share, say): it isn't backed up.
    let v = opened("/mnt/nas/y.img /a ext4 loop 0 0");
    let m = missing(&v);
    assert!(
        m.len() == 1 && m[0].contains("/mnt/nas/y.img") && m[0].contains("isn't in the tree"),
        "{m:?}"
    );
    let v = opened("/srv/tools:/mnt/nas=RO:/mnt/d* /a mergerfs defaults 0 0");
    let m = missing(&v);
    let absent = "from /mnt/nas, /mnt/d*, which isn't in the tree";
    assert!(m.len() == 1 && m[0].contains(absent), "{m:?}");
    // A share, a virtual machine's host's directory, a kernel view.
    for line in [
        "gluster1:/vol /a glusterfs defaults,_netdev 0 0",
        "mon1,mon2:/ /a ceph name=a,_netdev 0 0",
        "a@1b2c.cephfs=/ /a ceph _netdev 0 0",
        "/hostshare /a 9p trans=virtio 0 0",
        "hostshare /a virtiofs defaults 0 0",
        "https://dav.example/d /a davfs rw 0 0",
        "//nas/old /a smbfs guest 0 0",
        "none /a bpf defaults 0 0",
    ] {
        let v = opened(line);
        let n = notes(&v);
        assert!(
            n.contains("fstab: /a (") && n.contains("on no disk of this machine"),
            "{line}: {n}"
        );
        assert_eq!(missing(&v), Vec::<String>::new(), "{line}");
    }
    // A disk that isn't here still stops the run.
    for line in [
        "UUID=GONE /a ext4 defaults 0 2",
        "UUID=GONE /a ext4 loop 0 0",
        "ID=wwn-0x5000 /a ext4 defaults 0 2",
        "/dev/sdz1 /a iso9660 ro 0 0",
    ] {
        let f = fake(line);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        let (code, text) = refusal(&v);
        assert_eq!(
            (c, code.as_str()),
            (1, "fstab_device_missing"),
            "{line}: {text}"
        );
    }
}

#[test]
fn open_and_close_wait_for_each_other() {
    let mut f = luks_lvm();
    f.lock_held = true;
    let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "busy"));
    assert!(f.calls.borrow().is_empty());
    let f = f.file(STATE, "{}");
    let (c, d) = super::close(&f, STATE);
    assert_eq!(c, 1);
    assert_eq!(
        d.get_arr("refused").unwrap()[0].get_str("code"),
        Some("busy")
    );
    assert!(f.calls.borrow().is_empty());
    assert!(f.files.borrow().contains_key(STATE));
}

#[test]
fn luks_with_integrity_stops_the_run() {
    let f = luks_lvm().text(
        &[
            "cryptsetup",
            "luksDump",
            "--dump-json-metadata",
            "/dev/vda3",
        ],
        r#"{"keyslots":{"0":{"type":"luks2"}},"tokens":{},"segments":{"0":{"type":"crypt","integrity":{"type":"hmac(sha256)"}}}}"#,
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
    assert_eq!((c, refusal(&v).0.as_str()), (1, "luks_unhandled"));
    assert!(!f.called("cryptsetup open"));
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn luks2_metadata_that_cant_be_read_stops_the_run() {
    // cryptsetup prints the JSON (exit 0) of a LUKS2 header only: not
    // read, whether dm-integrity is under it isn't known, and the plain
    // dump isn't a LUKS1 one, even where its label reads as a keyslot's line.
    for label in ["root", "x\nKey Slot 0: ENABLED"] {
        for json in [
            "",
            r#"{"keyslots":{"0":{"type":"luks2"}},"segments":{"0":{"integrity":{"#,
            r#"{"keyslots":{"0":{"type":"luks2"}},"tokens":{},"segments":{"0":{"type":"crypt","integrity":{"type":"aead"},"x":NaN}}}"#,
        ] {
            let f = luks_lvm()
                .text(
                    &[
                        "cryptsetup",
                        "luksDump",
                        "--dump-json-metadata",
                        "/dev/vda3",
                    ],
                    json,
                )
                .text(
                    &["cryptsetup", "luksDump", "/dev/vda3"],
                    &format!(
                        "LUKS header information\nVersion:       \t2\nLabel:         \t{label}\n"
                    ),
                );
            let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
            assert_eq!(c, 1, "{label:?}, {json}: opened");
            let (code, text) = refusal(&v);
            assert_eq!(code, "luks_unreadable", "{label:?}, {json}: {text}");
            assert!(
                text.contains("LUKS2 metadata") && text.contains("at byte") && text.contains(LOG),
                "{text}"
            );
            assert!(!f.called("cryptsetup open"), "{json}");
            all_closed(&f, &["/dev/vda"]);
        }
    }
}

#[test]
fn luks1_or_a_cryptsetup_without_the_json_dump_reads_the_plain_one() {
    // LUKS1 (its version not given), as cryptsetup answers it; and one
    // before 2.4, which has no --dump-json-metadata.
    for err in [
        "Dump operation is not supported for this device type.",
        "cryptsetup: --dump-json-metadata: unknown option",
    ] {
        let f = luks_lvm()
            .exact(
                "cryptsetup luksDump --dump-json-metadata /dev/vda3",
                Out::fail(1, err),
            )
            .text(
                &["cryptsetup", "luksDump", "/dev/vda3"],
                "LUKS header information for /dev/vda3\n\nVersion:       \t1\nPayload offset:\t4096\n\nKey Slot 0: ENABLED\nKey Slot 1: DISABLED\n",
            );
        let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
        ok_or_show(c, &v, &f);
    }
}

/// The root on vda1, and vda2 a PV whose LV nothing mounts, which stops the
/// run (`uncovered`).
fn pv_beside_root(vgs: &str, lvs: &str) -> Fake {
    let t = |lv: bool| {
        let pv = n("/dev/vda2", "part", "LVM2_member");
        let pv = if lv {
            pv.kid(n("/dev/mapper/vg0-data", "lvm", "ext4").uuid("D1"))
        } else {
            pv
        };
        tree(&[n("/dev/vda", "disk", "")
            .kid(n("/dev/vda1", "part", "ext4").uuid("R1"))
            .kid(pv)])
    };
    let f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t(false)))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t(false)))
        .words(&["vgs", "--reportformat"], Out::text(vgs))
        .words(&["lvs", "--reportformat"], Out::text(lvs))
        .words(&["vgchange", "-ay"], Out::text(""))
        .on(
            &["vgchange", "-ay"],
            vec![
                Effect::Node("/dev/mapper/vg0-data".into()),
                Effect::Answer(lsblk_key(&["/dev/vda"]), Out::text(&t(true))),
            ],
        )
        .content(
            "/dev/vda1",
            &[
                ("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n"),
                ("etc/os-release", "ID=debian\n"),
            ],
        )
        .content("/dev/mapper/vg0-data", &[("x", "")]);
    clean_ext(f, &["/dev/vda1", "/dev/mapper/vg0-data"])
}

const DATA_LV: &str = r#"{"report":[{"lv":[{"vg_name":"vg0","lv_name":"data","segtype":"linear","lv_attr":"-wi-------","lv_uuid":"d1","pool_lv":"","thin_id":"","lv_size":"100","chunk_size":"0","lv_health_status":""}]}]}"#;

/// LVM's report of KIND with no rows, as LVM prints it.
fn no_rows(kind: &str) -> String {
    format!(r#"{{"report":[{{"{kind}":[]}}]}}"#)
}

#[test]
fn an_lvm_report_that_cant_be_read_stops_the_run() {
    // With a report not read, no LV is seen, and the PV itself is passed
    // over as a layer's member.
    let outcome = |vgs: &str, lvs: &str| {
        let f = pv_beside_root(vgs, lvs);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        if c == 0 {
            return "opened".to_string();
        }
        all_closed(&f, &["/dev/vda"]);
        let (code, text) = refusal(&v);
        if code == "lvm_failed" {
            assert!(text.contains("/dev/vda2") && text.contains(LOG), "{text}");
        }
        code
    };
    let vgs = lvm_vgs();
    let got = [
        outcome(&vgs, DATA_LV),
        outcome(&vgs[..30], DATA_LV),
        outcome(&vgs, &DATA_LV[..60]),
        outcome(&vgs, "{}"),
        outcome(&vgs, r#"{"report":[{}]}"#),
        // A PV in no VG.
        outcome(&no_rows("vg"), &no_rows("lv")),
    ];
    assert_eq!(
        got,
        [
            "uncovered",
            "lvm_failed",
            "lvm_failed",
            "lvm_failed",
            "lvm_failed",
            "opened"
        ]
    );
}

/// `pv_beside_root` with ROW, `pvs --foreign --shared`'s for vda2's VG
/// (`data`, UUID CC, two LVs) changed by it, and FSTAB lines more; LVS: that
/// `lvs`'s (name, attributes).
fn passed_over(row: &[(&str, &str)], fstab: &str, lvs: &[(&str, &str)]) -> Fake {
    let mut r = vec![
        ("pv_name", "/dev/vda2"),
        ("pv_uuid", "PV2"),
        ("vg_name", "data"),
        ("vg_uuid", "CC"),
        ("vg_attr", "wz--n-"),
        ("vg_systemid", ""),
        ("vg_lock_type", ""),
        ("lv_count", "2"),
    ];
    for (k, v) in row {
        r.iter_mut().find(|x| x.0 == *k).unwrap().1 = v;
    }
    let cells: Vec<String> = r.iter().map(|(k, v)| format!("{k:?}:{v:?}")).collect();
    let lvs: Vec<String> = lvs
        .iter()
        .map(|(n, a)| format!(r#"{{"vg_uuid":"CC","lv_name":"{n}","lv_attr":"{a}"}}"#))
        .collect();
    pv_beside_root(&no_rows("vg"), &no_rows("lv"))
        .words(
            &["pvs", "--foreign", "--shared"],
            Out::text(&format!(
                r#"{{"report":[{{"pv":[{{{}}}]}}]}}"#,
                cells.join(",")
            )),
        )
        .words(
            &["lvs", "--foreign", "--shared"],
            Out::text(&format!(r#"{{"report":[{{"lv":[{}]}}]}}"#, lvs.join(","))),
        )
        .content(
            "/dev/vda1",
            &[(
                "etc/fstab",
                &format!("UUID=R1 / ext4 defaults 0 1\n{fstab}"),
            )],
        )
}

/// Refused as uncovered, saying each of WORDS; the text.
fn uncovered(f: &Fake, words: &[&str]) -> String {
    let (c, v) = open(f, &opts(&["vda"], &[]));
    assert_eq!(c, 1, "{words:?}: opened");
    let (code, text) = refusal(&v);
    assert_eq!(code, "uncovered", "{text}");
    // With a dev, the stick says it in words of its own (bko-stick-lib,
    // source_refusal), which cuts the text at the flag.
    assert!(v.get_arr("refused").unwrap()[0].get_str("dev").is_none());
    let shown = text.split(" (--allow-uncovered").next().unwrap();
    for w in words {
        assert!(shown.contains(w), "{w}: {text}");
    }
    assert!(!f.called("vgchange") && !f.called("lvchange"));
    all_closed(f, &["/dev/vda"]);
    text
}

/// Opened, with vda2 and why in `unmounted`.
fn listed(f: &Fake, allow: bool, why: &str) {
    let mut o = opts(&["vda"], &[]);
    o.allow_uncovered = allow;
    let (c, v) = open(f, &o);
    ok_or_show(c, &v, f);
    let u = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .find(|u| u.get_str("name") == Some("/dev/vda2"))
        .unwrap_or_else(|| panic!("{}", v.pretty()));
    assert_eq!(
        (u.get_str("kind"), u.get_str("fstype")),
        (Some("filesystem"), Some("LVM2_member"))
    );
    assert!(u.get_str("why").unwrap().contains(why), "{u:?}");
    assert!(!f.called("vgchange") && !f.called("lvchange"));
}

#[test]
fn a_volume_group_lvm_passes_over_is_uncovered() {
    // vgs and lvs leave out another host's VG and a shared one, exit 0.
    let plain = [("a", "-wi-------"), ("b", "-wi-------")];
    for (id, lock, whose, next) in [
        (
            "nas1",
            "",
            "another host (system ID \"nas1\")",
            "`lvm systemid`",
        ),
        (
            "nas1",
            "none",
            "another host (system ID \"nas1\")",
            "`lvm systemid`",
        ),
        (
            "",
            "sanlock",
            "lock type \"sanlock\"",
            "disconnect that disk",
        ),
    ] {
        let f = || passed_over(&[("vg_systemid", id), ("vg_lock_type", lock)], "", &plain);
        let name = "/dev/vda2 is a PV of volume group \"data\"";
        uncovered(&f(), &[name, whose, next]);
        listed(&f(), true, whose);
        // With the root or a line's LV in it, not no_root or a missing device.
        let mut f1 = f();
        f1.content.insert("/dev/vda1".into(), BTreeMap::new());
        uncovered(&f1, &[name, whose]);
        let f2 = passed_over(
            &[("vg_systemid", id), ("vg_lock_type", lock)],
            "/dev/data/a /srv ext4 defaults 0 2\n",
            &plain,
        );
        uncovered(&f2, &[name, whose]);
    }
    // Nothing in it to miss; and an lvm2 that knows no such field, or no
    // such option, goes on as before.
    let old = |err: &str| {
        pv_beside_root(&no_rows("vg"), &no_rows("lv"))
            .words(&["pvs", "--foreign", "--shared"], Out::fail(3, err))
    };
    for f in [
        passed_over(&[("vg_systemid", "nas1"), ("lv_count", "0")], "", &[]),
        old("  Logical Volume Fields\n  Unrecognised field: vg_lock_type"),
        old("pvs: unrecognized option '--shared'\n  Error during parsing of command line."),
    ] {
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(v.get_arr("unmounted").unwrap().len(), 0);
    }
    for err in [
        "  Failed to scan devices",
        "  /dev/vda2: unrecognised label",
        "  Unrecognised field: pv_uuid",
    ] {
        let (c, v) = open(&old(err), &opts(&["vda"], &[]));
        assert_eq!((c, refusal(&v).0.as_str()), (1, "lvm_failed"), "{err}");
    }
}

#[test]
fn a_passed_over_volume_group_fstab_doesnt_count_on_is_listed() {
    // HA-LVM: the cluster's VG, its LVs on noauto or nofail lines.
    let id = [("vg_systemid", "nas1")];
    let lines = "/dev/data/a /srv/a ext4 noauto 0 0\n/dev/mapper/data-b--1 /srv/b ext4 defaults,nofail 0 0\n";
    let ab = [("a", "-wi-------"), ("b-1", "-wi-------")];
    listed(&passed_over(&id, lines, &ab), false, "noauto");
    listed(
        &passed_over(&[("vg_lock_type", "dlm")], lines, &ab),
        false,
        "noauto",
    );
    // A thin pool, an LV LVM skips, and swap have no files to miss.
    let four = [("vg_systemid", "nas1"), ("lv_count", "4")];
    let more = [
        ("a", "Vwi---tz--"),
        ("pool", "twi---tz--"),
        ("snap", "Vwi---tz-k"),
        ("sw", "-wi-------"),
    ];
    let sw = "/dev/data/a /srv/a ext4 noauto 0 0\n/dev/data/sw none swap sw 0 0\n";
    listed(&passed_over(&four, sw, &more), false, "noauto");
    // One no line names, one mounted by a line that isn't noauto, and LVs
    // lvs doesn't list.
    let f = passed_over(&id, "/dev/data/a /srv/a ext4 noauto 0 0\n", &ab);
    uncovered(&f, &["volume group \"data\""]);
    let must = "/dev/data/a /srv/a ext4 noauto 0 0\n/dev/data/b-1 /srv/b ext4 defaults 0 0\n";
    uncovered(&passed_over(&id, must, &ab), &["volume group \"data\""]);
    uncovered(
        &passed_over(&id, lines, &ab[..1]),
        &["volume group \"data\""],
    );
    uncovered(&passed_over(&id, lines, &[]), &["volume group \"data\""]);
}

#[test]
fn an_exported_volume_group_or_a_pv_lvm_doesnt_list_is_uncovered() {
    // Exported: vgs and pvs list it, lvs doesn't.
    let exported = || {
        passed_over(&[("vg_attr", "wzx-n-")], "", &[]).words(
            &["vgs", "--reportformat"],
            Out::text(
                r#"{"report":[{"vg":[{"vg_name":"data","vg_uuid":"CC","vg_attr":"wzx-n-"}]}]}"#,
            ),
        )
    };
    uncovered(
        &exported(),
        &[
            "/dev/vda2 is a PV of volume group \"data\", which is exported",
            "vgimport",
        ],
    );
    listed(&exported(), true, "exported");
    // Clustered: pvs has no row for its PV.
    let absent = |rows: &str| {
        let t = tree(&[n("/dev/vda", "disk", "")
            .kid(n("/dev/vda1", "part", "ext4").uuid("R1"))
            .kid(n("/dev/vda2", "part", "LVM2_member").uuid("PV2"))]);
        pv_beside_root(&no_rows("vg"), &no_rows("lv"))
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
            .words(
                &["pvs", "--foreign"],
                Out::text(&format!(r#"{{"report":[{{"pv":[{rows}]}}]}}"#)),
            )
    };
    let text = uncovered(&absent(""), &["/dev/vda2 is a PV that LVM doesn't list"]);
    assert!(text.contains("disconnect that disk"), "{text}");
    listed(&absent(""), true, "doesn't list");
    // A PV of its VG that isn't here has a row, and is no device.
    let unknown = r#"{"pv_name":"[unknown]","pv_uuid":"PV9","vg_name":"data","vg_uuid":"CC","vg_attr":"wz-pn-","vg_systemid":"nas1","vg_lock_type":"","lv_count":"2"}"#;
    let here = unknown
        .replace("[unknown]", "/dev/vda2")
        .replace("PV9", "PV2");
    let text = uncovered(
        &absent(&format!("{unknown},{here}")),
        &["/dev/vda2 is a PV of"],
    );
    assert!(!text.contains("unknown"), "{text}");
    // Listed by another name, or by another path to the same PV: healthy.
    let row = |name: &str, uuid: &str| {
        format!(
            r#"{{"pv_name":"{name}","pv_uuid":"{uuid}","vg_name":"","vg_uuid":"","vg_attr":"","vg_systemid":"","vg_lock_type":"","lv_count":""}}"#
        )
    };
    for f in [
        absent(&row("/dev/disk/by-id/x", "")).real("/dev/disk/by-id/x", "/dev/vda2"),
        absent(&row("/dev/vdb2", "PV2")),
    ] {
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(v.get_arr("unmounted").unwrap().len(), 0);
    }
}

#[test]
fn an_interrupted_luks2_reencryption_is_refused_before_any_key_is_asked_for() {
    let json = |flags: &str| {
        format!(
            r#"{{"keyslots":{{"0":{{"type":"luks2"}}}},"tokens":{{}},"segments":{{"0":{{"type":"crypt"}},"1":{{"type":"crypt","flags":[{flags}]}}}},"config":{{"requirements":{{"mandatory":["online-reencrypt-v2"]}}}}}}"#
        )
    };
    let fake = |flags: &str| {
        luks_lvm().text(
            &[
                "cryptsetup",
                "luksDump",
                "--dump-json-metadata",
                "/dev/vda3",
            ],
            &json(flags),
        )
    };
    for keys in [&[][..], &[("any", "/run/k")]] {
        let f = fake(r#""in-reencryption""#);
        let (c, v) = open(&f, &opts(&["vda"], keys));
        assert_eq!(c, 1);
        let (code, text) = refusal(&v);
        assert_eq!(code, "luks_unhandled", "{text}");
        assert!(
            text.contains("re-encryption of /dev/vda3 was interrupted")
                && text.contains("start the installed system"),
            "{text}"
        );
        assert!(!f.called("cryptsetup open"));
        all_closed(&f, &["/dev/vda"]);
    }
    // Paused between two segments: opened as before.
    let f = fake("");
    let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
    ok_or_show(c, &v, &f);
}

/// `lsblk -s`'s answer: DEV on the whole disk DISK.
fn on_disk(f: Fake, dev: &str, disk: &str) -> Fake {
    let mut k: Vec<&str> = "lsblk -J -s -p -o NAME,KNAME,TYPE".split(' ').collect();
    k.push(dev);
    f.text(&k, &tree(&[n(dev, "part", "").kid(n(disk, "disk", ""))]))
}

/// The activations and deactivations of VGs, each as run.
fn vgchanges(f: &Fake) -> Vec<String> {
    let calls = f.calls.borrow();
    calls
        .iter()
        .filter(|c| c.starts_with("vgchange"))
        .cloned()
        .collect()
}

#[test]
fn a_pv_whose_volume_groups_metadata_isnt_here_is_uncovered() {
    // lvm2 2.03.31, `pvcreate --metadatacopies 0` and the VG's other PV
    // away: no name, no LVs, and `vgs` lists nothing.
    let f = || {
        passed_over(
            &[
                ("vg_name", "[unknown]"),
                ("vg_uuid", ""),
                ("vg_attr", "r-----"),
                ("lv_count", "0"),
            ],
            "",
            &[],
        )
    };
    let text = uncovered(
        &f(),
        &["/dev/vda2 is a PV of a volume group whose metadata"],
    );
    assert!(!text.contains("unknown"), "{text}");
    listed(&f(), true, "metadata");
    // Its own is here, but damaged.
    let area = |b: Vec<u8>| {
        let mut f = f();
        f.dev_bytes.insert("/dev/vda2".into(), b);
        f
    };
    let mut b = crate::probe::lvm::sample::pv(512, 1 << 20);
    let whole = uncovered(&area(b.clone()), &["(on a disk that isn't here?)"]);
    assert!(!whole.contains("damaged"), "{whole}");
    b[4096..8192].fill(0);
    let text = uncovered(
        &area(b),
        &["/dev/vda2 is a PV whose own metadata area is damaged"],
    );
    assert!(!text.contains("isn't here"), "{text}");
}

/// `pv_beside_root` with vg0 open from vda2 (its `data` on a nofail line),
/// and on vda3 another VG of that name and LV, with ATTR and SYSID; VGS:
/// `vgs`'s report.
fn same_name(vgs: &str, attr: &str, sysid: &str) -> Fake {
    let t = |lv: bool| {
        let mut pv = n("/dev/vda2", "part", "LVM2_member").uuid("PV2");
        if lv {
            pv = pv.kid(n("/dev/mapper/vg0-data", "lvm", "ext4").uuid("D1"));
        }
        tree(&[n("/dev/vda", "disk", "")
            .kid(n("/dev/vda1", "part", "ext4").uuid("R1"))
            .kid(pv)
            .kid(n("/dev/vda3", "part", "LVM2_member").uuid("PV3"))])
    };
    let row = |pv: &str, uuid: &str, vg: &str, attr: &str, id: &str| {
        format!(
            r#"{{"pv_name":"{pv}","pv_uuid":"{uuid}","vg_name":"vg0","vg_uuid":"{vg}","vg_attr":"{attr}","vg_systemid":"{id}","vg_lock_type":"","lv_count":"1"}}"#
        )
    };
    let rows = [
        row("/dev/vda2", "PV2", "AA", "wz--n-", ""),
        row("/dev/vda3", "PV3", "CC", attr, sysid),
    ];
    let f = pv_beside_root(vgs, DATA_LV)
        .exact(&lsblk_key(&[]), Out::text(&t(false)))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t(false)))
        .on(
            &["vgchange", "-ay"],
            vec![Effect::Answer(
                lsblk_key(&["/dev/vda"]),
                Out::text(&t(true)),
            )],
        )
        .words(
            &["pvs", "--foreign", "--shared"],
            Out::text(&format!(r#"{{"report":[{{"pv":[{}]}}]}}"#, rows.join(","))),
        )
        .words(
            &["lvs", "--foreign", "--shared"],
            // Not an exported VG's.
            Out::text(&if sysid.is_empty() {
                no_rows("lv")
            } else {
                r#"{"report":[{"lv":[{"vg_uuid":"AA","lv_name":"data","lv_attr":"-wi-------"},{"vg_uuid":"CC","lv_name":"data","lv_attr":"-wi-------"}]}]}"#.to_string()
            }),
        )
        .content(
            "/dev/vda1",
            &[
                (
                    "etc/fstab",
                    "UUID=R1 / ext4 defaults 0 1\n/dev/mapper/vg0-data /srv ext4 nofail 0 2\n",
                ),
                ("srv/.keep", ""),
            ],
        );
    on_disk(f, "/dev/mapper/vg0-data", "/dev/vda")
}

#[test]
fn a_volume_group_with_an_opened_ones_name_isnt_spared_by_its_lines() {
    let own = r#"{"report":[{"vg":[{"vg_name":"vg0","vg_uuid":"AA","vg_attr":"wz--n-"}]}]}"#;
    let f = same_name(own, "wz--n-", "nas1");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!(c, 1, "{}", v.pretty());
    let (code, text) = refusal(&v);
    assert_eq!(code, "uncovered", "{text}");
    assert!(text.contains("/dev/vda3 is a PV of") && !text.contains("vda2"));
    all_closed(&f, &["/dev/vda"]);
    let f = same_name(own, "wz--n-", "nas1");
    let mut o = opts(&["vda"], &[]);
    o.allow_uncovered = true;
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    assert!(f.mounted().contains(&format!("{ALT}/srv")));
}

#[test]
fn a_volume_group_with_an_exported_ones_name_opens_and_closes() {
    let twins = |attr: &str| {
        format!(
            r#"{{"report":[{{"vg":[{{"vg_name":"vg0","vg_uuid":"CC","vg_attr":"{attr}"}},{{"vg_name":"vg0","vg_uuid":"AA","vg_attr":"wz--n-"}}]}}]}}"#
        )
    };
    // By name, LVM can't tell them apart ("Multiple VGs found with the same
    // name"): only vg0's own PV is in sight of what opens and closes it.
    let f = same_name(&twins("wzx-n-"), "wzx-n-", "");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!(c, 1);
    let (code, text) = refusal(&v);
    assert_eq!(code, "uncovered", "{text}");
    assert!(text.contains("/dev/vda3 is a PV of volume group \"vg0\", which is exported"));
    let ran = vgchanges(&f);
    assert_eq!(ran.len(), 2, "{ran:#?}");
    assert!(ran[0].contains("-ay") && ran[1].contains("-an"));
    for c in &ran {
        assert!(c.contains("^/dev/vda2$") && !c.contains("vda3"), "{c}");
    }
    all_closed(&f, &["/dev/vda"]);
    // Neither exported: nothing is tried.
    let f = same_name(&twins("wz--n-"), "wz--n-", "");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "lvm_failed"), "{text}");
    assert!(
        text.contains("two volume groups here are named vg0"),
        "{text}"
    );
    assert_eq!(vgchanges(&f).len(), 0);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn a_volume_group_with_the_installed_systems_own_id_isnt_spared() {
    let ab = [("a", "-wi-------"), ("b", "-wi-------")];
    let lines =
        |o: &str| format!("/dev/data/a /srv/a ext4 {o} 0 0\n/dev/data/b /srv/b ext4 {o} 0 0\n");
    let fake = |o: &str, files: &[(&str, &str)]| {
        passed_over(&[("vg_systemid", "thisbox")], &lines(o), &ab).content("/dev/vda1", files)
    };
    let local = |id: &str| format!("local {{\n system_id = \"{id}\"\n}}\n");
    let source = |s: &str| format!("global {{\n system_id_source = \"{s}\"\n}}\n");
    let conf = ("etc/lvm/lvm.conf", &*source("lvmlocal"));
    let text = uncovered(
        &fake(
            "nofail",
            &[conf, ("etc/lvm/lvmlocal.conf", &local("thisbox"))],
        ),
        &[
            "the installed system's own system ID (\"thisbox\")",
            "the stick can't open",
            "back up from the running installed system",
        ],
    );
    assert!(!text.contains("another host") && !text.contains("disconnect"));
    // Another host's.
    listed(
        &fake("nofail", &[conf, ("etc/lvm/lvmlocal.conf", &local("box2"))]),
        false,
        "another host",
    );
    // Nor does the installed system mount these by itself.
    let f = || {
        fake(
            "noauto",
            &[conf, ("etc/lvm/lvmlocal.conf", &local("thisbox"))],
        )
    };
    listed(&f(), false, "own system ID");
    // The note is made before whose it is is known.
    let (_, v) = open(&f(), &opts(&["vda"], &[]));
    let notes = v.get_arr("notes").unwrap();
    let said = notes
        .iter()
        .filter_map(Value::as_str)
        .find(|n| n.contains("thisbox"))
        .unwrap();
    assert!(
        said.contains("which has a system ID") && !said.contains("another host"),
        "{said}"
    );
    // The hostname isn't known: it may be the installed system's.
    let conf = ("etc/lvm/lvm.conf", &*source("uname"));
    uncovered(&fake("nofail", &[conf]), &["`lvm systemid`"]);
    listed(&fake("noauto", &[conf]), false, "another host");
    let host = ("etc/hostname", "thisbox\n");
    uncovered(&fake("nofail", &[conf, host]), &["own system ID"]);
    let full = ("etc/hostname", "thisbox.example.org\n");
    uncovered(&fake("nofail", &[conf, full]), &["own system ID"]);
    // Swap has no files to miss.
    let sw = "/dev/data/a none swap sw 0 0\n/dev/data/b none swap nofail 0 0\n";
    listed(
        &passed_over(&[("vg_systemid", "thisbox")], sw, &ab).content("/dev/vda1", &[conf, host]),
        false,
        "own system ID",
    );
}

#[test]
fn a_missing_device_is_laid_to_a_passed_over_volume_group_only_where_it_may_be_in_it() {
    let id = [("vg_systemid", "nas1"), ("lv_count", "1")];
    let a = [("a", "-wi-------")];
    let noauto = "/dev/data/a /srv/a ext4 noauto 0 0\n";
    let of = |fstab: &str| {
        let f = passed_over(&id, fstab, &a);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        assert_eq!(c, 1, "{fstab}");
        all_closed(&f, &["/dev/vda"]);
        refusal(&v)
    };
    for fstab in [
        &format!("{noauto}UUID=1111-2222 /srv/m ext4 defaults 0 2\n"),
        "/dev/data2/a /srv/m ext4 defaults 0 2\n",
        "/dev/mapper/data--2-a /srv/m ext4 defaults 0 2\n",
        "/dev/vdz1 /srv/m ext4 defaults 0 2\n",
        "PARTUUID=1111-2222 /srv/m ext4 defaults 0 2\n",
        "PARTLABEL=data /srv/m ext4 defaults 0 2\n",
        "/dev/disk/by-partuuid/1111-2222 /srv/m ext4 defaults 0 2\n",
        "/dev/disk/by-id/ata-DISK_S1-part1 /srv/m ext4 defaults 0 2\n",
        "/dev/disk/by-id/dm-name-data2-a /srv/m ext4 defaults 0 2\n",
    ] {
        let (code, text) = of(fstab);
        assert_eq!(code, "fstab_device_missing", "{fstab}: {text}");
    }
    for fstab in [
        "UUID=1111-2222 /srv/m ext4 defaults 0 2\n",
        "/dev/mapper/data-a /srv/m ext4 defaults 0 2\n",
        "/dev/disk/by-id/dm-name-data-a /srv/m ext4 defaults 0 2\n",
        "/dev/disk/by-label/x /srv/m ext4 defaults 0 2\n",
        "/dev/data/a /srv/m ext4 defaults 0 2\n",
    ] {
        let (code, text) = of(fstab);
        assert_eq!(code, "uncovered", "{fstab}: {text}");
        // The flag doesn't bring the device back.
        assert!(!text.contains("--allow-uncovered"), "{text}");
    }
}

#[test]
fn every_line_of_an_lv_spares_it_or_none_does() {
    // A line mount_rest doesn't come to (one a degraded machine's warning
    // passes over is another).
    let f = passed_over(
        &[("vg_systemid", "nas1"), ("lv_count", "1")],
        "/dev/data/a /srv/a ext4 noauto 0 0\n/dev/mapper/data-a none ext4 defaults 0 0\n",
        &[("a", "-wi-------")],
    );
    uncovered(&f, &["volume group \"data\""]);
}

const WWN_A: &str = "naa.5000c500a1b2c3d5\n";
const WWN_B: &str = "naa.5000c500a1b2c3d6\n";

/// F with /dev/vda there by a second path too, /dev/vdb: every answer about
/// the one is given for the other.
fn by_two_paths(f: Fake) -> Fake {
    let both = |t: &str| {
        let list = t
            .trim_end()
            .strip_prefix(r#"{"blockdevices":["#)
            .and_then(|t| t.strip_suffix("]}"))
            .unwrap();
        Out::text(&format!(
            r#"{{"blockdevices":[{list},{}]}}"#,
            list.replace("vda", "vdb")
        ))
    };
    let one = lsblk_key(&["/dev/vda"]);
    let tree = f.exact.borrow()[&one].stdout.clone();
    let more: Vec<(String, Out)> = f
        .exact
        .borrow()
        .iter()
        .filter(|(k, _)| k.contains("/dev/vda") && **k != one)
        .map(|(k, o)| (k.replace("vda", "vdb"), o.clone()))
        .collect();
    f.exact.borrow_mut().extend(more);
    f.exact(&lsblk_key(&[]), both(&tree))
        .exact(&lsblk_key(&["/dev/vda", "/dev/vdb"]), both(&tree))
        .file("/sys/block/vda/wwid", WWN_A)
        .file("/sys/block/vdb/wwid", WWN_A)
}

/// Both paths are refused, whatever is allowed; either one opens it all, as
/// if the other weren't there.
#[test]
fn a_disk_by_two_paths_is_refused_and_opens_by_one() {
    let btrfs = || {
        btrfs_fake(0).text(
            &["btrfs", "inspect-internal", "dump-super", "/dev/vda2"],
            "magic\t\t_BHRfS_M [match]\nfsid\t\tFS1\nlog_root\t0\nnum_devices\t1\ndev_item.devid\t\t1\n",
        )
    };
    let md = || {
        md_fake(&[("/dev/vda1", 9)], 1, Out::text("")).text(
            &["mdadm", "--examine", "--export", "/dev/vda1"],
            &format!("MD_LEVEL=raid1\nMD_DEVICES=1\nMD_NAME=h:root\nMD_UUID={MD_U}\nMD_DEV_UUID=e:f\nMD_EVENTS=9\n"),
        )
    };
    let zfs = || {
        let mut f = zfs_fake("ONLINE");
        let cfg = r#"{"version":5000,"name":"rpool","state":0,"txg":4,"pool_guid":7,"guid":43}"#;
        let cfg = crate::json::parse(cfg).unwrap();
        for d in ["/dev/vda3", "/dev/vdb3"] {
            f.dev_bytes
                .insert(d.into(), crate::probe::zfs::pack::vdev(4 << 20, &cfg));
        }
        f
    };
    type Make<'a> = &'a dyn Fn() -> Fake;
    let cases: [(Make<'_>, &[(&str, &str)], &str, &str); 4] = [
        (
            &luks_lvm,
            &[("any", "/run/k")],
            "luks_unhandled",
            "LUKS volume",
        ),
        (&md, &[], "md_unhandled", "RAID member"),
        (
            &zfs,
            &[("rpool/ROOT", "/run/k")],
            "pool_import_failed",
            "ZFS pool member",
        ),
        (&btrfs, &[], "btrfs_copies", "device of btrfs FS1"),
    ];
    for (make, keys, code, what) in cases {
        let o = opts(&["vda"], keys);
        let (one, two) = (make(), by_two_paths(make()));
        let (c, v) = open(&one, &o);
        ok_or_show(c, &v, &one);
        let (c, w) = open(&two, &o);
        ok_or_show(c, &w, &two);
        for k in ["root", "mounts", "unmounted"] {
            let text = |v: &Value| v.get(k).map(Value::compact);
            assert_eq!(text(&v), text(&w), "{what}: {k}");
        }
        // But for a note: it may be a copy.
        let notes = |v: &Value| v.get_arr("notes").unwrap().to_vec();
        let mut more = notes(&w);
        let is = "/dev/vdb, left out, has the WWN of /dev/vda: if it is that disk by another path, nothing is missing; if it is a copy, what was changed on it isn't in the backup";
        let at = more.iter().position(|n| n.as_str() == Some(is)).unwrap();
        more.remove(at);
        assert_eq!(more, notes(&v), "{what}");
        assert_eq!(*one.calls.borrow(), *two.calls.borrow(), "{what}");

        for allow in [false, true] {
            let f = by_two_paths(make());
            let mut o = opts(&["vda", "vdb"], keys);
            o.allow_uncovered = allow;
            let (c, v) = open(&f, &o);
            let (got, text) = refusal(&v);
            assert_eq!((c, got.as_str()), (1, code), "{text}");
            for w in [
                &format!("hold the same {what}"),
                "their disks have one WWN, so they may be one disk by two paths, or one is a copy: not opened; leave one of /dev/vda and /dev/vdb out (--disk with the others only), or shut down and disconnect it: either path, or the copy",
            ] {
                assert!(text.contains(w), "{w}: {text}");
            }
            assert!(!f.called("mount -t"));
            all_closed(&f, &["/dev/vda", "/dev/vdb"]);
        }
    }
}

#[test]
fn a_pv_by_two_paths_or_copied_is_refused() {
    let paths = ["/dev/vda", "/dev/vdb", "/dev/vdc"];
    let with = |serials: [&str; 2], opens: bool, disks: &[&str]| {
        let t = |lv: bool| {
            let pv = |d: &str, s: &str| n(d, "disk", "LVM2_member").uuid("PV2").set("serial", s);
            let mut b = pv("/dev/vdb", serials[0]);
            if lv {
                b = b.kid(n("/dev/mapper/vg0-data", "lvm", "ext4").uuid("D1"));
            }
            let mut all = vec![
                n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "ext4").uuid("R1")),
                b,
            ];
            if disks.contains(&"/dev/vdc") {
                all.push(pv("/dev/vdc", serials[1]));
            }
            tree(&all)
        };
        let row = if opens {
            r#""vg_name":"vg0","vg_uuid":"AA","vg_attr":"wz--n-","vg_systemid":"""#
        } else {
            r#""vg_name":"vg1","vg_uuid":"CC","vg_attr":"wz--n-","vg_systemid":"nas1""#
        };
        let vgs = if opens {
            r#"{"report":[{"vg":[{"vg_name":"vg0","vg_uuid":"AA","vg_attr":"wz--n-"}]}]}"#.into()
        } else {
            no_rows("vg")
        };
        let f = pv_beside_root(&vgs, if opens { DATA_LV } else { r#"{"report":[{"lv":[]}]}"# })
            .exact(&lsblk_key(&[]), Out::text(&t(false)))
            .exact(&lsblk_key(disks), Out::text(&t(false)))
            .on(
                &["vgchange", "-ay"],
                vec![Effect::Answer(lsblk_key(disks), Out::text(&t(true)))],
            )
            .words(
                &["pvs", "--foreign", "--shared"],
                Out::text(&format!(
                    r#"{{"report":[{{"pv":[{{"pv_name":"/dev/vdb","pv_uuid":"PV2",{row},"vg_lock_type":"","lv_count":"1"}}]}}]}}"#
                )),
            )
            .content(
                "/dev/vda1",
                &[
                    (
                        "etc/fstab",
                        "UUID=R1 / ext4 defaults 0 1\n/dev/mapper/vg0-data /srv ext4 nofail 0 2\n",
                    ),
                    ("srv/.keep", ""),
                ],
            );
        on_disk(f, "/dev/mapper/vg0-data", "/dev/vdb")
    };
    let fake = |serials: [&str; 2], opens: bool| with(serials, opens, &paths);
    let o = opts(&["vda", "vdb", "vdc"], &[]);
    let wwid = |f: Fake, b: &str, c: &str| {
        f.file("/sys/block/vdb/device/wwid", b)
            .file("/sys/block/vdc/device/wwid", c)
    };
    // One path alone opens it all.
    let two = ["/dev/vda", "/dev/vdb"];
    let f = wwid(with(["S1", "S1"], true, &two), WWN_A, WWN_A);
    let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.get_arr("unmounted").unwrap().len(), 0);
    let ran = vgchanges(&f);
    assert_eq!(ran.len(), 1, "{ran:?}");
    assert!(ran[0].contains("^/dev/vdb$") && !ran[0].contains("vdc"));
    // Two paths, a copy, two LUNs of one array, nothing to tell by.
    for f in [
        wwid(fake(["S1", "S1"], true), WWN_A, WWN_A),
        fake(["S1", "S2"], true),
        fake(["S1", "S1"], true),
        wwid(fake(["S1", "S1"], true), WWN_A, WWN_B),
        wwid(fake(["S1", "S2"], true), WWN_A, WWN_A),
        fake(["", ""], true),
        wwid(fake(["S1", "S1"], true), "t10.ATA x\n", "t10.ATA x\n"),
    ] {
        let (c, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "lvm_failed"), "{text}");
        let says = "/dev/vdb and /dev/vdc hold the same PV of volume group vg0";
        assert!(text.contains(says), "{text}");
        let differ = f.files.borrow().get("/sys/block/vdc/device/wwid") == Some(&WWN_B.into());
        assert_eq!(text.contains("two different disks"), differ, "{text}");
        let one = f.files.borrow().get("/sys/block/vdc/device/wwid") == Some(&WWN_A.into());
        assert_eq!(
            text.contains("leave one of /dev/vdb and /dev/vdc out"),
            one,
            "{text}"
        );
        assert_eq!(
            text.contains("by two paths, which the stick can't tell"),
            !differ && !one,
            "{text}"
        );
        assert_eq!(vgchanges(&f).len(), 0);
        all_closed(&f, &paths);
    }
    // Both are named where neither is opened.
    for (c, how) in [
        (
            WWN_A,
            " (and /dev/vdc, a copy of it, or its disk by another path: the two disks have one WWN; leave one of them out (--disk), or shut down and disconnect it)",
        ),
        (
            WWN_B,
            " (and /dev/vdc, a copy of it: they are two different disks)",
        ),
        (
            "t10.x\n",
            " (and /dev/vdc, a copy of it, or the same disk by another path)",
        ),
    ] {
        let f = wwid(fake(["S1", "S1"], false), WWN_A, c);
        let (c, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "uncovered"), "{text}");
        let says = format!("/dev/vdb{how} is a PV of");
        assert!(text.starts_with(&says), "{text}");
    }
}

#[test]
fn a_filesystem_or_luks_volume_by_two_paths_is_named_twice() {
    let paths = ["/dev/vda", "/dev/vdb", "/dev/vdc"];
    let o = opts(&["vda", "vdb", "vdc"], &[]);
    let fake = |fstype: &str, c: &str| {
        let t = tree(&[
            n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "ext4").uuid("R1")),
            n("/dev/vdb", "disk", fstype)
                .uuid("D1")
                .set("serial", "S1")
                .set("fsver", "2"),
            n("/dev/vdc", "disk", fstype)
                .uuid("D1")
                .set("serial", "S1")
                .set("fsver", "2"),
        ]);
        let f = Fake::new()
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&paths), Out::text(&t))
            .words(
                &["luksDump", "--dump-json-metadata"],
                Out::text(luks_json()),
            )
            .content(
                "/dev/vda1",
                &[
                    (
                        "etc/fstab",
                        "UUID=R1 / ext4 defaults 0 1\nUUID=D1 /srv ext4 defaults 0 2\n",
                    ),
                    ("etc/os-release", "ID=debian\n"),
                    ("srv/.keep", ""),
                ],
            )
            .content("/dev/vdb", &[("x", "")])
            .file("/sys/block/vdb/device/wwid", WWN_A)
            .file("/sys/block/vdc/device/wwid", c);
        let f = on_disk(f, "/dev/vdb", "/dev/vdb");
        clean_ext(f, &["/dev/vda1", "/dev/vdb", "/dev/vdc"])
    };
    // lsblk -s of a whole disk is the disk alone.
    let whole = |f: Fake| {
        let mut k: Vec<&str> = "lsblk -J -s -p -o NAME,KNAME,TYPE".split(' ').collect();
        k.push("/dev/vdb");
        f.text(&k, &tree(&[n("/dev/vdb", "disk", "")]))
    };
    for (wwn, says) in [
        (
            WWN_A,
            "/dev/vdc (ext4, with /dev/vdb's UUID: a copy of it, or its disk by another path: the two disks have one WWN; leave one of them out (--disk), or shut down and disconnect it",
        ),
        (
            WWN_B,
            "/dev/vdc (ext4, with /dev/vdb's UUID: a copy of it: they are two different disks",
        ),
    ] {
        let f = whole(fake("ext4", wwn));
        let (c, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "uncovered"), "{text}");
        assert!(text.contains(says), "{text}");
        // Nothing mounts either.
        let f = fake("ext4", wwn).content(
            "/dev/vda1",
            &[("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n")],
        );
        let mut o = o.clone();
        o.allow_uncovered = true;
        let (c, v) = open(&f, &o);
        ok_or_show(c, &v, &f);
        assert_eq!(v.get_arr("unmounted").unwrap().len(), 2);
        // LUKS: neither wants the key.
        let f = fake("crypto_LUKS", wwn);
        let (c, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "luks_unhandled"), "{text}");
        assert!(
            text.contains("/dev/vdb and /dev/vdc hold the same LUKS volume (D1)"),
            "{text}"
        );
        all_closed(&f, &paths);
    }
}

#[test]
fn a_disk_multipathd_holds_is_refused_with_its_map() {
    let refused = |held: bool, wwid: &str, words: &[&str]| {
        let path = |d: &str| {
            let p = n(d, "disk", "mpath_member");
            let part = n("/dev/mapper/mpatha-part1", "part", "ext4");
            if held {
                p.kid(n("/dev/mapper/mpatha", "mpath", "").kid(part))
            } else {
                p
            }
        };
        let t = tree(&[
            path("/dev/vdb"),
            path("/dev/vdc"),
            n("/dev/vdd", "disk", "ext4"),
        ]);
        let f = Fake::new()
            .exact(&lsblk_key(&[]), Out::text(&t))
            .file("/sys/block/vdb/wwid", WWN_A)
            .file("/sys/block/vdc/wwid", wwid);
        let (c, v) = open(&f, &opts(&["vdb"], &[]));
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "in_use"), "{text}");
        let other = if held || wwid == WWN_A {
            "blockdev --rereadpt /dev/vdc; "
        } else {
            ""
        };
        let back = format!(
            "make its paths plain disks again (blockdev --rereadpt /dev/vdb; {other}then udevadm trigger --settle --subsystem-match=block), and try again"
        );
        for w in words.iter().chain(&[back.as_str()]) {
            assert!(text.contains(w), "{w}: {text}");
        }
        assert!(
            !text.contains("source close") && !text.contains("multipath -w"),
            "{text}"
        );
        text
    };
    refused(
        true,
        WWN_B,
        &[
            "multipath map mpatha",
            "stop multipathd",
            "(multipath -f mpatha)",
        ],
    );
    // The map is gone, its marks aren't: on this disk, and on another one,
    // which this isn't about.
    for wwid in [WWN_A, WWN_B, ""] {
        let text = refused(false, wwid, &["mpath_member"]);
        assert!(!text.contains("multipath -f"), "{text}");
    }
    // LVM would pass over a disk in multipath's list.
    let f = passed_over(&[], "", &[]);
    open(&f, &opts(&["vda"], &[]));
    assert!(f.called("multipath_component_detection=0"));
}

#[test]
fn a_pv_without_metadata_in_no_volume_group_isnt_passed_over_silently() {
    // `pvcreate --metadatacopies 0`, its VG's other PV away, and an lvm2
    // that didn't mark it as used: like a PV in no VG, but for its count.
    let fake = |mdas: &str, data: [u8; 2]| {
        let mut f = pv_beside_root(&no_rows("vg"), &no_rows("lv")).words(
            &["pvs", "--foreign", "--shared"],
            Out::text(&format!(
                r#"{{"report":[{{"pv":[{{"pv_name":"/dev/vda2","pv_uuid":"PV2","vg_name":"","vg_uuid":"","vg_attr":"r-----","vg_systemid":"","vg_lock_type":"","lv_count":"0","pv_mda_used_count":"{mdas}","pe_start":"1048576"}}]}}]}}"#
            )),
        );
        let mut b = vec![0; 3 << 20];
        b[600] = 1;
        // Left from before, and ext's magic number.
        b[(1 << 20) + 5000] = 1;
        b[(1 << 20) + 1080..][..2].copy_from_slice(&data);
        f.dev_bytes.insert("/dev/vda2".into(), b);
        f
    };
    let what = "/dev/vda2 is a PV without metadata";
    let ext = [0x53, 0xef];
    uncovered(&fake("0", ext), &[what, "left over from a removed one"]);
    listed(&fake("0", ext), true, "without metadata");
    for (mdas, data, noted) in [("0", [0, 0], true), ("1", ext, false)] {
        let f = fake(mdas, data);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        let notes = v.get_arr("notes").unwrap();
        let said = notes
            .iter()
            .filter_map(Value::as_str)
            .any(|n| n.starts_with(what));
        assert_eq!(said, noted, "{notes:?}");
        assert_eq!(v.get_arr("unmounted").unwrap().len(), 0);
    }
}

#[test]
fn a_whole_system_on_a_disk_by_two_paths_opens_by_one() {
    let (vda, vdb) = (["/dev/vda1", "/dev/vda2"], ["/dev/vdb1", "/dev/vdb2"]);
    let disk = |d: &str, p: [&str; 2], data: &str| {
        n(d, "disk", "")
            .set("serial", "S1")
            .kid(n(p[0], "part", "ext4").uuid("R1").set("partuuid", "P-1"))
            .kid(
                n(p[1], "part", "ext4")
                    .uuid(data)
                    .set("partuuid", "P-2")
                    .set("maj:min", if d == "/dev/vda" { "8:2" } else { "8:18" }),
            )
    };
    let fake = |wwid: &str, data: &str, fstab: &str| {
        let t = tree(&[disk("/dev/vda", vda, "D1"), disk("/dev/vdb", vdb, data)]);
        let mut f = Fake::new()
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda", "/dev/vdb"]), Out::text(&t))
            .exact(
                &lsblk_key(&["/dev/vda"]),
                Out::text(&tree(&[disk("/dev/vda", vda, "D1")])),
            )
            .file("/sys/block/vda/wwid", WWN_A)
            .file("/sys/block/vdb/wwid", wwid)
            .file("/run/udev/data/b8:2", "S:disk/by-id/wwn-x-part2\n")
            .file("/run/udev/data/b8:18", "S:disk/by-id/wwn-x-part2\n")
            .real("/dev/disk/by-id/wwn-x-part2", "/dev/vdb2");
        for p in [vda, vdb] {
            let root = [
                ("etc/fstab", fstab),
                ("etc/os-release", "ID=debian\n"),
                ("srv/.k", ""),
            ];
            f = f.content(p[0], &root).content(p[1], &[("x", "")]);
            f = clean_ext(f, &p);
        }
        on_disk(f, "/dev/vda2", "/dev/vda")
    };
    let o = opts(&["vda", "vdb"], &[]);
    let root = "UUID=R1 / ext4 defaults 0 1\n";
    // By one path, whichever of the two the link udev made is to.
    for spec in ["UUID=D1", "PARTUUID=P-2", "/dev/disk/by-id/wwn-x-part2"] {
        let f = fake(
            WWN_A,
            "D1",
            &format!("{root}{spec} /srv ext4 defaults 0 2\n"),
        );
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        assert!(!f.called("/dev/vdb"), "{spec}");
        assert_eq!(v.get_arr("notes").unwrap().len(), 1);
        assert_eq!(v.get_arr("unmounted").unwrap().len(), 0);
    }
    // Both: a copy, or not told apart.
    for (wwid, data, how) in [
        (WWN_B, "D1", "two different disks"),
        ("", "D1", "the same disk by another path"),
        (WWN_A, "D1", "the two disks have one WWN"),
        (WWN_A, "D2", "the two disks have one WWN"),
    ] {
        let (c, v) = open(&fake(wwid, data, root), &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "two_roots"), "{text}");
        for w in [
            "/dev/vdb1 has /dev/vda1's UUID",
            how,
            "only one of the two disks (--disk)",
        ] {
            assert!(text.contains(w), "{w}: {text}");
        }
    }
}

/// A snapshot in the same volume group: no disk to disconnect.
#[test]
fn a_snapshot_lvm_activates_is_refused_with_its_way_out() {
    let fake = |fstype: &str| {
        let lv = |name: &str| n(name, "dm", fstype).uuid("VR");
        let both = tree(&[n("/dev/vda", "disk", "").kid(
            n("/dev/vda2", "part", "LVM2_member")
                .kid(n("/dev/mapper/vg-boot", "lvm", "ext4").uuid("VB"))
                .kid(lv("/dev/mapper/vg-root"))
                .kid(lv("/dev/mapper/vg-snap")),
        )]);
        let mut f = thin_fake_with(
            "",
            r#",{"vg_name":"vg","lv_name":"snap","segtype":"thin","lv_attr":"Vwi---tz--","lv_uuid":"s-1","pool_lv":"pool","thin_id":"2","lv_size":"4096","chunk_size":"0","lv_health_status":""}"#,
        )
        .on(
            &["dmsetup", "create", "vg-snap"],
            vec![Effect::Answer(lsblk_key(&["/dev/vda"]), Out::text(&both))],
        )
        .content(
            "/dev/mapper/vg-snap",
            &[("etc/fstab", ""), ("etc/os-release", "ID=vanilla\n")],
        );
        for d in ["/dev/mapper/vg-root", "/dev/mapper/vg-snap"] {
            f = clean_ext(f, &[d]).text(
                &["btrfs", "inspect-internal", "dump-super", d],
                "magic\t\t_BHRfS_M [match]\nfsid\t\tVR\nlog_root\t0\nnum_devices\t1\ndev_item.uuid\t\tx\ndev_item.devid\t\t1\n",
            );
        }
        f
    };
    for (fstype, code, says) in [
        (
            "btrfs",
            "btrfs_copies",
            "/dev/mapper/vg-root and /dev/mapper/vg-snap hold the same device of btrfs VR, and are two LVs of volume group vg, so one is a snapshot or a copy: not opened; ",
        ),
        (
            "ext4",
            "two_roots",
            "/dev/mapper/vg-snap has /dev/mapper/vg-root's UUID (a snapshot or a copy of it, both in volume group vg): ",
        ),
    ] {
        let f = fake(fstype);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        let (got, text) = refusal(&v);
        assert_eq!((c, got.as_str()), (1, code), "{text}");
        for w in [
            says,
            "lvremove VG/LV",
            "lvchange --setactivationskip y VG/LV",
        ] {
            assert!(text.contains(w), "{w}: {text}");
        }
        assert!(
            !text.contains("disconnect") && !text.contains("WWN"),
            "{text}"
        );
        all_closed(&f, &["/dev/vda"]);
    }
}

/// A partition table and no partitions: a multipath path taken back whose
/// table the kernel wasn't told to read again.  What is on them would be
/// nowhere.
#[test]
fn a_disk_whose_partitions_the_kernel_doesnt_show_is_refused() {
    use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
    let gpt = |first: &[u64], ss: usize| {
        let mut img = vec![0u8; 4 << 20];
        let part = |f: &u64| {
            let t = "0fc63daf-8483-4772-8e79-3d69d8477de4";
            (t, "cafe0000-0000-4000-8000-000000000001", *f, f + 9, 0, "")
        };
        write_gpt(
            &mut img,
            ss,
            &GptSpec {
                disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
                parts: first.iter().map(part).collect(),
            },
        );
        img
    };
    let mbr = |ptype: u8, flag: u8, start: u32| {
        let mut img = vec![0u8; 1 << 20];
        mbr_entry(&mut img[..512], 0, flag, ptype, start, 1000);
        img
    };
    let fake = |fstype: &str, bytes: Vec<u8>, kids: bool| {
        let mut b = n("/dev/vdb", "disk", fstype).uuid("X1");
        if kids {
            b = b.kid(n("/dev/vdb1", "part", ""));
        }
        let t = tree(&[
            n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "ext4").uuid("R1")),
            b,
        ]);
        let mut f = clean_ext(Fake::new(), &["/dev/vda1"])
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda", "/dev/vdb"]), Out::text(&t))
            .file("/sys/block/vdb/size", "8192\n")
            .content(
                "/dev/vda1",
                &[
                    ("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n"),
                    ("etc/os-release", "ID=debian\n"),
                ],
            );
        f.dev_bytes.insert("/dev/vdb".into(), bytes);
        f
    };
    let o = opts(&["vda", "vdb"], &[]);
    let big = |f: Fake| f.file("/sys/block/vdb/queue/logical_block_size", "4096\n");
    for (f, what) in [
        (
            fake("", gpt(&[2048, 4096], 512), false),
            "it has a GPT partition table with 2 partitions the kernel doesn't show",
        ),
        (
            big(fake("", gpt(&[256], 4096), false)),
            "it has a GPT partition table with 1 partition the",
        ),
        (
            fake("", mbr(0x83, 0x80, 2048), false),
            "it has an MBR partition table with 1 partition the",
        ),
    ] {
        let (c, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "partitions_unread"), "{text}");
        let way = "(blockdev --rereadpt /dev/vdb; then udevadm trigger --settle --subsystem-match=block), and try again";
        for w in [&format!("/dev/vdb: {what}"), way] {
            assert!(text.contains(w), "{w}: {text}");
        }
        assert_eq!(
            v.get_arr("refused").unwrap()[0].get_str("dev"),
            Some("/dev/vdb")
        );
        assert!(!f.called("blockdev --setro"));
    }
    // Reading the table again may not help.
    let f = fake("", mbr(0x42, 0, 63), false);
    let (c, v) = open(&f, &o);
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "partitions_unread"), "{text}");
    let says = "/dev/vdb: it is a Windows dynamic disk (MBR type 42) and the kernel shows no volume on it, so";
    assert!(text.starts_with(says), "{text}");
    assert!(
        text.contains("if it has any, have the table read again (blockdev --rereadpt /dev/vdb; "),
        "{text}"
    );
    // Both paths of a disk are named at once, not one after the other; nor
    // a disk whose partitions are shown.
    let vdb = || n("/dev/vdb", "disk", "");
    let t = tree(&[
        vdb(),
        n("/dev/vdc", "disk", ""),
        n("/dev/vdd", "disk", "").kid(n("/dev/vdd1", "part", "ext4")),
    ]);
    let mut f = Fake::new().exact(&lsblk_key(&[]), Out::text(&t));
    for d in ["vdb", "vdc", "vdd"] {
        f = f
            .file(&format!("/sys/block/{d}/size"), "8192\n")
            .file(&format!("/sys/block/{d}/wwid"), WWN_A);
        f.dev_bytes.insert(format!("/dev/{d}"), gpt(&[2048], 512));
    }
    let (_, text) = refusal(&open(&f, &opts(&["vdb"], &[])).1);
    let way = "(blockdev --rereadpt /dev/vdb; blockdev --rereadpt /dev/vdc; then udevadm";
    assert!(text.contains(way), "{text}");
    // A disk that holds something as a whole (FAT's, NTFS's and an
    // isohybrid's first sector may look like an MBR; a member of a mirror
    // or pool may keep an older table, or show the array's), and one the
    // kernel does show partitions of, or never would.
    for f in [
        fake("vfat", mbr(0x0c, 0x80, 2048), false),
        fake("ntfs", mbr(0x07, 0x80, 2048), false),
        fake("iso9660", mbr(0x17, 0x80, 64), false),
        fake("linux_raid_member", gpt(&[2048], 512), false),
        fake("zfs_member", gpt(&[2048], 512), false),
        fake("", gpt(&[2048], 512), true),
        fake("", gpt(&[], 512), false),
        fake("", mbr(0, 0, 0), false),
        fake("", mbr(0x83, 0x12, 2048), false),
        fake("", mbr(0x83, 0, 9000), false),
        fake("", vec![0u8; 1 << 20], false),
    ] {
        let (_, v) = open(&f, &o);
        assert!(!v.compact().contains("partitions_unread"), "{}", v.pretty());
        assert!(f.called("blockdev --setro /dev/vdb"));
    }
}

/// A GPT the kernel doesn't take: refused by what is wrong with it, or with
/// --allow-uncovered noted, listed, and named where something is missing.
#[test]
fn a_disk_whose_gpt_the_kernel_refuses_is_named() {
    use crate::parttable::build::{GptSpec, write_gpt};
    let gpt = |ss: usize, first: u64| {
        let mut img = vec![0u8; 4 << 20];
        let part = (
            "0fc63daf-8483-4772-8e79-3d69d8477de4",
            "cafe0000-0000-4000-8000-000000000001",
            first,
            first + 9,
            0,
            "",
        );
        write_gpt(
            &mut img,
            ss,
            &GptSpec {
                disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
                parts: vec![part],
            },
        );
        img
    };
    let zeroed = |from: usize, to: usize| {
        let mut img = gpt(512, 2048);
        img[from..to].fill(0);
        img
    };
    // DISK: what vdb is; ROOT: whether vda has an installed system, whose
    // fstab has LINE too.
    let fake = |bytes: Vec<u8>, fstype: &str, size: &str, ss: &str, root: bool, line: &str| {
        let t = tree(&[
            n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "ext4").uuid("R1")),
            n("/dev/vdb", "disk", fstype),
        ]);
        let tab = format!("UUID=R1 / ext4 defaults 0 1\n{line}");
        let files: &[(&str, &str)] = if root {
            &[
                ("etc/fstab", &tab),
                ("etc/os-release", "ID=debian\n"),
                ("srv/.k", ""),
            ]
        } else {
            &[("x", "")]
        };
        let mut f = clean_ext(Fake::new(), &["/dev/vda1"])
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda", "/dev/vdb"]), Out::text(&t))
            .file("/sys/block/vdb/size", size)
            .file("/sys/block/vdb/queue/logical_block_size", ss)
            .content("/dev/vda1", files);
        f.dev_bytes.insert("/dev/vdb".into(), bytes);
        f
    };
    let o = opts(&["vda", "vdb"], &[]);
    let mut allow = o.clone();
    allow.allow_uncovered = true;
    let damaged = "/dev/vdb: the primary copy of its GPT is damaged and the backup copy is good, so the kernel shows none of its 1 partition";
    let partx =
        "`partx -u /dev/vdb` shows it with nothing written to the disk; or repair the table";
    let dock = "attach the disk without the dock or enclosure";
    let cases = [
        (zeroed(512, 1024), "8192", "512", damaged, partx),
        // Its entries.
        (zeroed(1024, 1152), "8192", "512", damaged, partx),
        (
            gpt(4096, 256),
            "8192",
            "512",
            "/dev/vdb: its GPT was made for sectors of 4096 bytes and here it has sectors of 512, so",
            dock,
        ),
        (
            gpt(512, 2048),
            "8192",
            "4096",
            "/dev/vdb: its GPT was made for sectors of 512 bytes and here it has sectors of 4096, so",
            dock,
        ),
        (
            gpt(512, 2048),
            "8100",
            "512",
            "/dev/vdb: its GPT was made for a larger disk (it goes to sector 8158, and the disk has 8100), so",
            "reading the table again doesn't help",
        ),
    ];
    for (img, size, ss, what, way) in cases {
        let with = |root: bool, line: &str| fake(img.clone(), "", size, ss, root, line);
        let f = with(true, "");
        let (c, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "partitions_unread"), "{text}");
        assert!(text.starts_with(what) && text.contains(way), "{text}");
        assert!(
            text.contains("--allow-uncovered") && !text.contains("--rereadpt"),
            "{text}"
        );
        assert!(!f.called("blockdev --setro"));

        let f = with(true, "UUID=D1 /srv ext4 nofail 0 2\n");
        let (c, v) = open(&f, &allow);
        ok_or_show(c, &v, &f);
        let notes = v.get_arr("notes").unwrap();
        let noted = |n: &Value| {
            n.as_str()
                .is_some_and(|n| n.contains(what) && n.contains(way))
        };
        assert_eq!(notes.iter().filter(|n| noted(n)).count(), 1, "{notes:?}");
        let listed = |u: &&Value| u.get_str("name") == Some("/dev/vdb");
        assert_eq!(
            v.get_arr("unmounted")
                .unwrap()
                .iter()
                .filter(listed)
                .count(),
            1
        );

        for (root, line, want) in [
            (
                true,
                "UUID=D1 /srv ext4 defaults 0 2\n",
                "fstab_device_missing",
            ),
            (false, "", "no_root"),
        ] {
            let (c, v) = open(&with(root, line), &allow);
            let (code, text) = refusal(&v);
            assert_eq!((c, code.as_str()), (1, want), "{text}");
            assert!(
                text.contains(&format!("; it may be on {what}")) && text.contains(way),
                "{text}"
            );
        }
    }
    // A disk whose start was wiped, or both copies, and one that can't be
    // read are noted and listed, no more; one that holds something as a
    // whole isn't.
    let wiped = "only the backup copy at its end is left";
    let mut lost = zeroed(512, 1024);
    lost[(4 << 20) - 512..].fill(0);
    let gone = "no copy of its GPT can be read";
    let unread = "it can't be read, so whether";
    for (img, fstype, size, opens, what) in [
        (zeroed(0, 1 << 16), "", "8192", true, Some((wiped, "gpt"))),
        (zeroed(0, 1 << 16), "ext4", "8192", true, None),
        (zeroed(0, 1 << 16), "linux_raid_member", "8192", true, None),
        (lost.clone(), "", "8192", true, Some((gone, "gpt"))),
        (lost, "ext4", "8192", true, None),
        (Vec::new(), "", "8192", true, Some((unread, "unknown"))),
        (Vec::new(), "", "8192", false, Some((unread, "unknown"))),
        (Vec::new(), "", "0", false, None),
        (Vec::new(), "ext4", "8192", false, None),
    ] {
        let line = if fstype.is_empty() {
            ""
        } else {
            "UUID=D1 /srv ext4 nofail 0 2\n"
        };
        let mut f = fake(img, fstype, size, "512", true, line);
        if !opens {
            f.unopenable.insert("/dev/vdb".into());
        }
        let (c, v) = open(&f, &o);
        assert!(!v.compact().contains("partitions_unread"), "{}", v.pretty());
        assert!(f.called("blockdev --setro /dev/vdb"));
        for x in [wiped, gone, unread] {
            let said = v.compact().contains(x);
            assert_eq!(said, what.is_some_and(|w| w.0 == x), "{x}: {}", v.pretty());
        }
        if let Some((_, fstype)) = what {
            ok_or_show(c, &v, &f);
            let u = &v.get_arr("unmounted").unwrap()[0];
            assert_eq!(u.get_str("name"), Some("/dev/vdb"));
            assert_eq!(u.get_str("fstype"), Some(fstype));
        }
    }
}

/// A GPT over an older FAT, whose boot sector udev still sees: the disk is
/// no filesystem, and its table is judged as any other's.  And an fstab line
/// by a link to a disk left out says so.
#[test]
fn an_old_fat_under_a_gpt_isnt_one() {
    let mut img = crate::probe::fat::sample::fat32(8192, 7, "OLD");
    let boot = img[..446].to_vec();
    img.resize(4 << 20, 0);
    let fat = img.clone();
    let part = (
        "0fc63daf-8483-4772-8e79-3d69d8477de4",
        "cafe0000-0000-4000-8000-000000000001",
        2048,
        2057,
        0,
        "",
    );
    let spec = crate::parttable::build::GptSpec {
        disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
        parts: vec![part],
    };
    crate::parttable::build::write_gpt(&mut img, 512, &spec);
    img[..446].copy_from_slice(&boot);
    let fake = |img: &[u8], shown: bool, line: &str| {
        let mut b = n("/dev/vdb", "disk", "vfat").uuid("OLD1");
        if shown {
            b = b.kid(n("/dev/vdb1", "part", "ext4").uuid("D1"));
        }
        let a = || n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "ext4").uuid("R1"));
        let t = tree(&[a(), b]);
        let tab = format!("UUID=R1 / ext4 defaults 0 1\n{line}");
        let files = [
            ("etc/fstab", tab.as_str()),
            ("etc/os-release", "ID=debian\n"),
            ("srv/.k", ""),
        ];
        let mut f = clean_ext(Fake::new(), &["/dev/vda1", "/dev/vdb1"])
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda", "/dev/vdb"]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda"]), Out::text(&tree(&[a()])))
            .file("/sys/block/vdb/size", "8192")
            .content("/dev/vda1", &files)
            .content("/dev/vdb1", &[("x", "")]);
        f.dev_bytes.insert("/dev/vdb".into(), img.to_vec());
        f.real
            .insert("/dev/disk/by-path/p-part1".into(), "/dev/vdb1".into());
        f
    };
    let o = opts(&["vda", "vdb"], &[]);
    let srv = "UUID=D1 /srv ext4 defaults 0 2\n";
    let f = on_disk(fake(&img, true, srv), "/dev/vdb1", "/dev/vdb");
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    assert_eq!(v.get_arr("unmounted").unwrap().len(), 0, "{}", v.pretty());

    // Its table damaged, and both copies.
    let mut bad = img.clone();
    bad[512..1024].fill(0);
    let (_, v) = open(&fake(&bad, false, ""), &o);
    let (code, text) = refusal(&v);
    assert_eq!(code, "partitions_unread", "{text}");
    assert!(text.contains("the primary copy of its GPT is damaged"));
    bad[(4 << 20) - 512..].fill(0);
    let (_, v) = open(&fake(&bad, false, srv), &o);
    let (code, text) = refusal(&v);
    assert_eq!(code, "fstab_device_missing", "{text}");
    assert!(text.contains("; it may be on /dev/vdb: it has a protective MBR, but no copy"));

    // A FAT made since is one.
    let (_, v) = open(&fake(&fat, false, ""), &o);
    let (_, text) = refusal(&v);
    assert!(text.contains("/dev/vdb (vfat)"), "{text}");

    let by_path = "/dev/disk/by-path/p-part1 /srv ext4 defaults 0 2\n";
    let (_, v) = open(&fake(&img, true, by_path), &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!(code, "not_internal", "{text}");
    assert!(
        text.contains("it is /dev/vdb1, on a disk left out (not given with --disk)"),
        "{text}"
    );
}

#[test]
fn a_copied_btrfs_zfs_or_md_member_is_refused() {
    let paths = ["/dev/vda", "/dev/vdb"];
    let o = opts(&["vda", "vdb"], &[]);
    let fake = |fstype: &str, wwid: &str| {
        let t = tree(&paths.map(|d| n(d, "disk", fstype).uuid("U1").set("serial", "S1")));
        Fake::new()
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&paths), Out::text(&t))
            .file("/sys/block/vda/wwid", WWN_A)
            .file("/sys/block/vdb/wwid", wwid)
    };
    let copies = |f: &Fake, code: &str, what: &str| {
        let (c, v) = open(f, &o);
        let (got, text) = refusal(&v);
        assert_eq!((c, got.as_str()), (1, code), "{text}");
        let says =
            format!("/dev/vda and /dev/vdb hold the same {what}, and are two different disks");
        assert!(text.starts_with(&says), "{text}");
        assert!(!f.called("mount -t"));
        all_closed(f, &paths);
    };
    // Past the look for copies: these fakes answer nothing after it.
    let none = |f: &Fake| {
        let (_, v) = open(f, &o);
        let (code, text) = refusal(&v);
        assert!(!text.contains("hold the same"), "{code}: {text}");
    };

    let btrfs = |wwid: &str, ids: [u32; 2]| {
        let mut f = fake("btrfs", wwid);
        for (d, id) in paths.iter().zip(ids) {
            // (Not said, as 0.)
            let id = if id == 0 {
                "?".to_string()
            } else {
                id.to_string()
            };
            f = f.text(
                &["btrfs", "inspect-internal", "dump-super", d],
                &format!("magic\t\t_BHRfS_M [match]\nfsid\t\tU1\nlog_root\t0\nnum_devices\t2\ndev_item.uuid\t\tx\ndev_item.devid\t\t{id}\n"),
            );
        }
        f
    };
    let f = btrfs(WWN_B, [1, 1]);
    copies(&f, "btrfs_copies", "device of btrfs U1");
    assert!(!f.called("btrfs device scan /dev"));
    let f = btrfs(WWN_B, [1, 2]);
    none(&f);
    assert!(f.called("btrfs device scan /dev/vda") && f.called("btrfs device scan /dev/vdb"));
    // Which device each is can't be told.
    for ids in [[0, 0], [1, 0], [0, 2]] {
        let f = btrfs(WWN_B, ids);
        let (c, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "btrfs_copies"), "{text}");
        assert!(
            text.starts_with("/dev/vda and /dev/vdb are both of btrfs U1, and which"),
            "{text}"
        );
        assert!(!f.called("btrfs device scan"));
        all_closed(&f, &paths);
    }

    let zfs = |guids: [u32; 2]| {
        let mut f = fake("zfs_member", WWN_B);
        for (d, g) in paths.iter().zip(guids) {
            let cfg = format!(
                r#"{{"version":5000,"name":"rpool","state":0,"txg":4,"pool_guid":7,"guid":{g}}}"#
            );
            let cfg = crate::json::parse(&cfg).unwrap();
            f.dev_bytes
                .insert((*d).into(), crate::probe::zfs::pack::vdev(4 << 20, &cfg));
        }
        f
    };
    copies(&zfs([43, 43]), "pool_import_failed", "ZFS pool member");
    let f = zfs([43, 44]);
    none(&f);
    assert!(f.called("zpool import -d /dev/vda -d /dev/vdb"));

    let md = |ids: [&str; 2], events: [u32; 2]| {
        let mut f = fake("linux_raid_member", WWN_B);
        for (i, d) in paths.iter().enumerate() {
            f = f.text(
                &["mdadm", "--examine", "--export", d],
                &format!("MD_LEVEL=raid1\nMD_DEVICES=2\nMD_NAME=h:0\nMD_UUID=a:b:c:d\nMD_DEV_UUID={}\nMD_EVENTS={}\n", ids[i], events[i]),
            );
        }
        f
    };
    copies(&md(["e:f", "e:f"], [9, 9]), "md_unhandled", "RAID member");
    none(&md(["e:f", "e:0"], [9, 9]));
    none(&md(["e:f", "e:f"], [9, 8]));
}

#[test]
fn a_pv_on_the_roots_disk_isnt_to_be_disconnected() {
    for row in [
        ("vg_systemid", "nas1"),
        ("vg_lock_type", "dlm"),
        ("vg_attr", "wzx-n-"),
    ] {
        let plain = [("a", "-wi-------"), ("b", "-wi-------")];
        let f = |disk: &str| {
            let f = on_disk(passed_over(&[row], "", &plain), "/dev/vda1", "/dev/vda");
            on_disk(f, "/dev/vda2", disk)
        };
        uncovered(&f("/dev/vdb"), &["disconnect that disk"]);
        let near = uncovered(&f("/dev/vda"), &["installed system"]);
        assert!(!near.contains("disconnect"), "{near}");
        // The running system can't open another host's either.
        assert_eq!(
            near.contains("noauto line"),
            row.0 == "vg_systemid",
            "{near}"
        );
    }
}

#[test]
fn every_luks_volume_is_looked_at_before_a_key_is_asked_for() {
    // A healthy one first, the interrupted one second, and no key.
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda2", "part", "ext4").uuid("B1"))
        .kid(
            n("/dev/vda3", "part", "crypto_LUKS")
                .uuid(L1)
                .set("fsver", "2"),
        )
        .kid(
            n("/dev/vda4", "part", "crypto_LUKS")
                .uuid("L-4")
                .set("fsver", "2"),
        )]);
    for keys in [&[][..], &[("any", "/run/k")]] {
        let f = luks_lvm()
            .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
            .text(
                &["cryptsetup", "luksDump", "--dump-json-metadata", "/dev/vda4"],
                r#"{"keyslots":{"0":{"type":"luks2"}},"tokens":{},"segments":{"0":{"type":"crypt"},"1":{"type":"crypt","flags":["in-reencryption"]}},"config":{"requirements":{"mandatory":["online-reencrypt-v2"]}}}"#,
            );
        let (c, v) = open(&f, &opts(&["vda"], keys));
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "luks_unhandled"), "{text}");
        // The installed system may know the disk by another name.
        assert!(
            text.contains("--resume-only /dev/disk/by-uuid/L-4)"),
            "{text}"
        );
        assert!(!f.called("cryptsetup open"));
        all_closed(&f, &["/dev/vda"]);
    }
}

#[test]
fn a_btrfs_default_subvolume_not_read_stops_the_run_where_it_decides_the_root() {
    let top = format!("{WORK}/top-FS1");
    let fstab = "UUID=FS1 / btrfs defaults 0 0\nUUID=BOOT /boot ext4 defaults 0 2\n";
    // The default subvolume (@new) boots, and nothing else names it.
    let fake = |def: Out| {
        let mut f = btrfs_roots(
            "",
            "ID 256 gen 9 top level 5 parent_uuid - path @old\n\
             ID 257 gen 9 top level 5 parent_uuid - path @home\n\
             ID 258 gen 9 top level 5 parent_uuid 1-2 path @new\n",
            &[(256, "@old", "@old"), (258, "@new", "@new")],
            258,
        )
        .content("/dev/vda1", &[("grub/grub.cfg", "")])
        .content(
            "/dev/vda2",
            &[("@old/etc/fstab", fstab), ("@new/etc/fstab", fstab)],
        )
        .exact(&format!("btrfs subvolume get-default {top}"), def);
        f.default_sub.insert("/dev/vda2".into(), "@new".into());
        f
    };
    let f = fake(Out::text("ID 258 gen 9 top level 5 path @new\n"));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "subvol"]), Some("@new"));
    for (def, why) in [
        (Out::fail(1, "ERROR: failed to search"), "failed to search"),
        (Out::text("garbled\n"), "it says \"garbled\""),
    ] {
        let f = fake(def.clone());
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        assert_eq!(c, 1, "{why}: opened");
        let (code, text) = refusal(&v);
        assert_eq!(code, "command_failed", "{text}");
        assert!(
            text.contains("/dev/vda2") && text.contains(why) && text.contains(LOG),
            "{text}"
        );
        all_closed(&f, &["/dev/vda"]);
        // The kernel's line names @, the one root there: whatever the
        // default is, it is that one.
        let f = btrfs_roots(
            "",
            "ID 256 gen 9 top level 5 parent_uuid - path @\n\
             ID 257 gen 9 top level 5 parent_uuid - path @home\n",
            &[(256, "@", "@")],
            256,
        )
        .exact(&format!("btrfs subvolume get-default {top}"), def);
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(v.str_at(&["root", "subvol"]), Some("@"));
        let notes = v.get_arr("notes").unwrap();
        assert!(
            notes
                .iter()
                .filter_map(Value::as_str)
                .any(|n| n.contains("/dev/vda2's default btrfs subvolume") && n.contains(why)),
            "{notes:?}"
        );
    }
}

/// The root on vda1 (ext4), and a btrfs of data on vda2, at /data.
fn data_btrfs(root: bool) -> Fake {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "ext4").uuid("R1"))
        .kid(n("/dev/vda2", "part", "btrfs").uuid("FS1"))]);
    let top = format!("{WORK}/top-FS1");
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .text(&["btrfs", "inspect-internal", "dump-super", "/dev/vda2"], "csum_type\t0 (crc32c)\nmagic\t\t_BHRfS_M [match]\nfsid\t\tFS1\nlog_root\t0\nnum_devices\t1\n")
        .text(&["btrfs", "subvolume", "get-default", &top], "ID 5 (FS_TREE)\n")
        .exact(
            &format!("btrfs subvolume list -q {top}"),
            Out::fail(1, "ERROR: can't perform the search"),
        )
        .content("/dev/vda2", &[("m/x", "")]);
    f = if root {
        f.content(
            "/dev/vda1",
            &[
                (
                    "etc/fstab",
                    "UUID=R1 / ext4 defaults 0 1\nUUID=FS1 /data btrfs defaults 0 0\n",
                ),
                ("etc/os-release", "ID=debian\n"),
                ("data/.k", ""),
            ],
        )
    } else {
        f.content("/dev/vda1", &[("x", "")])
    };
    for d in ["/dev/vda1", "/dev/vda2"] {
        let (argv, out) = lsblk_s(d, "/dev/vda");
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        f = f.text(&a, &out);
    }
    clean_ext(f, &["/dev/vda1"])
}

#[test]
fn btrfs_subvolumes_that_cant_be_listed_go_through_allow_uncovered() {
    let mut allow = opts(&["vda"], &[]);
    allow.allow_uncovered = true;
    let refused = |f: &Fake, o: &Opts, code: &str| {
        let (c, v) = open(f, o);
        assert_eq!(c, 1, "opened");
        let (got, text) = refusal(&v);
        assert_eq!(got, code, "{text}");
        // "DEV isn't mounted" is what the stick makes of an uncovered dev.
        if code == "uncovered" {
            assert!(v.get_arr("refused").unwrap()[0].get_str("dev").is_none());
        }
        assert!(
            text.contains("/dev/vda2's btrfs subvolumes can't be listed (exit 1: ERROR: can't perform the search)")
                && text.contains(LOG),
            "{text}"
        );
        all_closed(f, &["/dev/vda"]);
    };
    // It only names what isn't backed up.
    refused(&data_btrfs(true), &opts(&["vda"], &[]), "uncovered");
    let f = data_btrfs(true);
    let (c, v) = open(&f, &allow);
    ok_or_show(c, &v, &f);
    let notes = v.get_arr("notes").unwrap();
    assert!(
        notes
            .iter()
            .filter_map(Value::as_str)
            .any(|n| n.contains("/dev/vda2's btrfs subvolumes can't be listed")),
        "{notes:?}"
    );
    // A root may be in one: none is found elsewhere, or its top level holds
    // one too.
    refused(&data_btrfs(false), &allow, "command_failed");
    let f = data_btrfs(false).content(
        "/dev/vda2",
        &[("etc/fstab", ""), ("etc/os-release", "ID=arch\n")],
    );
    refused(&f, &allow, "command_failed");
}

#[test]
fn a_zfs_bootfs_not_read_stops_the_run_where_it_decides_the_root() {
    let bootfs = |f: Fake| {
        f.exact(
            "zpool get -H -o value bootfs rpool",
            Out::fail(1, "cannot open 'rpool'"),
        )
    };
    let o = opts(&["vda"], &[("rpool/ROOT", "/run/k")]);
    // One dataset holds a system: bootfs can name no other.
    let f = bootfs(zfs_fake("ONLINE"));
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "dataset"]), Some("rpool/ROOT/void"));
    // rpool/ROOT/old holds one too, which bootfs may name.
    let two = |f: Fake| {
        let mut f = f
            .text(
                &[
                    "zfs",
                    "get",
                    "-H",
                    "-o",
                    "value",
                    "mountpoint",
                    "rpool/ROOT/old",
                ],
                "/\n",
            )
            .content(
                "rpool/ROOT/old",
                &[("etc/fstab", ""), ("etc/os-release", "ID=void\n")],
            );
        f.zfs_mp.insert("rpool/ROOT/old".into(), ALT.into());
        f
    };
    let f = two(zfs_fake("ONLINE"));
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    let f = bootfs(two(zfs_fake("ONLINE")));
    let (c, v) = open(&f, &o);
    assert_eq!(c, 1, "opened {:?}", v.str_at(&["root", "dataset"]));
    let (code, text) = refusal(&v);
    assert_eq!(code, "command_failed", "{text}");
    assert!(
        text.contains("pool rpool's bootfs can't be read (exit 1: cannot open 'rpool')")
            && text.contains("rpool/ROOT/void, rpool/ROOT/old")
            && text.contains(LOG),
        "{text}"
    );
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn a_loader_entry_on_the_esp_names_the_mapping() {
    // No crypttab line: systemd-boot's entry on the ESP (not mounted when
    // the names are read) names the mapping cryptroot.
    let vda = lsblk_key(&["/dev/vda"]);
    let name = "cryptroot";
    let f = luks_lvm()
        .content("/dev/mapper/vg0-root", &[("etc/crypttab", "")])
        .content(
            "/dev/vda1",
            &[(
                "loader/entries/arch.conf",
                &format!(
                    "title Arch\noptions rd.luks.name={L1}={name} root=/dev/mapper/vg0-root rw\n"
                ),
            )],
        )
        .on(
            &["cryptsetup", "open", name],
            vec![Effect::Answer(
                vda.clone(),
                Out::text(&luks_tree(name, false)),
            )],
        )
        .on(
            &["vgchange", "-ay", &format!("/dev/mapper/{name}$")],
            vec![
                Effect::Answer(vda.clone(), Out::text(&luks_tree(name, true))),
                Effect::Node("/dev/mapper/vg0-root".into()),
                Effect::Node("/dev/mapper/vg0-swap".into()),
            ],
        );
    let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert!(f.called(&format!("/dev/vda3 {name}")));
    let l = v
        .get_arr("opened")
        .unwrap()
        .iter()
        .find(|o| o.get_str("kind") == Some("luks"))
        .unwrap();
    assert_eq!(l.get_str("name"), Some(name));
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn cryptdevice_names_the_mapping_whatever_names_its_device() {
    // Arch's encrypt hook takes cryptdevice=DEVICE:NAME[:OPTIONS], DEVICE a
    // tag or a path; Alpine's cryptroot= the same.  No crypttab line.
    let vda = lsblk_key(&["/dev/vda"]);
    let tags = |tree: &str| {
        let uuid = format!(r#""uuid":"{L1}""#);
        let more = r#""label":"ARCH","partuuid":"ab-03","partlabel":"crypt""#;
        Out::text(&tree.replace(&uuid, &format!("{uuid},{more}")))
    };
    let opened_as = |cmdline: &str| {
        let grub = format!("GRUB_CMDLINE_LINUX=\"{cmdline} root=/dev/mapper/vg0-root\"\n");
        let files = [("etc/crypttab", ""), ("etc/default/grub", grub.as_str())];
        let mut f = luks_lvm()
            .content("/dev/mapper/vg0-root", &files)
            .real("/dev/disk/by-id/nvme-X-part3", "/dev/vda3");
        for name in [format!("luks-{L1}"), "cryptroot".to_string()] {
            let answer = |lvs| Effect::Answer(vda.clone(), tags(&luks_tree(&name, lvs)));
            f = f
                .on(&["cryptsetup", "open", &name], vec![answer(false)])
                .on(
                    &["vgchange", "-ay", &format!("/dev/mapper/{name}$")],
                    vec![
                        answer(true),
                        Effect::Node("/dev/mapper/vg0-root".into()),
                        Effect::Node("/dev/mapper/vg0-swap".into()),
                    ],
                );
        }
        let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
        ok_or_show(c, &v, &f);
        let opened = v.get_arr("opened").unwrap().iter();
        let luks: Vec<&Value> = opened
            .filter(|o| o.get_str("kind") == Some("luks"))
            .collect();
        assert_eq!(luks.len(), 1, "{cmdline}: {luks:?}");
        luks[0].get_str("name").unwrap().to_string()
    };
    let mut wrong = Vec::new();
    for dev in [
        format!("UUID={L1}").as_str(),
        "PARTUUID=AB-03",
        "LABEL=ARCH",
        "PARTLABEL=crypt",
        "/dev/vda3",
        format!("/dev/disk/by-uuid/{L1}").as_str(),
        "/dev/disk/by-partuuid/ab-03",
        "/dev/disk/by-id/nvme-X-part3",
    ] {
        for line in [
            format!("cryptdevice={dev}:cryptroot"),
            format!("cryptdevice={dev}:cryptroot:allow-discards,no-read-workqueue"),
            format!("cryptroot={dev} cryptdm=cryptroot"),
        ] {
            if opened_as(&line) != "cryptroot" {
                wrong.push(line);
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    // Another device's, or none given: under the volume's UUID, as before.
    for line in [
        "cryptdevice=/dev/vda2:cryptroot",
        "cryptdevice=PARTUUID=ab-02:cryptroot",
        "cryptdevice=/dev/vda3",
        "cryptdevice=/dev/vda3::allow-discards",
        "cryptroot=/dev/vda2 cryptdm=cryptroot",
    ] {
        assert_eq!(opened_as(line), format!("luks-{L1}"), "{line}");
    }
}

const L2: &str = "2b2c3d4e-0000-4000-8000-00000000000b";
const L3: &str = "3b2c3d4e-0000-4000-8000-00000000000c";
const L4: &str = "4b2c3d4e-0000-4000-8000-00000000000d";

/// What the open makes of a machine with two LUKS volumes and FILES in its
/// root, ESP on its ESP: the names of the root's volume and of the other,
/// or the refusal's code.  The stick finds the data disk first: vda, L2 on
/// vda2; the root is on vdb, on L1 on vdb2, by the mapping cryptroot in its
/// fstab, which mounts that one once more.  A third volume, L3 on vdb3, is
/// there if a file has its UUID, and its name comes last; so is a fourth, L4
/// on vda3.
fn two_luks(files: &[(&str, &str)], esp: &[(&str, &str)]) -> String {
    two_luks_with(files, esp, &[]).unwrap_or_else(|e| e.0)
}

/// `two_luks`, with THEIRS on the filesystem in L2; a refusal's text too.
#[allow(clippy::too_many_lines)]
fn two_luks_with(
    files: &[(&str, &str)],
    esp: &[(&str, &str)],
    theirs: &[(&str, &str)],
) -> Result<String, (String, String)> {
    let is_in = |l: &str| files.iter().chain(esp).any(|(_, t)| t.contains(l));
    let (third, fourth) = (is_in(L3), is_in(L4));
    let disks = lsblk_key(&["/dev/vda", "/dev/vdb"]);
    let luks = |dev: &str, uuid: &str| {
        n(dev, "part", "crypto_LUKS")
            .uuid(uuid)
            .set("fsver", "2")
            .set("label", if uuid == L1 { "root" } else { "data" })
            .set("partlabel", "crypt")
            .set("partuuid", format!("part-{}", &uuid[..1]))
    };
    let mut vdb = n("/dev/vdb", "disk", "")
        .kid(n("/dev/vdb1", "part", "vfat").uuid("E1"))
        .kid(luks("/dev/vdb2", L1));
    if third {
        vdb = vdb.kid(luks("/dev/vdb3", L3));
    }
    let mut vda = n("/dev/vda", "disk", "").kid(luks("/dev/vda2", L2));
    if fourth {
        vda = vda.kid(luks("/dev/vda3", L4));
    }
    let bare = tree(&[vda, vdb]);
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n/dev/mapper/cryptroot /srv/vol auto defaults 0 2\n";
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&bare))
        .exact(&disks, Out::text(&bare))
        .words(
            &["luksDump", "--dump-json-metadata"],
            Out::text(luks_json()),
        )
        .words(&["cryptsetup", "open"], Out::text(""))
        .on(
            &["cryptsetup", "close"],
            vec![Effect::Answer(disks.clone(), Out::text(&bare))],
        )
        .content("/dev/vda2", &[("theirs", "")])
        .content("/dev/vda2", theirs)
        .content("/dev/vdb3", &[("new", "")])
        .content("/dev/vda3", &[("theirs", "")])
        .content(
            "/dev/vdb2",
            &[
                ("etc/fstab", fstab),
                ("etc/os-release", "ID=arch\n"),
                ("efi/.k", ""),
                ("srv/data/.k", ""),
                ("srv/vol/.k", ""),
            ],
        )
        .content("/dev/vdb2", files)
        .content("/dev/vdb1", &[(".k", "")])
        .content("/dev/vdb1", esp);
    f = on_disk(f, "/dev/vdb1", "/dev/vdb");
    let own = [L1, L2].map(|l| format!("luks-{l}"));
    let bko = [L1, L2].map(|l| format!("bko-luks-{l}"));
    let known = [
        "cryptroot",
        "old",
        "data",
        "donn\u{e9}es",
        r"donn\xc3\xa9es",
    ];
    for name in own.iter().chain(&bko).map(String::as_str).chain(known) {
        let map = format!("/dev/mapper/{}", crate::sys::dm_escaped(name));
        for (dev, fs) in [("/dev/vda2", "D2"), ("/dev/vdb2", "R1")] {
            let is = format!(r#""name":"{dev}""#);
            let kid = n(&map, "crypt", "ext4").uuid(fs).json().compact();
            let with = format!(r#"{is},"children":[{kid}]"#);
            f = f.on(
                &["cryptsetup", "open", &format!("{dev} {name}")],
                vec![Effect::Edit(disks.clone(), is, with)],
            );
        }
        f = clean_ext(on_disk(f, &map, "/dev/vdb"), &[map.as_str()]);
    }
    for (dev, fs, name) in [
        ("/dev/vdb3", "D3", format!("luks-{L3}")),
        ("/dev/vdb3", "D3", "data".into()),
        ("/dev/vdb3", "D3", own[1].clone()),
        ("/dev/vdb3", "D3", "old".into()),
        ("/dev/vda3", "D4", format!("luks-{L4}")),
        ("/dev/vda3", "D4", "data".into()),
    ] {
        let map = format!("/dev/mapper/{name}");
        let is = format!(r#""name":"{dev}""#);
        let kid = n(&map, "crypt", "ext4").uuid(fs).json().compact();
        let with = format!(r#"{is},"children":[{kid}]"#);
        f = clean_ext(on_disk(f, &map, &dev[..8]), &[map.as_str()]).on(
            &["cryptsetup", "open", &format!("{dev} {name}")],
            vec![Effect::Edit(disks.clone(), is, with)],
        );
    }
    let (c, v) = open(&f, &opts(&["vda", "vdb"], &[("any", "/run/k")]));
    if c != 0 {
        return Err(refusal(&v));
    }
    let named = |dev: &str| {
        let opened = v.get_arr("opened").unwrap();
        let l = opened.iter().find(|o| o.get_str("dev") == Some(dev));
        l.unwrap().get_str("name").unwrap().to_string()
    };
    let mut names = format!("{}, {}", named("/dev/vdb2"), named("/dev/vda2"));
    if third {
        names = format!("{names}, {}", named("/dev/vdb3"));
    }
    if fourth {
        names = format!("{names}, {}", named("/dev/vda3"));
    }
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda", "/dev/vdb"]);
    let names = names.replace(L1, "L1").replace(L2, "L2");
    Ok(names.replace(L3, "L3").replace(L4, "L4"))
}

/// `two_luks`' fstab where the root's mapping is `données`, as the
/// installed system has it.
const ESCAPED_FSTAB: (&str, &str) = (
    "etc/fstab",
    "/dev/mapper/donn\\xc3\\xa9es / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n/dev/mapper/donn\\xc3\\xa9es /srv/vol ext4 defaults 0 2\n",
);

/// `two_luks`' fstab with `/` by its UUID: whose cryptroot is, it doesn't say.
const BY_UUID_FSTAB: (&str, &str) = (
    "etc/fstab",
    "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n/dev/mapper/cryptroot /srv/vol auto defaults 0 2\n",
);

/// CASES (a line of /etc/default/grub, a loader entry's options) whose
/// machine (`two_luks`) doesn't come out as WANT.
fn not_as(want: &str, cases: &[(&str, &str)]) -> Vec<String> {
    let mut wrong = Vec::new();
    for (grub, entry) in cases {
        let entry = format!("title Arch\noptions {entry} rw\n");
        let got = two_luks(
            &[("etc/default/grub", &format!("{grub}\n"))],
            &[("loader/entries/arch.conf", &entry)],
        );
        if got != want {
            wrong.push(format!("{grub} | {}: {got}", entry.trim_end()));
        }
    }
    wrong
}

#[test]
fn a_cryptdevice_path_names_the_volume_of_the_root_and_no_other() {
    // The kernel numbers the disks as it finds them: the installed system's
    // vda2 is the stick's vdb2, and its /home would be read off the other
    // disk.  The hook opens the volume `/` is on.
    let line = |dev: &str| format!("GRUB_CMDLINE_LINUX=\"cryptdevice={dev}:cryptroot\"");
    let alpine = "GRUB_CMDLINE_LINUX=\"cryptroot=/dev/vda2 cryptdm=cryptroot\"";
    // Nor does a tag tell one volume from the other that both have.
    let named = [
        line("/dev/vda2"),
        line("/dev/vdb2"),
        line("/dev/sda2"),
        line("PARTLABEL=crypt"),
        line("/dev/disk/by-partlabel/crypt"),
    ];
    for line in named.iter().map(String::as_str).chain([alpine]) {
        let files = [("etc/default/grub", line), BY_UUID_FSTAB];
        assert_eq!(two_luks(&files, &[]), "cryptroot, luks-L2", "{line}");
    }
    let mut cases: Vec<(&str, &str)> = named.iter().map(|l| (l.as_str(), "")).collect();
    cases.push((alpine, ""));
    // fstab has the name for `/`, so another line's is of other days.
    cases.push((&named[0], "cryptdevice=/dev/vda2:old"));
    assert_eq!(not_as("cryptroot, luks-L2", &cases), Vec::<String>::new());
    // Another partition, or another volume's tag: without fstab's word for
    // `/` it has no name, and the line of fstab that needs one stops the
    // open.
    for other in [
        line("/dev/vda3"),
        line("/dev/vda"),
        line("PARTUUID=part-2"),
        line("PARTUUID=part-3"),
    ] {
        let files = [("etc/default/grub", other.as_str()), BY_UUID_FSTAB];
        assert_eq!(two_luks(&files, &[]), "fstab_device_missing", "{other}");
    }
    // So has crypttab's name for a volume that isn't here: it is that one's.
    let tab = [
        ("etc/crypttab", "cryptroot UUID=gone none luks\n"),
        ("etc/default/grub", &named[0]),
        BY_UUID_FSTAB,
    ];
    assert_eq!(two_luks(&tab[..2], &[]), "cryptroot, luks-L2");
    assert_eq!(two_luks(&tab, &[]), "fstab_device_missing");
    // The other volume's luks-UUID: a system copied to another disk keeps
    // its names, and crypttab has that one's.
    let tab = format!("data UUID={L2} none luks\n");
    let line = format!("GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vda2:luks-{L2}\"\n");
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let files = [
        ("etc/crypttab", tab.as_str()),
        ("etc/default/grub", &line),
        ("etc/fstab", fstab),
    ];
    assert_eq!(two_luks(&files, &[]), "luks-L2, data");
}

/// The ways a machine can have the kernel command line OWN, its own, beside
/// OLD, one of other days: the files in its root, and those on its ESP.  OLD
/// is in limine.conf from the fourth on.
fn old_beside_own(old: &str, own: &str) -> Vec<[Vec<(&'static str, String)>; 2]> {
    let entry = |l: &str| format!("title Arch\noptions {l} rw\n");
    let menu = |l: &str| format!("menuentry 'Arch' {{\n\tlinux /vmlinuz {l} rw\n}}\n");
    let limine = |l: &str| format!("/Arch\n    protocol: linux\n    cmdline: {l} rw\n");
    let grub = format!("#GRUB_CMDLINE_LINUX=\"{old}\"\nGRUB_CMDLINE_LINUX=\"{own}\"\n");
    let default = format!("KERNEL_CMDLINE[default]=\"{own} rw\"\n");
    let conf = "limine.conf";
    let (a, b) = ("loader/entries/a.conf", "loader/entries/b.conf");
    vec![
        [vec![("etc/default/grub", grub)], vec![]],
        [vec![("boot/grub/grub.cfg", menu(old) + &menu(own))], vec![]],
        [vec![], vec![(a, entry(old)), (b, entry(own))]],
        [vec![], vec![(conf, limine(old) + &limine(own))]],
        [vec![], vec![(conf, limine(own) + &limine(old))]],
        [
            vec![("etc/default/limine", default)],
            vec![(conf, limine(old))],
        ],
        [vec![], vec![(a, entry(own)), (conf, limine(old))]],
    ]
}

/// Which of those WAYS, with FILES in the root too, `two_luks` doesn't make
/// WANT of (a machine whose names start so).
fn ways_not_as(
    want: &str,
    files: &[(&str, &str)],
    ways: &[[Vec<(&'static str, String)>; 2]],
) -> Vec<String> {
    let mut wrong = Vec::new();
    for way in ways {
        let [mut root, esp] = [0, 1].map(|i| -> Vec<(&str, &str)> {
            way[i].iter().map(|(p, t)| (*p, t.as_str())).collect()
        });
        root.extend(files);
        let got = two_luks(&root, &esp);
        if !got.starts_with(want) {
            wrong.push(format!("{way:?}: {got}"));
        }
    }
    wrong
}

#[test]
fn an_old_line_gives_fstab_s_name_for_the_root_to_no_other_volume() {
    // The other disk had the system once, or has another: an entry of that
    // has its volume, by UUID, under the root's name.  The machine's own
    // entry gives the root's by another tag or a path, and the other disk's
    // /home was read for its own.
    let none = Vec::<String>::new();
    let hook = "cryptdevice=PARTUUID=part-1:cryptroot root=/dev/mapper/cryptroot";
    let alpine = "cryptroot=/dev/vda2 cryptdm=cryptroot root=/dev/mapper/cryptroot";
    let old = [
        format!("cryptdevice=UUID={L2}:cryptroot root=/dev/mapper/cryptroot"),
        format!("rd.luks.name={L2}=cryptroot root=/dev/mapper/cryptroot"),
        format!("cryptroot=UUID={L2} cryptdm=cryptroot root=/dev/mapper/cryptroot"),
    ];
    for (old, own) in old.iter().flat_map(|o| [(o, hook), (o, alpine)]) {
        let ways = old_beside_own(old, own);
        assert_eq!(ways_not_as("cryptroot, luks-L2", &[], &ways), none);
    }
    // Alpine's cryptdm= is for the device on its own line.
    let its = format!("cryptroot=UUID={L2} cryptdm=old root=/dev/mapper/old");
    let ways = old_beside_own(&its, alpine);
    assert_eq!(ways_not_as("cryptroot, ", &[], &ways), none);
    // fstab has the name as device-mapper writes it.
    let [old_one, own] = [&old[1], hook].map(|l| l.replace("cryptroot", "donn\u{e9}es"));
    let ways = old_beside_own(&old_one, &own);
    let got = ways_not_as("donn\u{e9}es, luks-L2", &[ESCAPED_FSTAB], &ways);
    assert_eq!(got, none);
    // Nor does it take a line of its own that is read, and can be this
    // volume's: `/` is on it, whatever the other system called it.
    let second = format!("{} rd.luks.name={L1}=old", old[1]);
    for own in ["quiet", "cryptdevice=/dev/vda3:cryptroot"] {
        for old in old.iter().chain([&second]) {
            let ways = old_beside_own(old, own);
            assert_eq!(ways_not_as("cryptroot, luks-L2", &[], &ways), none);
        }
    }
    // The initramfs opens it by its line, whatever crypttab has.
    let tab = format!("old UUID={L1} none luks\n");
    let ways = old_beside_own(&old[0], hook);
    let got = ways_not_as("cryptroot, luks-L2", &[("etc/crypttab", &tab)], &ways);
    assert_eq!(got, none);
}

#[test]
fn limine_s_lines_name_only_the_volume_they_boot_from() {
    // limine.conf keeps the entries of other days and of other systems.
    // fstab has `/` by UUID here, so it doesn't say whose the name is.
    let none = Vec::<String>::new();
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n/dev/mapper/cryptroot /srv/vol auto defaults 0 2\n";
    let files = [("etc/fstab", fstab)];
    let old = format!("rd.luks.name={L2}=cryptroot root=/dev/mapper/cryptroot");
    let second = format!("{old} rd.luks.name={L1}=old");
    let hook = "cryptdevice=PARTUUID=part-1:cryptroot".to_string();
    let data = format!("rd.luks.name={L1}=cryptroot root=UUID=R1 rd.luks.name={L2}=data");
    for old in [&old, &second] {
        for own in [&hook, &data] {
            let ways = &old_beside_own(old, own)[3..5];
            assert_eq!(ways_not_as("cryptroot, luks-L2", &files, ways), none);
        }
        // (/etc/default/limine isn't limine.conf: it is the system's own.)
        let ways = &old_beside_own(old, &data)[5..6];
        assert_eq!(ways_not_as("cryptroot, data", &files, ways), none);
        let ways = &old_beside_own(old, "quiet")[3..];
        assert_eq!(ways_not_as("fstab_device_missing", &files, ways), none);
    }
}

#[test]
fn a_name_that_a_volume_has_goes_to_no_other_by_a_command_line() {
    // The data disk is a new one, and crypttab has it: an entry of the days
    // before has the name for the old disk, which is still here.  One that
    // boots stops the open, but for Limine's.
    let none = Vec::<String>::new();
    let map = "UUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let old = format!("{own} rd.luks.name={L2}=data");
    let tab = |uuid: &str| format!("data UUID={uuid} none luks\n");
    let (new, here, gone) = (tab(L3), tab(L2), tab("gone"));
    let fstab = format!(
        "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=D2 /srv/vol ext4 defaults 0 2\n{map}"
    );
    let files = [("etc/crypttab", new.as_str()), ("etc/fstab", &fstab)];
    let mut ways = old_beside_own(&old, &own);
    let boot: Vec<_> = ways.drain(1..3).collect();
    assert_eq!(ways_not_as("names_differ", &files, &boot), none);
    assert_eq!(ways_not_as("cryptroot, luks-L2, data", &files, &ways), none);
    // Limine's old entry has it for the volume `/` is on: by crypttab it is
    // the other's, or that of one that isn't here.
    let fstab = format!("UUID=R1 / ext4 defaults 0 1\n{map}");
    let old = format!("rd.luks.name={L1}=data root=/dev/mapper/data");
    let ways = &old_beside_own(&old, "quiet")[3..];
    for (tab, want) in [(here, "luks-L1, data"), (gone, "fstab_device_missing")] {
        let files = [("etc/crypttab", tab.as_str()), ("etc/fstab", &fstab)];
        assert_eq!(ways_not_as(want, &files, ways), none);
    }
    // There another line may have it, as before.
    let line = format!("GRUB_CMDLINE_LINUX=\"rd.luks.name={L2}=data\"\n");
    let tab = tab("gone");
    let files = [
        ("etc/crypttab", tab.as_str()),
        ("etc/fstab", &fstab),
        ("etc/default/grub", &line),
    ];
    assert_eq!(two_luks(&files, &[]), "luks-L1, data");
}

/// Whether GOT is the refusal of a name that two volumes here would have,
/// with each of WORDS in its text.
fn two_for_one_name(got: &Result<String, (String, String)>, words: &[&str]) -> bool {
    got.as_ref()
        .is_err_and(|(code, text)| code == "names_differ" && words.iter().all(|w| text.contains(w)))
}

#[test]
fn a_name_for_two_volumes_here_stops_the_open() {
    // The data disk is a new one, and the old one is still in.  crypttab has
    // the name for one of them, and a live line for the other, by its UUID:
    // the old one's files were opened as the machine's.
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let vols = [[L2, "/dev/vda2", "part-2"], [L3, "/dev/vdb3", "part-3"]];
    let mut wrong = Vec::new();
    for (tab, line) in [(vols[0], vols[1]), (vols[1], vols[0])] {
        for word in [
            format!("rd.luks.name={}=data", line[0]),
            format!("luks.name={}=data", line[0]),
            format!("cryptdevice=UUID={}:data", line[0]),
        ] {
            let own = format!("{own} {word}");
            let mut ways = old_beside_own("quiet", &own);
            ways.push([vec![("etc/kernel/cmdline", own.clone())], vec![]]);
            for (device, options) in [
                (format!("UUID={}", tab[0]), "luks"),
                (format!("PARTUUID={}", tab[2]), "luks,nofail"),
                (tab[1].to_string(), "luks,noauto"),
            ] {
                let text = format!("# {L3}\ndata {device} none {options}\n");
                let words = [tab[1], line[1], &word, &format!("data {device}")];
                for [root, esp] in &ways {
                    let mut files = vec![("etc/fstab", fstab), ("etc/crypttab", &text)];
                    files.extend(root.iter().map(|(p, t)| (*p, t.as_str())));
                    let esp: Vec<_> = esp.iter().map(|(p, t)| (*p, t.as_str())).collect();
                    let got = two_luks_with(&files, &esp, &[]);
                    if !two_for_one_name(&got, &words) {
                        wrong.push(format!("{text}{root:?}{esp:?}: {got:?}"));
                    }
                }
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    // It isn't where crypttab or the configuration calls that one otherwise,
    // or where the line is another system's.
    let old = format!("rd.luks.name={L2}=old");
    let grub = format!("GRUB_CMDLINE_LINUX=\"{old}\"\n");
    let new = format!("data UUID={L3} none luks\n");
    let both = format!("{new}old UUID={L2} none luks\n");
    let data = format!("{own} rd.luks.name={L2}=data");
    let other = format!("rd.luks.name={L2}=data root=UUID=other");
    let own = format!("GRUB_CMDLINE_LINUX=\"{own}\"\n");
    let fstab = format!("{fstab}UUID=D2 /srv/vol ext4 defaults 0 2\n");
    for (tab, grub, entry, want) in [
        (&both, "", &data, "cryptroot, old, data"),
        (&new, grub.as_str(), &data, "cryptroot, old, data"),
        (&new, &own, &other, "cryptroot, luks-L2, data"),
    ] {
        let files = [
            ("etc/fstab", fstab.as_str()),
            ("etc/crypttab", tab.as_str()),
            ("etc/default/grub", grub),
        ];
        let entry = format!("options {entry}\n");
        let esp = [("loader/entries/arch.conf", entry.as_str())];
        assert_eq!(two_luks(&files, &esp), want);
    }
    // The name of the volume that `/` is on is none for it: all of crypttab
    // is of the days when that was the root's.
    let tab = format!("cryptroot UUID={L3} none luks\ndata UUID={L2} none luks\n");
    let line = format!("rd.luks.name={L3}=data");
    let grub = format!("{own}GRUB_CMDLINE_LINUX_DEFAULT=\"{line}\"\n");
    let words = ["/dev/vda2", "/dev/vdb3", &line, &format!("data UUID={L2}")];
    for root in ["/dev/mapper/cryptroot", "UUID=R1"] {
        let fstab = fstab.replace("/dev/mapper/cryptroot", root);
        let files = [
            ("etc/fstab", fstab.as_str()),
            ("etc/crypttab", &tab),
            ("etc/default/grub", &grub),
        ];
        let got = two_luks_with(&files, &[], &[]);
        assert!(two_for_one_name(&got, &words), "{root}: {got:?}");
    }
}

#[test]
fn a_name_for_two_by_the_kernel_s_lines_stops_the_open() {
    // crypttab has no line for the data volume.  The configuration has the
    // name for one that is here, and an entry for the other.  Either may be
    // of other days: the file of a boot loader that isn't used any more, or
    // the entry of an old kernel.  (fstab mounts both by their UUIDs too, so
    // that none is left over.)
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\nUUID=D2 /srv/vol ext4 nofail 0 2\nUUID=D3 /mnt ext4 nofail 0 2\n";
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let [old, new] = [L2, L3].map(|l| format!("rd.luks.name={l}=data"));
    let words = ["/dev/vda2", "/dev/vdb3", &old, &new];
    let grub = |l: &str| ("etc/default/grub", format!("GRUB_CMDLINE_LINUX=\"{l}\"\n"));
    let entry = |l: &str| ("loader/entries/arch.conf", format!("options {l}\n"));
    let default = |l: &str| ("etc/default/limine", format!("KERNEL_CMDLINE=\"{l}\"\n"));
    let limine = |l: &str| ("limine.conf", format!("/Arch\n    cmdline: {l}\n"));
    let open = |conf: &(&str, String), tab: &str, entry: &(&str, String)| {
        let files = [
            ("etc/fstab", fstab),
            ("etc/crypttab", tab),
            (conf.0, &conf.1),
            ("mnt/.k", ""),
        ];
        two_luks_with(&files, &[(entry.0, &entry.1)], &[])
    };
    let mut wrong = Vec::new();
    for (conf, theirs) in [(&old, &new), (&new, &old)] {
        let [conf, theirs] = [conf, theirs].map(|w| format!("{own} {w}"));
        for (conf, entry) in [
            (grub(&conf), entry(&theirs)),
            (("etc/kernel/cmdline", conf.clone()), entry(&theirs)),
        ] {
            let got = open(&conf, "", &entry);
            if !two_for_one_name(&got, &words) {
                wrong.push(format!("{conf:?} {entry:?}: {got:?}"));
            }
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    // So it does where an old entry has it for the root's too, by its own
    // `root=`: that is sure only of the name that one has.
    let tab = format!("cryptroot UUID={L1} none luks\n");
    let auto = fstab.replace("/srv/data ext4", "/srv/data auto");
    let line = |l: &str| format!("options rd.luks.name={l}=data root=UUID=R1\n");
    let grub_old = grub(&old);
    let files = [
        ("etc/fstab", auto.as_str()),
        ("etc/crypttab", &tab),
        (grub_old.0, &grub_old.1),
        ("mnt/.k", ""),
    ];
    let text = line(L1) + &line(L3);
    let got = two_luks_with(&files, &[("loader/entries/arch.conf", &text)], &[]);
    assert!(two_for_one_name(&got, &words), "{got:?}");
    // And where the configuration calls that one otherwise, but the first of
    // the files, a comment, has it as the entry does; not an entry of another
    // system's.
    let [old, new] = [&old, &new].map(|w| format!("{own} {w}"));
    let note = format!("#GRUB_CMDLINE_LINUX=\"{old}\"\n");
    let conf = format!("{new} rd.luks.name={L2}=old");
    let files = [
        ("etc/fstab", fstab),
        ("etc/default/grub", &note),
        ("etc/kernel/cmdline", &conf),
        ("mnt/.k", ""),
    ];
    let other = old.replace("root=/dev/mapper/cryptroot", "root=UUID=other");
    for (path, text) in [entry(&old), limine(&old)] {
        let got = two_luks_with(&files, &[(path, &text)], &[]);
        assert!(two_for_one_name(&got, &words), "{path}: {got:?}");
    }
    for (path, text) in [entry(&other), limine(&other)] {
        let got = two_luks_with(&files, &[(path, &text)], &[]);
        assert_eq!(got, Ok("cryptroot, old, data".into()), "{path}");
    }
    // What the configuration has for another `/` calls it nothing.
    let theirs = format!("root=UUID=other rd.luks.name={L2}=old");
    let (grub_new, entry_old) = (grub(&new), entry(&old));
    let files = [
        ("etc/fstab", fstab),
        (grub_new.0, &grub_new.1),
        ("etc/kernel/cmdline", &theirs),
        ("mnt/.k", ""),
    ];
    let got = two_luks_with(&files, &[(entry_old.0, &entry_old.1)], &[]);
    assert!(two_for_one_name(&got, &words), "{got:?}");
    // Not where the entry is another system's, where the configuration calls
    // that one otherwise, or where fstab doesn't mount the name; limine.conf
    // has old entries at all times, which are nothing to crypttab, or to what
    // it isn't made of.
    let tab = format!("data UUID={L3} none luks\n");
    for (conf, tab, entry, want) in [
        (grub(&new), "", entry(&other), "luks-L2"),
        (default(&new), "", limine(&other), "luks-L2"),
        (
            grub(&format!("{new} rd.luks.name={L2}=old")),
            "",
            entry(&old),
            "old",
        ),
        (grub(&new), "", limine(&old), "luks-L2"),
        (default(&new), &tab, limine(&old), "luks-L2"),
    ] {
        let want = Ok(format!("cryptroot, {want}, data"));
        assert_eq!(open(&conf, tab, &entry), want, "{conf:?}{tab}{entry:?}");
    }
    let fstab = fstab.replace("/dev/mapper/data", "UUID=D3");
    let (conf, entry) = (grub(&new), entry(&old));
    let files = [
        ("etc/fstab", fstab.as_str()),
        (conf.0, &conf.1),
        ("mnt/.k", ""),
    ];
    let got = two_luks(&files, &[(entry.0, &entry.1)]);
    assert_eq!(got, "cryptroot, luks-L2, data");
}

#[test]
fn a_file_of_limine_s_that_is_left_over_gives_no_name() {
    // The system has another boot loader now, and its data are on another
    // volume.  /etc/default/limine isn't read at boot: it has the old one,
    // which was opened as the machine's.
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\nUUID=D2 /srv/vol ext4 nofail 0 2\nUUID=D3 /mnt ext4 nofail 0 2\n";
    let own = format!("rd.luks.name={L1}=cryptroot root=UUID=R1");
    let line = |l: &str, name: &str| format!("rd.luks.name={l}={name}");
    let [old, new, gone] = [L2, L3, "gone"].map(|l| line(l, "data"));
    let open = |conf: &str, tab: &str, grub: &str, entry: &str, limine: &str| {
        let [conf, entry, limine] = [conf, entry, limine].map(|l| format!("{own} {l}"));
        let conf = format!("KERNEL_CMDLINE[default]=\"{conf}\"\n");
        let entry = format!("options {entry}\n");
        let limine = format!("/Arch\n    cmdline: {limine}\n");
        let files = [
            ("etc/fstab", fstab),
            ("etc/default/limine", &conf),
            ("etc/crypttab", tab),
            ("etc/default/grub", grub),
            ("mnt/.k", ""),
        ];
        let esp = [
            ("loader/entries/arch.conf", entry.as_str()),
            ("limine.conf", &limine),
        ];
        two_luks_with(&files, &esp, &[])
    };
    let right = Ok("cryptroot, luks-L2, data".to_string());
    assert_eq!(open(&old, "", "", &new, "quiet"), right);
    // Or it calls the new one otherwise; an old entry may, beside one that has
    // the same.
    let both = format!("{} {}", line(L2, "old"), line(L3, "was"));
    let named = Ok("cryptroot, old, data".to_string());
    assert_eq!(open(&both, "", "", &new, "quiet"), named);
    let both = format!("{} {new}", line(L2, "old"));
    let was = line(L3, "was");
    assert_eq!(open(&both, "", "", &was, &both), named);
    // The new one isn't here: the old one isn't it.
    let tab = "data PARTUUID=part-9 none luks\n";
    let note = format!("#GRUB_CMDLINE_LINUX=\"{gone}\"\n");
    for (tab, grub, entry) in [("", "", gone.as_str()), (tab, "", ""), ("", &note, "")] {
        let got = open(&old, tab, grub, entry, "quiet");
        assert_eq!(got.unwrap_err().0, "fstab_device_missing", "{tab}{grub}");
    }
    // Nor is it, where only limine.conf has the new one.
    let got = open(&old, "", "", "quiet", &new);
    assert_eq!(got.unwrap_err().0, "fstab_device_missing");
    // Where nothing is against it, it is the configuration; and where an
    // entry has it as well, or the rest of the configuration another, either
    // may be the old one.
    assert_eq!(open(&new, "", "", "", "quiet"), right);
    let grub = format!("GRUB_CMDLINE_LINUX=\"{old}\"\n");
    for (conf, grub, entry, limine) in [
        (&old, "", new.as_str(), old.as_str()),
        (&new, &grub, "quiet", &new),
        (&new, &grub, "quiet", "quiet"),
    ] {
        let got = open(conf, "", grub, entry, limine);
        assert!(
            two_for_one_name(&got, &["/dev/vda2", "/dev/vdb3", &old, &new]),
            "{got:?}"
        );
    }
}

#[test]
fn a_file_of_the_days_of_another_root_gives_no_name() {
    // `/` was on L2, which has the data now, and L3 had them.  A file still
    // says so: L3's were mounted at /srv/data.
    let now = format!("rd.luks.name={L1}=cryptroot rd.luks.name={L2}=data");
    let then = format!("rd.luks.name={L2}=cryptroot rd.luks.name={L3}=data");
    let tab = format!("cryptroot UUID={L2} none luks\ndata UUID={L3} none luks\n");
    let open = |slash: &str, tab: &str, grub: &str, entry: &str, limine: &str| {
        let fstab = format!(
            "{slash} / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\nUUID=D3 /mnt ext4 nofail 0 2\n"
        );
        let grub = format!("GRUB_CMDLINE_LINUX=\"{grub}\"\n");
        let entry = format!("options {entry} root=UUID=R1\n");
        let limine = format!("/Arch\n    cmdline: {limine} root=UUID=R1\n");
        let files = [
            ("etc/fstab", fstab.as_str()),
            ("etc/crypttab", tab),
            ("etc/default/grub", &grub),
            ("mnt/.k", ""),
        ];
        let esp = [
            ("loader/entries/arch.conf", entry.as_str()),
            ("limine.conf", &limine),
        ];
        two_luks_with(&files, &esp, &[])
    };
    let mut wrong = Vec::new();
    let [by_uuid, by_name] = ["UUID=R1", "/dev/mapper/cryptroot"];
    for (slash, tab, grub, entry, limine) in [
        (by_uuid, tab.as_str(), "", now.as_str(), ""),
        (by_name, &tab, "", &now, ""),
        (by_name, &tab, "", "", &now),
        (by_uuid, "", &then, &now, ""),
    ] {
        let got = open(slash, tab, grub, entry, limine);
        if !two_for_one_name(&got, &["/dev/vda2", "/dev/vdb3"]) {
            wrong.push(format!("{tab}{grub}{entry}{limine}: {got:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
    let own = format!("rd.luks.name={L1}=cryptroot");
    for (tab, entry, limine) in [
        ("", &own, ""),
        ("data /dev/vdc9 none luks\n", &own, ""),
        ("", &own, &now),
    ] {
        let got = open(by_uuid, tab, &then, entry, limine);
        assert_eq!(got.unwrap_err().0, "fstab_device_missing", "{tab}{limine}");
    }
    // (Where that other volume isn't here, the rest may be of today.)
    let moved = format!("rd.luks.name=gone=cryptroot rd.luks.name={L2}=data");
    let got = open(by_uuid, "", &moved, &own, "");
    assert_eq!(got, Ok("cryptroot, data".into()));
    // (And a line for another `/` names no volume here.)
    let theirs = format!("rd.luks.name={L2}=data root=UUID=other");
    let got = open(by_uuid, "", &theirs, &own, "");
    assert_eq!(got.unwrap_err().0, "fstab_device_missing");
    // Or the root's own volume had the data, and what has them now isn't here.
    for root in ["/dev/mapper/cryptroot", "UUID=D2", "UUID=other"] {
        let was = format!("rd.luks.name={L1}=data rd.luks.name=gone=old root={root}");
        for data in ["gone", L2] {
            let now = format!("{own} rd.luks.name={data}=data");
            let got = open(by_uuid, "", &was, &now, "");
            let code = got.as_ref().map_err(|e| e.0.as_str());
            let want = if data == L2 {
                "names_differ"
            } else {
                "fstab_device_missing"
            };
            assert_eq!(code, Err(want), "{was}: {got:?}");
        }
    }
}

#[test]
fn a_tag_of_two_volumes_here_stops_the_open() {
    // crypttab has the data volume by a tag that the old one has too: the
    // one that was found first was opened as the machine's.
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let line = format!("GRUB_CMDLINE_LINUX=\"rd.luks.name={L3}=data\"\n");
    let quiet = format!("# {L3}\n");
    for device in [
        "PARTLABEL=crypt",
        "LABEL=data",
        "/dev/disk/by-partlabel/crypt",
    ] {
        let tab = format!("data {device} none luks\n");
        for grub in [&line, &quiet] {
            let files = [
                ("etc/fstab", fstab),
                ("etc/crypttab", &tab),
                ("etc/default/grub", grub),
            ];
            let got = two_luks_with(&files, &[], &[]);
            let words = ["/dev/vda2", "/dev/vdb3", &format!("data {device}")];
            assert!(two_for_one_name(&got, &words), "{tab}{grub}{got:?}");
        }
    }
    // The volume that `/` is on has the name, by fstab or by a line with its
    // UUID, whichever has the tag too; by nothing else.
    let tab = ("etc/crypttab", "cryptroot PARTLABEL=crypt none luks\n");
    assert_eq!(two_luks(&[tab], &[]), "cryptroot, luks-L2");
    let entry = format!("options rd.luks.name={L1}=cryptroot root=UUID=R1\n");
    let esp = [("loader/entries/arch.conf", entry.as_str())];
    assert_eq!(two_luks(&[tab, BY_UUID_FSTAB], &esp), "cryptroot, luks-L2");
    let got = two_luks_with(&[tab, BY_UUID_FSTAB], &[], &[]);
    let words = ["/dev/vda2", "/dev/vdb2", "cryptroot PARTLABEL=crypt"];
    assert!(two_for_one_name(&got, &words), "{got:?}");
}

#[test]
fn a_name_that_may_be_the_root_s_stops_the_open_too() {
    // crypttab has a name for another volume here, and has it for this one by
    // /dev/vdb2 too, or it is this one's `luks-UUID`: nothing says whose.
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n";
    let old = format!("cryptroot UUID={L2} none luks\n");
    let own = "cryptroot /dev/vdb2 none luks\n";
    let tag = format!("luks-{L1} PARTUUID=part-2 none luks\n");
    let (tab, back) = (format!("{old}{own}"), format!("{own}{old}"));
    let bare = format!("GRUB_CMDLINE_LINUX=\"rd.luks.uuid={L1}\"\n");
    let open = |fstab: &str, tab: &str, grub: &str| {
        let files = [
            ("etc/fstab", fstab),
            ("etc/crypttab", tab),
            ("etc/default/grub", grub),
        ];
        two_luks_with(&files, &[], &[])
    };
    let by_tab = "/dev/vdb2 in crypttab (cryptroot /dev/vdb2)";
    let theirs = format!("/dev/vda2 in crypttab (cryptroot UUID={L2})");
    for (tab, grub) in [(&tab, ""), (&back, ""), (&tab, &bare)] {
        let got = open(fstab, tab, grub);
        assert!(
            two_for_one_name(&got, &[&theirs, by_tab]),
            "{tab}{grub}{got:?}"
        );
    }
    let got = open(fstab, &tag, "");
    let theirs = format!("/dev/vda2 in crypttab (luks-{L1} PARTUUID=part-2)");
    assert!(
        two_for_one_name(&got, &[&theirs, "/dev/vdb2 by its UUID"]),
        "{got:?}"
    );
    // Not where crypttab's last line for that one has another name;
    let last = format!("{tag}old UUID={L2} none luks\n");
    assert_eq!(open(fstab, &last, ""), Ok("luks-L1, old".into()));
    // where a line gives the root's a name, or opens it without one; or where
    // fstab mounts the other's.
    let slash = fstab.replace("UUID=R1", "/dev/mapper/cryptroot");
    let data = fstab.replace("UUID=D2", "/dev/mapper/cryptroot");
    let grub = format!("GRUB_CMDLINE_LINUX=\"rd.luks.name={L1}=old\"\n");
    for (fstab, tab, grub, want) in [
        (slash.as_str(), &tab, "", "cryptroot, luks-L2"),
        (fstab, &tab, &grub, "old, cryptroot"),
        (fstab, &tag, &bare, "luks-L1, luks-L2"),
        (&data, &tab, "", "luks-L1, cryptroot"),
    ] {
        assert_eq!(open(fstab, tab, grub), Ok(want.to_string()));
    }
}

#[test]
fn the_boot_entries_name_a_volume_that_crypttab_lacks() {
    // Though it has the one that `/` is on.
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let tab = format!("cryptroot UUID={L1} none luks\n");
    let files = [("etc/fstab", fstab), ("etc/crypttab", &tab)];
    let entry = format!("options root=/dev/mapper/cryptroot rd.luks.name={L2}=data\n");
    let esp = [("loader/entries/arch.conf", entry.as_str())];
    assert_eq!(two_luks(&files, &esp), "cryptroot, data");
}

#[test]
fn with_an_old_disk_here_a_name_in_doubt_goes_to_no_volume() {
    // The system was moved to a new disk, and the old one is in too: a line
    // of its days has the name of the root's volume for L2.  Such a line may
    // have the data volume's for the old one, which may be L4.
    let map = "UUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/vol ext4 defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let fstab =
        format!("/dev/mapper/cryptroot / ext4 defaults 0 1\n{map}UUID=D4 /mnt ext4 nofail 0 2\n");
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let old = format!("rd.luks.name={L2}=cryptroot root=/dev/mapper/cryptroot");
    let conf = |l: &str| format!("GRUB_CMDLINE_LINUX=\"{l}\"\n");
    let open = |tab: &str, grub: &str, lines: &[&str]| {
        let files = [
            ("etc/fstab", fstab.as_str()),
            ("etc/crypttab", tab),
            ("etc/default/grub", grub),
            ("mnt/.k", ""),
        ];
        let entries: Vec<String> = lines.iter().map(|l| format!("options {l}\n")).collect();
        let names = ["loader/entries/a.conf", "loader/entries/b.conf"];
        let esp = names.into_iter().zip(entries.iter().map(String::as_str));
        two_luks(&files, &esp.collect::<Vec<_>>())
    };
    let (sure, missing) = ("cryptroot, luks-L2, data, luks-L4", "fstab_device_missing");
    let (own_conf, tab) = (conf(&own), format!("data UUID={L3} none luks\n"));
    let want = "cryptroot, luks-L2, data";
    // By the kernel's name, which another may have had.
    let number = format!("# {L3}\ndata /dev/vdb3 none luks\n");
    assert_eq!(open(&number, &own_conf, &[]), want);
    assert_eq!(open(&number, &own_conf, &[&old]), missing);
    // (Where no file has the root's volume, that was called by its UUID, and
    // the line for L2 stood against nothing.)
    assert_eq!(open(&number, "", &[&old]), want);
    // crypttab has the name for one that isn't here as well.
    let again = format!("{tab}data UUID=gone none luks\n");
    assert_eq!(open(&again, &own_conf, &[]), want);
    assert_eq!(open(&again, &own_conf, &[&old]), missing);
    // The configuration has the name for a volume that isn't here, or an
    // entry that boots the system does: that is read though crypttab has all
    // the volumes, as it has the root's name twice.
    let gone = format!("{own} rd.luks.name=gone=data");
    let both = format!("# {L4}\n{tab}");
    assert_eq!(open(&both, &conf(&gone), &[]), sure);
    assert_eq!(open(&both, &conf(&gone), &[&old]), missing);
    let twice = format!("cryptroot UUID={L1} none luks\ncryptroot UUID={L2} none luks\n{tab}");
    assert_eq!(open(&twice, "", &[&own]), want);
    assert_eq!(open(&twice, "", &[&gone]), missing);
    // It is crypttab that has the root's name for L2, and nothing says what
    // L4 is called.
    let stale = format!("cryptroot UUID={L2} none luks\n{both}");
    assert_eq!(open(&both, &own_conf, &[&old]), sure);
    assert_eq!(open(&stale, &own_conf, &[]), missing);
    let stale = stale.replace(L4, "");
    assert_eq!(open(&stale, &own_conf, &[]), want);
    // Another system's line has the name for L4, and there is no
    // configuration, but an entry at most.
    let right = format!("cryptroot UUID={L1} none luks\n{tab}");
    let other = format!("{old} rd.luks.name={L4}=data");
    assert_eq!(open(&right, &own_conf, &[&other]), sure);
    for lines in [&[other.as_str()][..], &[&own, &other]] {
        assert_eq!(open(&right, "", lines), missing);
    }
    // Entries that agree are not against crypttab's line for a disk that is
    // gone: they may be as old.
    let new = format!("{own} rd.luks.name={L3}=data");
    let gone = "data UUID=gone none luks\n";
    assert_eq!(open(gone, "", &[&new]), want);
    assert_eq!(open(gone, "", &[&new, &old]), missing);
    assert_eq!(open("", "", &[&new, &old]), want);
    // Nor against a comment's; and no more is crypttab.
    let note = "#GRUB_CMDLINE_LINUX=\"rd.luks.name=gone=data\"\n";
    for (tab, line) in [("", &new), (&tab, &own)] {
        assert_eq!(open(tab, note, &[line]), want);
        assert_eq!(open(tab, note, &[line, &old]), missing);
    }
}

#[test]
fn a_name_is_in_doubt_where_fstab_has_a_volume_by_another_than_the_first() {
    // By a comment, the first line there is, the root's volume is `enc`.
    // If fstab waits for it as cryptroot at /var too, not all the files are
    // of the same days.
    let map = "UUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/vol ext4 defaults 0 2\nUUID=D4 /mnt ext4 nofail 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let enc = format!("# rd.luks.name={L1}=enc\n");
    let conf = |l: &str| format!("{enc}GRUB_CMDLINE_LINUX=\"{l}\"\n");
    let var = "/dev/mapper/cryptroot /var ext4 defaults 0 2\n";
    let open = |var: &str, tab: &str, grub: &str, lines: &[&str]| {
        let fstab = format!("/dev/mapper/cryptroot / ext4 defaults 0 1\n{map}{var}");
        let files = [
            ("etc/fstab", fstab.as_str()),
            ("etc/crypttab", tab),
            ("etc/default/grub", grub),
            ("mnt/.k", ""),
            ("var/.k", ""),
        ];
        let entries: Vec<String> = lines.iter().map(|l| format!("options {l}\n")).collect();
        let names = ["loader/entries/a.conf", "loader/entries/b.conf"];
        let esp = names.into_iter().zip(entries.iter().map(String::as_str));
        two_luks(&files, &esp.collect::<Vec<_>>())
    };
    let (own_conf, tab) = (conf(&own), format!("data UUID={L3} none luks\n"));
    let number = format!("# {L3} {L4}\ndata /dev/vdb3 none luks\n");
    let gone = conf(&format!("{own} rd.luks.name=gone=data"));
    let two = format!("{enc}# rd.luks.name={L4}=old\n# rd.luks.name={L4}=data\n");
    let new = format!("{own} rd.luks.name={L3}=data");
    let cases: [(&str, &str, &[&str]); 4] = [
        (&number, &own_conf, &[]),
        (&tab, &gone, &[]),
        (&tab, &two, &[&own]),
        // An entry has the name, and a later one doesn't.
        ("", &enc, &[&new, &own]),
    ];
    for (tab, grub, lines) in cases {
        for var in ["", &var.replace("defaults", "nofail")] {
            let got = open(var, tab, grub, lines);
            let ok = got.starts_with("cryptroot, luks-L2, data");
            assert!(ok, "{var}{tab}{grub}{lines:?}: {got}");
        }
        let got = open(var, tab, grub, lines);
        assert_eq!(got, "fstab_device_missing", "{tab}{grub}{lines:?}");
    }
    // Not where every entry has it.
    let got = open(var, "", &enc, &[&new, &new]);
    assert_eq!(got, "cryptroot, luks-L2, data");
    // Or fstab has another type for the name that a comment gives L2, which
    // has an ext4.
    let old = format!("{own_conf}# rd.luks.name={L2}=old\n");
    let mnt = |fstype: &str| format!("/dev/mapper/old /var {fstype} nofail 0 2\n");
    let got = open(&mnt("ext4"), &number, &old, &[]);
    assert_eq!(got, "cryptroot, luks-L2, data, luks-L4");
    let got = open(&mnt("auto"), &number, &old, &[]);
    assert_eq!(got, "cryptroot, luks-L2, data, luks-L4");
    let got = open(&mnt("xfs"), &number, &old, &[]);
    assert_eq!(got, "fstab_device_missing");
}

#[test]
fn a_name_that_the_second_reading_takes_back_stops_the_open() {
    // grub.cfg is on an encrypted /boot, which is open by its name the second
    // time only.  A line in it has the root's name for L4: then `data`, by
    // the kernel's name, is in doubt, and L3 was open as that already.
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/old /boot ext4 defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\nUUID=D4 /mnt ext4 nofail 0 2\n";
    let tab = format!("# {L3} {L4}\nold UUID={L2} none luks\ndata /dev/vdb3 none luks\n");
    let files = [
        ("etc/fstab", fstab),
        ("etc/crypttab", &tab),
        ("boot/.k", ""),
        ("mnt/.k", ""),
    ];
    let open = |line: &str| {
        let menu = format!("\tlinux /vmlinuz {line} root=/dev/mapper/cryptroot\n");
        two_luks_with(&files, &[], &[("grub/grub.cfg", &menu)])
    };
    let want = Ok("cryptroot, old, data, luks-L4".into());
    assert_eq!(open("quiet"), want);
    // (That L4 is `luks-UUID` is nothing new.)
    assert_eq!(open(&format!("rd.luks.name={L4}=luks-{L4}")), want);
    let got = open(&format!("rd.luks.name={L4}=cryptroot"));
    assert_eq!(got.unwrap_err().0, "names_differ");
}

#[test]
fn a_name_that_fstab_mounts_as_another_type_is_not_the_root_s() {
    // An old entry calls the root's volume as crypttab does another one, and
    // fstab mounts that: its line was passed over, as for the root's own
    // device.  Neither has the name.
    let tab = format!("old UUID={L2} none luks\n");
    let entry = format!("options rd.luks.name={L1}=old root=UUID=R1\n");
    let open = |slash: &str, fstype: &str, entry: &str| {
        let fstab = format!(
            "UUID=R1 / {slash} defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n/dev/mapper/old /srv/vol {fstype} defaults 0 2\n"
        );
        let files = [("etc/fstab", fstab.as_str()), ("etc/crypttab", &tab)];
        two_luks(&files, &[("loader/entries/arch.conf", entry)])
    };
    for (slash, other) in [
        ("ext4", "xfs"),
        ("ext4", "ext4"),
        ("ext4", "btrfs"),
        ("auto", "xfs"),
    ] {
        assert_eq!(open(slash, other, &entry), "fstab_device_missing");
    }
    // It may be the root's, as a subvolume of the same btrfs is.
    assert_eq!(open("ext4", "auto", &entry), "old, luks-L2");
    // But that takes more than a comment.
    let comment = format!("#{entry}");
    assert_eq!(open("ext4", "auto", &comment), "fstab_device_missing");
}

#[test]
fn a_data_volume_s_name_that_the_root_s_has_too_stops_the_open() {
    // The volume that `/` is on was the data volume before, and another is
    // that now: crypttab, or a line of the kernel's, still has the name for
    // it.  Its files were mounted at /srv/data, where fstab doesn't say that
    // they are of another type.
    let open = |name: &str, fstype: &str, tab: &str, grub: &str, entry: &str| {
        let fstab = format!(
            "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/{name} /srv/data {fstype} defaults 0 2\nUUID=D2 /srv/vol ext4 nofail 0 2\n"
        );
        let grub = format!("GRUB_CMDLINE_LINUX=\"{grub}\"\n");
        let entry = format!("options {entry}\n");
        let files = [
            ("etc/fstab", fstab.as_str()),
            ("etc/crypttab", tab),
            ("etc/default/grub", &grub),
        ];
        two_luks_with(&files, &[("loader/entries/arch.conf", &entry)], &[])
    };
    let code = |got: Result<String, (String, String)>| got.map_err(|e| e.0);
    let missing = Err("fstab_device_missing".to_string());
    let data = format!("rd.luks.name={L2}=data");
    let was = format!("rd.luks.name={L1}=data");
    let both = format!("rd.luks.name={L1}=cryptroot {data}");
    let hook = "cryptdevice=PARTUUID=part-1:data";
    let quiet = "root=UUID=R1";
    for fstype in ["ext4", "auto"] {
        let open = |tab: &str, grub: &str, entry: &str| {
            let got = open("data", fstype, tab, grub, entry);
            (
                two_for_one_name(&got, &["/dev/vda2", "/dev/vdb2", &data]),
                got,
            )
        };
        for device in [&format!("UUID={L1}"), "PARTUUID=part-1"] {
            let line = format!("data {device}");
            for (grub, entry) in [(&data, quiet), (&both, quiet), (&"quiet".into(), &both)] {
                let (two, got) = open(&format!("{line} none luks\n"), grub, entry);
                let text = got.as_ref().unwrap_err();
                assert!(two && text.1.contains(&line), "{line} {grub}: {got:?}");
            }
        }
        let (two, got) = open("", &was, &both);
        assert!(two && got.as_ref().unwrap_err().1.contains(&was), "{got:?}");
        // By a kernel's name it may be another's; but the data volume may be
        // what that is here, unless the other can't be mounted there.
        let (_, got) = open("data /dev/vdb2 none luks\n", &both, quiet);
        assert_eq!(code(got), missing);
        let (_, got) = open("data /dev/vda2 none luks\n", &was, quiet);
        if fstype == "ext4" {
            assert_eq!(code(got), missing);
        } else {
            let text = got.as_ref().unwrap_err();
            let line = "/dev/vda2 in crypttab (data /dev/vda2)";
            assert!(text.0 == "names_differ" && text.1.contains(line), "{got:?}");
        }
        // crypttab's last line for a volume counts: it is no name for two.
        let last = format!("data UUID={L1} none luks\ncryptroot UUID={L1} none luks\n");
        let (_, got) = open(&last, &data, quiet);
        assert_eq!(code(got), missing);
        // Where the configuration has both, or crypttab the data volume, an
        // old entry that has it for the root's is nothing.
        let old = format!("{quiet} {was}\noptions {quiet} {both}");
        let last = format!("{quiet} {both}\noptions {quiet} {was}");
        let tab = format!("data UUID={L2} none luks\n");
        for (tab, grub, entries) in [
            ("", both.as_str(), &old),
            (&tab, &both, &old),
            (&tab, "quiet", &last),
        ] {
            let (_, got) = open(tab, grub, entries);
            assert_eq!(code(got), Ok("cryptroot, data".into()), "{tab}{grub}");
        }
        // By another tag, which says nothing of the data volume.
        let (two, got) = open("", hook, &both);
        if fstype == "ext4" {
            assert_eq!(code(got), Ok("cryptroot, data".into()));
        } else {
            let text = got.as_ref().unwrap_err();
            assert!(
                two && text.1.contains("/dev/vdb2, which / is on"),
                "{got:?}"
            );
        }
    }
    // So it does where a line of limine.conf's alone has the data volume's.
    let grub = format!("GRUB_CMDLINE_LINUX=\"rd.luks.name={L1}=cryptroot\"\n");
    let files = [
        (
            "etc/fstab",
            "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\nUUID=D2 /srv/vol ext4 nofail 0 2\n",
        ),
        ("etc/crypttab", "data PARTUUID=part-1 none luks\n"),
        ("etc/default/grub", &grub),
    ];
    let text = format!("/Arch\n    cmdline: {both} {quiet}\n");
    let got = two_luks_with(&files, &[("limine.conf", &text)], &[]);
    let words = ["/dev/vda2", "/dev/vdb2 in crypttab", &data];
    assert!(two_for_one_name(&got, &words), "{got:?}");
    // A volume's `luks-UUID` is its own, if fstab has another type for it.
    let own = format!("luks-{L2}");
    let tab = format!("{own} PARTUUID=part-1 none luks\n");
    assert_eq!(code(open(&own, "ext4", &tab, "quiet", quiet)), missing);
    let hook = format!("cryptdevice=PARTUUID=part-1:{own}");
    let got = open(&own, "ext4", "", &hook, quiet);
    assert_eq!(code(got), Ok("luks-L1, luks-L2".into()));
}

#[test]
fn a_line_with_its_root_names_the_root_s_volume_for_sure() {
    // The system was copied to this disk, and /etc/default/grub still has the
    // volume of the old one, which is in too, without a root=.
    let line = format!("GRUB_CMDLINE_LINUX=\"rd.luks.name={L2}=cryptroot\"\n");
    let tab = format!("cryptroot UUID={L1} none luks\n");
    let old_tab = format!("cryptroot UUID={L2} none luks\n");
    let open = |fstab, tab: &str, grub: &str, entry: &str| {
        let files = [fstab, ("etc/crypttab", tab), ("etc/default/grub", grub)];
        let entry = format!("options {entry}\n");
        two_luks(&files, &[("loader/entries/arch.conf", &entry)])
    };
    let right = "cryptroot, luks-L2";
    for word in [
        format!("rd.luks.name={L1}=cryptroot"),
        "cryptdevice=PARTUUID=part-1:cryptroot".into(),
    ] {
        for root in ["UUID=R1", "/dev/mapper/cryptroot"] {
            let entry = format!("{word} root={root}");
            for tab in ["", &tab] {
                assert_eq!(
                    open(BY_UUID_FSTAB, tab, &line, &entry),
                    right,
                    "{tab}{entry}"
                );
            }
            assert_eq!(open(BY_UUID_FSTAB, &old_tab, "", &entry), right, "{entry}");
        }
    }
    // Nor is another system's line with that name for its own `/` anything
    // to this one.
    let quiet = "root=UUID=R1";
    let its = line.replace("cryptroot", "cryptroot root=/dev/mapper/cryptroot");
    assert_eq!(open(BY_UUID_FSTAB, &tab, &its, quiet), right);
    // Without such a line the name may be a data volume's: but for that of
    // `/` in fstab.
    assert_eq!(open(BY_UUID_FSTAB, &tab, &line, quiet), "names_differ");
    let own = line.replace(L2, L1);
    assert_eq!(open(BY_UUID_FSTAB, &old_tab, &own, quiet), "names_differ");
    let by_name = BY_UUID_FSTAB.1.replace("UUID=R1", "/dev/mapper/cryptroot");
    let by_name = ("etc/fstab", by_name.as_str());
    assert_eq!(open(by_name, &tab, &line, quiet), right);
    assert_eq!(open(by_name, &old_tab, &own, quiet), right);
}

#[test]
fn a_volume_that_crypttab_has_twice_has_the_name_by_its_tag() {
    // The kernel's name was another's there: the volume was opened as that
    // one, and its files were taken for the other's.
    let tab = format!("old UUID={L2} none luks\ndata /dev/vda2 none luks\n");
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let old = "/dev/mapper/old /srv/vol ext4 nofail 0 2\n";
    let with = format!("{fstab}{old}");
    let open = |fstab: &str| two_luks(&[("etc/fstab", fstab), ("etc/crypttab", &tab)], &[]);
    assert_eq!(open(&with), "fstab_device_missing");
    // Where fstab hasn't the first, that is of other days; so it is, if that
    // is the name of the root's volume.
    assert_eq!(open(fstab), "cryptroot, data");
    let tab = tab.replace("old", "cryptroot");
    let files = [("etc/fstab", fstab), ("etc/crypttab", &tab)];
    assert_eq!(two_luks(&files, &[]), "cryptroot, data");
    // The last line for a volume counts: it is no name for two.
    let both =
        format!("data UUID={L2} none luks\nold UUID={L2} none luks\ndata UUID={L3} none luks\n");
    let map = format!("{fstab}UUID=D2 /srv/vol ext4 defaults 0 2\n");
    let files = [("etc/fstab", map.as_str()), ("etc/crypttab", &both)];
    assert_eq!(two_luks(&files, &[]), "cryptroot, old, data");
}

#[test]
fn crypttab_keeps_a_name_only_where_it_is_sure() {
    // The machine's own line has its volume's UUID.  crypttab has the volume
    // as /dev/vda2, which it is there, with the disks found in another
    // order; or it has the one the system was copied from.  /srv/vol was
    // read off the other disk.
    let none = Vec::<String>::new();
    let map = "UUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n/dev/mapper/cryptroot /srv/vol auto defaults 0 2\n";
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let ways = old_beside_own("quiet", &own);
    let line = |device: &str| format!("cryptroot {device} none luks\n");
    let (path, copied) = (line("/dev/vda2"), line(&format!("UUID={L2}")));
    let (by_uuid, by_name) = ("UUID=R1", "/dev/mapper/cryptroot");
    for (tab, root, ways) in [
        (&path, by_uuid, &ways[..3]),
        (&path, by_name, &ways[..]),
        (&copied, by_uuid, &ways[..3]),
        (&copied, by_name, &ways[..]),
    ] {
        let fstab = format!("{root} / ext4 defaults 0 1\n{map}");
        let files = [("etc/fstab", fstab.as_str()), ("etc/crypttab", tab)];
        assert_eq!(ways_not_as("cryptroot, luks-L2", &files, ways), none);
    }
    // Of two other volumes, neither has the name: /dev/vdb3 may be another's.
    let tab = format!("# {L3}\ndata /dev/vdb3 none luks\n");
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/vol ext4 defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let files = [("etc/crypttab", tab.as_str()), ("etc/fstab", fstab)];
    let ways = old_beside_own("quiet", &format!("{own} rd.luks.name={L2}=data"));
    let got = ways_not_as("names_differ", &files, &ways[..3]);
    assert_eq!(got, none);
}

#[test]
fn crypttab_gives_the_name_of_the_root_s_volume_to_no_other() {
    // The system was copied to this disk, and crypttab still has the volume
    // of the old one; or it has this one as /dev/vda2, which is the other
    // disk here.  The machine's own line has it by another tag: /srv/vol was
    // read off the other disk.
    let none = Vec::<String>::new();
    let map = "UUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n/dev/mapper/cryptroot /srv/vol auto defaults 0 2\n";
    let hook = "cryptdevice=PARTUUID=part-1:cryptroot root=/dev/mapper/cryptroot";
    let mut ways = old_beside_own("quiet", hook);
    // In the configuration, by a path too.
    let path = old_beside_own("quiet", &hook.replace("PARTUUID=part-1", "/dev/vda2"));
    ways.extend([0, 5].map(|i| path[i].clone()));
    let unread = &old_beside_own("quiet", "quiet")[..1];
    for device in [&format!("UUID={L2}"), "PARTUUID=part-2", "/dev/vda2"] {
        let tab = format!("cryptroot {device} none luks\n");
        for root in ["/dev/mapper/cryptroot", "UUID=R1"] {
            let fstab = format!("{root} / ext4 defaults 0 1\n{map}");
            let files = [("etc/fstab", fstab.as_str()), ("etc/crypttab", &tab)];
            let got = ways_not_as("cryptroot, luks-L2", &files, &ways);
            assert_eq!(got, none, "{tab}{root}");
        }
        // fstab's name for `/` is its own, though no line of its is read.
        let files = [("etc/crypttab", tab.as_str())];
        assert_eq!(ways_not_as("cryptroot, luks-L2", &files, unread), none);
    }
    let tab = format!("donn\u{e9}es UUID={L2} none luks\n");
    let files = [("etc/crypttab", tab.as_str()), ESCAPED_FSTAB];
    assert_eq!(two_luks(&files, &[]), r"donn\xc3\xa9es, luks-L2");
    // Nor does another get what an old entry calls it, as before, unless
    // crypttab has a name for both.
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let old = format!("\tlinux /vmlinuz rd.luks.name={L1}=data root=/dev/mapper/data\n");
    let data = "data PARTUUID=part-2 none luks\n";
    let both = format!("cryptroot UUID={L1} none luks\n{data}");
    for (tab, want) in [(data, "fstab_device_missing"), (&both, "cryptroot, data")] {
        let files = [
            ("etc/crypttab", tab),
            ("etc/fstab", fstab),
            ("boot/grub/grub.cfg", &old),
        ];
        assert_eq!(two_luks(&files, &[]), want);
    }
}

#[test]
fn the_root_s_own_line_comes_before_an_old_one_by_uuid() {
    // As above, with fstab's `/` by UUID: whose the name is, only the lines
    // say.  The old one has it for the other disk's volume.
    let none = Vec::<String>::new();
    let old = format!("rd.luks.name={L2}=cryptroot root=/dev/mapper/cryptroot");
    let second = format!("{old} rd.luks.name={L1}=old");
    let hook = format!("cryptdevice=UUID={L2}:cryptroot root=/dev/mapper/cryptroot");
    for old in [&old, &second, &hook] {
        for own in [
            "cryptdevice=PARTUUID=part-1:cryptroot root=/dev/mapper/cryptroot",
            "cryptroot=/dev/vda2 cryptdm=cryptroot root=/dev/mapper/cryptroot",
        ] {
            let ways = old_beside_own(old, own);
            let got = ways_not_as("cryptroot, luks-L2", &[BY_UUID_FSTAB], &ways);
            assert_eq!(got, none);
        }
    }
}

#[test]
fn the_root_s_volume_has_the_surest_of_its_names() {
    // fstab has `/` by UUID, and /srv/vol needs the name.
    let l1 = format!("UUID={L1}");
    let by_uuid = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let hook =
        |device: &str, name: &str| format!("cryptdevice={device}:{name} root=/dev/mapper/{name}");
    let (own, old) = (hook("/dev/vda2", "cryptroot"), hook("/dev/vdx2", "old"));
    let data = format!("rd.luks.name={L1}=data root=UUID=other");
    for (tab, entry, limine) in [
        // crypttab has it twice.
        (format!("old {l1} x\ncryptroot {l1} x\n"), "quiet", "quiet"),
        // crypttab's by the kernel's name: vdb2 there was another; or it is
        // this one, as a line has it too, before another line by a path.
        ("old /dev/vdb2 x\n".into(), own.as_str(), "quiet"),
        ("cryptroot /dev/vdb2 x\n".into(), &old, own.as_str()),
        ("cryptroot /dev/vdb2 x\n".into(), "quiet", "quiet"),
        // By a number that nothing has here: it may be this one.
        ("cryptroot /dev/vdx2 x\n".into(), &own, "quiet"),
        // crypttab has it for a volume that isn't here, but the first of the
        // files has it, and Limine's line may be another's.
        ("cryptroot PARTUUID=part-9 x\n".into(), &by_uuid, &old),
        // Its luks-UUID is on a line that the system doesn't wait for.
        (String::new(), &own, "quiet"),
        // The first entry is of a system on another volume.
        (String::new(), &data, &by_uuid),
    ] {
        let noauto = format!("/dev/mapper/luks-{L1} /mnt ext4 noauto 0 0\n");
        let fstab = format!("{}{noauto}", BY_UUID_FSTAB.1);
        let files = [("etc/crypttab", tab.as_str()), ("etc/fstab", &fstab)];
        let entry = format!("title Arch\noptions {entry} rw\n");
        let limine = format!("/Arch\n    protocol: linux\n    cmdline: {limine} rw\n");
        let esp = [
            ("loader/entries/arch.conf", entry.as_str()),
            ("limine.conf", &limine),
        ];
        let got = two_luks(&files, &esp);
        assert_eq!(got, "cryptroot, luks-L2", "{tab}{entry}{limine}");
    }
    // With a line for each volume here in crypttab the entries are read too:
    // vdb2 may be another's.
    let tab = format!("old /dev/vdb2 x\ndata UUID={L2} x\n");
    let entry = format!("title Arch\noptions {by_uuid} rw\n");
    let files = [("etc/crypttab", tab.as_str()), BY_UUID_FSTAB];
    let esp = [("loader/entries/arch.conf", entry.as_str())];
    assert_eq!(two_luks(&files, &esp), "cryptroot, data");
    // crypttab has the name for a volume that isn't here: it is that one's,
    // whatever an entry has by a tag, or the configuration by a path.
    let fstab = BY_UUID_FSTAB.1.replace("cryptroot", "data");
    for (file, device) in [
        ("boot/grub/grub.cfg", "PARTUUID=part-1"),
        ("etc/default/grub", "/dev/vda2"),
    ] {
        let line = format!("GRUB_CMDLINE_LINUX=\"{}\"\n", hook(device, "data"));
        let files = [
            ("etc/crypttab", "data UUID=gone none luks\n"),
            ("etc/fstab", &fstab),
            (file, &line),
        ];
        assert_eq!(two_luks(&files, &[]), "fstab_device_missing", "{file}");
    }
}

#[test]
fn a_copied_system_s_volume_keeps_the_old_one_s_luks_uuid() {
    // Its names were copied with it, and the old disk is still here: that was
    // opened under its luks-UUID, and /srv/vol was read off it.
    let none = Vec::<String>::new();
    let name = format!("luks-{L2}");
    let want = "luks-L2, bko-luks-L2";
    let by_uuid = BY_UUID_FSTAB.1.replace("cryptroot", &name);
    let files = [("etc/fstab", by_uuid.as_str())];
    for own in [
        format!("rd.luks.name={L1}={name} root=/dev/mapper/{name}"),
        format!("cryptdevice=PARTUUID=part-1:{name} root=/dev/mapper/{name}"),
    ] {
        let ways = old_beside_own("quiet", &own);
        assert_eq!(ways_not_as(want, &files, &ways), none);
    }
    let tab = format!("{name} UUID={L1} none luks\n");
    assert_eq!(two_luks(&[("etc/crypttab", &tab), files[0]], &[]), want);
    // Or only fstab's line for `/` has it.
    let by_name = by_uuid.replace("UUID=R1", &format!("/dev/mapper/{name}"));
    assert_eq!(two_luks(&[("etc/fstab", &by_name)], &[]), want);
    // Or the other volume has this one's.
    let tab = format!("luks-{L1} UUID={L2} none luks\n");
    let fstab = format!(
        "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/luks-{L1} /srv/data ext4 defaults 0 2\n"
    );
    let files = [("etc/crypttab", tab.as_str()), ("etc/fstab", &fstab)];
    assert_eq!(two_luks(&files, &[]), "bko-luks-L1, luks-L1");
}

#[test]
fn an_old_line_gives_the_name_of_a_volume_that_is_away_to_no_other() {
    // The data disk is a new one, and it is dead or left out.  The old one is
    // here, and a line of its days, or a comment, has the name for it: its
    // files were taken for the machine's.  crypttab has the new one; or it
    // has /dev/vdb2, which the root is on here.
    let none = Vec::<String>::new();
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let old = format!("{own} rd.luks.name={L2}=data");
    let map = "UUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    for root in ["/dev/mapper/cryptroot", "UUID=R1"] {
        let fstab = format!("{root} / ext4 defaults 0 1\n{map}");
        for device in ["UUID=gone", "PARTUUID=part-9", "/dev/vdc2", "/dev/vdb2"] {
            // (Where the system boots without it, too.)
            let tab = format!("data {device} none luks,nofail\n");
            let files = [("etc/crypttab", tab.as_str()), ("etc/fstab", &fstab)];
            let ways = old_beside_own(&old, &own);
            let got = ways_not_as("fstab_device_missing", &files, &ways);
            assert_eq!(got, none, "{tab}{root}");
        }
        // Or the configuration has it.
        let files = [("etc/fstab", fstab.as_str())];
        let new = format!("{own} rd.luks.name=gone=data");
        let ways = old_beside_own(&old, &new);
        for ways in [&ways[..1], &ways[5..6]] {
            let mut ways = ways.to_vec();
            ways[0][1].push(("loader/entries/a.conf", format!("options {old}\n")));
            let got = ways_not_as("fstab_device_missing", &files, &ways);
            assert_eq!(got, none, "{root}");
        }
    }
}

#[test]
fn entries_that_agree_are_the_configuration() {
    // The data disk is a new one, and the old one is gone: crypttab still has
    // that.  The new one's name is in the entries alone.
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\nUUID=D2 /srv/vol ext4 nofail 0 2\nUUID=D4 /mnt ext4 nofail 0 2\n";
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let new = format!("{own} rd.luks.name={L2}=data");
    let by = |lines: &[&str], grub: &str, tab: &str| {
        let files = [
            ("etc/fstab", fstab),
            ("etc/crypttab", tab),
            ("etc/default/grub", grub),
            ("mnt/.k", ""),
        ];
        let entry = |l: &&str| format!("title Arch\noptions {l} rw\n");
        let entries: Vec<String> = lines.iter().map(entry).collect();
        let names = ["loader/entries/a.conf", "loader/entries/b.conf"];
        let esp = names.into_iter().zip(entries.iter().map(String::as_str));
        let menu = lines.iter().map(|l| format!("\tlinux /vmlinuz {l}\n"));
        let menu = menu.collect::<Vec<_>>().concat();
        let mut root = files.to_vec();
        root.push(("boot/grub/grub.cfg", &menu));
        let got = two_luks(&files, &esp.collect::<Vec<_>>());
        assert_eq!(got, two_luks(&root, &[]), "{lines:?}{grub}{tab}");
        got
    };
    let quiet = "GRUB_CMDLINE_LINUX=\"quiet\"\n";
    for tab in ["UUID=gone", "PARTUUID=part-9", "/dev/vdc2"] {
        let tab = format!("data {tab} none luks\n");
        // One entry, two, or one beside another system's.
        let other = format!("rd.luks.name={L2}=old root=UUID=other");
        for lines in [&[new.as_str()][..], &[&new, &new], &[&new, &other]] {
            assert_eq!(by(lines, quiet, &tab), "cryptroot, data");
        }
        // Not where one that boots the system hasn't it, or the
        // configuration has the root's only, or a comment another volume.
        let conf = format!("GRUB_CMDLINE_LINUX=\"{own}\"\n");
        let bare = format!("{own} rd.luks.uuid={L2}");
        let comment = format!("# rd.luks.name={L3}=data\n");
        let later = format!("# rd.luks.name={L3}=old\n{comment}");
        for (lines, grub) in [
            (&[new.as_str(), &own][..], quiet),
            (&[&new, "root=/dev/mapper/vg-root"], quiet),
            (&[&bare], quiet),
            (&[&new], conf.as_str()),
            (&[&new], &comment),
            (&[&new], &later),
        ] {
            assert_eq!(
                by(lines, grub, &tab),
                "fstab_device_missing",
                "{lines:?}{grub}"
            );
        }
    }
    // Nor where crypttab has it for another here, though its last line for
    // that has another name.
    let tab = format!("data UUID={L3} none luks\nold UUID={L3} none luks\n");
    assert_eq!(by(&[&new], quiet, &tab), "fstab_device_missing");
    // The number in crypttab may be that of another here, or of this one and
    // another: one entry isn't enough then.
    let tab = format!("# {L3}\ndata /dev/vdc3 none luks\n");
    assert_eq!(by(&[&new], quiet, &tab), "fstab_device_missing");
    let new = format!("{own} rd.luks.name={L3}=data");
    assert_eq!(by(&[&new], quiet, &tab), "cryptroot, luks-L2, data");
    let tab = format!("# {L4}\n{tab}");
    assert_eq!(by(&[&new], quiet, &tab), "fstab_device_missing");
    let got = by(&[&new, &new], quiet, &tab);
    assert_eq!(got, "cryptroot, luks-L2, data, luks-L4");
}

#[test]
fn a_comment_names_no_volume_but_the_root_s_by_itself() {
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n/dev/mapper/old /srv/vol ext4 nofail 0 2\n";
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let comment = |name: &str| format!("#GRUB_CMDLINE_LINUX=\"rd.luks.name={L2}={name}\"\n");
    let open = |grub: &str, own: &str, tab: &str| {
        let files = [
            ("etc/fstab", fstab),
            ("etc/default/grub", grub),
            ("etc/crypttab", tab),
        ];
        let entry = format!("title Arch\noptions {own} rw\n");
        two_luks(&files, &[("loader/entries/arch.conf", &entry)])
    };
    // Nothing else has it, or a live line has another.
    let (data, old) = (comment("data"), comment("old"));
    assert_eq!(open(&data, &own, ""), "fstab_device_missing");
    let both = format!("{own} rd.luks.name={L2}=data");
    assert_eq!(open(&old, &both, ""), "cryptroot, data");
    let both = format!("{own} rd.luks.name={L2}=old");
    assert_eq!(open(&data, &both, ""), "fstab_device_missing");
    // crypttab has the name, by the number that the kernel gave a partition
    // then: vdc2 there may be vda2 here, or a disk that is gone.
    let tab = |device: &str| format!("data {device} none luks\n");
    for own in [&own, &both] {
        let got = open(&data, own, &tab("/dev/vdc2"));
        assert_eq!(got, "fstab_device_missing");
    }
    // Or that number is another's here, which crypttab calls otherwise.
    let two = format!("{}cryptroot UUID={L3} none luks\n", tab("/dev/vdb3"));
    assert_eq!(open(&data, &own, &two), "fstab_device_missing");
}

#[test]
fn a_luks_uuid_that_fstab_uses_may_be_the_name_of_another_volume() {
    // The data disk is a new one, under the old one's luks-UUID.  The old one
    // is here, and was opened as that, whether the new one is or not.
    let name = format!("luks-{L2}");
    let fstab = |root: &str| {
        format!(
            "{root} / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/vol ext4 defaults 0 2\n/dev/mapper/{name} /srv/data ext4 defaults 0 2\n"
        )
    };
    let named = fstab("/dev/mapper/cryptroot");
    let open = |fstab: &str, tab: &str, entry: &str| {
        let files = [("etc/fstab", fstab), ("etc/crypttab", tab)];
        let entry = format!("title Arch\noptions {entry} rw\n");
        two_luks(&files, &[("loader/entries/arch.conf", &entry)])
    };
    let missing = "fstab_device_missing";
    let tab = |device: &str| format!("{name} {device} none luks\n");
    let new = tab(&format!("UUID={L3}"));
    let want = "cryptroot, bko-luks-L2, luks-L2";
    assert_eq!(open(&named, &new, "quiet"), want);
    for device in ["UUID=gone", "PARTUUID=part-9", "/dev/vdc1"] {
        assert_eq!(open(&named, &tab(device), "quiet"), missing, "{device}");
    }
    let line = format!("rd.luks.name=gone={name}");
    assert_eq!(open(&named, "", &line), missing);
    let limine = format!("/Arch\n    protocol: linux\n    cmdline: {line} rw\n");
    let files = [("etc/fstab", named.as_str())];
    assert_eq!(two_luks(&files, &[("limine.conf", &limine)]), missing);
    // crypttab has the new one by a kernel's name: vdb3 may be another there,
    // unless something calls the old one otherwise.
    let path = format!("{}# {L3}\n", tab("/dev/vdb3"));
    assert_eq!(open(&named, &path, "quiet"), missing);
    let both = format!("{path}old UUID={L2} none luks\n");
    let want = "cryptroot, old, luks-L2";
    assert_eq!(open(&named, &both, "quiet"), want);
    let line = format!("rd.luks.name={L2}=old");
    assert_eq!(open(&named, &path, &line), want);
    // Nothing has it for another, and nothing calls the old one otherwise.
    assert_eq!(open(&named, "", "quiet"), "cryptroot, luks-L2");
    assert_eq!(
        open(&named, &tab("/dev/vdc2"), "quiet"),
        "cryptroot, luks-L2"
    );
    let same = format!("# rd.luks.name={L2}={name}\n{}", tab("/dev/vdc2"));
    let files = [("etc/fstab", &*named), ("etc/crypttab", &tab("/dev/vdc2"))];
    let with = [files[0], files[1], ("etc/default/grub", &same)];
    assert_eq!(two_luks(&with, &[]), "cryptroot, luks-L2");
    // An old entry does, and crypttab may have the new one, or the volume
    // that `/` is on may be the one.
    let old = format!("rd.luks.name={L2}=old root=/dev/mapper/old");
    assert_eq!(open(&named, "", &old), "cryptroot, luks-L2");
    assert_eq!(open(&named, &tab("/dev/vdc2"), &old), missing);
    let by_uuid = fstab("UUID=R1");
    assert_eq!(open(&by_uuid, "", &old), missing);
    // Or crypttab does, by a kernel's name, and the root's volume has that.
    let old = format!("rd.luks.name={L1}=old root=/dev/mapper/old");
    let tab = "old /dev/vda2 none luks\n";
    assert_eq!(open(&by_uuid, tab, &old), missing);
}

#[test]
fn another_system_s_entry_gives_only_the_names_that_nothing_is_against() {
    let fstab = "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let own = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let entry = |line: &str| format!("title Arch\noptions {line} rw\n");
    let own = entry(&own);
    let open = |line: &str, more: &str| {
        let (line, more) = (entry(line), entry(more));
        let esp = [
            ("loader/entries/a.conf", own.as_str()),
            ("loader/entries/b.conf", &line),
            ("loader/entries/c.conf", &more),
        ];
        two_luks(&[("etc/fstab", fstab)], &esp)
    };
    // What it calls the volume that its own `/` is on.
    for line in [
        format!("rd.luks.name={L2}=data root=/dev/mapper/data"),
        format!("cryptdevice=UUID={L2}:data root=/dev/mapper/data"),
        format!("cryptdevice=UUID={L2}:data root=/dev/mapper/vg0-root"),
    ] {
        assert_eq!(open(&line, ""), "fstab_device_missing", "{line}");
    }
    // It opens it beside another.
    let data = format!("rd.luks.name={L2}=data root=UUID=other");
    assert_eq!(open(&data, ""), "cryptroot, data");
    // Two that differ: the first is as good as the second.
    let old = format!("rd.luks.name={L2}=old root=UUID=other");
    assert_eq!(open(&data, &old), "cryptroot, data");
    let its = format!("rd.luks.name={L2}=old root=/dev/mapper/old");
    for old in [&old, &its] {
        assert_eq!(open(old, &data), "fstab_device_missing");
    }
    let away = fstab.replace("ext4 defaults 0 2\n", "ext4 nofail 0 2\n");
    let away = format!("{away}UUID=D2 /srv/vol ext4 defaults 0 2\n");
    let two = [entry(&its), entry(&data)];
    let esp = [
        ("loader/entries/a.conf", own.as_str()),
        ("loader/entries/b.conf", &two[0]),
        ("loader/entries/c.conf", &two[1]),
    ];
    assert_eq!(
        two_luks(&[("etc/fstab", &away)], &esp),
        "cryptroot, luks-L2"
    );
    // Nor is it, if crypttab has the name for another here by the kernel's
    // name for that, and an earlier file has a different one.
    let grub = format!("#GRUB_CMDLINE_LINUX=\"rd.luks.name={L2}=old\"\n# {L3}\n");
    let map = format!("{fstab}UUID=D2 /srv/vol ext4 defaults 0 2\n");
    let files = [
        ("etc/fstab", map.as_str()),
        ("etc/default/grub", &grub),
        ("etc/crypttab", "data /dev/vdb3 none luks\n"),
    ];
    let data = entry(&data);
    let esp = [
        ("loader/entries/a.conf", own.as_str()),
        ("loader/entries/b.conf", &data),
    ];
    assert_eq!(two_luks(&files, &esp), "cryptroot, luks-L2, data");
    // But the system's own configuration is sure.
    let entry = entry(&old);
    let esp = [
        ("loader/entries/a.conf", own.as_str()),
        ("loader/entries/b.conf", &entry),
    ];
    let limine = format!("KERNEL_CMDLINE[default]=\"rd.luks.name={L2}=data\"\n");
    let files = [("etc/fstab", fstab), ("etc/default/limine", &limine)];
    assert_eq!(two_luks(&files, &esp), "cryptroot, data");
    // Not where it has the name for two.
    let grub = "GRUB_CMDLINE_LINUX=\"rd.luks.name=gone=data\"\n";
    let with = [files[0], files[1], ("etc/default/grub", grub)];
    assert_eq!(two_luks(&with, &esp), "fstab_device_missing");
    // It has the name for another volume, which crypttab calls otherwise.
    let both = format!("{fstab}/dev/mapper/old /srv/vol ext4 defaults 0 2\n");
    let grub = format!("GRUB_CMDLINE_LINUX=\"rd.luks.name={L3}=old\"\n");
    let tab = format!("data UUID={L3} none luks\n");
    let files = [
        ("etc/fstab", both.as_str()),
        ("etc/default/grub", &grub),
        ("etc/crypttab", &tab),
    ];
    assert_eq!(two_luks(&files, &esp), "cryptroot, old, data");
    assert_eq!(two_luks(&files[..2], &esp), "fstab_device_missing");
}

#[test]
fn a_leftover_cryptdevice_line_leaves_the_name_told_by_uuid() {
    // The loader entry boots it; GRUB's defaults are of other days.
    let entry = format!("rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot");
    let by_uuid = format!("#GRUB_CMDLINE_LINUX=\"cryptdevice=UUID={L1}:old\"");
    let cases: Vec<(&str, &str)> = [
        "",
        "GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vdb2:old\"",
        "#GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vdb2:old\"",
        "GRUB_CMDLINE_LINUX=\"\" # cryptdevice=/dev/vdb2:old",
        "GRUB_CMDLINE_LINUX=\"cryptdevice=PARTUUID=part-1:old\"",
        // The same name, by what is the other volume's path here.
        "GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vda2:cryptroot\"",
        &by_uuid,
    ]
    .map(|grub| (grub, entry.as_str()))
    .to_vec();
    assert_eq!(not_as("cryptroot, luks-L2", &cases), Vec::<String>::new());
    // A commented path names nothing.
    let path = "#GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vdb2:cryptroot\"\n";
    let files = [("etc/default/grub", path), BY_UUID_FSTAB];
    assert_eq!(two_luks(&files, &[]), "fstab_device_missing");
    // A commented UUID does when nothing else names the volume, or when
    // fstab uses its name.
    let by_uuid = by_uuid.replace("old", "cryptroot");
    let other = entry.replace("cryptroot", "old");
    assert_eq!(
        not_as("cryptroot, luks-L2", &[(&by_uuid, ""), (&by_uuid, &other)]),
        Vec::<String>::new()
    );
    // (Which has it as device-mapper writes it.)
    let by_uuid = by_uuid.replace("cryptroot", "donn\u{e9}es") + "\n";
    let other = format!("title Arch\noptions {other} rw\n");
    let files = [("etc/default/grub", by_uuid.as_str()), ESCAPED_FSTAB];
    let esp = [("loader/entries/arch.conf", other.as_str())];
    assert_eq!(two_luks(&files, &esp), "donn\u{e9}es, luks-L2");
}

#[test]
fn a_leftover_cryptdevice_line_renames_no_volume_that_is_luks_uuid() {
    let stale = "GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vdb2:old\"\n";
    let grub = ("etc/default/grub", stale);
    // fstab has it as luks-UUID, or the loader entry opens it as that.
    let fstab = format!(
        "/dev/mapper/luks-{L1} / ext4 defaults 0 1\nUUID=D2 /srv/data ext4 defaults 0 2\nUUID=E1 /efi vfat defaults 0 2\n"
    );
    let same = "luks-L1, luks-L2";
    assert_eq!(two_luks(&[grub, ("etc/fstab", &fstab)], &[]), same);
    let fstab = fstab.replace(&format!("/dev/mapper/luks-{L1}"), "UUID=R1");
    for opts in [
        format!("rd.luks.uuid={L1} root=UUID=R1"),
        format!("rd.luks.uuid=luks-{} root=UUID=R1", &L1[..8]),
        format!("root=/dev/mapper/luks-{L1}"),
    ] {
        let entry = format!("title Arch\noptions {opts} rw\n");
        let esp = [("loader/entries/arch.conf", entry.as_str())];
        let got = two_luks(&[grub, ("etc/fstab", &fstab)], &esp);
        assert_eq!(got, same, "{opts}");
    }
    // Or another line of fstab has it so.
    let fstab = format!("{fstab}/dev/mapper/luks-{L1} /srv/vol ext4 defaults 0 2\n");
    assert_eq!(two_luks(&[grub, ("etc/fstab", &fstab)], &[]), same);
}

#[test]
fn rd_luks_uuid_gives_no_name_against_crypttab_s() {
    // It says that a volume is opened, not what it is called: crypttab has
    // that, by the kernel's names, and no other line.
    let none = Vec::<String>::new();
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let tab = "cryptroot /dev/vdb2 none luks\ndata /dev/vda2 none luks\n";
    let files = [("etc/fstab", fstab), ("etc/crypttab", tab)];
    for key in ["rd.luks.uuid=", "luks.uuid=", "rd.luks.uuid=luks-"] {
        let ways = old_beside_own("quiet", &format!("{key}{L1} {key}{L2}"));
        assert_eq!(ways_not_as("cryptroot, data", &files, &ways), none);
    }
    // grub.cfg is on an encrypted /boot, which is read once that is open
    // under crypttab's name for it.
    let boot = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /boot ext4 defaults 0 2\n";
    let files = [("etc/fstab", boot), files[1], ("boot/.k", "")];
    let menu = format!("\tlinux /vmlinuz root=UUID=R1 rd.luks.uuid={L1}\n");
    let got = two_luks_with(&files, &[], &[("grub/grub.cfg", &menu)]);
    assert_eq!(got, Ok("cryptroot, data".into()));
    // Nor against another live line's, but against a comment's.
    let fstab = fstab.replace("/dev/mapper/data", "UUID=D2");
    let grub = format!(
        "#GRUB_CMDLINE_LINUX=\"rd.luks.name={L1}=old\"\nGRUB_CMDLINE_LINUX=\"rd.luks.uuid={L1}\"\n"
    );
    let files = [("etc/fstab", fstab.as_str()), ("etc/default/grub", &grub)];
    let entry = |name: &str| format!("options rd.luks.name={L1}={name} root=UUID=R1\n");
    let by = |entry: &str, tab: &str| {
        let with = [files[0], files[1], ("etc/crypttab", tab)];
        two_luks(&with, &[("loader/entries/arch.conf", entry)])
    };
    assert_eq!(by(&entry("cryptroot"), ""), "cryptroot, luks-L2");
    assert_eq!(by("", ""), "luks-L1, luks-L2");
    // crypttab's may be of another, which is /dev/vdb2 there: crypttab has
    // that by its UUID as well, or fstab mounts it, and not as `/`.
    let tab = "data /dev/vdb2 none luks\n";
    let l2 = format!("data UUID={L2} none luks\n");
    assert_eq!(by("", &format!("{tab}{l2}")), "names_differ");
    assert_eq!(by(&entry("data"), &l2), "luks-L1, data");
    let fstab = fstab.replace("UUID=D2", "/dev/mapper/data");
    let with = [("etc/fstab", &*fstab), files[1], ("etc/crypttab", tab)];
    assert_eq!(two_luks(&with, &[]), "fstab_device_missing");
}

#[test]
fn a_line_without_a_name_leaves_it_to_crypttab() {
    // Debian's initramfs takes crypttab's name for the volume, by /dev/vdb2
    // too, and its command line has none.  An old entry was before that; and
    // so was crypttab's line for a disk that is gone.
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n";
    let menu = |l: &str| format!("menuentry 'x' {{\n\tlinux /vmlinuz {l} ro\n}}\n");
    let by = |lines: &[&str], tab: &str, conf: &str| {
        let grub: String = lines.iter().map(|l| menu(l)).collect();
        let files = [
            ("etc/fstab", fstab),
            ("etc/crypttab", tab),
            ("etc/default/grub", conf),
            ("boot/grub/grub.cfg", &grub),
        ];
        two_luks(&files, &[])
    };
    let old = format!("cryptdevice=UUID={L1}:old root=UUID=R1");
    let bare = format!("rd.luks.uuid={L1} root=UUID=R1");
    let tab = "cryptroot /dev/vdb2 none luks\n";
    let twice = format!("cryptroot UUID=gone none luks\n{tab}");
    let want = "cryptroot, luks-L2";
    for own in ["root=UUID=R1", "root=/dev/mapper/vg-root", &bare] {
        assert_eq!(by(&[&old, own], tab, ""), want, "{own}");
        assert_eq!(by(&[own], &twice, ""), want, "{own}");
    }
    // One that has no root (a memory test's) says nothing.
    assert_eq!(by(&[&old, "console=ttyS0"], tab, ""), "old, luks-L2");
    // Nor do the names change when an encrypted /boot has been opened, and
    // the lines on that are read.
    let boot = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /boot ext4 defaults 0 2\n";
    let two = format!("{twice}data /dev/vda2 none luks\n");
    let files = [("etc/fstab", boot), ("etc/crypttab", &two), ("boot/.k", "")];
    let lines = menu("root=UUID=R1") + &menu("rd.luks.name=gone=cryptroot root=UUID=other");
    let got = two_luks_with(&files, &[], &[("grub/grub.cfg", &lines)]);
    assert_eq!(got, Ok("cryptroot, data".into()));
    // Another's lines with the name don't matter, but those of this one do.
    let other = format!("rd.luks.name={L2}=cryptroot root=/dev/mapper/vg2-root");
    assert_eq!(by(&[&other, &bare], tab, ""), want);
    let both = format!("{bare} rd.luks.name={L2}=cryptroot");
    assert_eq!(by(&[&both], tab, ""), "luks-L1, luks-L2");
    // It is the configuration's line, and the entry is old.
    let conf = format!("GRUB_CMDLINE_LINUX=\"{bare}\"\n");
    assert_eq!(by(&[&old], tab, &conf), want);
    // Alpine's has it by the path that the configuration has.
    let own = "cryptroot=/dev/vdb2 cryptdm=cryptroot root=UUID=R1";
    let old = format!("cryptroot=UUID={L1} cryptdm=old root=UUID=R1");
    let conf = format!("GRUB_CMDLINE_LINUX=\"{own}\"\n");
    assert_eq!(by(&[own, &old], "", &conf), want);
    assert_eq!(by(&[&old], "", &conf), "old, luks-L2");
    // A line for swap with a random key names no LUKS volume.
    let swap = "old /dev/vdb2 /dev/urandom swap\n";
    for (own, want) in [
        (format!("rd.luks.name={L1}=cryptroot root=UUID=R1"), want),
        ("root=UUID=R1".to_string(), "luks-L1, luks-L2"),
    ] {
        assert_eq!(by(&[&own], swap, ""), want);
    }
}

#[test]
fn one_name_goes_to_no_two_volumes() {
    // Two installed systems' entries, or crypttab's line and an entry.  The
    // initramfs opens the volume `/` is on first, so the name is that one's.
    let l2 = "2b2c3d4e-0000-4000-8000-00000000000b";
    let both = format!("rd.luks.name={l2}=cryptroot rd.luks.name={L1}=cryptroot");
    let want = "cryptroot, luks-L2";
    assert_eq!(not_as(want, &[("", &both)]), Vec::<String>::new());
    let entry = format!("title Arch\noptions rd.luks.name={L1}=cryptroot rw\n");
    let esp = [("loader/entries/arch.conf", entry.as_str())];
    let tab = format!("cryptroot UUID={l2} none luks\n");
    assert_eq!(two_luks(&[("etc/crypttab", &tab)], &esp), want);
    // luks-UUID is taken as well.
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n";
    let grub = format!("GRUB_CMDLINE_LINUX=\"cryptdevice=UUID={l2}:luks-{L1}\"\n");
    let files = [("etc/default/grub", grub.as_str()), ("etc/fstab", fstab)];
    assert_eq!(two_luks(&files, &[]), "luks-L1, luks-L2");
    // A path in cryptdevice= is less sure than crypttab's line.
    let tab = tab.replace("cryptroot", "data");
    let grub = "GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vda2:data\"\n";
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\n/dev/mapper/data /srv/data ext4 defaults 0 2\n";
    let files = [
        ("etc/crypttab", tab.as_str()),
        ("etc/default/grub", grub),
        ("etc/fstab", fstab),
    ];
    assert_eq!(two_luks(&files, &[]), "luks-L1, data");
}

#[test]
fn the_names_read_again_are_those_read_first() {
    // Two systems, each with its `cryptroot`, and a comment that has another
    // name for the other's volume: which it is, is in doubt both times.
    let entry = |uuid: &str| format!("title Arch\noptions rd.luks.name={uuid}=cryptroot rw\n");
    let (a, b) = (entry(L1), entry(L2));
    let esp = [
        ("loader/entries/a.conf", a.as_str()),
        ("loader/entries/b.conf", &b),
    ];
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n";
    let grub = format!("#GRUB_CMDLINE_LINUX=\"rd.luks.name={L2}=data\"\n");
    let files = [("etc/fstab", fstab), ("etc/default/grub", &grub)];
    assert_eq!(two_luks(&files, &esp), "cryptroot, luks-L2");
}

#[test]
fn limine_s_command_lines_name_the_mapping_too() {
    let default = |o: &str| format!("KERNEL_CMDLINE[default]=\"quiet {o} rw\"\n");
    let conf = |o: &str| format!("timeout: 3\n/Arch\n    protocol: linux\n    cmdline: {o} rw\n");
    let tag = "cryptdevice=PARTUUID=part-1:cryptroot";
    let path = "cryptdevice=/dev/vda2:cryptroot";
    let uuid = format!("rd.luks.name={L1}=cryptroot");
    // In the root, its own /boot included, and on the ESP.
    for (root, esp, text) in [
        ("etc/default/limine", "", default(tag)),
        ("boot/limine.conf", "", conf(path)),
        ("boot/limine/limine.conf", "", conf(&uuid)),
        ("", "limine.conf", conf(&uuid)),
        ("", "limine/limine.conf", conf(tag)),
        ("", "EFI/arch-limine/limine.conf", conf(path)),
    ] {
        let got = two_luks(&[(root, &text)], &[(esp, &text)]);
        assert_eq!(got, "cryptroot, luks-L2", "{root}{esp}");
    }
    // One left over, or a comment in it, changes nothing.
    let old = conf(&format!("cryptdevice=UUID={L1}:old"));
    let entry = format!("title Arch\noptions {uuid} rw\n");
    let esp = [
        ("limine.conf", old.as_str()),
        ("loader/entries/arch.conf", &entry),
    ];
    assert_eq!(two_luks(&[], &esp), "cryptroot, luks-L2");
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n";
    let grub = format!("GRUB_CMDLINE_LINUX=\"rd.luks.uuid={L1}\"\n");
    let files = [("etc/fstab", fstab), ("etc/default/grub", &grub)];
    let comment = old.replace("    cmdline", "    #cmdline");
    for (files, text) in [(&files[..], &old), (&files[..1], &comment)] {
        let got = two_luks(files, &[("limine.conf", text)]);
        assert_eq!(got, "luks-L1, luks-L2", "{text}");
    }
}

#[test]
fn a_name_on_the_command_line_is_checked_however_it_is_given() {
    // By the volume's UUID, a tag or a path, for GRUB, systemd-boot and
    // Limine: one that cryptsetup refuses (or that isn't UTF-8) is passed
    // over, and one that device-mapper escapes opens.
    let node = |name: &str| format!("/dev/mapper/{}", crate::sys::dm_escaped(name));
    let mut wrong = Vec::new();
    let mut check = |name: &str, fstab: (&str, &str), want: &str| {
        for line in [
            format!("rd.luks.name={L1}={name}"),
            format!("cryptdevice=UUID={L1}:{name}"),
            format!("cryptdevice=PARTUUID=part-1:{name}:allow-discards"),
            format!("cryptdevice=/dev/vda2:{name}"),
            format!("cryptroot=/dev/vda2 cryptdm={name}"),
            format!("rd.luks.name={L1}={name} root={}", node(name)),
        ] {
            let grub = format!("GRUB_CMDLINE_LINUX=\"{line}\"\n");
            let entry = format!("title Arch\noptions {line} rw\n");
            let limine = format!("/Arch\n    protocol: linux\n    cmdline: {line} rw\n");
            for (root, esp, text) in [
                ("etc/default/grub", "", &grub),
                ("", "loader/entries/arch.conf", &entry),
                ("etc/default/limine", "", &grub),
                ("boot/limine.conf", "", &limine),
                ("", "limine.conf", &limine),
            ] {
                let got = two_luks(&[fstab, (root, text)], &[(esp, text)]);
                if got != want {
                    wrong.push(format!("{root}{esp}: {line}: {got}"));
                }
            }
        }
    };
    let by_uuid = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n";
    let long = "\u{437}".repeat(13);
    for name in [long.as_str(), r"a\x20b(c)", "donn\u{fffd}es"] {
        check(name, ("etc/fstab", by_uuid), "luks-L1, luks-L2");
    }
    check("donn\u{e9}es", ESCAPED_FSTAB, "donn\u{e9}es, luks-L2");
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_cryptdevice_path_names_neither_volume_of_a_root_on_two() {
    // btrfs on both: the hook opens one of them, and which isn't said.  Nor
    // is it once the other is open again under crypttab's name for it.
    const L2: &str = "2b2c3d4e-0000-4000-8000-00000000000b";
    let vda = lsblk_key(&["/dev/vda"]);
    let luks = |dev: &str, uuid: &str| n(dev, "part", "crypto_LUKS").uuid(uuid).set("fsver", "2");
    let bare = tree(&[n("/dev/vda", "disk", "")
        .kid(luks("/dev/vda2", L1))
        .kid(luks("/dev/vda3", L2))]);
    let top = format!("{WORK}/top-FS1");
    for (name, slash) in [
        ("data", "UUID=FS1"),
        ("donn\u{e9}es", "UUID=FS1"),
        // fstab has the name of one of them: the other isn't called so.
        ("data", "/dev/mapper/data"),
    ] {
        let tab = format!("{name} UUID={L2} none luks\n");
        let fstab = format!("{slash} / btrfs subvol=root 0 0\n");
        let mut f = Fake::new()
            .exact(&lsblk_key(&[]), Out::text(&bare))
            .exact(&vda, Out::text(&bare))
            .words(
                &["luksDump", "--dump-json-metadata"],
                Out::text(luks_json()),
            )
            .words(&["cryptsetup", "open"], Out::text(""))
            .on(
                &["cryptsetup", "close"],
                vec![Effect::Answer(vda.clone(), Out::text(&bare))],
            )
            .text(
                &["btrfs", "subvolume", "get-default", &top],
                "ID 5 (FS_TREE)\n",
            )
            .text(
                &["btrfs", "subvolume", "list", "-q", &top],
                "ID 256 gen 9 top level 5 parent_uuid - path root\n",
            )
            .text(&["btrfs", "inspect-internal", "rootid", ALT], "256\n")
            .content(
                "/dev/vda2",
                &[
                    ("root/etc/fstab", &fstab),
                    ("root/etc/os-release", "ID=arch\n"),
                    ("root/etc/crypttab", &tab),
                    (
                        "root/etc/default/grub",
                        "GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vda2:cryptroot\"\n",
                    ),
                ],
            );
        f.subvol_ids.insert(256, "root".into());
        for (dev, id, name) in [
            ("/dev/vda2", 1, format!("luks-{L1}").as_str()),
            ("/dev/vda2", 1, "cryptroot"),
            ("/dev/vda3", 2, format!("luks-{L2}").as_str()),
            ("/dev/vda3", 2, name),
        ] {
            let map = format!("/dev/mapper/{}", crate::sys::dm_escaped(name));
            let is = format!(r#""name":"{dev}""#);
            let kid = n(&map, "crypt", "btrfs").uuid("FS1").json().compact();
            let with = format!(r#"{is},"children":[{kid}]"#);
            f = f.on(
                &["cryptsetup", "open", &format!("{dev} {name}")],
                vec![Effect::Edit(vda.clone(), is, with)],
            );
            f = on_disk(f, &map, "/dev/vda").text(
                &["btrfs", "inspect-internal", "dump-super", &map],
                &format!("magic\t\t_BHRfS_M [match]\nfsid\t\tFS1\nlog_root\t0\nnum_devices\t2\ndev_item.devid\t\t{id}\n"),
            );
        }
        let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
        ok_or_show(c, &v, &f);
        let opened = v.get_arr("opened").unwrap().iter();
        let names: Vec<&str> = opened
            .filter(|o| o.get_str("kind") == Some("luks"))
            .filter_map(|o| o.get_str("name"))
            .collect();
        assert_eq!(names, [format!("luks-{L1}").as_str(), name]);
        let (c, _) = super::close(&f, STATE);
        assert_eq!(c, 0);
        all_closed(&f, &["/dev/vda"]);
    }
}

/// F with vg0's LV root, a device of the btrfs FS1, on vdb2 while LVM has it
/// active.  DISKS: the lsblk command that shows the disks.
fn with_vg0_root(f: Fake, disks: &str) -> Fake {
    let lv = "/dev/mapper/vg0-root";
    let pv = n("/dev/vdb2", "part", "LVM2_member").uuid("");
    let active = pv.clone().kid(n(lv, "lvm", "btrfs").uuid("FS1"));
    let [pv, active] = [pv, active].map(|n| n.json().compact());
    let lvs = DATA_LV.replace("data", "root");
    f.words(&["vgs", "--reportformat"], Out::text(&lvm_vgs()))
        .words(&["lvs", "--reportformat"], Out::text(&lvs))
        .words(&["vgchange"], Out::text(""))
        .on(
            &["vgchange", "-ay"],
            vec![
                Effect::Node(lv.into()),
                Effect::Edit(disks.into(), pv.clone(), active.clone()),
            ],
        )
        .on(
            &["vgchange", "-an"],
            vec![
                Effect::Gone(lv.into()),
                Effect::Edit(disks.into(), active, pv),
            ],
        )
}

/// The names the open gives the LUKS volumes of a machine with `/` on a btrfs
/// of two devices: the first in L1 on vda2, a seed if SEED, and its own on
/// vdb2, in L2, or if LV in vg0's root.  FILES are in `/`, ENTRIES on the ESP.
fn names_on_two(
    seed: bool,
    lv: bool,
    files: &[(&str, &str)],
    entries: &[(&str, &str)],
) -> Vec<String> {
    let disks = lsblk_key(&["/dev/vda", "/dev/vdb"]);
    let part = |dev: &str, fstype: &str, uuid: &str| n(dev, "part", fstype).uuid(uuid);
    let luks = |dev: &str, uuid: &str| part(dev, "crypto_LUKS", uuid).set("fsver", "2");
    let own = if lv {
        part("/dev/vdb2", "LVM2_member", "")
    } else {
        luks("/dev/vdb2", L2)
    };
    let bare = Out::text(&tree(&[
        n("/dev/vda", "disk", "")
            .kid(part("/dev/vda1", "vfat", "E1"))
            .kid(luks("/dev/vda2", L1)),
        n("/dev/vdb", "disk", "").kid(own),
    ]));
    let top = format!("{WORK}/top-FS1");
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), bare.clone())
        .exact(&disks, bare.clone())
        .words(
            &["luksDump", "--dump-json-metadata"],
            Out::text(luks_json()),
        )
        .words(&["cryptsetup", "open"], Out::text(""))
        .on(
            &["cryptsetup", "close"],
            vec![Effect::Answer(disks.clone(), bare)],
        )
        .text(
            &["btrfs", "subvolume", "get-default", &top],
            "ID 5 (FS_TREE)\n",
        )
        .text(&["btrfs", "subvolume", "list", "-q", &top], "")
        .text(&["btrfs", "inspect-internal", "rootid", ALT], "5\n")
        .content("/dev/vda1", entries);
    for dev in ["/dev/vda2", "/dev/vdb2", "/dev/mapper/vg0-root"] {
        f = f.content(dev, &[("etc/os-release", "ID=arch\n"), ("efi/.k", "")]);
        f = f.content(dev, files);
    }
    f = on_disk(with_vg0_root(f, &disks), "/dev/vda1", "/dev/vda");
    let of = if seed { "SEED" } else { "FS1" };
    let generation = if seed { 10 } else { 23 };
    let both = [(1, of), (2, "FS1")];
    let on = &both[..2 - usize::from(seed)];
    let [luks1, luks2] = [L1, L2].map(|l| format!("luks-{l}"));
    let first = [luks1.as_str(), "base"];
    let second = if lv {
        ["vg0-root"; 2]
    } else {
        [luks2.as_str(), "root"]
    };
    let volumes = [("/dev/vda2", of, first), ("/dev/vdb2", "FS1", second)];
    for (dev, uuid, names) in volumes {
        for name in names {
            let map = format!("/dev/mapper/{name}");
            let is = format!(r#""name":"{dev}""#);
            let kid = n(&map, "crypt", "btrfs").uuid(uuid).json().compact();
            let with = format!(r#"{is},"children":[{kid}]"#);
            f = on_disk(f, &map, &dev[..8]).on(
                &["cryptsetup", "open", &format!("{dev} {name}")],
                vec![Effect::Edit(disks.clone(), is, with)],
            );
        }
    }
    for a in first {
        for b in second {
            let [a, b] = [a, b].map(|name| format!("/dev/mapper/{name}"));
            let devs = [
                (a.as_str(), of, 1, generation, on),
                (b.as_str(), "FS1", 2, 23, &both[..]),
            ];
            f = seeded_devs(f, &[&a, &b], &devs);
        }
    }
    let (c, v) = open(&f, &opts(&["vda", "vdb"], &[("any", "/run/k")]));
    if c != 0 {
        return vec![refusal(&v).1];
    }
    assert_eq!(super::close(&f, STATE).0, 0);
    all_closed(&f, &["/dev/vda", "/dev/vdb"]);
    let opened = v.get_arr("opened").unwrap().iter();
    opened
        .filter(|o| o.get_str("kind") == Some("luks"))
        .map(|o| o.get_str("name").unwrap().to_string())
        .collect()
}

/// A LUKS volume that a device of the root's btrfs is in has a name of its
/// own, also where that is a seed (QA 57+66).  Beside an LV that `/` is on as
/// well it got that one's name, by fstab's line for `/`, and nothing opened.
/// And an entry of the days before the btrfs was built on the seed boots that
/// by itself: it gave the seed's volume a name.
#[test]
fn a_volume_beside_the_one_fstab_has_for_the_root_keeps_its_name() {
    let mut wrong = Vec::new();
    let fstab = |dev: &str| format!("{dev} / btrfs defaults 0 0\nUUID=E1 /efi vfat defaults 0 2\n");
    let on_lv = fstab("/dev/mapper/vg0-root");
    let tab = format!("base UUID={L1} none luks\n");
    for seed in [false, true] {
        let files = [("etc/fstab", on_lv.as_str()), ("etc/crypttab", &tab)];
        let names = names_on_two(seed, true, &files, &[]);
        if names != ["base"] {
            wrong.push(format!("on an LV, {seed}: {names:?}"));
        }
    }
    let entry = |line: &str| format!("title Arch\noptions {line} rw\n");
    let both = format!("rd.luks.name={L1}=base rd.luks.name={L2}=root");
    let by_tag = fstab("UUID=FS1");
    for (old, own) in [
        ("UUID=SEED", "UUID=FS1"),
        ("/dev/mapper/root", "/dev/mapper/root"),
    ] {
        let entries = [
            entry(&format!("rd.luks.name={L1}=root root={old}")),
            entry(&format!("{both} root={own}")),
        ];
        let entries = [
            ("loader/entries/a.conf", entries[0].as_str()),
            ("loader/entries/b.conf", &entries[1]),
        ];
        let names = names_on_two(true, false, &[("etc/fstab", &by_tag)], &entries);
        if names != ["base", "root"] {
            wrong.push(format!("{old}: {names:?}"));
        }
    }
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_boot_filesystem_s_line_may_have_a_slash_at_its_end() {
    // mount takes `/boot/` for /boot: the loader entry that names the
    // mapping is there.
    let entry = format!("title Arch\noptions rd.luks.name={L1}=cryptroot rw\n");
    for at in ["/boot", "/boot/", "/efi/", "/boot/efi/"] {
        let fstab = format!(
            "/dev/mapper/cryptroot / ext4 defaults 0 1\nUUID=E1 {at} vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n/dev/mapper/cryptroot /srv/vol auto defaults 0 2\n"
        );
        let dir = format!("{}/.k", at.trim_matches('/'));
        let files = [("etc/fstab", fstab.as_str()), (&dir, "")];
        let esp = [("loader/entries/arch.conf", entry.as_str())];
        assert_eq!(two_luks(&files, &esp), "cryptroot, luks-L2", "{at}");
    }
}

#[test]
fn a_root_inside_another_btrfs_root_is_its_content() {
    // An nspawn machine under the root subvolume has its own fstab and
    // os-release: still one installed system.
    let f = btrfs_fake(0).content(
        "/dev/vda2",
        &[
            ("root/var/lib/machines/etc/fstab", "\n"),
            ("root/var/lib/machines/etc/os-release", "ID=debian\n"),
        ],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "subvol"]), Some("root"));
}

#[test]
fn other_boot_environments_and_their_children_stay_unmounted() {
    // The OpenZFS HOWTO's layout, two boot environments, no bootfs: the
    // canmount=on one is the root, and only its own var/lib is mounted.
    let a = "rpool/ROOT/ubuntu_a";
    let b = "rpool/ROOT/ubuntu_b";
    let files = [
        ("etc/fstab", "UUID=EF /boot/efi vfat defaults 0 0\n"),
        ("etc/os-release", "ID=ubuntu\n"),
        ("boot/efi/.k", ""),
        ("home/.k", ""),
        ("var/lib/.k", ""),
    ];
    let mut f = zfs_fake("ONLINE")
        .zfs_list(
            "name,mountpoint,canmount,org.zfsbootmenu:active",
            &format!("rpool\tnone\toff\t-\nrpool/ROOT\tnone\toff\t-\n{a}\t{ALT}\ton\t-\n{b}\t{ALT}\tnoauto\t-\n{b}/var/lib\t{ALT}/var/lib\ton\t-\n{a}/var/lib\t{ALT}/var/lib\ton\t-\nrpool/home\t{ALT}/home\ton\t-\n"),
        )
        .text(&["zfs", "get", "-H", "-o", "value", "mountpoint", a], "/\n")
        .zfs_list(
            "name,canmount,mountpoint,keystatus,mounted",
            &format!("rpool\toff\tnone\t-\tno\n{a}\ton\t{ALT}\tavailable\tyes\n{b}\tnoauto\t{ALT}\tavailable\tno\n{b}/var/lib\ton\t{ALT}/var/lib\tavailable\tno\n{a}/var/lib\ton\t{ALT}/var/lib\tavailable\tno\nrpool/home\ton\t{ALT}/home\tavailable\tno\n"),
        )
        .content(a, &files)
        .content(b, &files);
    for ds in [a, b] {
        f.zfs_mp.insert(ds.into(), ALT.into());
        f.zfs_mp
            .insert(format!("{ds}/var/lib"), format!("{ALT}/var/lib"));
    }
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "dataset"]), Some(a));
    assert!(f.called(&format!("zfs mount {a}/var/lib")));
    assert!(!f.called(&format!("zfs mount {b}")));
    let un: Vec<&str> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter_map(|u| u.get_str("name"))
        .collect();
    assert!(
        un.contains(&b) && un.contains(&format!("{b}/var/lib").as_str()),
        "{un:?}"
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn ubuntus_zfs_containers_at_slash_are_no_boot_environments() {
    // ubuntu26-zfs (S2's QEMU check): rpool and rpool/USERDATA are
    // canmount=off at /, containers of the root and of the homes; the root's
    // own children and USERDATA's are the installed system's, mounted.
    let a = "rpool/ROOT/ubuntu_a";
    let home = "rpool/USERDATA/home_a";
    let files = [
        ("etc/fstab", "UUID=EF /boot/efi vfat defaults 0 0\n"),
        ("etc/os-release", "ID=ubuntu\n"),
        ("boot/efi/.k", ""),
        ("home/.k", ""),
        ("var/.k", ""),
    ];
    let mut f = zfs_fake("ONLINE")
        .zfs_list(
            "name,mountpoint,canmount,org.zfsbootmenu:active",
            &format!("rpool\t{ALT}\toff\t-\nrpool/ROOT\tnone\toff\t-\n{a}\t{ALT}\ton\t-\n{a}/var\t{ALT}/var\ton\t-\nrpool/USERDATA\t{ALT}\toff\t-\n{home}\t{ALT}/home\ton\t-\n"),
        )
        .text(&["zfs", "get", "-H", "-o", "value", "mountpoint", a], "/\n")
        .zfs_list(
            "name,canmount,mountpoint,keystatus,mounted",
            &format!("rpool\toff\t{ALT}\t-\tno\nrpool/ROOT\toff\tnone\t-\tno\n{a}\ton\t{ALT}\tavailable\tyes\n{a}/var\ton\t{ALT}/var\tavailable\tno\nrpool/USERDATA\toff\t{ALT}\t-\tno\n{home}\ton\t{ALT}/home\tavailable\tno\n"),
        )
        .content(a, &files);
    f.zfs_mp.insert(a.into(), ALT.into());
    f.zfs_mp.insert(format!("{a}/var"), format!("{ALT}/var"));
    f.zfs_mp.insert(home.into(), format!("{ALT}/home"));
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "dataset"]), Some(a));
    assert!(f.called(&format!("zfs mount {a}/var")));
    assert!(f.called(&format!("zfs mount {home}")));
    let un: Vec<(&str, &str)> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter_map(|u| Some((u.get_str("name")?, u.get_str("why")?)))
        .collect();
    for (name, why) in &un {
        assert!(
            !why.contains("boot environment"),
            "{name} taken for a boot environment: {un:?}"
        );
    }
    assert!(un.iter().any(|(n, _)| *n == "rpool"), "{un:?}");
    assert!(
        !un.iter().any(|(n, _)| n.starts_with(a) || *n == home),
        "{un:?}"
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn a_gpt_name_ending_in_a_quote_is_found() {
    // debian13-hostile (S2's QEMU check): /data by PARTLABEL=data,\040"x"
    // in fstab, the GPT name `data, "x"`; only a pair of quotes is taken off.
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "ext4").uuid("R"))
        .kid(
            n("/dev/vda2", "part", "ext4")
                .uuid("D")
                .set("partlabel", "data, \"x\""),
        )
        .kid(
            n("/dev/vda3", "part", "ext4")
                .uuid("Q")
                .set("partlabel", "q"),
        )]);
    let root = [
        (
            "etc/fstab",
            "UUID=R / ext4 defaults 0 1\nPARTLABEL=data,\\040\"x\" /data ext4 defaults 0 2\nPARTLABEL=\"q\" /q ext4 defaults 0 2\n",
        ),
        ("etc/os-release", "ID=debian\n"),
        ("data/.k", ""),
        ("q/.k", ""),
    ];
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .content("/dev/vda1", &root)
        .content("/dev/vda2", &[("partition-name.txt", "")])
        .content("/dev/vda3", &[("x", "")]);
    for d in ["/dev/vda1", "/dev/vda2", "/dev/vda3"] {
        f = f.text(
            &["lsblk", "-J", "-s", "-p", "-o", "NAME,KNAME,TYPE", d],
            &tree(&[n(d, "part", "").kid(n("/dev/vda", "disk", ""))]),
        );
    }
    let f = clean_ext(f, &["/dev/vda1", "/dev/vda2", "/dev/vda3"]);
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(
        f.mounted(),
        [ALT.to_string(), format!("{ALT}/data"), format!("{ALT}/q")]
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn abroot_mounts_the_present_root_and_lists_the_other() {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(
            n("/dev/vda2", "part", "ext4")
                .set("label", "vos-boot")
                .uuid("VBOOT"),
        )
        .kid(
            n("/dev/vda3", "part", "ext4")
                .set("label", "vos-a")
                .uuid("VA"),
        )
        .kid(
            n("/dev/vda4", "part", "ext4")
                .set("label", "vos-b")
                .uuid("VB"),
        )
        .kid(
            n("/dev/vda5", "part", "ext4")
                .set("label", "vos-var")
                .uuid("VV"),
        )]);
    let grub = "set default=0\nmenuentry 'Vanilla OS' {\n  configfile \"/abroot/vos-b/grub.cfg\"\n}\nmenuentry 'Previous' {\n  configfile \"/abroot/vos-a/grub.cfg\"\n}\n";
    let root = [
        (
            "etc/fstab",
            "LABEL=vos-boot /boot ext4 defaults 0 2\nLABEL=vos-var /var ext4 defaults 0 2\n",
        ),
        ("etc/os-release", "ID=vanilla\n"),
        ("boot/.k", ""),
        ("var/.k", ""),
    ];
    let f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .content("/dev/vda2", &[("grub/grub.cfg", grub)])
        .content("/dev/vda3", &root)
        .content("/dev/vda4", &root)
        .content("/dev/vda5", &[("lib/x", "")])
        .text(
            &[
                "lsblk",
                "-J",
                "-s",
                "-p",
                "-o",
                "NAME,KNAME,TYPE",
                "/dev/vda2",
            ],
            &tree(&[n("/dev/vda2", "part", "").kid(n("/dev/vda", "disk", ""))]),
        );
    let f = clean_ext(f, &["/dev/vda2", "/dev/vda3", "/dev/vda4", "/dev/vda5"]);
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda4"));
    assert_eq!(v.str_at(&["root", "abroot"]), Some("vos-b"));
    assert_eq!(
        f.mounted(),
        [ALT.to_string(), format!("{ALT}/var"), format!("{ALT}/boot")]
    );
    let u = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .find(|u| u.get_str("name") == Some("/dev/vda3"))
        .unwrap();
    assert!(u.get_str("why").unwrap().contains("ABRoot"));
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn abroot_on_btrfs_takes_the_present_root_by_its_label() {
    // vanilla3 (S2's QEMU check): ABRoot's roots are btrfs, labelled vos-a
    // and vos-b, each with the installed system in its top level.
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(
            n("/dev/vda2", "part", "ext4")
                .set("label", "vos-boot")
                .uuid("VBOOT"),
        )
        .kid(
            n("/dev/vda3", "part", "btrfs")
                .set("label", "vos-a")
                .uuid("FA"),
        )
        .kid(
            n("/dev/vda4", "part", "btrfs")
                .set("label", "vos-b")
                .uuid("FB"),
        )
        .kid(
            n("/dev/vda5", "part", "ext4")
                .set("label", "vos-var")
                .uuid("VV"),
        )]);
    let grub =
        "set default=0\nmenuentry 'Vanilla OS' {\n  configfile \"/abroot/vos-b/grub.cfg\"\n}\n";
    let root = [
        ("etc/fstab", "LABEL=vos-boot /boot ext4 defaults 0 2\n"),
        ("etc/os-release", "ID=vanilla\n"),
        ("boot/.k", ""),
        ("var/.k", ""),
    ];
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .content("/dev/vda2", &[("grub/grub.cfg", grub)])
        .content("/dev/vda3", &root)
        .content("/dev/vda4", &root)
        .content(
            "/dev/vda5",
            &[("lib/x", ""), ("lib/abroot/etc/vos-b/machine-id", "5bb3\n")],
        )
        .text(&["btrfs", "inspect-internal", "rootid", ALT], "5\n");
    for (d, u) in [("/dev/vda3", "FA"), ("/dev/vda4", "FB")] {
        let top = format!("{WORK}/top-{u}");
        f = f
            .text(
                &["btrfs", "inspect-internal", "dump-super", d],
                &format!("magic\t\t_BHRfS_M [match]\nfsid\t\t{u}\nlog_root\t0\nnum_devices\t1\n"),
            )
            .text(
                &["btrfs", "subvolume", "get-default", &top],
                "ID 5 (FS_TREE)\n",
            )
            .text(&["btrfs", "subvolume", "list", "-q", &top], "");
    }
    for d in ["/dev/vda2", "/dev/vda3", "/dev/vda4", "/dev/vda5"] {
        f = f.text(
            &["lsblk", "-J", "-s", "-p", "-o", "NAME,KNAME,TYPE", d],
            &tree(&[n(d, "part", "").kid(n("/dev/vda", "disk", ""))]),
        );
    }
    let f = clean_ext(f, &["/dev/vda2", "/dev/vda5"]);
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda4"));
    assert_eq!(v.str_at(&["root", "abroot"]), Some("vos-b"));
    assert_eq!(
        f.mounted(),
        [ALT.to_string(), format!("{ALT}/var"), format!("{ALT}/boot")]
    );
    let u = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .find(|u| u.get_str("name") == Some("/dev/vda3"))
        .unwrap();
    assert!(u.get_str("why").unwrap().contains("ABRoot"));
    // The present root's /etc overlay upper, on /var: recorded for the
    // dump (sys::SourceChroot), nothing mounted over the tree's /etc.
    let st = super::state::State::load(&f, STATE).unwrap().unwrap();
    assert_eq!(st.etc_upper.as_deref(), Some("var/lib/abroot/etc/vos-b"));
    assert!(!f.mounted().iter().any(|m| m.ends_with("/etc")));
    let src = super::state_source(f.files.borrow().get(STATE).unwrap()).unwrap();
    assert_eq!(
        src,
        (
            ALT.to_string(),
            Some("var/lib/abroot/etc/vos-b".to_string())
        )
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn chrooted_source_is_the_altroot_seen_from_init_never_the_running_system() {
    let state = format!(
        "{{\"format\": \"bko-holt-source-state\", \"schema\": 1, \"altroot\": \"{ALT}\", \"etc_upper\": \"var/lib/abroot/etc/vos-b\", \"steps\": []}}"
    );
    let (alt, up) = super::state_source(&state).unwrap();
    let of = |me, init, at| super::chroot_source_of(me, init, at, alt.clone(), up.clone());
    // Chrooted into the altroot: / is ALT as init sees it.
    let s = of((8, 2), Some((259, 2)), Some((8, 2))).unwrap();
    assert_eq!(s.altroot, ALT);
    assert_eq!(s.etc_upper.as_deref(), Some("var/lib/abroot/etc/vos-b"));
    // The running system (a source open or not): / is init's root.
    assert_eq!(of((259, 2), Some((259, 2)), Some((8, 2))), None);
    assert_eq!(of((259, 2), Some((259, 2)), None), None);
    // Chrooted somewhere else (a dump of a restored target).
    assert_eq!(of((9, 2), Some((259, 2)), Some((8, 2))), None);
    // State files that name no usable altroot or upper.
    for bad in [
        "{}",
        "{\"format\": \"bko-holt-source-state\", \"altroot\": \"/\"}",
        "{\"format\": \"bko-holt-source-state\", \"altroot\": \"rel\"}",
        "{\"format\": \"bko-holt-source-state\", \"altroot\": \"/mnt/../x\"}",
        "not json",
    ] {
        assert_eq!(super::state_source(bad), None, "{bad}");
    }
    for up in ["/abs", "../x", "a/../b", "a//b", ""] {
        let t = format!(
            "{{\"format\": \"bko-holt-source-state\", \"altroot\": \"{ALT}\", \"etc_upper\": \"{up}\"}}"
        );
        assert_eq!(
            super::state_source(&t),
            Some((ALT.to_string(), None)),
            "{up}"
        );
    }
}

#[test]
fn fstab_options_the_stick_kernel_refuses_fall_back_to_the_clean_ones() {
    let f = luks_lvm().words(
        &["mount", "-t", "vfat", "-o", "ro,umask=0077,utf8"],
        Out::fail(32, "mount: bad option"),
    );
    let o = opts(&["QM001"], &[("any", "/run/k")]);
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    // The clean options, and the utf8 fstab's line got (names outside
    // ASCII read as on the running system).
    assert!(f.called(&format!(
        "mount -t vfat -o ro,utf8 /dev/vda1 {ALT}/boot/efi"
    )));
    let notes = v.get_arr("notes").unwrap();
    assert!(
        notes
            .iter()
            .any(|n| n.as_str().is_some_and(|n| n.contains("with ro,utf8 alone"))),
        "{notes:?}"
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
}

// ---- close ------------------------------------------------------------------------

#[test]
fn close_keeps_what_it_cant_undo_and_the_guard_then_finishes() {
    let f = md_fake(&[("/dev/vda1", 40)], 1, Out::text(""));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    f.stuck.borrow_mut().insert(ALT.to_string());
    let (c, d) = super::close(&f, STATE);
    assert_eq!(c, 1);
    assert!(!f.called("blockdev --setrw"));
    // The array under the busy mount stays (mdadm refuses it).
    assert!(f.nodes.borrow().contains("/dev/md/root"));
    assert_eq!(f.mounted(), [ALT.to_string()]);
    let left: Vec<&str> = d
        .get_arr("left")
        .unwrap()
        .iter()
        .filter_map(|s| s.get_str("kind"))
        .collect();
    assert_eq!(left, ["set_ro", "md", "mount"]);
    assert!(
        d.get_arr("close_problems")
            .unwrap()
            .iter()
            .any(|p| p.get_str("why").unwrap().contains("busy"))
    );
    // Freed: a second close does the rest.
    f.stuck.borrow_mut().clear();
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

#[test]
fn a_state_file_this_bko_holt_cant_read_is_left_alone() {
    let f = Fake::new().file(
        STATE,
        "{\"format\": \"bko-holt-source-state\", \"schema\": 9}",
    );
    let (c, d) = super::close(&f, STATE);
    assert_eq!(c, 1);
    assert_eq!(
        d.get_arr("refused").unwrap()[0].get_str("code"),
        Some("state_unreadable")
    );
    assert!(f.files.borrow().contains_key(STATE));
}

#[test]
fn shell_words_quote_what_needs_it() {
    assert_eq!(
        super::shell_words(&[
            "vgchange",
            "--devicesfile",
            "",
            "--config",
            "a { b=1 }",
            "vg0"
        ]),
        "vgchange --devicesfile '' --config 'a { b=1 }' vg0"
    );
}

#[test]
fn fs_options_keep_what_shapes_the_tree_and_its_mount() {
    use super::parse::{btrfs_options, fs_options};
    // vfat: owner, modes, names as the running system reads them; utf8
    // unless fstab says otherwise; nothing that writes.
    assert_eq!(fs_options("vfat", "umask=0077"), "ro,umask=0077,utf8");
    assert_eq!(fs_options("vfat", "defaults"), "ro,utf8");
    assert_eq!(
        fs_options(
            "vfat",
            "utf8=0,iocharset=iso8859-1,shortname=mixed,flush,discard,x-systemd.automount,nofail,uid=1000,errors=remount-ro"
        ),
        "ro,utf8=0,iocharset=iso8859-1,shortname=mixed,uid=1000,errors=remount-ro"
    );
    assert_eq!(fs_options("vfat", "rw,uni_xlate"), "ro,uni_xlate");
    // ext: errors= and the atime and nosuid flags, ACLs and xattrs; never
    // the journal's or discard.
    assert_eq!(
        fs_options(
            "ext4",
            "noatime,errors=remount-ro,discard,commit=60,data=journal,user_xattr,nosuid,rw"
        ),
        "ro,noload,noatime,errors=remount-ro,user_xattr,nosuid"
    );
    assert_eq!(fs_options("ext4", "defaults"), "ro,noload");
    assert_eq!(fs_options("ext2", "errors=continue"), "ro,errors=continue");
    // XFS: its external log and realtime devices, nothing of the log's size.
    assert_eq!(
        fs_options(
            "xfs",
            "defaults,logbufs=8,logdev=/dev/vdb1,nouuid,norecovery"
        ),
        "ro,norecovery,logdev=/dev/vdb1,nouuid"
    );
    // btrfs: as before.
    assert_eq!(
        fs_options("btrfs", "subvol=@,compress=zstd,discard=async"),
        btrfs_options("subvol=@,compress=zstd,discard=async")
    );
    // A type with nothing of its own kept: the clean options and flags.
    assert_eq!(fs_options("ext3", "noatime,barrier=1"), "ro,noload,noatime");
    // Never what would hide the disk's ACLs or user xattrs from the
    // backup, nor errors=panic on the stick.
    assert_eq!(
        fs_options("ext4", "noacl,nouser_xattr,errors=panic,acl"),
        "ro,noload,acl"
    );
    assert_eq!(fs_options("ext2", "nouser_xattr"), "ro");
    assert_eq!(
        fs_options("vfat", "errors=panic,umask=022"),
        "ro,umask=022,utf8"
    );
}

#[test]
fn vfat_silent_lines_get_the_installed_kernels_fat_defaults() {
    use super::parse::{FatDefaults, fat_defaults, fs_options_fat};
    // Debian's (utf8, ascii), Ubuntu's (neither: iso8859-1), a config
    // without vfat, and none at all.
    let debian = "CONFIG_VFAT_FS=m\nCONFIG_FAT_DEFAULT_CODEPAGE=437\nCONFIG_FAT_DEFAULT_IOCHARSET=\"ascii\"\nCONFIG_FAT_DEFAULT_UTF8=y\n";
    let ubuntu = "CONFIG_VFAT_FS=y\nCONFIG_FAT_DEFAULT_IOCHARSET=\"iso8859-1\"\n# CONFIG_FAT_DEFAULT_UTF8 is not set\n";
    let d = fat_defaults(debian).unwrap();
    assert_eq!(
        d,
        FatDefaults {
            utf8: true,
            iocharset: Some("ascii".into())
        }
    );
    let u = fat_defaults(ubuntu).unwrap();
    assert!(!u.utf8);
    assert_eq!(fat_defaults("# CONFIG_VFAT_FS is not set\n"), None);
    assert_eq!(fat_defaults("not a config"), None);
    assert_eq!(
        fat_defaults("CONFIG_VFAT_FS=y\nCONFIG_FAT_DEFAULT_IOCHARSET=\"x,y\"\n")
            .unwrap()
            .iocharset,
        None
    );
    assert_eq!(
        fs_options_fat("vfat", "umask=0077,shortname=mixed", Some(&d)),
        "ro,umask=0077,shortname=mixed,utf8,iocharset=ascii"
    );
    assert_eq!(
        fs_options_fat("vfat", "umask=0077", Some(&u)),
        "ro,umask=0077,iocharset=iso8859-1"
    );
    // What fstab says wins.
    assert_eq!(
        fs_options_fat("vfat", "utf8=0,iocharset=koi8-r", Some(&d)),
        "ro,utf8=0,iocharset=koi8-r"
    );
    assert_eq!(fs_options_fat("vfat", "defaults", None), "ro,utf8");
    // Only vfat's.
    assert_eq!(
        fs_options_fat("ext4", "noatime", Some(&d)),
        "ro,noload,noatime"
    );
}

#[test]
fn fallback_options_keep_vfat_utf8() {
    use super::parse::fallback_options;
    // A codepage the stick's kernel lacks: dropped, utf8 kept.
    assert_eq!(fallback_options("vfat", "ro,codepage=850,utf8"), "ro,utf8");
    assert_eq!(fallback_options("vfat", "ro,utf8=1"), "ro,utf8");
    assert_eq!(fallback_options("vfat", "ro,utf8=0,iocharset=koi8-r"), "ro");
    assert_eq!(
        fallback_options("ext4", "ro,noload,errors=remount-ro"),
        "ro,noload"
    );
    assert_eq!(
        fallback_options("xfs", "ro,norecovery,logdev=/dev/x"),
        "ro,norecovery"
    );
}

// ---- D9: what the installed system never mounts but boots from ---------------------

const ESP_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const PU_B: &str = "0b0b0b0b-0000-4000-8000-000000000001";
const PU_C: &str = "0c0c0c0c-0000-4000-8000-000000000001";

fn lsblk_s(dev: &str, disk: &str) -> (Vec<String>, String) {
    (
        [
            "lsblk",
            "-J",
            "-s",
            "-p",
            "-o",
            "NAME,KNAME,TYPE",
            dev,
        ]
        .iter()
        .map(ToString::to_string)
        .collect(),
        tree(&[n(dev, "part", "").kid(n(disk, "disk", ""))]),
    )
}

/// A plain machine (ext4 root vda2, the ESP vda1) with, when COPIES,
/// ubuntu26-raid's ESP copies on vdb1 and vdc1 that nothing mounts.  ROOT
/// is the root's files beside etc/os-release.
fn esp_machine(root: &[(&str, &str)], copies: bool, esp_label: &str) -> Fake {
    let esp = |name: &str, pu: &str| {
        n(name, "part", "vfat")
            .set("parttype", ESP_TYPE.to_ascii_uppercase())
            .set("partuuid", pu)
            .set("partlabel", esp_label)
    };
    let mut disks = vec![
        n("/dev/vda", "disk", "")
            .set("serial", "QM001")
            .kid(esp("/dev/vda1", "0a0a0a0a-0000-4000-8000-000000000001").uuid("E1"))
            .kid(n("/dev/vda2", "part", "ext4").uuid("R1")),
    ];
    if copies {
        disks.push(n("/dev/vdb", "disk", "").kid(esp("/dev/vdb1", PU_B).uuid("E2")));
        disks.push(n("/dev/vdc", "disk", "").kid(esp("/dev/vdc1", PU_C).uuid("E3")));
    }
    let t = tree(&disks);
    let mut all = vec![stick()];
    all.extend(disks.iter().cloned());
    let mut files = vec![("etc/os-release", "ID=ubuntu\n")];
    files.extend_from_slice(root);
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&tree(&all)))
        .exact(&lsblk_key(&["/dev/vda", "/dev/vdb", "/dev/vdc"]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .content("/dev/vda2", &files)
        .content("/dev/vda1", &[("EFI/ubuntu/grubx64.efi", "")])
        .content("/dev/vdb1", &[("EFI/ubuntu/grubx64.efi", "")])
        .content("/dev/vdc1", &[("EFI/ubuntu/grubx64.efi", "")])
        .content("bko-esp", &[]);
    for (d, k) in [
        ("/dev/vda1", "/dev/vda"),
        ("/dev/vda2", "/dev/vda"),
        ("/dev/vdb1", "/dev/vdb"),
        ("/dev/vdc1", "/dev/vdc"),
    ] {
        let (argv, out) = lsblk_s(d, k);
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        f = f.text(&a, &out);
    }
    clean_ext(f, &["/dev/vda2"])
}

fn extra_kinds(v: &Value) -> Vec<(String, String)> {
    v.get_arr("extra")
        .unwrap()
        .iter()
        .map(|e| {
            (
                e.get_str("kind").unwrap().to_string(),
                e.get_str("target").unwrap().to_string(),
            )
        })
        .collect()
}

/// ubuntu26-raid (E2, the user 2026-12-10): the ESP copies grub-multi-install
/// keeps are mounted read-only on the stick, outside the tree, under WORK/esp
/// (a tmpfs of our own), each at its PARTUUID; the document's `extra` and the
/// state name each by its path in the backup (/run/bko-esp/PARTUUID) and
/// where it is (`at`).  Nothing is mounted over the root's /run, which may
/// hold files (the installer's, F1): the backup reads them as they are.  No
/// --allow-uncovered needed; close takes it all away, the ESPs first.
#[test]
fn esp_copies_are_mounted_on_the_stick_and_backed_up_d9() {
    let f = esp_machine(
        &[
            ("etc/fstab", "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /boot/efi vfat umask=0077 0 1\n"),
            ("boot/efi/.k", ""),
            ("run/subiquity/left-by-installer", "x"),
        ],
        true,
        "",
    );
    let (c, v) = open(&f, &opts(&["vda", "vdb", "vdc"], &[]));
    ok_or_show(c, &v, &f);
    let dir = format!("{WORK}/esp");
    let b = format!("{dir}/{PU_B}");
    let cc = format!("{dir}/{PU_C}");
    assert_eq!(
        f.mounted(),
        [ALT.to_string(), format!("{ALT}/boot/efi"), dir.clone(), b.clone(), cc.clone()]
    );
    assert_eq!(
        extra_kinds(&v),
        [
            ("esp_copy".to_string(), format!("/run/bko-esp/{PU_B}")),
            ("esp_copy".to_string(), format!("/run/bko-esp/{PU_C}"))
        ]
    );
    let ats: Vec<&str> = v
        .get_arr("extra")
        .unwrap()
        .iter()
        .filter_map(|e| e.get_str("at"))
        .collect();
    assert_eq!(ats, [b.as_str(), cc.as_str()]);
    // Our tmpfs first, then the copies, read as fstab's ESP; nothing over
    // the root's /run, no metadata copied onto anything.
    let tmpfs = f.index(&format!("mount -t tmpfs -o size=1m,nr_inodes=4096,mode=0700 bko-esp {dir}"));
    assert!(tmpfs < f.index(&format!("mount -t vfat -o ro,umask=0077,utf8 /dev/vdb1 {b}")));
    assert!(f.called(&format!("mount -t vfat -o ro,umask=0077,utf8 /dev/vdc1 {cc}")));
    assert!(!f.mounted().iter().any(|m| m.starts_with(&format!("{ALT}/run"))));
    for w in ["stat -c", "getfattr", "setfattr", "touch"] {
        assert!(!f.called(w), "ran {w}");
    }
    // The document's mounts are the tree's only.
    let targets: Vec<&str> = v
        .get_arr("mounts")
        .unwrap()
        .iter()
        .filter_map(|m| m.get_str("target"))
        .collect();
    assert_eq!(targets, ["/", "/boot/efi"]);
    // The state names them for the dump and the backup.
    let st = super::state::State::load(&f, STATE).unwrap().unwrap();
    assert_eq!(
        st.tree_esps
            .iter()
            .map(|e| (e.dev.as_str(), e.path.as_str(), e.at.as_str()))
            .collect::<Vec<_>>(),
        [
            ("vdb1", format!("/run/bko-esp/{PU_B}").as_str(), b.as_str()),
            ("vdc1", format!("/run/bko-esp/{PU_C}").as_str(), cc.as_str())
        ]
    );
    assert_eq!(st.tree_esps[0].options, "ro,umask=0077,utf8");
    assert!(v.get_arr("unmounted").unwrap().is_empty(), "{}", v.pretty());
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda", "/dev/vdb", "/dev/vdc"]);
    // The ESPs off before our tmpfs.
    let calls = f.calls.borrow();
    let off = |t: &str| calls.iter().rposition(|c| *c == format!("umount {t}")).unwrap();
    assert!(off(&b) < off(&dir) && off(&cc) < off(&dir));
}

/// A root with no /run directory (the snapshot would get one it never
/// had), or whose own /run holds a bko-esp (the backup's would mix with
/// it), leaves the copies to coverage: refused, or listed.
#[test]
fn esp_copies_without_run_or_beside_the_roots_own_bko_esp() {
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /boot/efi vfat defaults 0 1\n";
    let f = esp_machine(&[("etc/fstab", fstab), ("boot/efi/.k", "")], true, "");
    let (c, v) = open(&f, &opts(&["vda", "vdb", "vdc"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "uncovered"), "{}", v.pretty());
    assert!(text.contains("/dev/vdb1 (vfat)") && text.contains("/dev/vdc1 (vfat)"), "{text}");
    assert!(!f.called("bko-esp"));
    all_closed(&f, &["/dev/vda", "/dev/vdb", "/dev/vdc"]);
    let f = esp_machine(&[("etc/fstab", fstab), ("boot/efi/.k", ""), ("run/bko-esp/x", "")], true, "");
    let (c, v) = open(&f, &opts(&["vda", "vdb", "vdc"], &[]));
    let (code, _) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "uncovered"), "{}", v.pretty());
    assert!(!f.called("mount -t tmpfs"));
    assert!(
        v.get_arr("notes")
            .unwrap()
            .iter()
            .any(|n| n.as_str().is_some_and(|s| s.contains("its own /run/bko-esp"))),
        "{}",
        v.pretty()
    );
    all_closed(&f, &["/dev/vda", "/dev/vdb", "/dev/vdc"]);
}

/// gpt-auto: no fstab line for the ESP; the root has the generator and a
/// /boot that isn't empty, so the ESP goes where gpt-auto puts it then:
/// /efi, with gpt-auto's umask.
#[test]
fn a_gpt_auto_esp_is_mounted_where_systemd_would() {
    let f = esp_machine(
        &[
            ("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n"),
            ("boot/vmlinuz-7.0", ""),
            ("usr/lib/systemd/system-generators/systemd-gpt-auto-generator", ""),
        ],
        false,
        "",
    );
    f.dirs.borrow_mut().insert(format!("{ALT}/efi"));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(extra_kinds(&v), [("esp_gpt_auto".to_string(), "/efi".to_string())]);
    assert!(f.called(&format!(
        "mount -t vfat -o ro,umask=0077,noexec,nosuid,nodev,utf8 /dev/vda1 {ALT}/efi"
    )));
    // Nothing in the generator's text and no library: umask, said so.
    assert!(gpt_note(&v).contains("no ESP mask found"), "{}", v.pretty());
    // A generator whose text holds the newer pair: its options.
    let f = gpt_auto_machine(&[]).words(
        &["grep", super::open::MASK_RE, &format!("{ALT}/{GEN}")],
        Out::text("fmask=0177,dmask=0077\n"),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(f.called(&format!(
        "mount -t vfat -o ro,fmask=0177,dmask=0077,noexec,nosuid,nodev,utf8 /dev/vda1 {ALT}/efi"
    )));
    // No generator: it isn't gpt-auto's, and nothing else claims it.
    let f = esp_machine(
        &[("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n"), ("boot/vmlinuz-7.0", "")],
        false,
        "",
    );
    f.dirs.borrow_mut().insert(format!("{ALT}/efi"));
    f.dirs.borrow_mut().insert(format!("{ALT}/run"));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(
        extra_kinds(&v),
        [(
            "esp_copy".to_string(),
            "/run/bko-esp/0a0a0a0a-0000-4000-8000-000000000001".to_string()
        )]
    );
}

const GEN: &str = "usr/lib/systemd/system-generators/systemd-gpt-auto-generator";

/// A gpt-auto machine as `a_gpt_auto_esp_is_mounted_where_systemd_would`'s
/// (/efi), the root holding FILES too.
fn gpt_auto_machine(files: &[(&str, &str)]) -> Fake {
    let mut root = vec![
        ("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n"),
        ("boot/vmlinuz-7.0", ""),
        (GEN, ""),
    ];
    root.extend_from_slice(files);
    let f = esp_machine(&root, false, "");
    f.dirs.borrow_mut().insert(format!("{ALT}/efi"));
    f
}

/// The open's note on gpt-auto's options.
fn gpt_note(v: &Value) -> String {
    v.get_arr("notes")
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .find(|n| n.contains("gpt-auto's options") || n.contains("no ESP mask found"))
        .unwrap_or_default()
        .to_string()
}

/// The `grep -o` of `MASK_RE` on the root's file REL answers T.
fn masks_in(f: Fake, rel: &str, t: &str) -> Fake {
    f.words(
        &["grep", super::open::MASK_RE, &format!("{ALT}/{rel}")],
        Out::text(t),
    )
}

/// The generator names the library LIB (its DT_NEEDED).
fn links(f: Fake, lib: &str) -> Fake {
    f.words(
        &["grep", super::open::SHARED_NAME_RE, &format!("{ALT}/{GEN}")],
        Out::text(&format!("{lib}\n")),
    )
}

/// H3 (stick-stacks, arch-gptauto): systemd 262 keeps gpt-auto's ESP masks
/// in libsystemd-shared, not the generator; the library the generator
/// names is searched (a leftover of another release is not), and its
/// fmask/dmask is what the ESP is mounted with: files 0600, as the running
/// system shows them.
#[test]
fn gpt_auto_masks_from_systemd_262s_shared_library() {
    let lib = "usr/lib/systemd/libsystemd-shared-262-1.so";
    let old = "usr/lib/systemd/libsystemd-shared-261-1.so";
    let f = gpt_auto_machine(&[(lib, ""), (old, "")]);
    let f = masks_in(f, old, "umask=0077\n");
    let f = masks_in(f, lib, "fmask=0177,dmask=0077\n");
    let f = links(f, "libsystemd-shared-262-1.so");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(f.called(&format!(
        "mount -t vfat -o ro,fmask=0177,dmask=0077,noexec,nosuid,nodev,utf8 /dev/vda1 {ALT}/efi"
    )));
    assert!(!f.called(&format!("{ALT}/{old}")));
    let n = gpt_note(&v);
    assert!(n.contains("fmask=0177,dmask=0077") && n.contains(&format!("/{lib}")), "{n}");
    // The extra entry records them (load mounts the restore's ESP with them).
    let e = &v.get_arr("extra").unwrap()[0];
    assert!(e.get_str("options").unwrap().contains("fmask=0177,dmask=0077"));
}

/// Debian's 257: libsystemd-shared in the multiarch directory, its text
/// holding the older umask; an old systemd's generator holding the umask
/// itself; a library found with no name in the generator, when it is the
/// only one.
#[test]
fn gpt_auto_masks_from_debians_library_and_old_generators() {
    let lib = "usr/lib/x86_64-linux-gnu/systemd/libsystemd-shared-257.so";
    let f = gpt_auto_machine(&[(lib, "")]);
    let f = masks_in(f, lib, "umask=0077\n");
    let f = links(f, "libsystemd-shared-257.so");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(f.called(&format!(
        "mount -t vfat -o ro,umask=0077,noexec,nosuid,nodev,utf8 /dev/vda1 {ALT}/efi"
    )));
    assert!(gpt_note(&v).contains("gpt-auto's options umask=0077"), "{}", v.pretty());
    // The generator's own umask (systemd before the library had it).
    let f = masks_in(gpt_auto_machine(&[]), GEN, "umask=0077\n");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(f.called("ro,umask=0077,noexec,nosuid,nodev,utf8 /dev/vda1"));
    assert!(gpt_note(&v).contains("gpt-auto's options umask=0077"), "{}", v.pretty());
    // No name in the generator: the one library there is.
    let lib = "usr/lib64/systemd/libsystemd-shared-258.so";
    let f = masks_in(gpt_auto_machine(&[(lib, "")]), lib, "fmask=0177,dmask=0077\n");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(f.called("ro,fmask=0177,dmask=0077,noexec,nosuid,nodev,utf8 /dev/vda1"));
    // ...but of two, none: nothing found, umask with the note.
    let two = "usr/lib64/systemd/libsystemd-shared-257.so";
    let f = masks_in(gpt_auto_machine(&[(lib, ""), (two, "")]), lib, "fmask=0177,dmask=0077\n");
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert!(f.called("ro,umask=0077,noexec,nosuid,nodev,utf8 /dev/vda1"));
    assert!(gpt_note(&v).contains("no ESP mask found"), "{}", v.pretty());
}

#[test]
fn esp_masks_and_shared_lib_names_parse_grep_output() {
    use super::open::{esp_masks, shared_lib_names};
    // The pair wins over a umask, in any file.
    assert_eq!(
        esp_masks(&["umask=0077\n", "fmask=0177,dmask=0077\n"]).as_deref(),
        Some("fmask=0177,dmask=0077")
    );
    assert_eq!(esp_masks(&["umask=0077\numask=0077\n"]).as_deref(), Some("umask=0077"));
    // Another value, the only one: parsed as it is.
    assert_eq!(esp_masks(&["umask=0022\n"]).as_deref(), Some("umask=0022"));
    assert_eq!(
        esp_masks(&["fmask=0133,dmask=0022\n"]).as_deref(),
        Some("fmask=0133,dmask=0022")
    );
    // Several: systemd's own, else none (ambiguous).
    assert_eq!(esp_masks(&["umask=0022\numask=0077\n"]).as_deref(), Some("umask=0077"));
    assert_eq!(esp_masks(&["umask=0022\numask=0002\n"]), None);
    assert_eq!(
        esp_masks(&["fmask=0133,dmask=0022\nfmask=0177,dmask=0077\n"]).as_deref(),
        Some("fmask=0177,dmask=0077")
    );
    // Nothing, or no mask grep -o could have matched.
    assert_eq!(esp_masks(&[]), None);
    assert_eq!(esp_masks(&["", "umask=0088\nfmask=0177\numask=00777\nfmask=0177,dmask=0077x\n"]), None);
    assert_eq!(
        shared_lib_names("libsystemd-shared-262-1.so\nlibsystemd-shared-262-1.so\nx/libsystemd-shared-1.so\nlibsystemd-shared-.so.1\n"),
        ["libsystemd-shared-262-1.so"]
    );
    assert!(shared_lib_names("").is_empty());
}

/// Solus: clr-boot-manager's ESP (its GPT name ESP) at /boot, which
/// nothing else mounts; over a /boot of the root that holds files, it goes
/// where it hides nothing (the tree's /run).
#[test]
fn clr_boot_managers_esp_is_mounted_at_boot() {
    let f = esp_machine(
        &[
            ("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n"),
            ("usr/bin/clr-boot-manager", ""),
        ],
        false,
        "ESP",
    );
    f.dirs.borrow_mut().insert(format!("{ALT}/boot"));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(extra_kinds(&v), [("esp_cbm".to_string(), "/boot".to_string())]);
    assert!(f.mounted().contains(&format!("{ALT}/boot")));
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
    let f = esp_machine(
        &[
            ("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n"),
            ("boot/stray", "x"),
            ("usr/bin/clr-boot-manager", ""),
        ],
        false,
        "ESP",
    );
    f.dirs.borrow_mut().insert(format!("{ALT}/run"));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(
        extra_kinds(&v),
        [(
            "esp_copy".to_string(),
            "/run/bko-esp/0a0a0a0a-0000-4000-8000-000000000001".to_string()
        )]
    );
    assert!(!f.mounted().contains(&format!("{ALT}/boot")));
}

/// vanilla3: ABRoot's init LV (abroot.json's thinInitVolume) at
/// /boot/init; the other root still listed, not mounted.
#[test]
fn abroot_init_is_mounted_at_boot_init_d9() {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda2", "part", "ext4").set("label", "vos-boot").uuid("VBOOT"))
        .kid(n("/dev/vda3", "part", "ext4").set("label", "vos-a").uuid("VA"))
        .kid(n("/dev/vda4", "part", "ext4").set("label", "vos-b").uuid("VB"))
        .kid(n("/dev/vda5", "part", "ext4").set("label", "vos-var").uuid("VV"))
        .kid(n("/dev/vda6", "part", "ext4").set("label", "vos-init").uuid("VI"))]);
    let grub = "set default=0\nmenuentry 'Vanilla OS' {\n  configfile \"/abroot/vos-b/grub.cfg\"\n}\nmenuentry 'Previous' {\n  configfile \"/abroot/vos-a/grub.cfg\"\n}\n";
    let root = [
        (
            "etc/fstab",
            "LABEL=vos-boot /boot ext4 defaults 0 2\nLABEL=vos-var /var ext4 defaults 0 2\n",
        ),
        ("etc/os-release", "ID=vanilla\n"),
        (
            "usr/share/abroot/abroot.json",
            "{\"thinProvisioning\": true, \"thinInitVolume\": \"vos-init\"}",
        ),
        ("boot/.k", ""),
        ("var/.k", ""),
    ];
    let f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .content("/dev/vda2", &[("grub/grub.cfg", grub)])
        .content("/dev/vda3", &root)
        .content("/dev/vda4", &root)
        .content("/dev/vda5", &[("lib/x", "")])
        .content("/dev/vda6", &[("vos-b/abroot.cfg", "")]);
    let (argv, out) = lsblk_s("/dev/vda2", "/dev/vda");
    let a: Vec<&str> = argv.iter().map(String::as_str).collect();
    let f = f.text(&a, &out);
    let f = clean_ext(
        f,
        &["/dev/vda2", "/dev/vda3", "/dev/vda4", "/dev/vda5", "/dev/vda6"],
    );
    f.dirs.borrow_mut().insert(format!("{ALT}/boot/init"));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(
        extra_kinds(&v),
        [("abroot_init".to_string(), "/boot/init".to_string())]
    );
    assert!(f.called(&format!("mount -t ext4 -o ro,noload /dev/vda6 {ALT}/boot/init")));
    assert!(
        v.get_arr("unmounted")
            .unwrap()
            .iter()
            .any(|u| u.get_str("name") == Some("/dev/vda3"))
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// The state's tree_esps: only plain kernel names and paths right under
/// /run/bko-esp, and an `at` (where the stick has it mounted) that is an
/// absolute path with no `..`; an older state without them reads as none.
#[test]
fn state_tree_esps_are_checked_when_read() {
    let v = crate::json::parse(
        r#"{"tree_esps": [{"dev": "vdb1", "path": "/run/bko-esp/0b0b", "options": "ro,utf8", "at": "/run/bko-holt/source/esp/0b0b"},
            {"dev": "vde1", "path": "/run/bko-esp/0e0e", "at": "/run/x/../../etc"},
            {"dev": "../sda", "path": "/run/bko-esp/x"},
            {"dev": "vdc1", "path": "/run/bko-esp/../../etc"},
            {"dev": "vdd1", "path": "/boot/efi"}]}"#,
    )
    .unwrap();
    let e = super::state::tree_esps_of(&v);
    assert_eq!(e.len(), 1);
    assert_eq!((e[0].dev.as_str(), e[0].options.as_str()), ("vdb1", "ro,utf8"));
    assert_eq!(e[0].at, "/run/bko-holt/source/esp/0b0b");
    assert!(super::state::tree_esps_of(&crate::json::parse("{}").unwrap()).is_empty());
}

/// The state's tree_bes (F6): only plain dataset names, paths under
/// /run/bko-be and absolute `at`s, none with a `.` or `..` component; an
/// older state without them reads as none.
#[test]
fn state_tree_bes_are_checked_when_read() {
    let v = crate::json::parse(
        r#"{"tree_bes": [{"dataset": "rpool/ROOT/old", "path": "/run/bko-be/old", "options": "ro,zfsutil", "at": "/run/bko-holt/source/be/old"},
            {"dataset": "rpool/ROOT/old/var", "path": "/run/bko-be/old/var", "at": "/run/bko-holt/source/be/old/var"},
            {"dataset": "rpool/ROOT/x", "path": "/run/bko-be/x", "at": "/run/x/../../etc"},
            {"dataset": "rpool/../x", "path": "/run/bko-be/x", "at": "/x"},
            {"dataset": "rpool/ROOT/a b", "path": "/run/bko-be/a b", "at": "/x/a b"},
            {"dataset": "rpool/ROOT/y", "path": "/run/bko-be/../y", "at": "/x"},
            {"dataset": "rpool/ROOT/z", "path": "/boot", "at": "/x"},
            {"dataset": "rpool/ROOT/w", "path": "/run/bko-be/w", "at": "x"}]}"#,
    )
    .unwrap();
    let b = super::state::tree_bes_of(&v);
    assert_eq!(
        b.iter()
            .map(|b| (b.dataset.as_str(), b.options.as_str()))
            .collect::<Vec<_>>(),
        [("rpool/ROOT/old", "ro,zfsutil"), ("rpool/ROOT/old/var", "ro")]
    );
    assert_eq!(b[1].at, "/run/bko-holt/source/be/old/var");
    assert!(super::state::tree_bes_of(&crate::json::parse("{}").unwrap()).is_empty());
}

/// Puppy Linux (crate::puppy): an ext4 with a frugal install and no fstab
/// is no installed root; `source open` says so, names it and the way it is
/// read offline (`dump --disk`), and closes everything.
#[test]
fn a_puppy_frugal_install_is_refused_with_the_way_to_read_it() {
    let d = "trixiepup64w";
    let f = esp_machine(
        &[
            (&format!("{d}/vmlinuz"), ""),
            (&format!("{d}/initrd.gz"), ""),
            (&format!("{d}/puppy_dpupt64w_2606.sfs"), ""),
            (&format!("{d}/dpupt64wsave/upper/etc/hostname"), "pup\n"),
        ],
        false,
        "",
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "puppy_frugal"), "{}", v.pretty());
    assert!(text.contains("/dev/vda2:/trixiepup64w") && text.contains("dump --disk"), "{text}");
    all_closed(&f, &["/dev/vda"]);
    // Without the puppy sfs it is no frugal install: no root, as before.
    let f = esp_machine(&[(&format!("{d}/vmlinuz"), ""), (&format!("{d}/initrd.gz"), "")], false, "");
    let (_, v) = open(&f, &opts(&["vda"], &[]));
    assert_eq!(refusal(&v).0, "no_root", "{}", v.pretty());
}

/// ZimaOS (crate::zimaos): its partitions (fixed PARTUUIDs) and no
/// installed root; `source open` says so and the way it is read offline
/// (`dump --disk`), and closes everything.
#[test]
fn zimaos_is_refused_with_the_way_to_read_it() {
    zimaos_refused_with(&[(".log/x", "")]);
}

/// `ZimaOS`'s fixed PARTUUIDs are conclusive: an `EasyOS` working dir or a
/// Puppy frugal install on its casaos-data doesn't make it either.
#[test]
fn zimaos_is_told_before_an_easyos_dir_or_a_puppy_frugal_install_on_it() {
    zimaos_refused_with(&[
        (".log/x", ""),
        ("easyos/vmlinuz", ""),
        ("easyos/initrd", ""),
        (
            "easyos/sfs/easyos/devuan/excalibur/easy_7.5.3_amd64.sfs",
            "",
        ),
        ("easyos/releases/easy-7.5.3/vmlinuz", ""),
        ("pup/vmlinuz", ""),
        ("pup/initrd.gz", ""),
        ("pup/puppy_dpupt64w_2606.sfs", ""),
    ]);
}

/// A `ZimaOS` disk whose casaos-data (p8) holds P8 is refused as zimaos.
fn zimaos_refused_with(p8: &[(&str, &str)]) {
    use crate::zimaos::{GUIDS, NAMES};
    let p = |k: usize, fs: &str| {
        n(&format!("/dev/vda{}", k + 1), "part", fs)
            .set("partuuid", GUIDS[k].to_ascii_uppercase())
            .set("partlabel", NAMES[k])
    };
    let disks = vec![
        n("/dev/vda", "disk", "")
            .set("serial", "ZIMA1")
            .kid(p(0, "vfat").uuid("5A49-4D41"))
            .kid(p(2, "squashfs"))
            .kid(p(6, "ext4").uuid("O1"))
            .kid(p(7, "ext4").uuid("D1")),
    ];
    let t = tree(&disks);
    let mut all = vec![stick()];
    all.extend(disks.iter().cloned());
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&tree(&all)))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .content("/dev/vda7", &[("upper_etc/hostname", "zima\n")])
        .content("/dev/vda8", p8);
    for d in ["/dev/vda1", "/dev/vda3", "/dev/vda7", "/dev/vda8"] {
        let (argv, out) = lsblk_s(d, "/dev/vda");
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        f = f.text(&a, &out);
    }
    let f = clean_ext(f, &["/dev/vda7", "/dev/vda8"]);
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "zimaos"), "{}", v.pretty());
    assert!(
        text.contains("/dev/vda1") && text.contains("/dev/vda8") && text.contains("dump --disk"),
        "{text}"
    );
    all_closed(&f, &["/dev/vda"]);
}

/// EasyOS (crate::easyos): an ext4 with its working directory and no
/// fstab is no installed root; `source open` says so and how it is read.
#[test]
fn an_easyos_working_partition_is_refused_with_the_way_to_read_it() {
    let f = esp_machine(
        &[
            ("easyos/vmlinuz", ""),
            ("easyos/initrd", ""),
            ("easyos/sfs/easyos/devuan/excalibur/easy_7.5.3_amd64.sfs", ""),
            ("easyos/releases/easy-7.5.3/vmlinuz", ""),
            ("easyos/.session/session1/etc/hostname", "easy\n"),
        ],
        false,
        "",
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "easyos_wkg"), "{}", v.pretty());
    assert!(text.contains("/dev/vda2:/easyos") && text.contains("dump --disk"), "{text}");
    all_closed(&f, &["/dev/vda"]);
}

/// `close::release` over a fake /proc: the first process found in a
/// namespace (a udev worker) is gone before nsenter opens it; the next
/// process in that namespace (udevd) takes the tree out instead.  Each
/// namespace is still done once (500, a second live process in udevd's,
/// isn't entered again), and our own never (600, in ours, has the tree).
#[test]
fn release_survives_a_process_gone() {
    struct P {
        procs: RefCell<BTreeMap<String, String>>,
        calls: RefCell<Vec<String>>,
    }
    impl Host for P {
        fn run(&self, argv: &[&str]) -> Out {
            // nsenter -t PID ...: the worker is gone by then.
            if argv[2] == "27677" {
                self.procs.borrow_mut().remove("27677");
                return Out::fail(1, "nsenter: cannot open /proc/27677/ns/mnt: No such file or directory");
            }
            self.calls.borrow_mut().push(argv.join(" "));
            Out::text("")
        }
        fn read(&self, path: &str) -> Option<String> {
            let pid = path.strip_prefix("/proc/")?.strip_suffix("/mountinfo")?;
            self.procs.borrow().get(pid)?;
            Some("22 1 0:40 / /mnt/bko-src rw - ext4 /dev/vda2 rw\n".into())
        }
        fn read_dev(&self, _: &str, _: usize) -> Option<Vec<u8>> {
            None
        }
        fn direct(&self, _: &str) -> Option<Box<dyn crate::bytes::ByteSource>> {
            None
        }
        fn lexists(&self, _: &str) -> bool {
            false
        }
        fn is_real_dir(&self, _: &str) -> bool {
            false
        }
        fn readlink(&self, path: &str) -> Option<String> {
            if path == "/proc/self/ns/mnt" {
                return Some("mnt:[1]".into());
            }
            let pid = path.strip_prefix("/proc/")?.strip_suffix("/ns/mnt")?;
            self.procs.borrow().get(pid).cloned()
        }
        fn realpath(&self, _: &str) -> Option<String> {
            None
        }
        fn list(&self, path: &str) -> Vec<String> {
            assert_eq!(path, "/proc");
            ["27677", "464", "468", "500", "600", "self"].map(String::from).to_vec()
        }
        fn mkdir(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn write_private(&self, _: &str, _: &str, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn remove(&self, _: &str) {}
        fn lock(&self, _: &str) -> Result<Option<Box<dyn std::any::Any>>, String> {
            Ok(None)
        }
        fn key_problem(&self, _: &str) -> Option<String> {
            None
        }
        fn sleep(&self, _: u64) {}
        fn log(&self, _: &str) {}
    }
    let h = P {
        procs: RefCell::new(
            [
                ("27677", "mnt:[2]"),
                ("464", "mnt:[3]"),
                ("468", "mnt:[2]"),
                ("500", "mnt:[2]"),
                ("600", "mnt:[1]"),
            ]
                .map(|(p, n)| (p.to_string(), n.to_string()))
                .into(),
        ),
        calls: RefCell::new(Vec::new()),
    };
    super::close::release(&h, &["/mnt/bko-src".to_string()]);
    assert_eq!(
        *h.calls.borrow(),
        [
            "nsenter -t 464 -m umount --recursive /mnt/bko-src",
            "nsenter -t 468 -m umount --recursive /mnt/bko-src",
        ]
    );
}

// ---- audit 2026-12-14: what `source open` takes and passes over -------------------

/// One btrfs (vda2) with /boot on ext4 (vda1).  DEF is get-default's
/// line, LIST `subvolume list -q`'s.  ROOTS are the subvolumes holding an
/// installed system (ID, path, the subvolume its fstab and kernel line
/// boot), each with its own path in etc/hostname.  BOOTED is the ID a
/// mount with fstab's own `subvol=` gets.
fn btrfs_roots(def: &str, list: &str, roots: &[(u64, &str, &str)], booted: u64) -> Fake {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "ext4").uuid("BOOT"))
        .kid(n("/dev/vda2", "part", "btrfs").uuid("FS1"))]);
    let top = format!("{WORK}/top-FS1");
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .text(&["btrfs", "inspect-internal", "dump-super", "/dev/vda2"], "csum_type\t0 (crc32c)\nmagic\t\t_BHRfS_M [match]\nfsid\t\tFS1\nlog_root\t0\nnum_devices\t1\n")
        .text(&["btrfs", "subvolume", "get-default", &top], def)
        .text(&["btrfs", "subvolume", "list", "-q", &top], list)
        .text(&["btrfs", "inspect-internal", "rootid", ALT], &format!("{booted}\n"))
        .content("/dev/vda2", &[("@home/m/x", "")]);
    let mut grub = String::new();
    for &(id, path, boots) in roots {
        let fstab = format!(
            "UUID=FS1 / btrfs subvol={boots} 0 0\nUUID=BOOT /boot ext4 defaults 1 2\nUUID=FS1 /home btrfs subvol=@home 0 0\n"
        );
        f = f.content(
            "/dev/vda2",
            &[
                (&format!("{path}/etc/fstab"), &fstab),
                (&format!("{path}/etc/os-release"), "ID=arch\n"),
                (&format!("{path}/etc/hostname"), path),
                (&format!("{path}/boot/.k"), ""),
                (&format!("{path}/home/.k"), ""),
            ],
        );
        let _ = writeln!(
            grub,
            "linux /vmlinuz root=UUID=FS1 ro rootflags=subvol={boots}"
        );
        f.subvol_ids.insert(id, path.to_string());
    }
    let mut f = f.content("/dev/vda1", &[("vmlinuz", ""), ("grub/grub.cfg", &grub)]);
    for d in ["/dev/vda1", "/dev/vda2"] {
        let (argv, out) = lsblk_s(d, "/dev/vda");
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        f = f.text(&a, &out);
    }
    clean_ext(f, &["/dev/vda1"])
}

#[test]
fn a_rolled_back_btrfs_root_is_opened_not_the_one_moved_aside() {
    // `mv @ @.broken; btrfs subvolume snapshot @snapshots/1 @` (a Timeshift
    // restore leaves the same shape): the / that boots is a snapshot, the old
    // root it replaced is not, and both hold fstab and os-release.
    let f = btrfs_roots(
        "ID 5 (FS_TREE)\n",
        "ID 256 gen 9 top level 5 parent_uuid - path @.broken\n\
         ID 257 gen 9 top level 5 parent_uuid - path @home\n\
         ID 258 gen 9 top level 5 parent_uuid 1-2 path @snapshots/1\n\
         ID 259 gen 9 top level 5 parent_uuid 3-4 path @\n",
        &[
            (256, "@.broken", "@"),
            (258, "@snapshots/1", "@"),
            (259, "@", "@"),
        ],
        259,
    );
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(
        (
            v.str_at(&["root", "subvol"]),
            f.read(&format!("{ALT}/etc/hostname")).as_deref(),
        ),
        (Some("@"), Some("@")),
        "(root.subvol, etc/hostname of the tree's /): {}",
        v.pretty()
    );
}

#[test]
fn the_btrfs_default_subvolume_doesnt_overrule_fstab_and_the_kernel_line() {
    // What boots is what fstab and rootflags=subvol= name, wherever
    // `set-default` (or `snapper rollback`) left the default.
    let outcome = |f: Fake| {
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        match v.str_at(&["root", "subvol"]) {
            Some(s) if c == 0 => s.to_string(),
            _ => refusal(&v).0,
        }
    };
    let set_default = |def: &str| {
        btrfs_roots(
            def,
            "ID 256 gen 9 top level 5 parent_uuid - path @\n\
             ID 257 gen 9 top level 5 parent_uuid - path @home\n\
             ID 258 gen 9 top level 5 parent_uuid 1-2 path @snapshots/1/snapshot\n",
            &[(256, "@", "@"), (258, "@snapshots/1/snapshot", "@")],
            256,
        )
    };
    // Two distributions on one btrfs are two installed systems.
    let two = |def: &str| {
        btrfs_roots(
            def,
            "ID 256 gen 9 top level 5 parent_uuid - path @arch\n\
             ID 257 gen 9 top level 5 parent_uuid - path @fedora\n\
             ID 258 gen 9 top level 5 parent_uuid - path @home\n",
            &[(256, "@arch", "@arch"), (257, "@fedora", "@fedora")],
            256,
        )
    };
    let got = [
        outcome(set_default("ID 5 (FS_TREE)\n")),
        outcome(set_default(
            "ID 258 gen 9 top level 5 path @snapshots/1/snapshot\n",
        )),
        outcome(two("ID 5 (FS_TREE)\n")),
        outcome(two("ID 256 gen 9 top level 5 path @arch\n")),
    ];
    // The same two disks, each with the default at the top and moved.
    assert_eq!(got, ["@", "@", "two_roots", "two_roots"]);
}

#[test]
fn the_btrfs_root_is_the_one_the_boot_entries_name_else_refused_when_unclear() {
    let outcome = |f: &Fake| {
        let (c, v) = open(f, &opts(&["vda"], &[]));
        match v.str_at(&["root", "subvol"]) {
            Some(s) if c == 0 => s.to_string(),
            _ => refusal(&v).0,
        }
    };
    let rolled_back = || {
        btrfs_roots(
            "ID 5 (FS_TREE)\n",
            "ID 256 gen 9 top level 5 parent_uuid - path @.broken\n\
             ID 257 gen 9 top level 5 parent_uuid - path @home\n\
             ID 258 gen 9 top level 5 parent_uuid 1-2 path @snapshots/1\n\
             ID 259 gen 9 top level 5 parent_uuid 3-4 path @\n",
            &[
                (256, "@.broken", "@"),
                (258, "@snapshots/1", "@"),
                (259, "@", "@"),
            ],
            259,
        )
    };
    // The separate /boot's are read, also when its line has a slash more.
    let slash = "UUID=FS1 / btrfs subvol=@ 0 0\nUUID=BOOT /boot/ ext4 defaults 1 2\nUUID=FS1 /home btrfs subvol=@home 0 0\n";
    let slash = rolled_back().content(
        "/dev/vda2",
        &["@.broken", "@snapshots/1", "@"]
            .map(|r| format!("{r}/etc/fstab"))
            .each_ref()
            .map(|p| (p.as_str(), slash)),
    );
    let (c, v) = open(&slash, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &slash);
    assert_eq!(v.str_at(&["root", "subvol"]), Some("@"));
    // No kernel command line to read (a UKI's is in the EFI binary): the
    // moved-aside root's fstab mounts / from @, which holds a root too.
    let unread = rolled_back().content("/dev/vda1", &[("grub/grub.cfg", "")]);
    let (_, v) = open(&unread, &opts(&["vda"], &[]));
    let (code, text) = refusal(&v);
    assert_eq!(code, "two_roots", "{}", v.pretty());
    assert!(text.contains("@.broken") && text.contains("mounts / from @"), "{text}");
    // A line whose root= is another filesystem boots another system.
    let other = rolled_back().content(
        "/dev/vda1",
        &[(
            "grub/grub.cfg",
            "linux /vmlinuz root=UUID=FS1 rootflags=subvol=@\nlinux /vmlinuz root=UUID=BOOT rootflags=subvol=@snapshots/1\n",
        )],
    );
    // The old root deleted after the rollback: only snapshots hold a root
    // (no_root before), the boot entries name @.
    let deleted = btrfs_roots(
        "ID 5 (FS_TREE)\n",
        "ID 257 gen 9 top level 5 parent_uuid - path @home\n\
         ID 258 gen 9 top level 5 parent_uuid 1-2 path @snapshots/1\n\
         ID 259 gen 9 top level 5 parent_uuid 3-4 path @\n",
        &[(258, "@snapshots/1", "@"), (259, "@", "@")],
        259,
    );
    // openSUSE with systemd-boot: an entry for each snapshot, / by the
    // default subvolume (no subvol= in fstab), the first install's root
    // not a snapshot.
    let suse_fstab = "UUID=FS1 / btrfs defaults 0 0\nUUID=BOOT /boot ext4 defaults 1 2\n";
    let suse = btrfs_roots(
        "ID 260 gen 9 top level 256 path @/.snapshots/5/snapshot\n",
        "ID 256 gen 9 top level 5 parent_uuid - path @\n\
         ID 257 gen 9 top level 256 parent_uuid - path @/.snapshots/1/snapshot\n\
         ID 260 gen 9 top level 256 parent_uuid 5-6 path @/.snapshots/5/snapshot\n",
        &[
            (257, "@/.snapshots/1/snapshot", "@/.snapshots/1/snapshot"),
            (260, "@/.snapshots/5/snapshot", "@/.snapshots/5/snapshot"),
        ],
        260,
    )
    .content(
        "/dev/vda2",
        &[
            ("@/.snapshots/1/snapshot/etc/fstab", suse_fstab),
            ("@/.snapshots/5/snapshot/etc/fstab", suse_fstab),
        ],
    );
    // The same with GRUB, which names no subvolume: the default boots.
    let mut suse_grub = btrfs_roots(
        "ID 260 gen 9 top level 256 path @/.snapshots/5/snapshot\n",
        "ID 256 gen 9 top level 5 parent_uuid - path @\n\
         ID 257 gen 9 top level 256 parent_uuid - path @/.snapshots/1/snapshot\n\
         ID 260 gen 9 top level 256 parent_uuid 5-6 path @/.snapshots/5/snapshot\n",
        &[(260, "@/.snapshots/5/snapshot", "x")],
        260,
    )
    .content(
        "/dev/vda2",
        &[("@/.snapshots/5/snapshot/etc/fstab", suse_fstab)],
    )
    .content("/dev/vda1", &[("grub/grub.cfg", "linux /vmlinuz root=UUID=FS1 ro\n")]);
    // A mount without subvol= gets the default.
    let mut suse = suse;
    for f in [&mut suse, &mut suse_grub] {
        f.default_sub
            .insert("/dev/vda2".into(), "@/.snapshots/5/snapshot".into());
    }
    assert_eq!(
        [
            outcome(&other),
            outcome(&deleted),
            outcome(&suse),
            outcome(&suse_grub)
        ],
        ["@", "@", "@/.snapshots/5/snapshot", "@/.snapshots/5/snapshot"]
    );
}

#[test]
fn a_legacy_or_none_zfs_dataset_fstab_doesnt_name_isnt_passed_over_in_silence() {
    // rpool/varlog, mountpoint=legacy, mounted at /var/log by a systemd
    // var-log.mount unit and not by fstab; rpool/old, mountpoint=none.  Each
    // must be mounted, stop the run or at least be named (stick-stacks.md
    // section 1); load makes every dataset of the layout.
    let f = zfs_fake("ONLINE").zfs_list(
        "name,canmount,mountpoint,keystatus,mounted",
        &format!("rpool\toff\tnone\t-\tno\nrpool/ROOT/void\tnoauto\t{ALT}\tavailable\tyes\nrpool/ROOT/old\tnoauto\t{ALT}\tavailable\tno\nrpool/home\ton\t{ALT}/home\tavailable\tno\nrpool/varlog\ton\tlegacy\t-\tno\nrpool/old\ton\tnone\t-\tno\n"),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    let doc = v.compact();
    let unnamed: Vec<&str> = ["rpool/varlog", "rpool/old"]
        .into_iter()
        .filter(|ds| !doc.contains(ds))
        .collect();
    assert_eq!(unnamed, Vec::<&str>::new(), "exit {c}: {}", v.pretty());
}

#[test]
fn legacy_and_none_datasets_are_looked_into_and_those_with_files_listed() {
    let f = zfs_fake("ONLINE")
        .zfs_list(
            "name,canmount,mountpoint,keystatus,mounted",
            &format!(
                "rpool\toff\tnone\t-\tno\nrpool/ROOT/void\tnoauto\t{ALT}\tavailable\tyes\nrpool/ROOT/old\tnoauto\t{ALT}\tavailable\tno\n\
                 rpool/home\ton\t{ALT}/home\tavailable\tno\nrpool/varlog\ton\tlegacy\t-\tno\nrpool/lxd\tnoauto\tlegacy\t-\tno\nrpool/empty\ton\tnone\t-\tno\n\
                 rpool/locked\ton\tlegacy\tunavailable\tno\nrpool/bad\ton\tnone\t-\tno\nrpool/lf\ton\tlegacy\t-\tno\nrpool/gone\toff\tlegacy\t-\tno\n"
            ),
        )
        .content(
            "rpool/ROOT/void",
            &[
                ("etc/fstab", "UUID=EF /boot/efi vfat defaults 0 0\nrpool/lf /opt/lf zfs defaults 0 0\n"),
                ("opt/lf/.k", ""),
            ],
        )
        .content("rpool/varlog", &[("syslog", "")])
        .content("rpool/lxd", &[("c1/rootfs/etc/hostname", "")])
        .content("rpool/lf", &[("x", "")])
        .words(&["mount", "-t", "zfs", "rpool/bad"], Out::fail(1, "cannot mount"));
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let un: Vec<(String, String)> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .map(|u| {
            (
                u.get_str("name").unwrap_or_default().to_string(),
                u.get_str("why").unwrap_or_default().to_string(),
            )
        })
        .filter(|u| u.0 != "rpool/ROOT/old")
        .collect();
    let names: Vec<&str> = un.iter().map(|u| u.0.as_str()).collect();
    // The fstab line's is mounted; canmount=off is never mounted (the
    // container datasets), as before.
    assert_eq!(names, ["rpool/varlog", "rpool/lxd", "rpool/locked", "rpool/bad"], "{un:?}");
    assert!(un[0].1.contains("mountpoint=legacy") && un[0].1.contains("holds files"), "{un:?}");
    assert!(un[2].1.contains("key isn't loaded"), "{un:?}");
    assert!(un[3].1.contains("mountpoint=none") && un[3].1.contains("won't mount"), "{un:?}");
    let notes = v.get_arr("notes").unwrap();
    assert!(
        notes.iter().any(|n| n.compact().contains("rpool/empty") && n.compact().contains("no files")),
        "{}",
        v.pretty()
    );
    assert!(f.called("mount -t zfs -o ro,zfsutil rpool/empty"));
    assert!(f.called("mount -t zfs -o ro rpool/varlog"));
    assert_eq!(
        f.mounted(),
        [
            ALT.to_string(),
            format!("{ALT}/boot/efi"),
            format!("{ALT}/home"),
            format!("{ALT}/opt/lf")
        ]
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// The list of the pool's volumes, each with its size in bytes.
const ZFS_VOLUMES: &[&str] = &[
    "zfs",
    "list",
    "-r",
    "-H",
    "-p",
    "-o",
    "name,volsize",
    "-t",
    "volume",
    "rpool",
];

#[test]
fn zfs_volumes_are_listed_as_not_backed_up_with_their_size() {
    // A VM's disk and a swap, which a backup of files hasn't; Ubuntu's
    // keystore is opened for its key.
    let f = zfs_fake("ONLINE").text(
        ZFS_VOLUMES,
        "rpool/data/vm-100-disk-0\t34359738368\nrpool/keystore\t20971520\nrpool/swap\t4402341478\n",
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let volumes: Vec<(&str, &str)> = v
        .get_arr("unmounted")
        .unwrap()
        .iter()
        .filter(|u| u.get_str("kind") == Some("volume"))
        .map(|u| (u.get_str("name").unwrap(), u.get_str("why").unwrap()))
        .collect();
    assert_eq!(
        volumes,
        [
            (
                "rpool/data/vm-100-disk-0",
                "a ZFS volume of 32 GiB: not backed up; a restore makes it again, empty"
            ),
            (
                "rpool/swap",
                "a ZFS volume of 4.1 GiB: not backed up; a restore makes it again, empty"
            ),
        ]
    );
    // Volumes that can't be listed stop nothing: a note says so.
    let f = zfs_fake("ONLINE").exact(
        &key(ZFS_VOLUMES),
        Out::fail(1, "cannot iterate filesystems: I/O error"),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let notes = v.get_arr("notes").unwrap();
    assert!(
        notes.iter().any(|n| {
            let n = n.as_str().unwrap();
            n.contains("volumes") && n.contains("I/O error")
        }),
        "{}",
        v.pretty()
    );
}

#[test]
fn an_fstab_line_on_a_zfs_volume_is_refused_for_what_it_is_or_listed() {
    // An ext4 for Docker on a volume of its own, named as the volume, as a
    // partition of it and by its UUID, whose link leads to the volume too;
    // and in a LUKS volume there, by crypttab's name for it.
    let fake = |spec: &str, options: &str| {
        zfs_fake("ONLINE")
            .text(ZFS_VOLUMES, "rpool/docker\t34359738368\n")
            .content(
                "rpool/ROOT/void",
                &[
                    (
                        "etc/fstab",
                        &format!("{spec} /var/lib/docker ext4 {options} 0 2\nUUID=EF /boot/efi vfat defaults 0 0\n"),
                    ),
                    ("etc/crypttab", "vault /dev/zvol/rpool/docker none luks\nvault2 UUID=DOCK none luks\ndonn\u{e9}es UUID=DOCK none luks\nloop /dev/mapper/loop\n"),
                    ("var/lib/docker/.k", ""),
                ],
            )
            .real("/dev/zvol/rpool/docker", "/dev/zd16")
            .real("/dev/zvol/rpool/docker-part1", "/dev/zd16p1")
            .real("/dev/disk/by-uuid/DOCK", "/dev/zd16")
            .real("/dev/disk/by-label/my\\x20docker", "/dev/zd16p1")
    };
    let mut o = opts(&["vda"], &[("rpool/ROOT", "/run/k")]);
    for spec in [
        "/dev/zvol/rpool/docker",
        "/dev/zvol/rpool/docker-part1",
        "UUID=DOCK",
        "LABEL=my\\040docker",
        "/dev/mapper/vault",
        "/dev/mapper/vault2",
        r"/dev/mapper/donn\xc3\xa9es",
    ] {
        o.allow_uncovered = false;
        let f = fake(spec, "defaults");
        let (c, v) = open(&f, &o);
        let (code, text) = refusal(&v);
        assert_eq!((c, code.as_str()), (1, "zfs_unhandled"), "{spec}: {text}");
        assert!(
            text.contains("/var/lib/docker") && text.contains("on the ZFS volume rpool/docker"),
            "{spec}: {text}"
        );
        assert!(!text.contains("left out"), "{spec}: {text}");
        all_closed(&f, &["/dev/vda"]);
        // Listed, for what it is: with --allow-uncovered, and where a
        // device that isn't here stops nothing either.
        for (options, allow) in [("defaults", true), ("noauto", false), ("nofail", false)] {
            o.allow_uncovered = allow;
            let f = fake(spec, options);
            let (c, v) = open(&f, &o);
            ok_or_show(c, &v, &f);
            let un = v.get_arr("unmounted").unwrap();
            let line = un
                .iter()
                .find(|u| u.compact().contains("/var/lib/docker"))
                .unwrap_or_else(|| panic!("{spec} {options}: {}", v.pretty()));
            let why = line.get_str("why").unwrap();
            assert!(
                why.contains("on the ZFS volume rpool/docker"),
                "{spec} {options}: {why}"
            );
            assert!(!why.contains("isn't here"), "{spec} {options}: {why}");
        }
    }
    // Another mapping isn't here.
    o.allow_uncovered = false;
    for spec in ["/dev/mapper/other", "/dev/mapper/loop"] {
        let (code, _) = refusal(&open(&fake(spec, "defaults"), &o).1);
        assert_eq!(code, "fstab_device_missing", "{spec}");
    }
}

/// `zfs_fake` with /home an ext4 of its own (vda4) and, for rpool/home,
/// rpool/media at /home/media.  LEFTOVER: the root's filesystem still has a
/// home/media directory, under /home.
fn zfs_media_under_home(leftover: bool) -> Fake {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "vfat").uuid("EF"))
        .kid(n("/dev/vda3", "part", "zfs_member"))
        .kid(n("/dev/vda4", "part", "ext4").uuid("HOME"))]);
    let mut f = zfs_fake("ONLINE")
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .zfs_list(
            "name,canmount,mountpoint,keystatus,mounted",
            &format!("rpool\toff\tnone\t-\tno\nrpool/ROOT/void\tnoauto\t{ALT}\tavailable\tyes\nrpool/ROOT/old\tnoauto\t{ALT}\tavailable\tno\nrpool/media\ton\t{ALT}/home/media\tavailable\tno\n"),
        )
        .content("rpool/ROOT/void", &[("etc/fstab", "UUID=EF /boot/efi vfat defaults 0 0\nUUID=HOME /home ext4 defaults 0 2\n")])
        .content("rpool/media", &[("film", "")])
        .content("/dev/vda4", &[("media/.k", ""), ("m/x", "")]);
    if leftover {
        f = f.content("rpool/ROOT/void", &[("home/media/.k", "")]);
    }
    f.zfs_mp
        .insert("rpool/media".into(), format!("{ALT}/home/media"));
    let (argv, out) = lsblk_s("/dev/vda4", "/dev/vda");
    let a: Vec<&str> = argv.iter().map(String::as_str).collect();
    let f = f.text(&a, &out);
    clean_ext(f, &["/dev/vda4"])
}

#[test]
fn a_zfs_dataset_below_an_fstab_mount_point_isnt_hidden_under_it() {
    let outcome = |leftover: bool| {
        let f = zfs_media_under_home(leftover);
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        let media = format!("{ALT}/home/media");
        // A later mount at a parent hides what was mounted below it.
        let m = f.mounted();
        let seen = m.iter().position(|t| *t == media).is_some_and(|i| {
            !m[i + 1..]
                .iter()
                .any(|t| media.starts_with(&format!("{t}/")))
        });
        (
            if c == 0 {
                "ok".to_string()
            } else {
                refusal(&v).0
            },
            seen,
            m,
        )
    };
    let (a, b) = (outcome(true), outcome(false));
    assert_eq!(
        [(a.0.as_str(), a.1), (b.0.as_str(), b.1)],
        [("ok", true), ("ok", true)],
        "(outcome, /home/media reachable), with and without the leftover directory; mounts in order: {:?} and {:?}",
        a.2,
        b.2
    );
}

/// `zfs_fake` with /home an ext4 of its own (vda4) and rpool/media at
/// /home/media (and, with CHILD, rpool/media/sub at /home/media/sub).
/// EXT4_DIR: the ext4 has a media directory; ROOT_DIR: the root's
/// filesystem has home/media under /home (zfs mount made it there when the
/// dataset was mounted before the ext4).
fn zfs_media_order(ext4_dir: bool, root_dir: bool, child: bool) -> Fake {
    let t = tree(&[n("/dev/vda", "disk", "")
        .kid(n("/dev/vda1", "part", "vfat").uuid("EF"))
        .kid(n("/dev/vda3", "part", "zfs_member"))
        .kid(n("/dev/vda4", "part", "ext4").uuid("HOME"))]);
    let mut rows = format!("rpool\toff\tnone\t-\tno\nrpool/ROOT/void\tnoauto\t{ALT}\tavailable\tyes\nrpool/ROOT/old\tnoauto\t{ALT}\tavailable\tno\nrpool/media\ton\t{ALT}/home/media\tavailable\tno\n");
    if child {
        rows.push_str(&format!("rpool/media/sub\ton\t{ALT}/home/media/sub\tavailable\tno\n"));
    }
    let mut f = zfs_fake("ONLINE")
        .exact(&lsblk_key(&[]), Out::text(&t))
        .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
        .zfs_list(
            "name,canmount,mountpoint,keystatus,mounted",
            &rows,
        )
        .content("rpool/ROOT/void", &[("etc/fstab", "UUID=EF /boot/efi vfat defaults 0 0\nUUID=HOME /home ext4 defaults 0 2\n")])
        .content("rpool/media", &[("film", ""), ("sub/.k", "")])
        .content("rpool/media/sub", &[("s", "")])
        .content("/dev/vda4", &[("m/x", "")]);
    if ext4_dir {
        f = f.content("/dev/vda4", &[("media/.k", "")]);
    }
    if root_dir {
        f = f.content("rpool/ROOT/void", &[("home/media/.k", "")]);
    }
    f.zfs_mp
        .insert("rpool/media".into(), format!("{ALT}/home/media"));
    f.zfs_mp
        .insert("rpool/media/sub".into(), format!("{ALT}/home/media/sub"));
    let (argv, out) = lsblk_s("/dev/vda4", "/dev/vda");
    let a: Vec<&str> = argv.iter().map(String::as_str).collect();
    let f = f.text(&a, &out);
    clean_ext(f, &["/dev/vda4"])
}

/// F's rpool/media with the mountpoint MEDIA, as `zfs list` prints it.
fn media_at(f: &mut Fake, media: &str) {
    {
        let mut exact = f.exact.borrow_mut();
        let rows = &mut exact.get_mut(&key(&zfs_list_argv("name,mountpoint"))).unwrap().stdout;
        let own = format!("rpool/media\t{ALT}/home/media\n");
        assert!(rows.contains(&own), "{rows}");
        *rows = rows.replace(&own, &format!("rpool/media\t{ALT}{media}\n"));
    }
    f.zfs_mp
        .insert("rpool/media".into(), format!("{ALT}{media}"));
}

/// A dataset and an fstab line at one path: the dataset is mounted and the
/// line passed over, whichever of them has a slash too many.
#[test]
fn a_dataset_and_a_line_at_one_path_are_one_with_a_slash_too_many() {
    for (line, media) in [
        ("/home", "/home"),
        ("/home/", "/home"),
        ("/home", "/home/"),
        ("/home/", "//home"),
    ] {
        let fstab =
            format!("UUID=EF /boot/efi vfat defaults 0 0\nUUID=HOME {line} ext4 defaults 0 2\n");
        let mut f = zfs_media_order(false, true, false)
            .content("rpool/ROOT/void", &[("etc/fstab", &fstab)]);
        media_at(&mut f, media);
        let mut o = opts(&["vda"], &[("rpool/ROOT", "/run/k")]);
        o.allow_uncovered = true;
        let (c, v) = open(&f, &o);
        ok_or_show(c, &v, &f);
        assert!(f.called("zfs mount rpool/media"), "{line} {media}");
        assert_eq!(
            f.mounted(),
            [
                ALT.to_string(),
                format!("{ALT}/boot/efi"),
                format!("{ALT}/home")
            ],
            "{line} {media}"
        );
        let (c, v) = super::close(&f, STATE);
        assert_eq!(c, 0, "{}", v.pretty());
        all_closed(&f, &["/dev/vda"]);
    }
}

/// Audit regression (open-4's fix): a dataset mounted before an ext4 at
/// its parent, which has no directory for it, is hidden on the installed
/// system.  It used to be opened (the dataset hidden); the path-order fix
/// refused the whole open target_unsafe.  It is opened again, the dataset
/// mounted first as there, with a note.
#[test]
fn a_dataset_the_fstab_parent_hides_is_mounted_first_with_a_note_not_refused() {
    for (child, home, media) in [
        (false, "/home", "/home/media"),
        (true, "/home", "/home/media"),
        (false, "/home/", "/home/media"),
        (false, "/home", "/home/media/"),
        (false, "/home", "//home//media"),
    ] {
        let fstab =
            format!("UUID=EF /boot/efi vfat defaults 0 0\nUUID=HOME {home} ext4 defaults 0 2\n");
        let mut f = zfs_media_order(false, true, child)
            .content("rpool/ROOT/void", &[("etc/fstab", &fstab)]);
        media_at(&mut f, media);
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        let mut want = vec![
            ALT.to_string(),
            format!("{ALT}/boot/efi"),
            format!("{ALT}/home/media"),
        ];
        if child {
            want.push(format!("{ALT}/home/media/sub"));
        }
        // /home last, over the dataset, as on the installed system (the
        // fake's lookup goes by the longest mount point, not by order).
        want.push(format!("{ALT}/home"));
        assert_eq!(f.mounted(), want, "child {child}");
        let doc: Vec<&str> = v
            .get_arr("mounts")
            .unwrap()
            .iter()
            .filter_map(|m| m.get_str("target"))
            .collect();
        assert_eq!(
            doc,
            want.iter()
                .map(|t| t.strip_prefix(ALT).filter(|r| !r.is_empty()).unwrap_or("/"))
                .collect::<Vec<_>>(),
            "{}",
            v.pretty()
        );
        let notes: Vec<String> = v
            .get_arr("notes")
            .unwrap()
            .iter()
            .map(Value::compact)
            .filter(|n| n.contains("hidden"))
            .collect();
        assert_eq!(notes.len(), 1, "{}", v.pretty());
        assert!(
            notes[0].contains("WARNING") && notes[0].contains("rpool/media's") && notes[0].contains("/home"),
            "{notes:?}"
        );
        let (c, _) = super::close(&f, STATE);
        assert_eq!(c, 0);
        all_closed(&f, &["/dev/vda"]);
    }
}

/// Neither the ext4 nor the root's filesystem has the dataset's
/// directory: refused, as before the path-order fix.
#[test]
fn a_dataset_with_no_directory_anywhere_is_still_refused() {
    let f = zfs_media_order(false, false, false);
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    assert_ne!(c, 0);
    assert_eq!(refusal(&v).0, "target_unsafe", "{}", v.pretty());
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// The ext4 has the dataset's directory (audit open-4): the dataset goes
/// over it, and its child on it, with no note; neither is taken as hidden
/// for the child's directory the ext4 hasn't.
#[test]
fn a_dataset_on_its_fstab_parent_and_its_child_arent_taken_as_hidden() {
    for root_dir in [false, true] {
        let f = zfs_media_order(true, root_dir, true);
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        assert_eq!(
            f.mounted(),
            [
                ALT.to_string(),
                format!("{ALT}/boot/efi"),
                format!("{ALT}/home"),
                format!("{ALT}/home/media"),
                format!("{ALT}/home/media/sub"),
            ]
        );
        assert!(f.lexists(&format!("{ALT}/home/media/film")));
        assert!(
            !v.get_arr("notes")
                .unwrap()
                .iter()
                .any(|n| n.compact().contains("hidden")),
            "{}",
            v.pretty()
        );
    }
}

#[test]
fn an_fstab_kernel_name_isnt_read_in_the_sticks_numbering_without_a_word() {
    // The installed system calls disk A sda and disk B sdb; the stick's
    // boot numbers them the other way round.
    let disks = [
        n("/dev/vda", "disk", "").kid(n("/dev/vda1", "part", "ext4").uuid("R")),
        n("/dev/sda", "disk", "")
            .set("serial", "DISK-B")
            .kid(n("/dev/sda1", "part", "ext4").uuid("B")),
        n("/dev/sdb", "disk", "")
            .set("serial", "DISK-A")
            .kid(n("/dev/sdb1", "part", "ext4").uuid("A")),
    ];
    let mut all =
        vec![n("/dev/sdc", "disk", "").kid(
            n("/dev/sdc1", "part", "iso9660").set("mountpoints", vec![Value::from("/cdrom")]),
        )];
    all.extend(disks.iter().cloned());
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), Out::text(&tree(&all)))
        .exact(&lsblk_key(&["/dev/vda", "/dev/sda", "/dev/sdb"]), Out::text(&tree(&disks)))
        .content(
            "/dev/vda1",
            &[
                ("etc/fstab", "UUID=R / ext4 defaults 0 1\n/dev/sda1 /srv/a ext4 defaults 0 2\n/dev/sdb1 /srv/b ext4 defaults 0 2\n"),
                ("etc/os-release", "ID=debian\n"),
                ("srv/a/.k", ""),
                ("srv/b/.k", ""),
            ],
        )
        // Where the installed system has each one.
        .content("/dev/sdb1", &[("mounted-at", "/srv/a")])
        .content("/dev/sda1", &[("mounted-at", "/srv/b")]);
    for (d, k) in [
        ("/dev/vda1", "/dev/vda"),
        ("/dev/sda1", "/dev/sda"),
        ("/dev/sdb1", "/dev/sdb"),
    ] {
        let (argv, out) = lsblk_s(d, k);
        let a: Vec<&str> = argv.iter().map(String::as_str).collect();
        f = f.text(&a, &out);
    }
    let f = clean_ext(f, &["/dev/vda1", "/dev/sda1", "/dev/sdb1"]);
    let (c, v) = open(&f, &opts(&["vda", "sda", "sdb"], &[]));
    let at_a = f.read(&format!("{ALT}/srv/a/mounted-at"));
    let said = ["notes", "unmounted"].iter().any(|k| {
        v.get_arr(k)
            .is_some_and(|a| a.iter().any(|x| x.compact().contains("/dev/sda1")))
    });
    // Right, refused or at least said.
    assert!(
        c != 0 || said || at_a.as_deref() == Some("/srv/a"),
        "exit {c}; /srv/a holds the filesystem the installed system has at {at_a:?}, and no note says its name was taken as the stick's: {}",
        v.pretty()
    );
}

/// open-5's `/`: fstab mounts / from a kernel name.  The root is found on
/// the stick's sda1 (the installed system's sdb1); fstab's `/dev/sda1 /`
/// names it only where the numbering agrees.  Where it doesn't (fstab's
/// /dev/sdb1 is, here, the other disk's data filesystem) the open is
/// refused, before anything is mounted but the root, and all is closed.
/// A name no device has here (/dev/sdc1) names nothing: the dump resolves
/// it to nothing, and load mounts / from what was mounted there.
#[test]
fn a_root_line_by_kernel_name_on_another_device_is_refused() {
    for (line, right) in [("/dev/sda1", true), ("/dev/sdb1", false), ("/dev/sdc1", true)] {
        let disks = [
            n("/dev/sda", "disk", "")
                .set("serial", "DISK-B")
                .kid(n("/dev/sda1", "part", "ext4").uuid("R")),
            n("/dev/sdb", "disk", "")
                .set("serial", "DISK-A")
                .kid(n("/dev/sdb1", "part", "ext4").uuid("D")),
        ];
        let fstab = format!("{line} / ext4 errors=remount-ro 0 1\nUUID=D /srv ext4 defaults 0 2\n");
        let mut f = Fake::new()
            .exact(&lsblk_key(&[]), Out::text(&tree(&disks)))
            .exact(&lsblk_key(&["/dev/sda", "/dev/sdb"]), Out::text(&tree(&disks)))
            .content(
                "/dev/sda1",
                &[
                    ("etc/fstab", fstab.as_str()),
                    ("etc/os-release", "ID=debian\n"),
                    ("srv/.k", ""),
                ],
            )
            .content("/dev/sdb1", &[("data", "")]);
        for (d, k) in [("/dev/sda1", "/dev/sda"), ("/dev/sdb1", "/dev/sdb")] {
            let (argv, out) = lsblk_s(d, k);
            let a: Vec<&str> = argv.iter().map(String::as_str).collect();
            f = f.text(&a, &out);
        }
        let f = clean_ext(f, &["/dev/sda1", "/dev/sdb1"]);
        let (c, v) = open(&f, &opts(&["sda", "sdb"], &[]));
        if right {
            ok_or_show(c, &v, &f);
            continue;
        }
        assert_ne!(c, 0, "{line}: {}", v.pretty());
        let (code, text) = refusal(&v);
        assert_eq!(code, "root_line_elsewhere", "{line}: {text}");
        assert!(text.contains(line) && text.contains("/dev/sda1") && text.contains("UUID="), "{text}");
        let (c, _) = super::close(&f, STATE);
        assert_eq!(c, 0);
        all_closed(&f, &["/dev/sda", "/dev/sdb"]);
    }
}
