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
use crate::mounts::below;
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
    /// Devices whose reads fail from this byte on.
    torn: BTreeMap<String, u64>,
    /// Another `source open` or `close` holds the lock.
    lock_held: bool,
    /// Pools whose `zpool export` answers "pool is busy" this many more
    /// times (the moment after their last dataset's unmount).
    busy_exports: RefCell<BTreeMap<String, u32>>,
    /// Loop devices `losetup --find` gave out (/dev/loop9 the first).
    loops: RefCell<u32>,
    /// Files that are there and can't be read, and directories that can't be
    /// listed (by path, or by the source mounted there): why.
    bad: BTreeMap<String, String>,
    /// Directories with one somewhere below that can't be listed (`has_files`).
    closed: BTreeSet<String>,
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

/// A device whose reads fail from a byte on, if one is given.
struct Torn(crate::bytes::MemSource, Option<u64>);

impl crate::bytes::ByteSource for Torn {
    fn size(&self) -> u64 {
        self.0.size()
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        let mut b = self.0.read_at(offset, len);
        if let Some(at) = self.1 {
            b.truncate(usize::try_from(at.saturating_sub(offset)).unwrap());
        }
        b
    }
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

    /// Whether the directory PATH can't be listed (`bad`).
    fn unlisted(&self, path: &str) -> bool {
        let mounts = self.mounts.borrow();
        let at = mounts.iter().rev().find(|m| m.target == path);
        self.bad.contains_key(path) || at.is_some_and(|m| self.bad.contains_key(&m.source))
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
            "zpool" if w("list") && w("guid") => {
                Out::fail(1, &format!("cannot open '{}': no such pool", argv[argv.len() - 1]))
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
            let esc = |s: &str| s.replace('\\', "\\134").replace(' ', "\\040");
            let all = self.mounts.borrow();
            return Some(all.iter().enumerate().fold(
                String::new(),
                |mut s, (i, m)| {
                    // (On the mount made before it that shows its place; one
                    // filesystem has one device number.)
                    let on = all[..i].iter().enumerate();
                    let on = on.filter(|(_, o)| o.target == m.target || below(&o.target, &m.target));
                    let on = on.max_by_key(|(j, o)| (o.target.len(), *j)).map_or(1, |(j, _)| j + 30);
                    let fs = all.iter().position(|o| o.source == m.source && o.fstype == m.fstype);
                    let _ = writeln!(
                        s,
                        "{} {on} 0:{} /{} {} ro - {} {} ro",
                        i + 30,
                        fs.unwrap_or(i) + 30,
                        m.sub,
                        esc(&m.target),
                        m.fstype,
                        esc(&m.source)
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
        let at = self.torn.get(path).copied();
        Some(Box::new(Torn(crate::bytes::MemSource(b), at)))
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
        if self.unlisted(path) {
            return Vec::new();
        }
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

    fn empty(&self, path: &str) -> Option<bool> {
        (!self.unlisted(path)).then(|| self.list(path).is_empty())
    }

    /// (A name of `content` that ends in a slash is an empty directory.)
    fn has_files(&self, path: &str, except: &[String]) -> Option<bool> {
        let path = &as_mounted(path);
        if self.unlisted(path) {
            return None;
        }
        let (files, rel) = self.in_mount(path)?;
        let dir = if rel.is_empty() { rel } else { format!("{rel}/") };
        let below: Vec<&str> = except.iter().filter_map(|e| e.strip_prefix(&format!("{path}/"))).collect();
        let apart = |k: &str| below.iter().any(|e| k == *e || k.starts_with(&format!("{e}/")));
        let mut inside = files.keys().filter_map(|k| k.strip_prefix(&dir));
        let found = inside.any(|k| !k.is_empty() && !k.ends_with('/') && !apart(k));
        (found || !self.closed.contains(path)).then_some(found)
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

/// LUKS1 whose one keyslot luksmeta gives to clevis: refused, with the way
/// to remove an outdated entry; with another keyslot, opened.
#[test]
fn luks1_that_clevis_alone_opens_says_how_to_remove_an_outdated_entry() {
    let mut head = vec![0u8; 12288];
    head[8192..8200].copy_from_slice(b"LUKSMETA");
    head[8240..8256].copy_from_slice(&crate::source::parse::CLEVIS_UUID);
    for (zero, refused) in [("DISABLED", true), ("ENABLED", false)] {
        let mut f = luks_lvm()
            .exact(
                "cryptsetup luksDump --dump-json-metadata /dev/vda3",
                Out::fail(1, "Dump operation is not supported for this device type."),
            )
            .text(
                &["cryptsetup", "luksDump", "/dev/vda3"],
                &format!("LUKS header information for /dev/vda3\n\nVersion:       \t1\nPayload offset:\t4096\n\nKey Slot 0: {zero}\nKey Slot 1: ENABLED\n"),
            );
        f.dev_bytes.insert("/dev/vda3".into(), head.clone());
        let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
        if refused {
            let (code, text) = refusal(&v);
            assert_eq!((c, code.as_str()), (1, "luks_machine_only"));
            assert!(text.contains("clevis holds: 1") && text.contains("luksmeta wipe -d /dev/vda3 -s N"), "{text}");
        } else {
            ok_or_show(c, &v, &f);
        }
    }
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
fn md_export(dev: &str) -> String {
    format!(
        "MD_LEVEL=raid1\nMD_DEVICES=2\nMD_NAME=host:0\nMD_UUID={MD_U}\nMD_DEV_UUID={dev}\nMD_EVENTS=40\n"
    )
}

/// The whole disk D, with an md superblock.
fn md_disk(d: &str) -> N {
    n(d, "disk", "linux_raid_member").uuid(MD_U)
}

/// DISK, or an array, with an ESP and a root: STEM and their numbers.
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

/// Whole DISKS as lsblk shows them, each with its bytes; RUNS: as it shows
/// them while an array runs.
fn md_rig(disks: &[(N, Vec<u8>)], runs: &[N]) -> Fake {
    let nodes: Vec<N> = disks.iter().map(|d| d.0.clone()).collect();
    let paths: Vec<&str> = nodes.iter().map(|d| d.o[0].1.as_str().unwrap()).collect();
    let (off, on) = (Out::text(&tree(&nodes)), Out::text(&tree(runs)));
    let key = lsblk_key(&paths);
    let mut f = Fake::new()
        .exact(&lsblk_key(&[]), off.clone())
        .exact(&key, off.clone())
        .words(&["mdadm", "--assemble"], Out::text(""))
        .on(
            &["mdadm", "--assemble"],
            vec![Effect::Answer(key.clone(), on)],
        )
        .on(&["mdadm", "--stop"], vec![Effect::Answer(key.clone(), off)])
        .real("/dev/md/0", "/dev/md127")
        .file("/sys/block/md127/md/array_state", "readonly\n")
        .file("/sys/block/md127/md/sync_action", "idle\n");
    for (d, (_, bytes)) in paths.iter().zip(disks) {
        f = f.text(&["mdadm", "--examine", "--export", d], &md_export(d));
        f.dev_bytes.insert((*d).into(), bytes.clone());
    }
    f
}

/// An installed system on `md_parts`' partitions of STEM, with LINES in its
/// fstab besides its own.
fn md_os(f: Fake, stem: &str, lines: &str) -> Fake {
    let [esp, root] = [1, 2].map(|no| format!("{stem}{no}"));
    let fstab =
        format!("UUID=R1 / ext4 defaults 0 1\nUUID=E1 /boot/efi vfat defaults 0 1\n{lines}");
    on_disk(clean_ext(f, &[&root]), &esp, "/dev/vda")
        .content(&esp, &[("EFI/debian/shimx64.efi", "x")])
        .content(
            &root,
            &[
                ("etc/fstab", &fstab),
                ("etc/os-release", "ID=debian\nVERSION_ID=13\n"),
                ("boot/efi/.k", ""),
                ("srv/.k", ""),
            ],
        )
}

/// A whole disk of 16384 sectors of a RAID1 with metadata VERSION, which takes
/// 16128 of them and has a GPT inside.
fn md_half(version: &str) -> Vec<u8> {
    use crate::parttable::build::{GptSpec, write_gpt};
    let mut img = crate::probe::md::sample::disk(version, 16384, 1, 16128);
    let spec = GptSpec {
        disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
        parts: vec![(
            crate::parttable::ESP,
            "cafe0000-0000-4000-8000-000000000001",
            2048,
            4095,
            0,
            "",
        )],
    };
    write_gpt(&mut img[..16128 * 512], 512, &spec);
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

/// QA 25: each disk of a RAID1 whose data starts where the disk does shows the
/// partitions that are inside, and one may be out of date.  Each was opened as
/// an ordinary disk: "two installed systems", and with one left out, as that
/// said to, the other one, old or not.  Two or more are refused together, with
/// --allow-uncovered too, whatever is on them, and before anything is opened.
#[test]
fn the_disks_of_a_raid1_that_is_partitioned_inside_are_refused() {
    let [a, b, c] = ["/dev/vda", "/dev/vdb", "/dev/vdc"];
    let half = |d: &str| md_parts(md_disk(d), d);
    let holds = |d: &str, fstype: &str| md_disk(d).kid(n(&format!("{d}1"), "part", fstype));
    let system = md_parts(n(a, "disk", ""), a);
    for version in ["1.0", "0.90"] {
        let img = &md_half(version);
        let mut lost = img.clone();
        lost[..2048 * 512].fill(0);
        let (lost, none) = (&lost, &vec![0; 512]);
        for (what, disks, refused) in [
            (
                "a system on it",
                vec![(half(a), img), (half(b), img)],
                [a, b],
            ),
            (
                "udev's blkid failed",
                vec![
                    (md_parts(n(a, "disk", ""), a), img),
                    (md_parts(n(b, "disk", ""), b), img),
                ],
                [a, b],
            ),
            (
                "data on it",
                vec![
                    (system.clone(), none),
                    (holds(b, "ext4"), img),
                    (holds(c, "ext4"), img),
                ],
                [b, c],
            ),
            (
                "given up: a system on one, data on the other",
                vec![(half(a), img), (holds(b, "ext4"), img)],
                [a, b],
            ),
            (
                "given up: an array on their partitions",
                vec![
                    (holds(a, "linux_raid_member"), img),
                    (holds(b, "linux_raid_member"), img),
                ],
                [a, b],
            ),
            (
                "it was stopped, which hides the partitions",
                vec![(md_disk(a), img), (md_disk(b), img)],
                [a, b],
            ),
            // (QA 66: also where the root has a device on the other one.)
            (
                "one lost its table",
                vec![
                    (system.clone(), none),
                    (holds(b, "btrfs"), img),
                    (md_disk(c), lost),
                ],
                [b, c],
            ),
        ] {
            let disks: Vec<_> = disks.into_iter().map(|d| (d.0, d.1.clone())).collect();
            let names: Vec<&str> = [a, b, c][..disks.len()].iter().map(|d| &d[5..]).collect();
            for allow_uncovered in [false, true] {
                let f = md_rig(&disks, &[]);
                let o = Opts {
                    allow_uncovered,
                    ..opts(&names, &[])
                };
                let (c, v) = open(&f, &o);
                assert_eq!(c, 1, "{what}, {version}: opened {}", v.pretty());
                let r = &v.get_arr("refused").unwrap()[0];
                let says = format!(
                    "{} are disks of one {}) that is partitioned inside, and one may be out of date: back up the running system instead; if it no longer starts, connect only the one of them known to be current; if that RAID1 was given up long ago and the disks are in use by themselves, its old superblocks are the cause, and backing up the running system works then too",
                    refused.join(" and "),
                    md_array(version)
                );
                assert_eq!(r.get_str("text"), Some(&*says), "{what}");
                assert_eq!(r.get_str("code"), Some("md_unhandled"));
                assert_eq!(r.get_str("dev"), Some(&*refused.join(" ")));
                assert!(!f.called("mdadm") && !f.called("mount "), "{what}");
                all_closed(&f, &refused);
            }
        }
    }
}

/// One of its disks alone, and an ordinary one that an old array left its
/// superblock on, can't be told apart: opened as the disk it is, and said.
#[test]
fn a_disk_with_a_raid1_superblock_opens_alone_as_the_disk_it_is() {
    use crate::probe::md::sample;
    let note = |d: &str, array: &str| {
        format!(
            "{d} is marked as a disk of a {array}, last updated 2026-11-04T21:44:05Z), but opened as a disk of its own; if this machine runs on that array, the backup is of one half of it, maybe an old or incomplete one, which bko-holt load restores as a plain disk"
        )
    };
    for version in ["1.0", "0.90"] {
        let (img, array) = (md_half(version), md_array(version));
        // The kernel takes none whose checksum is wrong.
        let mut bad = img.clone();
        bad[if version == "1.0" { 16368 } else { 16256 } * 512 + 200] ^= 1;
        let mut other = img.clone();
        sample::edit(&mut other, version, |sb| sb[20] = 0x99);
        let other_array = match version {
            "1.0" => array.replace("34353637", "99353637"),
            _ => array.replace("30313233", "30313299"),
        };
        let vda = || md_parts(md_disk("/dev/vda"), "/dev/vda");
        let vdb = md_disk("/dev/vdb").kid(n("/dev/vdb1", "part", "ext4").uuid("D1"));
        for (what, disks, notes) in [
            (
                "alone",
                vec![(vda(), img.clone())],
                vec![note("/dev/vda", &array)],
            ),
            ("a wrong checksum", vec![(vda(), bad)], vec![]),
            (
                "one of another array beside it",
                vec![(vda(), img.clone()), (vdb, other)],
                vec![note("/dev/vda", &array), note("/dev/vdb", &other_array)],
            ),
        ] {
            let names = &["vda", "vdb"][..disks.len()];
            let f = clean_ext(md_rig(&disks, &[]), &["/dev/vdb1"]);
            let f = on_disk(f, "/dev/vdb1", "/dev/vdb").content("/dev/vdb1", &[("data", "x")]);
            let srv = "UUID=D1 /srv ext4 defaults 0 2\n";
            let f = md_os(f, "/dev/vda", if names.len() == 2 { srv } else { "" });
            let (c, v) = open(&f, &opts(names, &[]));
            ok_or_show(c, &v, &f);
            assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda2"));
            assert!(!f.called("mdadm"), "{what}, {version}");
            let said: Vec<&str> = (v.get_arr("notes").unwrap().iter())
                .map(|n| n.as_str().unwrap())
                .collect();
            assert_eq!(said, notes, "{what}, {version}");
        }
        // mdadm takes the partitions away from a disk whose array it
        // assembles, and to stop it doesn't bring them back.
        let f = md_rig(&[(md_disk("/dev/vda"), img)], &[]);
        let (code, text) = refusal(&open(&f, &opts(&["vda"], &[])).1);
        assert_eq!(code, "partitions_unread", "{text}");
        assert!(text.contains("blockdev --rereadpt /dev/vda"), "{text}");
        assert!(!f.called("mdadm"), "{version}");
    }
}

/// An array that is named in fstab isn't there where one of its disks is
/// opened by itself.
#[test]
fn a_half_whose_fstab_names_the_array_says_what_to_do() {
    let half = "; it may be a partition of the RAID1 that /dev/vda is a disk of, which isn't opened as that: in the installed system, name it by its UUID in /etc/fstab, shut down and try again";
    for (spec, bytes, says) in [
        ("/dev/md0p1", md_half("1.0"), half),
        ("/dev/md/0p1", md_half("0.90"), half),
        ("/dev/disk/by-id/md-name-host:0-part1", md_half("1.0"), half),
        ("/dev/sdb1", md_half("1.0"), ""),
        ("/dev/md0p1", vec![0; 16384 * 512], ""),
    ] {
        let fstab = format!("UUID=R1 / ext4 defaults 0 1\n{spec} /boot/efi vfat defaults 0 1\n");
        let vda = md_parts(n("/dev/vda", "disk", ""), "/dev/vda");
        let f = md_os(md_rig(&[(vda, bytes)], &[]), "/dev/vda", "")
            .content("/dev/vda2", &[("etc/fstab", &fstab)]);
        let (code, text) = refusal(&open(&f, &opts(&["vda"], &[])).1);
        assert_eq!(code, "fstab_device_missing", "{text}");
        let why = format!("fstab: /boot/efi ({spec}) isn't on the internal disks{says}");
        assert_eq!(text, why);
    }
}

/// Whole-disk arrays whose disks show nothing of what is inside, as their data
/// starts further in or they are of another level: there is no other way to
/// back them up.  A note says that load makes no partitions in them.
#[test]
fn an_array_whose_disks_show_no_partitions_is_opened() {
    for (version, level, kind) in [
        ("1.1", 1, "raid1"),
        ("1.2", 1, "raid1"),
        ("1.2", 10, "raid10"),
    ] {
        let disks = ["/dev/vda", "/dev/vdb"];
        let img = crate::probe::md::sample::disk(version, 16384, level, 14080);
        let rig = disks.map(|d| (md_disk(d), img.clone()));
        let array = n("/dev/md127", kind, "").set("maj:min", "9:127");
        let array = md_parts(array, "/dev/md127p");
        let runs = disks.map(|d| md_holds(md_disk(d), &array));
        let mut f = md_os(md_rig(&rig, &runs), "/dev/md127p", "");
        for d in disks {
            let says = md_export(d).replace("raid1", kind);
            f = f.text(&["mdadm", "--examine", "--export", d], &says);
        }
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

/// A RAID1 of whole disks with a file system on it, and no partitions inside,
/// is opened as one though its data starts where the disks do.  So is a disk
/// beside it that left it, and has partitions of its own since, as that disk.
#[test]
fn a_raid1_with_no_partitions_inside_is_opened() {
    for version in ["1.0", "0.90"] {
        let mut img = crate::probe::md::sample::disk(version, 16384, 1, 16128);
        let fs = crate::probe::ext::sample::image(0x4, 0x40, 0, "data");
        img[..fs.len()].copy_from_slice(&fs);
        for (left, notes) in [(vec![0; 512], 0), (md_half(version), 1)] {
            let array = n("/dev/md127", "raid1", "ext4").uuid("D1");
            let vda = md_parts(n("/dev/vda", "disk", ""), "/dev/vda");
            let [b, c] = ["/dev/vdb", "/dev/vdc"].map(md_disk);
            let runs = [b.clone(), c.clone()].map(|d| md_holds(d, &array));
            let runs = [std::slice::from_ref(&vda), &runs[..]].concat();
            let rig = [(vda, left), (b, img.clone()), (c, img.clone())];
            let f = on_disk(md_rig(&rig, &runs), "/dev/md127", "/dev/vdb")
                .content("/dev/md127", &[("data", "x")]);
            let f = clean_ext(f, &["/dev/md127"]);
            let f = md_os(f, "/dev/vda", "UUID=D1 /srv ext4 defaults 0 2\n");
            let (c, v) = open(&f, &opts(&["vda", "vdb", "vdc"], &[]));
            ok_or_show(c, &v, &f);
            assert_eq!(v.str_at(&["root", "dev"]), Some("/dev/vda2"));
            assert!(f.mounted().contains(&format!("{ALT}/srv")));
            assert!(f.called("bko-src-md-vdb") && f.called("bko-src-md-vdc"));
            assert!(!f.called("bko-src-md-vda"));
            assert_eq!(v.get_arr("notes").unwrap().len(), notes, "{}", v.pretty());
        }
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
    f = f
        .text(ZFS_VOLUMES, "")
        .content("rpool/ROOT/old", &[("etc/os-release", "ID=void\n")])
        .zfs_list(
            "name,mountpoint,canmount,mounted,keystatus,org.zfsbootmenu:active",
            &format!("rpool\tnone\toff\tno\t-\t-\nrpool/ROOT\tnone\toff\tno\tavailable\t-\nrpool/ROOT/void\t{ALT}\tnoauto\tyes\tavailable\ton\nrpool/ROOT/old\t{ALT}\tnoauto\tno\tavailable\toff\nrpool/home\t{ALT}/home\ton\tyes\tavailable\t-\n"),
        );
    f.zfs_mp.insert("rpool/ROOT/void".into(), ALT.into());
    f.zfs_mp.insert("rpool/home".into(), format!("{ALT}/home"));
    f.dev_bytes.insert(
        "/dev/vda3".into(),
        zfs_label(r#"{"version":5000,"name":"rpool","state":0,"txg":4,"pool_guid":777,"guid":43}"#),
    );
    f
}

/// A ZFS pool member whose label's configuration is CFG.
fn zfs_label(cfg: &str) -> Vec<u8> {
    crate::probe::zfs::pack::vdev(1 << 20, &crate::json::parse(cfg).unwrap())
}

/// A member of a pool `zpool import` doesn't list is in none of the pools
/// opened, so its files aren't in the backup: it is in `unmounted`.  So is
/// one whose label can't be read; not a spare, which holds none, nor a disk
/// with partitions that still shows an old pool's label.
#[test]
fn a_member_of_a_pool_that_isnt_listed_is_named() {
    let old = r#"{"version":5000,"name":"tank","state":2,"txg":4,"pool_guid":5,"guid":44}"#;
    let away = old.replace(r#""state":2"#, r#""state":0"#);
    let away = away.as_str();
    let ours = r#"{"version":5000,"name":"rpool","state":0,"txg":4,"pool_guid":777,"guid":44}"#;
    let spare = r#"{"version":5000,"state":3,"guid":44}"#;
    let cases = [
        (Some(old), "", vec![("ZFS pool tank (ID 5, destroyed)", false)]),
        (Some(away), "", vec![("ZFS pool tank (ID 5, active), which zpool import doesn't list", true)]),
        (None, "", vec![("label can't be read", true)]),
        (Some(ours), "", vec![]),
        (Some(spare), "", vec![]),
        (Some(ours), "zfs_member", vec![]),
    ];
    for (label, whole, want) in cases {
        let t = tree(&[n("/dev/vda", "disk", whole)
            .kid(n("/dev/vda1", "part", "vfat").uuid("EF"))
            .kid(n("/dev/vda3", "part", "zfs_member"))
            .kid(n("/dev/vda4", "part", "zfs_member"))]);
        let mut scan = vec!["zpool", "import"];
        let mut import = vec!["zpool", "import", "-f", "-N", "-o", "readonly=on", "-R", ALT];
        for v in [&mut scan, &mut import] {
            if !whole.is_empty() {
                v.extend(["-d", "/dev/vda"]);
            }
            v.extend(["-d", "/dev/vda3", "-d", "/dev/vda4"]);
        }
        import.push("777");
        let mut f = zfs_fake("ONLINE")
            .exact(&lsblk_key(&[]), Out::text(&t))
            .exact(&lsblk_key(&["/dev/vda"]), Out::text(&t))
            .text(&scan, "   pool: rpool\n     id: 777\n  state: ONLINE\n")
            .text(&import, "");
        if let Some(l) = label {
            f.dev_bytes.insert("/dev/vda4".into(), zfs_label(l));
        }
        if !whole.is_empty() {
            f.dev_bytes.insert("/dev/vda".into(), zfs_label(old));
        }
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        let un: Vec<(&str, &str, Option<bool>)> = v
            .get_arr("unmounted")
            .unwrap()
            .iter()
            .filter(|u| u.get_str("kind") == Some("filesystem"))
            .map(|u| (u.get_str("name").unwrap(), u.get_str("why").unwrap(), u.get_bool("partial")))
            .collect();
        assert_eq!(un.len(), want.len(), "{label:?}: {un:?}");
        for ((name, why, partial), (w, lack)) in un.iter().zip(want) {
            assert_eq!((*name, *partial), ("/dev/vda4", Some(lack)));
            assert!(why.contains(w) && why.contains("saved"), "{why}");
        }
    }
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
    assert_eq!(
        bes(&v),
        ["boot_environment rpool/ROOT/old [rpool/ROOT/old]: its files aren't saved (org.zfsbootmenu:active=off hides it from the boot menu)"]
    );
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    assert!(f.called("zpool export rpool"));
    all_closed(&f, &["/dev/vda"]);
}

/// ZFS allows spaces in a pool's name, at its end too.  Its keystore is
/// found by udev's link, with `+` for each, and opened and closed by the
/// name device-mapper gives the mapping's node, with `\x20` for each.
#[test]
fn a_keystore_on_a_pool_with_a_space_in_its_name_is_opened_and_closed() {
    for (pool, link, map) in [
        ("my pool", "my+pool", "my\\x20pool"),
        ("my pool ", "my+pool+", "my\\x20pool\\x20"),
    ] {
        let link = format!("/dev/zvol/{link}/keystore");
        let map = format!("keystore-{map}");
        // `zfs_fake`'s machine, its pool named POOL and keyed as Ubuntu's.
        let named = |s: &str| s.replace("rpool", pool);
        let mut f = zfs_fake("ONLINE");
        f.exact = RefCell::new(
            f.exact
                .take()
                .into_iter()
                .map(|(k, o)| (named(&k), Out::text(&named(&o.stdout))))
                .collect(),
        );
        f.content = f.content.into_iter().map(|(k, v)| (named(&k), v)).collect();
        f.zfs_mp = f.zfs_mp.into_iter().map(|(k, v)| (named(&k), v)).collect();
        let ks = format!("{pool}/keystore");
        let f = f
            .on(&["zpool", "import", "-f"], vec![Effect::Node(link.clone())])
            .text(&["zfs", "list", "-H", "-o", "name", "-t", "volume", &ks], &format!("{ks}\n"))
            .text(&["cryptsetup", "luksDump", "--dump-json-metadata", &link], luks_json())
            .words(&["cryptsetup", "open", "--readonly", &link], Out::text(""))
            .content(&format!("/dev/mapper/{map}"), &[("system.key", "k")])
            .text(
                &["zfs", "get", "-r", "-H", "-p", "-o", "name,property,value", "encryptionroot,keystatus", "-t", "filesystem,volume", pool],
                &format!("{pool}\tencryptionroot\t{pool}\n{pool}\tkeystatus\tunavailable\n"),
            )
            .text(
                &["zfs", "get", "-H", "-o", "value", "keylocation", pool],
                &format!("file:///run/keystore/{pool}/system.key\n"),
            )
            .text(&["zfs", "load-key", pool], "");
        let (c, v) = open(&f, &opts(&["vda"], &[(&ks, "/run/k")]));
        ok_or_show(c, &v, &f);
        assert!(f.called(&format!(
            "mount -t ext4 -o ro,noload /dev/mapper/{map} /run/keystore/{pool}"
        )));
        assert!(f.called(&format!("zfs load-key {pool}")));
        let (c, _) = super::close(&f, STATE);
        assert_eq!(c, 0);
        assert!(f.called(&format!("cryptsetup close {map}")));
        assert!(!f.lexists(&format!("/dev/mapper/{map}")));
        all_closed(&f, &["/dev/vda"]);
    }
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

/// What the backup lacks of V's boot environments and datasets, one line each.
fn bes(v: &Value) -> Vec<String> {
    let un = v.get_arr("unmounted").unwrap().iter();
    un.filter(|u| matches!(u.get_str("kind"), Some("boot_environment" | "dataset")))
        .filter(|u| u.get_bool("partial") == Some(true))
        .map(|u| {
            let (kind, name) = (u.get_str("kind").unwrap(), u.get_str("name").unwrap());
            let sets: Vec<&str> = u.arr_at(&["datasets"]).iter().filter_map(Value::as_str).collect();
            [
                if u.get_bool("unlisted") == Some(true) { "unlisted " } else { "" },
                &format!("{kind} {name}"),
                &u.get_str("boot_environment").map_or(String::new(), |b| format!(" in {b}")),
                &if sets.is_empty() { String::new() } else { format!(" [{}]", sets.join(" ")) },
                &u.get_u64("size_bytes").map_or(String::new(), |n| format!(" {n}")),
                &format!(": {}", u.get_str("why").unwrap()),
            ]
            .concat()
        })
        .collect()
}

/// `zfs_fake`'s machine, its pool's filesystems ROWS: name, canmount,
/// keystatus, mountpoint (the altroot put before a path), `ZFSBootMenu`'s
/// property.  The root, rpool/ROOT/void, is mounted and has a /run.
fn zbm_fake(rows: &[&str]) -> Fake {
    let (mut plan, mut all, mut find, mut sizes) = (String::new(), String::new(), String::new(), String::new());
    for row in [&["rpool off - none -", "rpool/ROOT off available none -"], rows].concat() {
        let [ds, cm, ks, mp, active] = row.split(' ').collect::<Vec<_>>()[..] else {
            panic!("{row}");
        };
        let mounted = if ds == "rpool/ROOT/void" { "yes" } else { "no" };
        let mp = match mp {
            "/" => ALT.to_string(),
            _ if mp.starts_with('/') => format!("{ALT}{mp}"),
            _ => mp.to_string(),
        };
        plan += &format!("{ds}\t{cm}\t{mp}\t{ks}\t{mounted}\n");
        all += &format!("{ds}\t{mp}\t{cm}\t{mounted}\t{ks}\t{active}\n");
        sizes += &format!("{ds}\t7\n");
        find += &format!("{ds}\t{mp}\t{cm}\t{active}\n");
    }
    let mut f = zfs_fake("ONLINE");
    f.content.remove("rpool/ROOT/old");
    f.text(&["zpool", "get", "-H", "-o", "value", "bootfs", "rpool"], "rpool/ROOT/void\n")
        .zfs_list("name,mountpoint,canmount,org.zfsbootmenu:active", &find)
        .zfs_list("name,canmount,mountpoint,keystatus,mounted", &plan)
        .zfs_list("name,mountpoint,canmount,mounted,keystatus,org.zfsbootmenu:active", &all)
        .text(ZFS_REFERENCED, &sizes)
        .content("rpool/ROOT/void", &[("run/.k", "")])
        .content("bko-be", &[])
}

/// The user, 2027-01-02: each boot environment whose files the backup hasn't
/// is a lack, and so is one that can't be looked into; not one that is saved,
/// nor one without files.
#[test]
fn what_isnt_saved_of_the_other_boot_environments() {
    const VOID: &str = "rpool/ROOT/void noauto available / on";
    let hidden = "its files aren't saved (org.zfsbootmenu:active=off hides it from the boot menu)";
    let odd = "its files aren't saved (canmount=noauto, mountpoint=legacy)";
    let cases: [(&str, &[&str], &[(&str, &str)], &[String]); 10] = [
        ("saved", &["rpool/ROOT/old noauto available / -"], &[("rpool/ROOT/old", "etc/x")], &[]),
        (
            "hidden",
            &["rpool/ROOT/old noauto available / off"],
            &[("rpool/ROOT/old", "etc/x")],
            &[format!("boot_environment rpool/ROOT/old [rpool/ROOT/old] 7: {hidden}")],
        ),
        ("hidden, without files", &["rpool/ROOT/old noauto available / off"], &[], &[]),
        (
            "hidden, its key not loaded",
            &["rpool/ROOT/old noauto unavailable / off"],
            &[],
            &[format!("boot_environment rpool/ROOT/old [rpool/ROOT/old] 7: {hidden}")],
        ),
        (
            "children that nothing says where to mount",
            &[
                "rpool/ROOT/old noauto available / off",
                "rpool/ROOT/old/a noauto available legacy -",
                "rpool/ROOT/old/b off available none -",
            ],
            &[("rpool/ROOT/old", "etc/x"), ("rpool/ROOT/old/a", "x")],
            &[format!("boot_environment rpool/ROOT/old [rpool/ROOT/old rpool/ROOT/old/a] 14: {hidden}")],
        ),
        (
            "a child of one that is saved",
            &["rpool/ROOT/old noauto available / -", "rpool/ROOT/old/a noauto available none -"],
            &[("rpool/ROOT/old", "etc/x"), ("rpool/ROOT/old/a", "x")],
            &["dataset rpool/ROOT/old/a in rpool/ROOT/old 7: its files aren't saved (canmount=noauto, mountpoint=none)".into()],
        ),
        (
            "beside the root, at no place",
            &["rpool/ROOT/old noauto available legacy -"],
            &[("rpool/ROOT/old", "etc/x")],
            &[format!("boot_environment rpool/ROOT/old [rpool/ROOT/old] 7: {odd}")],
        ),
        (
            "beside the root, mounted in its tree",
            &["rpool/ROOT/home on available /home -"],
            &[("rpool/ROOT/home", "x")],
            &[],
        ),
        (
            "a container beside it",
            &["rpool/ROOT/more off available / -", "rpool/ROOT/more/old noauto available / off"],
            &[("rpool/ROOT/more/old", "etc/x")],
            &[format!("boot_environment rpool/ROOT/more/old [rpool/ROOT/more/old] 7: {hidden}")],
        ),
        (
            "inside the root",
            &["rpool/ROOT/void/old noauto available / off", "rpool/ROOT/void/old/a noauto available / off"],
            &[("rpool/ROOT/void/old", "etc/x")],
            &["boot_environment rpool/ROOT/void/old [rpool/ROOT/void/old] 7: its files aren't saved (canmount=noauto, mountpoint=/)".into()],
        ),
    ];
    for (what, sets, files, want) in cases {
        let mut f = zbm_fake(&[&[VOID], sets].concat());
        for (ds, file) in files {
            f = f.content(ds, &[(file, "")]);
        }
        f.zfs_mp.insert("rpool/ROOT/home".into(), format!("{ALT}/home"));
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        assert_eq!(bes(&v), want, "{what}");
        assert_eq!(super::close(&f, STATE).0, 0);
        all_closed(&f, &["/dev/vda"]);
    }
}

/// The same of the datasets that no boot environment has: one that holds files
/// is a lack, whatever keeps it from being mounted, and so is one that can't be
/// looked into; one that holds none, as the containers every pool has, isn't.
#[test]
fn a_dataset_that_nothing_mounts_is_a_lack_if_it_may_hold_files() {
    const WHY: &str = "this PC doesn't mount it at its start";
    for (what, set, files, want) in [
        ("canmount=off", "rpool/x off available /x -", true, Some(format!(" 7: {WHY} (canmount=off, mountpoint=/x): its files aren't saved"))),
        ("noauto", "rpool/x noauto available /x -", true, Some(format!(" 7: {WHY} (canmount=noauto, mountpoint=/x): its files aren't saved"))),
        ("off, no place", "rpool/x off available none -", true, Some(format!(" 7: {WHY} (canmount=off, mountpoint=none): its files aren't saved"))),
        ("none", "rpool/x on available none -", true, Some(format!(" 7: {WHY} (mountpoint=none): its files aren't saved"))),
        ("legacy", "rpool/x on available legacy -", true, Some(" 7: nothing here says where this PC mounts it (mountpoint=legacy, and no fstab line): its files aren't saved".into())),
        ("locked", "rpool/x off unavailable none -", false, Some(format!(" 7: {WHY} (canmount=off, mountpoint=none): its key isn't loaded, so it can't be looked into, and isn't saved"))),
        ("won't mount", "rpool/x off available none -", false, Some(format!(" 7: {WHY} (canmount=off, mountpoint=none): it can't be looked into, and isn't saved"))),
        ("a container", "rpool/x off available /x -", false, None),
        ("empty", "rpool/x on available legacy -", false, None),
        ("empty directories", "rpool/x off available /x -", false, None),
    ] {
        let mut f = zbm_fake(&["rpool/ROOT/void noauto available / on", set]);
        if files {
            f = f.content("rpool/x", &[("data", "")]);
        }
        if what == "empty directories" {
            f = f.content("rpool/x", &[("data/", ""), ("srv/vm/", "")]);
        }
        if what == "won't mount" {
            f = f.words(&["mount", "rpool/x"], Out::fail(32, "I/O error"));
        }
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        let want: Vec<String> = want.iter().map(|w| format!("dataset rpool/x{w}")).collect();
        assert_eq!(bes(&v), want, "{what}");
        let empty: Vec<&str> = v
            .get_arr("unmounted")
            .unwrap()
            .iter()
            .filter(|u| u.get_bool("holds_files") == Some(false) && u.get_bool("partial") == Some(false))
            .filter_map(|u| u.get_str("name"))
            .collect();
        let known = if want.is_empty() { &["rpool/x", "rpool", "rpool/ROOT"][..] } else { &["rpool", "rpool/ROOT"] };
        assert_eq!(empty, known, "{what}");
        assert_eq!(super::close(&f, STATE).0, 0);
        all_closed(&f, &["/dev/vda"]);
    }
}

/// One that won't mount, or whose files can't be listed, may hold files; its
/// size is left out when ZFS doesn't tell it.
#[test]
fn a_boot_environment_that_cant_be_looked_into_is_a_lack() {
    let rows = ["rpool/ROOT/void noauto available / on", "rpool/ROOT/old noauto available / -"];
    let f = zbm_fake(&rows)
        .content("rpool/ROOT/old", &[("etc/x", "")])
        .words(&["mount", "rpool/ROOT/old"], Out::fail(32, "I/O error"));
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert_eq!(
        bes(&v),
        ["boot_environment rpool/ROOT/old [rpool/ROOT/old] 7: its files aren't saved (it won't mount: exit 32: I/O error)"]
    );
}

/// The user, 2027-01-02: boot environments that can't be listed stop nothing,
/// but some that aren't saved may be there.
#[test]
fn boot_environments_that_cant_be_listed_are_a_lack() {
    let f = zbm_fake(&["rpool/ROOT/void noauto available / on"])
        .exact(&key(&zfs_list_argv("name,canmount,mounted,keystatus")), Out::fail(1, "I/O error"));
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let be = bes(&v);
    assert!(
        be.len() == 1
            && be[0].starts_with("unlisted boot_environment rpool: they can't be listed (")
            && be[0].contains("I/O error")
            && be[0].ends_with(""),
        "{be:?}"
    );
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

/// The way out that `source_untold` names: a close and an open again, where
/// the close can read the file; where it can't, it leaves all as it is, and an
/// open refuses too.
#[test]
fn a_state_the_dump_cant_take_is_closed_or_needs_a_restart() {
    let f = be_fake(&[("run/.k", "")], "available");
    let o = opts(&["vda"], &[("rpool/ROOT", "/run/k")]);
    let edit = |edit: &dyn Fn(&str) -> String| {
        let text = f.files.borrow()[STATE].clone();
        f.files.borrow_mut().insert(STATE.into(), edit(&text));
    };
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    let taken = || super::state_source(&f.files.borrow()[STATE]).is_ok();
    assert!(taken());
    edit(&|text| text.replace("\"/run/bko-be/old\"", "\"/elsewhere\""));
    assert!(!taken());
    assert_eq!(super::close(&f, STATE).0, 0);
    all_closed(&f, &["/dev/vda"]);
    let (c, v) = open(&f, &o);
    ok_or_show(c, &v, &f);
    edit(&|text| text[..text.len() / 2].into());
    assert!(!taken());
    let mounted = f.mounted();
    let (c, v) = super::close(&f, STATE);
    assert_eq!((c, refusal(&v).0.as_str()), (1, "state_unreadable"));
    let (c, v) = open(&f, &o);
    assert_eq!((c, refusal(&v).0.as_str()), (1, "altroot_unsafe"));
    assert_eq!(f.mounted(), mounted);
}

/// A ZFS dataset's name can end in a space: the pool's bootfs
/// `rpool/ROOT/void ` is the root, and the `rpool/ROOT/void` beside it an
/// inactive boot environment, on `TrueNAS`'s pool too (whose bootfs
/// `crate::zfs_be` counts as booted).
#[test]
fn a_bootfs_ending_in_a_space_is_not_the_dataset_without_it() {
    for pool in ["rpool", "boot-pool"] {
        // `be_fake_kids`' machine, its root's name with a space at the end;
        // the inactive one has the name without, and is a whole system too.
        let named = |s: &str| {
            s.replace("ROOT/void", "ROOT/void ")
                .replace("ROOT/old", "ROOT/void")
                .replace("rpool", pool)
        };
        let mut f = be_fake_kids(&[("run/.k", "")], "available", &[]);
        let whole = f.content["rpool/ROOT/void"].clone();
        f.content.get_mut("rpool/ROOT/old").unwrap().extend(whole);
        f.exact = RefCell::new(
            f.exact
                .take()
                .into_iter()
                .map(|(k, o)| (named(&k), Out::text(&named(&o.stdout))))
                .collect(),
        );
        f.content = f.content.into_iter().map(|(k, v)| (named(&k), v)).collect();
        f.zfs_mp.insert("rpool/ROOT/old".into(), ALT.into());
        f.zfs_mp = f.zfs_mp.into_iter().map(|(k, v)| (named(&k), v)).collect();
        let (root, other) = (format!("{pool}/ROOT/void "), format!("{pool}/ROOT/void"));
        let key = format!("{pool}/ROOT");
        let f = f.text(&["zfs", "load-key", "-L", "file:///run/k", &key], "");
        let (c, v) = open(&f, &opts(&["vda"], &[(&key, "/run/k")]));
        ok_or_show(c, &v, &f);
        assert_eq!(v.str_at(&["root", "dataset"]), Some(root.as_str()));
        assert!(!f.calls.borrow().contains(&format!("zfs mount {other}")));
        let extra: Vec<&str> = v
            .get_arr("extra")
            .unwrap()
            .iter()
            .filter_map(|e| e.get_str("dev"))
            .collect();
        assert_eq!(extra, [other.as_str()]);
        let (c, _) = super::close(&f, STATE);
        assert_eq!(c, 0);
        all_closed(&f, &["/dev/vda"]);
    }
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
/// loaded: nothing of it is mounted, and the backup lacks it.
#[test]
fn inactive_boot_environments_that_cant_be_mounted_are_a_lack() {
    for (files, key, why) in [
        (&[][..], "available", "no /run that is a real directory"),
        (&[("run/bko-be/x", "")][..], "available", "its own /run/bko-be"),
        (&[("run/.k", "")][..], "unavailable", "isn't loaded"),
    ] {
        let f = be_fake(files, key);
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        assert!(!f.called(&format!("rpool/ROOT/old {WORK}/be")), "{why}");
        let (be, said) = (bes(&v), format!("{v:?}"));
        assert_eq!(be.len(), 1, "{said}");
        assert!(be[0].starts_with("boot_environment rpool/ROOT/old [rpool/ROOT/old rpool/ROOT/old/var]: its files aren't saved ("), "{be:?}");
        assert!(be[0].contains(why) && be[0].ends_with(""), "{be:?}");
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
/// so the dump's `extra` and the state's `tree_bes` agree.  The backup lacks
/// a child with a space in its mount point; the boot environment's others are
/// taken.
#[test]
fn inactive_boot_environment_child_the_state_cant_keep_is_a_lack() {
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
    assert!(!f.called(&format!("rpool/ROOT/old/data {WORK}/be")), "{:?}", f.calls.borrow());
    let be = bes(&v);
    assert!(
        be.len() == 1
            && be[0].starts_with("dataset rpool/ROOT/old/data in rpool/ROOT/old: its files aren't saved (its name or mount point has a space")
            && be[0].ends_with(""),
        "{be:?}"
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
    assert_eq!(bes(&v), Vec::<String>::new());
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// The review of F6: two of a boot environment's children at one place (a
/// legacy one at its name, var, and one whose mountpoint is /var): the one
/// mounted on top (by path, then name) is taken, the hidden one isn't
/// mounted for nothing (`zfs_be::shadowed`): the backup lacks it.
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
    assert!(!f.called(&format!("rpool/ROOT/old/a {WORK}/be")), "{:?}", f.calls.borrow());
    assert!(f.called(&format!("rpool/ROOT/old/b {WORK}/be/old/var")));
    assert_eq!(
        bes(&v),
        ["dataset rpool/ROOT/old/a in rpool/ROOT/old: its files aren't saved (rpool/ROOT/old/b is mounted at its place, on top of it)"]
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

/// `luks_lvm` with a second LUKS volume of UUID, /dev/vda4.
fn luks_twice(uuid: &str) -> Fake {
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
        let f = luks_twice(&L1.to_uppercase());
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

/// The same for two UUIDs and one name: a copied disk was given a new UUID,
/// and its crypttab still names the mapping by the old one.
#[test]
fn two_luks_volumes_that_would_have_one_name_are_refused() {
    let old = "1b2c3d4e-0000-4000-8000-00000000000b";
    let f = luks_twice(old).content(
        "/dev/mapper/vg0-root",
        &[("etc/crypttab", &format!("luks-{old} UUID={L1} none luks\n"))],
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("a", "/run/k")]));
    let (code, text) = refusal(&v);
    assert_eq!((c, code.as_str()), (1, "names_differ"), "{text}");
    assert!(
        text.contains(&format!(
            "/dev/vda4 and /dev/vda3 would both be opened as luks-{old}"
        )),
        "{text}"
    );
    assert_eq!(v.get_arr("close_problems").map(Vec::len), Some(0));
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
    // Nor when zpool can't say at all: that isn't "no such pool".
    let f = f.exact(&key(own), Out::fail(1, "internal error: failed to initialize ZFS library"));
    let (c, v) = super::close(&f, STATE);
    assert_eq!(c, 1, "{}", v.pretty());
    assert!(v.compact().contains("whether the pool rpool is still imported"), "{}", v.pretty());
    assert!(!f.called("blockdev --setrw") && f.files.borrow().contains_key(STATE));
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
        .text(&["btrfs", "subvolume", "list", "-qR", &top], "ID 256 gen 9 top level 5 parent_uuid - path root\nID 257 gen 9 top level 5 parent_uuid - path home\nID 258 gen 9 top level 5 parent_uuid 1-2 path snap\nID 259 gen 9 top level 256 parent_uuid - path root/var/lib/machines\n")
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

/// The rows of V's `unmounted` for btrfs subvolumes, one line each.
fn subvolume_rows(v: &Value) -> Vec<String> {
    let un = v.get_arr("unmounted").unwrap().iter();
    un.filter(|u| u.get_str("kind") == Some("subvolume"))
        .map(|u| {
            let lack = if u.get_bool("partial").unwrap() { "LACK " } else { "" };
            format!("{lack}{}: {}", u.get_str("name").unwrap(), u.get_str("why").unwrap())
        })
        .collect()
}

/// The user, 2027-01-02: a subvolume that nothing mounts, or that another mount
/// hides, is a lack, unless it is known to hold no files, or is certainly a
/// snapshot.
#[test]
fn a_subvolume_that_nothing_mounts_is_a_lack_if_it_may_hold_files() {
    const FILES: &str = "this PC doesn't mount it: its files aren't saved";
    const NONE: &str = "this PC doesn't mount it: it holds no files";
    const SNAPSHOT: &str = "a snapshot that this PC doesn't mount: not backed up";
    let top = format!("{WORK}/top-FS1");
    for (what, rows, files, want) in [
        ("files", "- path old", &["old/etc/x"][..], vec![format!("LACK old: {FILES}")]),
        ("empty", "- path old", &["old/"], vec![format!("old: {NONE}")]),
        ("empty folders", "- path old", &["old/a/b/"], vec![format!("old: {NONE}")]),
        // openSUSE's @: what is in it has rows of its own.
        ("a parent of others", "- path old\n- path old/srv", &["old/srv/x"], vec![format!("old: {NONE}"), format!("LACK old/srv: {FILES}")]),
        ("a name's beginning", "- path old\n- path old-2", &["old-2/x"], vec![format!("old: {NONE}"), format!("LACK old-2: {FILES}")]),
        ("a read-only snapshot", "1-2 path ro", &["ro/x"], vec![format!("ro: {SNAPSHOT}")]),
        // It may be a live one that was put back from a snapshot.
        ("a writable one with an origin", "1-2 path old", &["old/x"], vec![format!("LACK old: {FILES}")]),
        ("Timeshift's", "1-2 path timeshift-btrfs/snapshots/2026-11-14_04-34-40/@", &["timeshift-btrfs/snapshots/2026-11-14_04-34-40/@/x"],
         vec![format!("timeshift-btrfs/snapshots/2026-11-14_04-34-40/@: {SNAPSHOT}")]),
        ("the system that Timeshift put aside", "- path timeshift-btrfs/snapshots/2026-11-14_04-34-40/@", &["timeshift-btrfs/snapshots/2026-11-14_04-34-40/@/x"],
         vec![format!("timeshift-btrfs/snapshots/2026-11-14_04-34-40/@: {SNAPSHOT}")]),
        ("snapper's", "- path .snapshots/1/snapshot", &[".snapshots/1/snapshot/x"], vec![format!(".snapshots/1/snapshot: {SNAPSHOT}")]),
        ("Nobara's", "- path .nobara-updater/0123456789abcdef0123456789abcdef/displaced", &[".nobara-updater/0123456789abcdef0123456789abcdef/displaced/x"],
         vec![format!(".nobara-updater/0123456789abcdef0123456789abcdef/displaced: {SNAPSHOT}")]),
        // The old system, Docker's layers and all.
        ("in Timeshift's", "- path timeshift-btrfs/snapshots/2026-11-14_04-34-40/@/var/lib/docker/btrfs/subvolumes/1a",
         &["timeshift-btrfs/snapshots/2026-11-14_04-34-40/@/var/lib/docker/btrfs/subvolumes/1a/x"],
         vec![format!("timeshift-btrfs/snapshots/2026-11-14_04-34-40/@/var/lib/docker/btrfs/subvolumes/1a: {SNAPSHOT}")]),
        ("beside Timeshift's", "- path timeshift-btrfs/old", &["timeshift-btrfs/old/x"], vec![format!("LACK timeshift-btrfs/old: {FILES}")]),
        // Read-only, and its origin is the one received before it (btrbk's, from another PC).
        ("a received one", "1-2 received_uuid 3-4 path ro", &["ro/x"], vec![format!("LACK ro: {FILES}")]),
        ("a received one, empty", "1-2 received_uuid 3-4 path ro", &["ro/"], vec![format!("ro: {NONE}")]),
        ("no received one", "1-2 received_uuid - path ro", &["ro/x"], vec![format!("ro: {SNAPSHOT}")]),
        ("snapper's, received", "1-2 received_uuid 3-4 path .snapshots/1/snapshot", &[".snapshots/1/snapshot/x"], vec![format!(".snapshots/1/snapshot: {SNAPSHOT}")]),
        ("in a mounted one", "- path home/old", &["home/old/x"], vec![]),
        ("in the mounted top level", "- path old\n- path root/home/old", &["old/x", "root/home/old/x"], vec![]),
        // In the mounted root, where fstab mounts another subvolume, or another disk, over it.
        ("hidden", "- path root/home", &["root/home/x"], vec!["LACK root/home: this PC mounts /home over it: its files aren't saved".into()]),
        ("hidden, farther up", "- path root/boot/old/er", &["root/boot/old/er/x"], vec!["LACK root/boot/old/er: this PC mounts /boot over it: its files aren't saved".into()]),
        ("hidden, empty", "- path root/home/old", &["root/home/old/a/"], vec!["root/home/old: this PC mounts /home over it: it holds no files".into()]),
        ("hidden, a snapshot", "1-2 path root/home/ro", &["root/home/ro/x"], vec![format!("root/home/ro: {SNAPSHOT}")]),
        ("a hidden one's name's beginning", "- path root/home-2", &["root/home-2/x"], vec![]),
    ] {
        let mut list = "ID 256 gen 9 top level 5 parent_uuid - path root\nID 257 gen 9 top level 5 parent_uuid - path home\n".to_string();
        for (row, id) in rows.lines().zip(300..) {
            let _ = writeln!(list, "ID {id} gen 9 top level 5 parent_uuid {row}");
        }
        let files: Vec<(&str, &str)> = files.iter().map(|f| (*f, "")).collect();
        let mut f = btrfs_fake(0)
            .text(&["btrfs", "subvolume", "list", "-qR", &top], &list)
            .text(&["btrfs", "property", "get", "-ts", &format!("{top}/ro"), "ro"], "ro=true\n")
            .text(&["btrfs", "property", "get", "-ts", &format!("{top}/root/home/ro"), "ro"], "ro=true\n")
            .text(&["btrfs", "property", "get", "-ts", &format!("{top}/old"), "ro"], "ro=false\n")
            .content("/dev/vda2", &files);
        if what == "in the mounted top level" {
            let fstab = "UUID=FS1 / btrfs subvol=root 0 0\nUUID=BOOT /boot ext4 defaults 1 2\nUUID=FS1 /home btrfs subvol=/ 0 0\n";
            f = f.content("/dev/vda2", &[("root/etc/fstab", fstab)]);
        }
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(subvolume_rows(&v), want, "{what}");
        assert_eq!(super::close(&f, STATE).0, 0);
        all_closed(&f, &["/dev/vda"]);
    }
}

/// openSUSE's @ (the user, 2027-01-02): no lack, if all that it holds beside
/// the running system is snapper's file, which that system has too.
#[test]
fn opensuses_unused_snapper_file_is_no_lack() {
    const LEFT: &str = "@/etc/snapper/configs/root";
    const OWN: &str = "@/.snapshots/1/snapshot/etc/snapper/configs/root";
    const ALONE: &str = "@: this PC doesn't mount it: it holds only etc/snapper/configs/root, and the running system has its own copy of that file";
    const LACK: &str = "LACK @: this PC doesn't mount it: its files aren't saved";
    let top = format!("{WORK}/top-FS1");
    let fstab = "UUID=FS1 / btrfs subvol=@/.snapshots/1/snapshot 0 0\nUUID=BOOT /boot ext4 defaults 1 2\nUUID=FS1 /home btrfs subvol=@/home 0 0\n";
    for (what, files, want) in [
        ("as installed", &[LEFT, OWN][..], ALONE),
        ("one more file", &[LEFT, OWN, "@/etc/fstab"], LACK),
        ("another file", &[OWN, "@/etc/snapper/configs/home"], LACK),
        ("a file in a folder of its name", &[OWN, "@/etc/snapper/configs/root/x"], LACK),
        ("no copy in the running system", &[LEFT], LACK),
        ("a link", &[LEFT, OWN], LACK),
        ("a link in the running system", &[LEFT, OWN], LACK),
        ("a folder that can't be read", &[LEFT, OWN], LACK),
        ("the running system is beside it", &[LEFT, "sys/etc/snapper/configs/root"], LACK),
    ] {
        let beside = what == "the running system is beside it";
        let (root, fstab) = if beside {
            ("sys", fstab.replace("@/.snapshots/1/snapshot", "sys"))
        } else {
            ("@/.snapshots/1/snapshot", fstab.to_string())
        };
        let list = format!("ID 256 gen 9 top level 5 parent_uuid - path @\nID 257 gen 9 top level 256 parent_uuid - path @/home\nID 258 gen 9 top level 256 parent_uuid - path {root}\n");
        let mut f = btrfs_fake(0).text(&["btrfs", "subvolume", "list", "-qR", &top], &list);
        f.content.remove("/dev/vda2");
        f.subvol_ids.clear();
        f.subvol_ids.insert(258, root.into());
        let at = |p: &str| format!("{root}/{p}");
        let (tab, release, boot, home) = (at("etc/fstab"), at("etc/os-release"), at("boot/"), at("home/"));
        let mut all = vec![(tab.as_str(), fstab.as_str()), (release.as_str(), "ID=opensuse-leap\n"), (boot.as_str(), ""), (home.as_str(), ""), ("@/home/m/x", "")];
        all.extend(files.iter().map(|p| (*p, "")));
        let mut f = f
            .text(&["btrfs", "inspect-internal", "rootid", ALT], "258\n")
            .content("/dev/vda2", &all);
        if what == "a link" {
            f.links.insert(format!("{top}/{LEFT}"), "/nowhere".into());
        } else if what == "a link in the running system" {
            f.links.insert(format!("{ALT}/etc/snapper/configs/root"), "/nowhere".into());
        } else if what == "a folder that can't be read" {
            f.closed.insert(format!("{top}/@"));
        }
        let (c, v) = open(&f, &opts(&["vda"], &[]));
        ok_or_show(c, &v, &f);
        assert_eq!(subvolume_rows(&v), [want], "{what}");
        assert_eq!(super::close(&f, STATE).0, 0);
    }
}

/// One that can't be looked into may hold files.
#[test]
fn a_subvolume_that_cant_be_looked_into_is_a_lack() {
    let top = format!("{WORK}/top-FS1");
    let mut f = btrfs_fake(0)
        .text(&["btrfs", "subvolume", "list", "-qR", &top], "ID 256 gen 9 top level 5 parent_uuid - path root\nID 257 gen 9 top level 5 parent_uuid - path home\nID 258 gen 9 top level 5 parent_uuid - path old\n")
        .content("/dev/vda2", &[("old/x/", "")]);
    f.closed.insert(format!("{top}/old"));
    let (c, v) = open(&f, &opts(&["vda"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(subvolume_rows(&v), ["LACK old: this PC doesn't mount it: it can't be looked into, and isn't saved"]);
}

/// The superblock of device ID of the btrfs FSID, which counts DEVS, as
/// `btrfs inspect-internal dump-super` prints it.
fn seeded_superblock(fsid: &str, devs: u32, id: u32) -> String {
    format!(
        "magic\t\t_BHRfS_M [match]\nfsid\t\t{fsid}\nchunk_root_generation\t8\nchunk_root\t\t22036480\nchunk_root_level\t0\nlog_root\t0\nnum_devices\t{devs}\ndev_item.devid\t\t{id}\n"
    )
}

/// F with DEVS, the two devices of the btrfs FS1.
fn btrfs_on_two(f: Fake, devs: [&str; 2]) -> Fake {
    devs.iter().zip(1..).fold(f, |f, (d, id)| {
        f.text(
            &["btrfs", "inspect-internal", "dump-super", d],
            &seeded_superblock("FS1", 2, id),
        )
    })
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

/// A seed device with nothing here that is built on it opens, with a
/// warning: what is built on it, on another disk, has the newer files.
#[test]
fn a_seed_device_with_nothing_built_on_it_here_is_opened_with_a_warning() {
    for flags in ["", SEED_FLAGS] {
        let f = btrfs_fake(0).text(
            &["btrfs", "inspect-internal", "dump-super", "/dev/vda2"],
            &(flags.to_string() + &seeded_superblock("FS1", 1, 1)),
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

#[test]
fn a_btrfs_built_on_a_seed_device_is_refused_for_that() {
    // `btrfstune -S 1 /dev/vda1`, then `btrfs device add /dev/vda3` on its
    // mount: a btrfs of its own, FS1, which counts the seed as a device.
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
        // Its fstab names the root as it was before the device was added.
        let f = f
            .content(
                "/dev/vda3",
                &[("etc/fstab", "/dev/vda1 / btrfs defaults 0 0\n")],
            )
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
    // The seeds are named as the installed system has them, whose /dev/vda1
    // may be another disk's, and all at once, for the btrfs it mounts.
    let one = [(1, "SEED"), (2, "FS1")];
    let two = [(1, "SEED"), (2, "SEED2"), (3, "FS1")];
    for (devs, here, seeds, ids) in [
        (
            &one[..],
            1,
            "a seed device (devid 1, btrfs SEED, disk serial S1)",
            "1",
        ),
        (&one, 0, "a seed device (devid 1, btrfs SEED)", "1"),
        (
            &two,
            0,
            "seed devices (devid 1, btrfs SEED; devid 2, btrfs SEED2)",
            "1 2",
        ),
        (
            &two,
            1,
            "seed devices (devid 1, btrfs SEED, disk serial S1; devid 2, btrfs SEED2)",
            "1 2",
        ),
        (
            &two,
            2,
            "seed devices (devid 1, btrfs SEED, disk serial S1; devid 2, btrfs SEED2, disk serial S1)",
            "1 2",
        ),
    ] {
        let (code, text) = refused(devs, here, true);
        assert_eq!(code, "btrfs_unhandled", "{text}");
        assert!(
            text.starts_with(&format!("btrfs FS1 is built on {seeds},"))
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
    // A directory: empty, not, or not to be listed.
    assert_eq!(h.empty(&at("dir")), Some(true));
    assert_eq!(h.empty(at("dir").trim_end_matches("/dir")), Some(false));
    assert_eq!(h.empty(&at("none")), None);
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

/// What a dataset holds: directories alone, at any depth, are no files;
/// anything else is, and what can't be read isn't known.
#[test]
fn directories_alone_are_no_files() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = crate::testutil::TempDir::new("has-files");
    let t = dir.path();
    let h = super::host::RealHost {
        log_path: t.join("log").to_str().unwrap().to_string(),
    };
    let top = |name: &str| {
        let top = t.join(name);
        std::fs::create_dir_all(top.join("data/a/b")).unwrap();
        std::fs::create_dir_all(top.join("srv")).unwrap();
        top
    };
    let has = |p: &std::path::Path| h.has_files(p.to_str().unwrap(), &[]);
    std::fs::create_dir_all(t.join("empty")).unwrap();
    assert_eq!(has(&t.join("empty")), Some(false));
    assert_eq!(has(&top("dirs")), Some(false));
    assert_eq!(has(&t.join("none")), None);
    let p = top("deep");
    std::fs::write(p.join("data/a/b/f"), "").unwrap();
    assert_eq!(has(&p), Some(true));
    let p = top("link");
    symlink("/nowhere", p.join("data/a/l")).unwrap();
    assert_eq!(has(&p), Some(true));
    let p = top("link-to-dir");
    symlink("../srv", p.join("data/l")).unwrap();
    assert_eq!(has(&p), Some(true));
    // (No device node without CAP_MKNOD: a FIFO is as little a file.)
    let p = top("fifo");
    let made = std::process::Command::new("mkfifo").arg(p.join("data/p")).status();
    assert!(made.unwrap().success());
    assert_eq!(has(&p), Some(true));
    // ZFS's own directory at the top is no content; one further down is.
    let p = top("snapdir");
    std::fs::create_dir_all(p.join(".zfs/snapshot/s")).unwrap();
    std::fs::write(p.join(".zfs/snapshot/s/f"), "").unwrap();
    assert_eq!(has(&p), Some(false));
    std::fs::create_dir(p.join("data/.zfs")).unwrap();
    std::fs::write(p.join("data/.zfs/f"), "").unwrap();
    assert_eq!(has(&p), Some(true));
    // Nor is what lies in a directory that another subvolume is in.
    let p = top("apart");
    std::fs::write(p.join("data/a/f"), "").unwrap();
    let apart = |dir: &str| h.has_files(p.to_str().unwrap(), &[p.join(dir).to_str().unwrap().to_string()]);
    assert_eq!((apart("data/a"), apart("srv")), (Some(false), Some(true)));
    assert_eq!((apart("data/a/f"), apart("data/a/g")), (Some(false), Some(true)));
    let regular = |name: &str| h.is_real_file(t.join(name).to_str().unwrap());
    assert_eq!(
        ["deep/data/a/b/f", "link/data/a/l", "fifo/data/p", "dirs/data", "none"].map(regular),
        [true, false, false, false, false]
    );
    let p = top("closed");
    std::fs::set_permissions(p.join("data/a"), PermissionsExt::from_mode(0o000)).unwrap();
    if std::fs::read_dir(p.join("data/a")).is_err() {
        assert_eq!(has(&p), None);
        // (A file beside it: that much is known.)
        std::fs::write(p.join("srv/f"), "").unwrap();
        assert_eq!(has(&p), Some(true));
    } else {
        eprintln!("SKIP: root reads a directory of mode 0000");
    }
    std::fs::set_permissions(p.join("data/a"), PermissionsExt::from_mode(0o700)).unwrap();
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
        let cfg = r#"{"version":5000,"name":"rpool","state":0,"txg":4,"pool_guid":777,"guid":43}"#;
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
            &format!("btrfs subvolume list -qR {top}"),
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

/// What the open makes of a machine with two LUKS volumes and FILES in its
/// root, ESP on its ESP: the names of the root's volume and of the other,
/// or the refusal's code.  The stick finds the data disk first: vda, L2 on
/// vda2; the root is on vdb, on L1 on vdb2, by the mapping cryptroot in its
/// fstab, which mounts that one once more.
fn two_luks(files: &[(&str, &str)], esp: &[(&str, &str)]) -> String {
    two_luks_with(files, esp, &[]).unwrap_or_else(|e| e.0)
}

/// `two_luks`, with THEIRS on the filesystem in L2; a refusal's text too.
fn two_luks_with(
    files: &[(&str, &str)],
    esp: &[(&str, &str)],
    theirs: &[(&str, &str)],
) -> Result<String, (String, String)> {
    let disks = lsblk_key(&["/dev/vda", "/dev/vdb"]);
    let luks = |dev: &str, uuid: &str| {
        n(dev, "part", "crypto_LUKS")
            .uuid(uuid)
            .set("fsver", "2")
            .set("partlabel", "crypt")
            .set("partuuid", format!("part-{}", &uuid[..1]))
    };
    let vdb = n("/dev/vdb", "disk", "")
        .kid(n("/dev/vdb1", "part", "vfat").uuid("E1"))
        .kid(luks("/dev/vdb2", L1));
    let vda = n("/dev/vda", "disk", "").kid(luks("/dev/vda2", L2));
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
    let known = [
        "cryptroot",
        "old",
        "data",
        "donn\u{e9}es",
        r"donn\xc3\xa9es",
    ];
    for name in own.iter().map(String::as_str).chain(known) {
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
    let (c, v) = open(&f, &opts(&["vda", "vdb"], &[("any", "/run/k")]));
    let named = |dev: &str| {
        let opened = v.get_arr("opened").unwrap();
        let l = opened.iter().find(|o| o.get_str("dev") == Some(dev));
        l.unwrap().get_str("name").unwrap().to_string()
    };
    let got = if c == 0 {
        assert_eq!(super::close(&f, STATE).0, 0);
        let names = format!("{}, {}", named("/dev/vdb2"), named("/dev/vda2"));
        Ok(names.replace(L1, "L1").replace(L2, "L2"))
    } else {
        Err(refusal(&v))
    };
    all_closed(&f, &["/dev/vda", "/dev/vdb"]);
    got
}

/// `two_luks`' fstab with `/` by its UUID: whose cryptroot is, it doesn't say.
const BY_UUID_FSTAB: (&str, &str) = (
    "etc/fstab",
    "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n/dev/mapper/cryptroot /srv/vol auto defaults 0 2\n",
);

/// And without that name.
const PLAIN_FSTAB: (&str, &str) = (
    "etc/fstab",
    "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /efi vfat defaults 0 2\nUUID=D2 /srv/data ext4 defaults 0 2\n",
);

#[test]
fn a_cryptdevice_path_names_the_volume_of_the_root_and_no_other() {
    // The kernel numbers the disks as it finds them: the installed system's
    // vda2 is the stick's vdb2, and its /home would be read off the other
    // disk.  The hook opens the volume `/` is on.
    let open = |line: &str| {
        let grub = format!("GRUB_CMDLINE_LINUX=\"{line}\"\n");
        two_luks(&[("etc/default/grub", &grub), BY_UUID_FSTAB], &[])
    };
    for dev in [
        "/dev/vda2",
        "/dev/vdb2",
        "/dev/sda2",
        // (Both volumes have this one.)
        "PARTLABEL=crypt",
        "/dev/disk/by-partlabel/crypt",
    ] {
        for line in [
            format!("cryptdevice={dev}:cryptroot"),
            format!("cryptroot={dev} cryptdm=cryptroot"),
        ] {
            assert_eq!(open(&line), "cryptroot, luks-L2", "{line}");
        }
    }
    // A tag goes before a number.
    let both = "cryptdevice=/dev/vda2:old cryptdevice=PARTUUID=part-1:cryptroot";
    assert_eq!(open(both), "cryptroot, luks-L2");
    // The other volume has crypttab's name, by a path too.
    let grub = "GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vdb2:cryptroot\"\n";
    let tab = ("etc/crypttab", "data /dev/vda2 none luks\n");
    let files = [("etc/default/grub", grub), tab, BY_UUID_FSTAB];
    assert_eq!(two_luks(&files, &[]), "cryptroot, data");
    // Another partition, another volume's tag, or a comment: the root's has
    // no name, and the line of fstab that needs one stops the open.
    for other in [
        "cryptdevice=/dev/vda3:cryptroot",
        "cryptdevice=/dev/vda:cryptroot",
        "cryptdevice=PARTUUID=part-2:cryptroot",
        "quiet\" # cryptdevice=/dev/vdb2:cryptroot",
    ] {
        assert_eq!(open(other), "fstab_device_missing", "{other}");
    }
}

#[test]
fn fstab_s_name_for_the_root_names_its_volume() {
    // Where nothing else does, or a hook's line of other days.
    let grub = "GRUB_CMDLINE_LINUX=\"cryptdevice=/dev/vdb2:old\"\n";
    let files = [("etc/default/grub", grub)];
    for files in [&[][..], &files] {
        assert_eq!(two_luks(files, &[]), "cryptroot, luks-L2");
    }
    // As the installed system has `données` there.
    let fstab = BY_UUID_FSTAB.1.replace("UUID=R1", "/dev/mapper/cryptroot");
    let fstab = fstab.replace("cryptroot", r"donn\xc3\xa9es");
    let got = two_luks(&[("etc/fstab", &fstab)], &[]);
    assert_eq!(got, r"donn\xc3\xa9es, luks-L2");
    // What has it by its UUID goes first, as ever.
    let tab = format!("cryptroot UUID={L1} none luks\n");
    let files = [files[0], BY_UUID_FSTAB, ("etc/crypttab", &tab)];
    assert_eq!(two_luks(&files, &[]), "cryptroot, luks-L2");
    // `/` is on an LV: the name is the LV's, though the VG has another now.
    let fstab = FSTAB.replace("vg0-root", "vg1-root");
    let files = [("etc/fstab", fstab.as_str()), ("etc/crypttab", "")];
    let f = luks_lvm().content("/dev/mapper/vg0-root", &files);
    let (c, v) = open(&f, &opts(&["vda"], &[("any", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert!(!f.called("vg1-root"));
}

#[test]
fn limine_s_command_lines_name_the_root_s_volume_and_no_other() {
    let default = |o: &str| format!("KERNEL_CMDLINE[default]=\"quiet {o} rw\"\n");
    let conf = |o: &str| format!("timeout: 3\n/Arch\n    protocol: linux\n    cmdline: {o} rw\n");
    let tag = "cryptdevice=PARTUUID=part-1:cryptroot";
    let path = "cryptdevice=/dev/vda2:cryptroot";
    let uuid = format!("rd.luks.name={L1}=cryptroot");
    let open = |root: &str, esp: &str, text: &str| {
        two_luks(&[BY_UUID_FSTAB, (root, text)], &[(esp, text)])
    };
    // In the root, its own /boot included, and on the ESP.
    for (root, esp, text) in [
        ("etc/default/limine", "", default(tag)),
        ("boot/limine.conf", "", conf(path)),
        ("boot/limine/limine.conf", "", conf(&uuid)),
        ("", "limine.conf", conf(&uuid)),
        ("", "limine/limine.conf", conf(tag)),
        ("", "EFI/arch-limine/limine.conf", conf(path)),
    ] {
        assert_eq!(open(root, esp, &text), "cryptroot, luks-L2", "{root}{esp}");
    }
    // A comment names nothing.
    let comment = "#".to_string() + &default(&uuid);
    let got = open("etc/default/limine", "", &comment);
    assert_eq!(got, "fstab_device_missing");
    let comment = conf(&uuid).replace("    cmdline", "    #cmdline");
    assert_eq!(open("", "limine.conf", &comment), "fstab_device_missing");
    // The line opens the volume, not fstab, whatever that calls `/`.
    let fstab = BY_UUID_FSTAB.1.replace("UUID=R1", "/dev/mapper/old");
    let got = two_luks(&[("etc/fstab", &fstab)], &[("limine.conf", &conf(&uuid))]);
    assert_eq!(got, "cryptroot, luks-L2");
    // limine.conf keeps the lines of other days and other systems.
    let other = conf(&format!("{uuid} rd.luks.name={L2}=data"));
    let got = two_luks(&[], &[("limine.conf", &other)]);
    assert_eq!(got, "cryptroot, luks-L2");
}

#[test]
fn the_root_s_volume_gets_no_name_that_another_has() {
    let tab = format!("data UUID={L2} none luks\n");
    let l2 = format!("luks-{L2}");
    let hook = |name: &str| format!("cryptdevice=/dev/vda2:{name}");
    for (tab, line, want) in [
        // By crypttab, or without a name of its own.
        (tab.as_str(), hook("data"), "luks-L1, data"),
        ("", hook(&l2), "luks-L1, luks-L2"),
        // The system was copied with its names, and the old disk's volume is
        // the data volume now.
        (&tab, hook(&l2), "luks-L2, data"),
        // The next one that fits.
        (
            &tab,
            hook("data") + " " + &hook("cryptroot"),
            "cryptroot, data",
        ),
    ] {
        let grub = format!("GRUB_CMDLINE_LINUX=\"{line}\"\n");
        let files = [
            ("etc/crypttab", tab),
            ("etc/default/grub", &grub),
            PLAIN_FSTAB,
        ];
        assert_eq!(two_luks(&files, &[]), want, "{tab}{line}");
    }
}

#[test]
fn a_name_for_two_luks_volumes_stops_the_open() {
    // The system was copied to this disk, and the old one is still in.
    let tab = format!("cryptroot UUID={L1} none luks\n");
    let old = format!("options rd.luks.name={L2}=cryptroot root=/dev/mapper/cryptroot\n");
    let both = format!("{old}options rd.luks.name={L1}=cryptroot root=/dev/mapper/cryptroot\n");
    for (tab, entries) in [(tab.as_str(), &old), ("", &both)] {
        let esp = [("loader/entries/arch.conf", entries.as_str())];
        let (code, text) = two_luks_with(&[("etc/crypttab", tab)], &esp, &[]).unwrap_err();
        assert_eq!(code, "names_differ", "{text}");
        let two = "/dev/vda2 and /dev/vdb2 would both be opened as cryptroot, ";
        assert!(text.starts_with(two) && text.contains("(--disk "), "{text}");
    }
}

#[test]
fn a_name_on_an_encrypted_boot_doesn_t_stop_the_open() {
    // grub.cfg is on a volume that is open by its name the second time only.
    // The root's has none in the root, so it keeps the one it has.
    let tab = format!("data UUID={L2} none luks\n");
    let fstab = PLAIN_FSTAB.1;
    let fstab = fstab.replace("UUID=D2 /srv/data", "/dev/mapper/data /boot");
    let files = [
        ("etc/fstab", fstab.as_str()),
        ("etc/crypttab", &tab),
        ("boot/.k", ""),
    ];
    let menu = "\tlinux /vmlinuz cryptdevice=PARTUUID=part-1:cryptroot\n";
    let got = two_luks_with(&files, &[], &[("grub/grub.cfg", menu)]);
    assert_eq!(got, Ok("luks-L1, data".into()));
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
fn a_name_on_the_command_line_is_checked_however_it_is_given() {
    // By the volume's UUID, a tag or a path, for GRUB, systemd-boot and
    // Limine: one that cryptsetup refuses (or that isn't UTF-8) is passed
    // over, and one that device-mapper escapes opens.
    let mut wrong = Vec::new();
    let mut check = |name: &str, fstab: (&str, &str), want: &str| {
        for line in [
            format!("rd.luks.name={L1}={name}"),
            format!("cryptdevice=UUID={L1}:{name}"),
            format!("cryptdevice=PARTUUID=part-1:{name}:allow-discards"),
            format!("cryptdevice=/dev/vda2:{name}"),
            format!("cryptroot=/dev/vda2 cryptdm={name}"),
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
    let long = "\u{437}".repeat(13);
    for name in [long.as_str(), r"a\x20b(c)", "donn\u{fffd}es"] {
        check(name, PLAIN_FSTAB, "luks-L1, luks-L2");
    }
    let fstab = BY_UUID_FSTAB.1.replace("cryptroot", r"donn\xc3\xa9es");
    let fstab = ("etc/fstab", fstab.as_str());
    check("donn\u{e9}es", fstab, "donn\u{e9}es, luks-L2");
    assert_eq!(wrong, Vec::<String>::new());
}

#[test]
fn a_cryptdevice_path_names_neither_volume_of_a_root_on_two() {
    // btrfs on both: the hook opens one of them, and which isn't said.  Nor
    // is it once the other is open again under crypttab's name for it.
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
                &["btrfs", "subvolume", "list", "-qR", &top],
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
/// of two devices: the first in L1 on vda2, the other vg0's root on vdb2.
/// FILES are in `/`.
fn names_beside_an_lv(files: &[(&str, &str)]) -> Vec<String> {
    let disks = lsblk_key(&["/dev/vda", "/dev/vdb"]);
    let part = |dev: &str, fstype: &str, uuid: &str| n(dev, "part", fstype).uuid(uuid);
    let luks = part("/dev/vda2", "crypto_LUKS", L1).set("fsver", "2");
    let bare = Out::text(&tree(&[
        n("/dev/vda", "disk", "")
            .kid(part("/dev/vda1", "vfat", "E1"))
            .kid(luks),
        n("/dev/vdb", "disk", "").kid(part("/dev/vdb2", "LVM2_member", "")),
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
        .text(&["btrfs", "subvolume", "list", "-qR", &top], "")
        .text(&["btrfs", "inspect-internal", "rootid", ALT], "5\n")
        .content("/dev/vda1", &[(".k", "")]);
    for dev in ["/dev/vda2", "/dev/mapper/vg0-root"] {
        f = f.content(dev, &[("etc/os-release", "ID=arch\n"), ("efi/.k", "")]);
        f = f.content(dev, files);
    }
    f = on_disk(with_vg0_root(f, &disks), "/dev/vda1", "/dev/vda");
    let first = format!("luks-{L1}");
    for name in [first.as_str(), "base"] {
        let map = format!("/dev/mapper/{name}");
        let is = r#""name":"/dev/vda2""#;
        let kid = n(&map, "crypt", "btrfs").uuid("FS1").json().compact();
        let with = format!(r#"{is},"children":[{kid}]"#);
        f = on_disk(f, &map, "/dev/vda").on(
            &["cryptsetup", "open", &format!("/dev/vda2 {name}")],
            vec![Effect::Edit(disks.clone(), is.into(), with)],
        );
        f = btrfs_on_two(f, [&map, "/dev/mapper/vg0-root"]);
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

/// A LUKS volume that a device of the root's btrfs is in gets no name from
/// fstab's line for `/` where that is an LV beside it (QA 57): it had the
/// LV's, and nothing opened.
#[test]
fn a_volume_beside_the_lv_fstab_has_for_the_root_keeps_its_name() {
    let fstab = "/dev/mapper/vg0-root / btrfs defaults 0 0\nUUID=E1 /efi vfat defaults 0 2\n";
    let tab = format!("base UUID={L1} none luks\n");
    let own = format!("luks-{L1}");
    for (tab, name) in [(tab.as_str(), "base"), ("", &own)] {
        let files = [("etc/fstab", fstab), ("etc/crypttab", tab)];
        assert_eq!(names_beside_an_lv(&files), [name]);
    }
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
        .zfs_list(
            "name,mountpoint,canmount,mounted,keystatus,org.zfsbootmenu:active",
            &format!("rpool\tnone\toff\tno\t-\t-\nrpool/ROOT\tnone\toff\tno\tavailable\t-\n{a}\t{ALT}\ton\tyes\tavailable\t-\n{b}\t{ALT}\tnoauto\tno\tavailable\t-\n{b}/var/lib\t{ALT}/var/lib\ton\tno\tavailable\t-\n{a}/var/lib\t{ALT}/var/lib\ton\tyes\tavailable\t-\nrpool/home\t{ALT}/home\ton\tyes\tavailable\t-\n"),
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
    assert_eq!(
        bes(&v),
        [format!("boot_environment {b} [{b}]: its files aren't saved (the root has no /run that is a real directory to keep them under: the backup would make one it never had)")]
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
        .find(|u| u.get_str("device") == Some("/dev/vda3"))
        .unwrap();
    assert!(u.get_str("why").unwrap().contains("ABRoot"));
    // The user, 2027-01-02: another boot environment, which the backup lacks.
    assert_eq!(
        (u.get_str("kind"), u.get_str("name"), u.get_bool("partial")),
        (Some("boot_environment"), Some("vos-a"), Some(true))
    );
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
            .text(&["btrfs", "subvolume", "list", "-qR", &top], "");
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
        .find(|u| u.get_str("device") == Some("/dev/vda3"))
        .unwrap();
    assert!(u.get_str("why").unwrap().contains("ABRoot"));
    // The user, 2027-01-02: another boot environment, which the backup lacks.
    assert_eq!(
        (u.get_str("kind"), u.get_str("name"), u.get_bool("partial")),
        (Some("boot_environment"), Some("vos-a"), Some(true))
    );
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
        "{\"format\": \"bko-holt-source-state\", \"schema\": 1, \"altroot\": \"/\"}",
        "{\"format\": \"bko-holt-source-state\", \"schema\": 1, \"altroot\": \"rel\"}",
        "{\"format\": \"bko-holt-source-state\", \"schema\": 1, \"altroot\": \"/mnt/../x\"}",
        "not json",
    ] {
        assert!(super::state_source(bad).is_err(), "{bad}");
    }
    for up in ["/abs", "../x", "a/../b", "a//b", ""] {
        let t = format!(
            "{{\"format\": \"bko-holt-source-state\", \"schema\": 1, \"altroot\": \"{ALT}\", \"etc_upper\": \"{up}\"}}"
        );
        assert!(super::state_source(&t).is_err(), "{up}");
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
    let ids = [(PU_B, "E2"), (PU_C, "E3")];
    esp_machine_of(root, copies.then_some(ids), esp_label)
}

/// `esp_machine` with COPIES' PARTUUIDs and volume IDs, vdb1's first.
fn esp_machine_of(root: &[(&str, &str)], copies: Option<[(&str, &str); 2]>, esp_label: &str) -> Fake {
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
    if let Some([(pu_b, id_b), (pu_c, id_c)]) = copies {
        disks.push(n("/dev/vdb", "disk", "").kid(esp("/dev/vdb1", pu_b).uuid(id_b)));
        disks.push(n("/dev/vdc", "disk", "").kid(esp("/dev/vdc1", pu_c).uuid(id_c)));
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

/// An ESP copy on a disk whose kernel name has a `/`, which the dump can't
/// take: each open writes it again, so its refusal names the ESP, and the way
/// out it names, an open without that disk, works.
#[test]
fn an_esp_on_a_disk_with_a_slash_in_its_name_is_named() {
    const AOE: &str = "/dev/etherd/e0.0";
    let root = [
        ("etc/fstab", "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /boot/efi vfat umask=0077 0 1\n"),
        ("boot/efi/.k", ""),
        ("run/.k", ""),
    ];
    let f = esp_machine(&root, true, "");
    let (argv, out) = lsblk_s(&format!("{AOE}p1"), AOE);
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let named = |disks: &[&str]| {
        let text = f.exact.borrow()[&lsblk_key(disks)].stdout.replace("/dev/vdc1", &format!("{AOE}p1"));
        text.replace("/dev/vdc", AOE)
    };
    let (all, mine) = (named(&[]), named(&["/dev/vda", "/dev/vdb", "/dev/vdc"]));
    let mut two = crate::json::parse(&mine).unwrap();
    two.get_mut("blockdevices").unwrap().as_array_mut().unwrap().pop();
    let f = f
        .exact(&lsblk_key(&[]), Out::text(&all))
        .exact(&lsblk_key(&["/dev/vda", "/dev/vdb", AOE]), Out::text(&mine))
        .exact(&lsblk_key(&["/dev/vda", "/dev/vdb"]), Out::text(&two.pretty()))
        .content(&format!("{AOE}p1"), &[("EFI/ubuntu/grubx64.efi", "")])
        .text(&argv, &out);
    let dumped = || {
        let state = f.files.borrow()[STATE].clone();
        let esp = super::slashed_esp(&state);
        super::state_in(&state).map(|_| ()).map_err(|why| super::source_untold(&why, esp.as_deref()))
    };
    for _ in 0..2 {
        let (c, v) = open(&f, &opts(&["vda", "vdb", AOE], &[]));
        ok_or_show(c, &v, &f);
        let refusal = dumped().unwrap_err();
        assert!(refusal.contains("/dev/etherd/e0.0p1 is an ESP that"), "{refusal}");
        assert!(refusal.contains("`bko-holt source open` without that disk"), "{refusal}");
        assert_eq!(super::close(&f, STATE).0, 0);
    }
    let (c, v) = open(&f, &opts(&["vda", "vdb"], &[]));
    ok_or_show(c, &v, &f);
    assert_eq!(dumped(), Ok(()));
    assert_eq!(super::close(&f, STATE).0, 0);

    // Another entry that can't be taken: the usual way out.
    for dev in ["../sda", "a//b", "a/b c", "sda 1", "/dev/sda1"] {
        let state = format!(r#"{{"tree_esps": [{{"dev": "{dev}"}}]}}"#);
        assert_eq!(super::slashed_esp(&state), None, "{dev}");
    }
    assert!(super::source_untold("x", None).contains("then `bko-holt source open` and the dump again"));
}

/// Cloned disks: the copies on vdb and vdc have one PARTUUID, so neither goes
/// by it, or the second would hide the first.  Each has a place of its own, in
/// the document, the state and the mounts alike: by its volume ID, or by its
/// kernel name where that is the same too.  The close takes both away, also
/// after a crash between the two mounts.
#[test]
fn esp_copies_with_one_partuuid_dont_hide_each_other() {
    let fstab = "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /boot/efi vfat umask=0077 0 1\n";
    let root = [("etc/fstab", fstab), ("boot/efi/.k", ""), ("run/x", "")];
    let (b, c) = ("4F3E-A1B2", "5A3E-A1B2");
    for (ids, names) in [([b, c], [b, c]), ([b, b], ["vdb1", "vdc1"])] {
        let f = esp_machine_of(&root, Some(ids.map(|id| (PU_B, id))), "");
        let (code, v) = open(&f, &opts(&["vda", "vdb", "vdc"], &[]));
        ok_or_show(code, &v, &f);
        let paths = names.map(|name| format!("/run/bko-esp/{name}"));
        let ats = names.map(|name| format!("{WORK}/esp/{name}"));
        let extra: Vec<String> = extra_kinds(&v).into_iter().map(|(_, target)| target).collect();
        assert_eq!(extra, paths);
        let mut st = super::state::State::load(&f, STATE).unwrap().unwrap();
        for (i, dev) in ["vdb1", "vdc1"].into_iter().enumerate() {
            let e = &st.tree_esps[i];
            assert_eq!((e.dev.as_str(), &e.path, &e.at), (dev, &paths[i], &ats[i]));
            assert!(f.called(&format!("/dev/{dev} {}", ats[i])));
        }
        assert_eq!(f.mounted()[3..], ats);
        // As if it had died before the second mount: recorded, not made, and
        // no copy named in the state yet.
        assert!(f.run(&["umount", &ats[1]]).ok());
        st.tree_esps.clear();
        st.save(&f, false).unwrap();
        assert_eq!(super::close(&f, STATE).0, 0);
        all_closed(&f, &["/dev/vda", "/dev/vdb", "/dev/vdc"]);
        let calls = f.calls.borrow();
        let off = |t: &str| calls.iter().rposition(|c| *c == format!("umount {t}")).unwrap();
        assert!(off(&ats[0]) < off(&format!("{WORK}/esp")));
    }
}

/// What a dump finds in the state after source open mounted two ESP copies on
/// cloned disks (vdb1 and vdc1, one PARTUUID), whose volume IDs are VOLUMES.
pub(crate) fn twin_esps(volumes: [&str; 2]) -> Vec<crate::sys::TreeEsp> {
    let root = [("etc/fstab", "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /boot/efi vfat umask=0077 0 1\n"), ("boot/efi/.k", ""), ("run/x", "")];
    let f = esp_machine_of(&root, Some(volumes.map(|id| (PU_B, id))), "");
    let (code, v) = open(&f, &opts(&["vda", "vdb", "vdc"], &[]));
    ok_or_show(code, &v, &f);
    super::state::State::load(&f, STATE).unwrap().unwrap().tree_esps
}

/// The dump takes the state of `twin_esps`' two copies, whichever names their
/// places have.
#[test]
fn a_dump_takes_the_places_of_esps_with_one_partuuid() {
    let root = [("etc/fstab", "UUID=R1 / ext4 defaults 0 1\nUUID=E1 /boot/efi vfat umask=0077 0 1\n"), ("boot/efi/.k", ""), ("run/x", "")];
    for (ids, names) in [(["1A34-ABCD", "1A34-ABCE"], ["1A34-ABCD", "1A34-ABCE"]), (["1A34-ABCD"; 2], ["vdb1", "vdc1"])] {
        let f = esp_machine_of(&root, Some(ids.map(|id| (PU_B, id))), "");
        let (code, v) = open(&f, &opts(&["vda", "vdb", "vdc"], &[]));
        ok_or_show(code, &v, &f);
        let state = f.files.borrow()[STATE].clone();
        let source = super::source_of(Ok(state), (1, 2), Some((3, 4)), |at| (at == ALT).then_some((1, 2)));
        let esps = source.unwrap().unwrap().tree_esps;
        let paths: Vec<&str> = esps.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(paths, names.map(|name| format!("/run/bko-esp/{name}")));
    }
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
/// where it hides nothing (the tree's /run).  So it does over one that
/// can't be listed, which isn't an empty one.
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
    let eio = (format!("{ALT}/boot"), "Input/output error (os error 5)".to_string());
    for unlisted in [None, Some(eio)] {
        let mut f = esp_machine(
            &[
                ("etc/fstab", "UUID=R1 / ext4 defaults 0 1\n"),
                ("boot/stray", "x"),
                ("usr/bin/clr-boot-manager", ""),
            ],
            false,
            "ESP",
        );
        f.bad.extend(unlisted);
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
            .any(|u| u.get_str("name") == Some("vos-a"))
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
        .text(&["btrfs", "subvolume", "list", "-qR", &top], list)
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
    let mut f = zfs_fake("ONLINE")
        .zfs_list(
            "name,canmount,mountpoint,keystatus,mounted",
            &format!(
                "rpool\toff\tnone\t-\tno\nrpool/ROOT/void\tnoauto\t{ALT}\tavailable\tyes\nrpool/ROOT/old\tnoauto\t{ALT}\tavailable\tno\n\
                 rpool/home\ton\t{ALT}/home\tavailable\tno\nrpool/varlog\ton\tlegacy\t-\tno\nrpool/lxd\tnoauto\tlegacy\t-\tno\nrpool/empty\ton\tnone\t-\tno\n\
                 rpool/locked\ton\tlegacy\tunavailable\tno\nrpool/bad\ton\tnone\t-\tno\nrpool/lf\ton\tlegacy\t-\tno\nrpool/gone\toff\tlegacy\t-\tno\n\
                 rpool/eio\ton\tlegacy\t-\tno\n"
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
    f.bad.insert("rpool/eio".into(), "Input/output error (os error 5)".into());
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    // The fstab line's is mounted; what can't be listed or opened isn't known
    // to be empty.
    let names: Vec<String> = bes(&v).iter().map(|l| l.split(':').next().unwrap().to_string()).collect();
    let want = ["rpool/bad", "rpool/eio", "rpool/locked", "rpool/lxd", "rpool/varlog"];
    let mut names: Vec<&str> = names.iter().filter_map(|n| n.strip_prefix("dataset ")).collect();
    names.sort_unstable();
    assert_eq!(names, want, "{}", v.pretty());
    let (c, _) = super::close(&f, STATE);
    assert_eq!(c, 0);
    all_closed(&f, &["/dev/vda"]);
}

/// The list of the pool's volumes, each with its size in bytes.
const ZFS_REFERENCED: &[&str] = &["zfs", "list", "-r", "-H", "-p", "-o", "name,referenced", "-t", "filesystem", "rpool"];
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

/// The ZFS volumes of V's `unmounted`: name, size, why, and whether the
/// backup lacks it.
fn volumes(v: &Value) -> Vec<(&str, Option<u64>, &str, bool)> {
    v.get_arr("unmounted")
        .unwrap()
        .iter()
        .filter(|u| u.get_str("kind") == Some("volume"))
        .map(|u| {
            (
                u.get_str("name").unwrap(),
                u.get_u64("size_bytes"),
                u.get_str("why").unwrap(),
                u.get_bool("partial").unwrap(),
            )
        })
        .collect()
}

#[test]
fn a_zfs_volume_for_swap_is_no_lack() {
    let swap = || crate::probe::misc::sample::swap(256, "");
    let with = |at: usize, bytes: &[u8]| {
        let mut b = swap();
        b[at..at + bytes.len()].copy_from_slice(bytes);
        b
    };
    let luks = || crate::probe::luks::sample::luks2("u", "");
    let (named, mapped) = (
        "/dev/zvol/rpool/my+swap none swap sw 0 0\n",
        "/dev/mapper/cswap none swap sw 0 0\n",
    );
    let other = "/dev/zvol/rpool/other none swap sw 0 0\n";
    let ext4 = crate::probe::ext::sample::image(0, 2, 0, "");
    // What is on it (None: it has no device), fstab's line, whether the
    // backup lacks it.
    for (what, holds, line, partial) in [
        ("in use", Some(swap()), named, false),
        ("not in use", Some(swap()), "", false),
        ("another's line", Some(swap()), other, false),
        ("dm-crypt's", Some(vec![7; 1 << 20]), mapped, false),
        ("LUKS's", Some(luks()), mapped, false),
        ("hibernated", Some(with(4086, b"S1SUSPEND\0")), named, false),
        ("nothing known", Some(vec![7; 1 << 20]), "", true),
        ("nothing known, its own line", Some(vec![7; 1 << 20]), named, true),
        ("a read fails later on", Some(swap()), named, true),
        ("dm-crypt's, a read fails later on", Some(vec![7; 1 << 20]), mapped, true),
        (
            "nothing known, another's line",
            Some(vec![7; 1 << 20]),
            other,
            true,
        ),
        ("LUKS, no line", Some(luks()), "", true),
        ("LUKS, the volume's line", Some(luks()), named, true),
        (
            "hibernated, no line",
            Some(with(4086, b"S1SUSPEND\0")),
            "",
            true,
        ),
        (
            "more pages than it has",
            Some(with(1028, &[0xff; 4])),
            "",
            true,
        ),
        ("under an MBR", Some(with(510, &[0x55, 0xaa])), named, true),
        ("under a GPT", Some(with(512, b"EFI PART")), named, true),
        ("a file system, and a line", Some(ext4), named, true),
        ("no device", None, named, true),
    ] {
        let mut f = zfs_fake("ONLINE")
            .text(ZFS_VOLUMES, "rpool/my swap\t1048576\n")
            .content(
                "rpool/ROOT/void",
                &[
                    (
                        "etc/fstab",
                        &format!("{line}UUID=EF /boot/efi vfat defaults 0 0\n"),
                    ),
                    (
                        "etc/crypttab",
                        "cswap /dev/zvol/rpool/my+swap /dev/urandom swap\n",
                    ),
                ],
            );
        let dev = "/dev/zvol/rpool/my+swap";
        match holds {
            Some(b) => {
                f.dev_bytes.insert(dev.into(), b);
                if what.ends_with("a read fails later on") {
                    f.torn.insert(dev.into(), 2048);
                }
            }
            None => {
                f.unopenable.insert(dev.into());
            }
        }
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        let why = if partial {
            "a ZFS volume (a virtual machine's disk, say): its content isn't saved"
        } else {
            "a ZFS volume for swap: nothing to back up"
        };
        assert_eq!(
            volumes(&v),
            [("rpool/my swap", Some(1_048_576), why, partial)],
            "{what}"
        );
    }
    // A pool without volumes.
    let f = zfs_fake("ONLINE").text(ZFS_VOLUMES, "");
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    assert_eq!(volumes(&v), []);
}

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
    // (What the swap's holds can't be told here: it isn't taken for one.)
    let why = "a ZFS volume (a virtual machine's disk, say): its content isn't saved";
    assert_eq!(
        volumes(&v),
        [
            ("rpool/data/vm-100-disk-0", Some(34_359_738_368), why, true),
            ("rpool/swap", Some(4_402_341_478), why, true),
        ]
    );
    // Volumes that can't be listed stop nothing, but some may be there.
    let f = zfs_fake("ONLINE").exact(
        &key(ZFS_VOLUMES),
        Out::fail(1, "cannot iterate filesystems: I/O error"),
    );
    let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
    ok_or_show(c, &v, &f);
    let un = v.get_arr("unmounted").unwrap().iter();
    let un: Vec<&Value> = un.filter(|u| u.get_str("kind") == Some("volume")).collect();
    assert_eq!(un.len(), 1);
    assert_eq!(
        (un[0].get_str("name"), un[0].get_bool("unlisted"), un[0].get_bool("partial")),
        (Some("rpool"), Some(true), Some(true))
    );
    assert!(un[0].get_str("why").unwrap().contains("I/O error"), "{un:?}");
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
            assert_eq!(
                (line.get_str("volume"), line.get_str("file")),
                (Some("rpool/docker"), Some("/var/lib/docker"))
            );
            assert!(volumes(&v)[0].3, "{spec} {options}");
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
/// mounted first as there.  The backup lacks its files (the
/// user, 2027-01-02).
#[test]
fn a_dataset_the_fstab_parent_hides_is_mounted_first_and_is_a_lack() {
    // UNLISTED: its files can't be listed, which isn't "it holds none".
    for (child, home, media, unlisted) in [
        (false, "/home", "/home/media", false),
        (true, "/home", "/home/media", false),
        (false, "/home/", "/home/media", false),
        (false, "/home", "/home/media/", false),
        (false, "/home", "//home//media", false),
        (false, "/home", "/home/media", true),
    ] {
        let fstab =
            format!("UUID=EF /boot/efi vfat defaults 0 0\nUUID=HOME {home} ext4 defaults 0 2\n");
        let mut f = zfs_media_order(false, true, child)
            .content("rpool/ROOT/void", &[("etc/fstab", &fstab)]);
        media_at(&mut f, media);
        if unlisted {
            f.bad.insert("rpool/media".into(), "Input/output error (os error 5)".into());
        }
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
        assert!(notes.is_empty(), "the row says it: {notes:?}");
        let says = if unlisted { "it can't be looked into, and isn't saved" } else { "its files aren't saved" };
        let mut lacks = vec![format!("dataset rpool/media: this PC mounts /home over it: {says}")];
        if child {
            lacks.push(format!("dataset rpool/media/sub: this PC mounts /home over it: {says}"));
        }
        assert_eq!(lost_sets(&v), lacks);
        assert!(!f.calls.borrow().iter().any(|c| c.contains("mount -t zfs") && c.contains("rpool/media")));
        let (c, _) = super::close(&f, STATE);
        assert_eq!(c, 0);
        all_closed(&f, &["/dev/vda"]);
    }
}

/// What the backup lacks of V's datasets, beside other boot environments.
fn lost_sets(v: &Value) -> Vec<String> {
    bes(v).into_iter().filter(|l| l.starts_with("dataset ")).collect()
}

/// A hidden dataset with empty folders alone, one the mount point of the next,
/// holds no files; that next one is judged by itself.
#[test]
fn a_hidden_dataset_without_files_is_no_lack() {
    for (sub, lacks) in [("s/", None), ("s", Some("dataset rpool/media/sub: this PC mounts /home over it: its files aren't saved"))] {
        let mut f = zfs_media_order(false, true, true);
        f.content.insert("rpool/media".into(), [("sub/".into(), String::new())].into());
        f.content.insert("rpool/media/sub".into(), [(sub.into(), String::new())].into());
        let (c, v) = open(&f, &opts(&["vda"], &[("rpool/ROOT", "/run/k")]));
        ok_or_show(c, &v, &f);
        assert_eq!(lost_sets(&v), lacks.into_iter().collect::<Vec<_>>());
        let notes = v.get("notes").unwrap().compact();
        assert!(notes.contains("it is hidden under /home (it holds no files)"), "{notes}");
        assert_eq!(super::close(&f, STATE).0, 0);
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
