//! `source open` on the FreeBSD stick against a fake PC: its disks are image
//! files that are really read, its commands answer from tables, and a mount
//! puts a file system's files into a real directory, so that what the opener
//! and `dump --altroot`'s own checks read is there.  What the commands say is
//! what FreeBSD 15.1's said in the lab (2026-12-27).

use super::*;
use crate::fsstat::Mounted;
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::source::close as close_doc;
use crate::testutil::Tree;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::rc::Rc;

const ALT: &str = "/mnt/bko-src";
const BOOT: &str = crate::other::freebsd::FREEBSD_BOOT;
const ESP: &str = crate::parttable::ESP;
const UFS: &str = "516e7cb6-6ecf-11d6-8ff8-00022d09712b";
const SWAP: &str = "516e7cb5-6ecf-11d6-8ff8-00022d09712b";
const ZFS: &str = "516e7cba-6ecf-11d6-8ff8-00022d09712b";
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const BASIC: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
const SECTORS: usize = 8192;

type Files = Vec<(String, String)>;

#[derive(Clone)]
struct Disk {
    name: String,
    image: Vec<u8>,
    /// `diskinfo -v`'s attachment and description.
    at: &'static str,
    descr: &'static str,
}

/// A dataset: name, canmount, mountpoint, jailed, encryption.
type Ds = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

#[derive(Default)]
struct Model {
    root: PathBuf,
    disks: Vec<Disk>,
    /// More lines for `kern.geom.conftxt`.
    geom: String,
    /// Exact answers, before everything else.
    answers: BTreeMap<String, Out>,
    /// Each file system's files, by what mounts it.
    content: BTreeMap<String, Files>,
    datasets: Vec<Ds>,
    volumes: String,
    snapshots: String,
    bookmarks: String,
    /// `zpool import`'s list, and the pool's ID and name in it.
    scan: String,
    pools: Vec<(&'static str, &'static str)>,
    wants_force: bool,
    bootfs: &'static str,
    /// (source, target, type, where what it hides is kept).
    mounts: RefCell<Vec<(String, String, String, u64)>>,
    /// Sources that are another file system now, with another ID.
    swapped: RefCell<Vec<String>>,
    imported: RefCell<Vec<(String, String)>>,
    calls: RefCell<Vec<String>>,
    lock_held: bool,
    /// The stop signal comes with the command that holds this.
    stop_at: Option<&'static str>,
    /// A place that doesn't unmount.
    stuck: RefCell<Option<String>>,
}

fn out_err(code: i32, err: &str) -> Out {
    Out::fail(code, err)
}

impl Model {
    fn p(&self, abs: &str) -> PathBuf {
        self.root.join(abs.trim_start_matches('/'))
    }

    fn mount(&self, source: &str, target: &str, ty: &str) -> Out {
        let Some(files) = self.content.get(source) else {
            return out_err(1, &format!("mount: {source}: No such file or directory"));
        };
        let at = self.p(target);
        if !at.is_dir() {
            return out_err(1, &format!("mount: {target}: No such file or directory"));
        }
        // What was there is hidden until the unmount.
        let id = self.calls.borrow().len();
        std::fs::rename(&at, self.p(&format!("/hidden{id}"))).unwrap();
        std::fs::create_dir(&at).unwrap();
        for (path, text) in files {
            let f = at.join(path.trim_start_matches('/'));
            if let Some(to) = text.strip_prefix("->") {
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                std::os::unix::fs::symlink(to, f).unwrap();
            } else if path.ends_with('/') {
                std::fs::create_dir_all(f).unwrap();
            } else {
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                std::fs::write(f, text).unwrap();
            }
        }
        self.over(source, target, ty);
        Out::text("")
    }

    /// SOURCE is in the mount table at TARGET, on top of what is there.
    fn over(&self, source: &str, target: &str, ty: &str) {
        let id = self.calls.borrow().len() as u64;
        self.mounts
            .borrow_mut()
            .push((source.into(), target.into(), ty.into(), id));
    }

    /// The file system's own ID, the same each time it is mounted.
    fn fsid(&self, source: &str) -> u64 {
        let sum = source
            .bytes()
            .fold(7, |n: u64, b| n * 31 % 1_000_003 + u64::from(b));
        sum + u64::from(self.swapped.borrow().iter().any(|s| s == source))
    }

    /// The kernel's mount table, taken apart as the real one.
    fn table(&self) -> Result<Vec<Mounted>, String> {
        let own = [
            ("/dev/ufs/BACKOTTER-bcb1496d", "/", "ufs", 1),
            ("devfs", "/dev", "devfs", 2),
        ];
        let more = self.mounts.borrow();
        let more = more
            .iter()
            .map(|(s, t, ty, _)| (&s[..], &t[..], &ty[..], self.fsid(s)));
        crate::fsstat::parse(&crate::fsstat::raw(
            &own.into_iter().chain(more).collect::<Vec<_>>(),
        ))
    }

    fn umount(&self, target: &str) -> Out {
        if self.stuck.borrow().as_deref() == Some(target) {
            return out_err(
                1,
                &format!("umount: unmount of {target} failed: Device busy"),
            );
        }
        // The last one there, when nothing is mounted in it.
        let mut all = self.mounts.borrow_mut();
        let Some(n) = all.iter().rposition(|m| m.1 == target) else {
            return out_err(
                1,
                &format!("umount: {target}: not a file system root directory"),
            );
        };
        if all[n + 1..]
            .iter()
            .any(|m| m.1.starts_with(&format!("{target}/")))
        {
            return out_err(
                1,
                &format!("umount: unmount of {target} failed: Device busy"),
            );
        }
        let hidden = self.p(&format!("/hidden{}", all.remove(n).3));
        if hidden.exists() {
            std::fs::remove_dir_all(self.p(target)).unwrap();
            std::fs::rename(hidden, self.p(target)).unwrap();
        }
        Out::text("")
    }

    fn conftxt(&self) -> String {
        let mut t = "0 DISK da0 4294967296 512 hd 255 sc 63\n1 PART da0s2 916037632 512 i 2 o 34091520 ty freebsd xs MBR xt 165\n2 PART da0s2a 916029440 512 i 1 o 8192 ty freebsd-ufs xs BSD xt 7\n3 LABEL ufs/BACKOTTER-bcb1496d 916029440 512 i 0 o 0\n".to_string();
        for d in &self.disks {
            t += &format!("0 DISK {} {} 512 hd 16 sc 63\n", d.name, d.image.len());
            for n in 1..=4 {
                t += &format!("1 PART {}p{n} 1 512 i {n} o 1 ty x xs GPT xt x\n", d.name);
            }
        }
        t + &self.geom
    }

    fn zfs_list(&self, of: &str, cols: &str, pool: &str) -> Out {
        if of == "volume" {
            return Out::text(&self.volumes);
        }
        if of == "snapshot" {
            return Out::text(&self.snapshots);
        }
        if of == "bookmark" {
            return Out::text(&self.bookmarks);
        }
        let mut t = String::new();
        for (name, canmount, mp, jailed, enc) in &self.datasets {
            if name.split('/').next() != Some(pool) {
                continue;
            }
            let mp = match *mp {
                "/" => ALT.to_string(),
                m if m.starts_with('/') => format!("{ALT}{m}"),
                m => m.to_string(),
            };
            t += &match cols {
                "name,encryption" => format!("{name}\t{enc}\n"),
                "name,canmount,jailed,refer" => format!("{name}\t{canmount}\t{jailed}\t98304\n"),
                "name,mountpoint" => format!("{name}\t{mp}\n"),
                "name,origin" => {
                    let old = name.ends_with("/old");
                    format!(
                        "{name}\t{}\n",
                        if old { "zroot/ROOT/default@a" } else { "-" }
                    )
                }
                _ => panic!("zfs list of {cols}"),
            };
        }
        Out::text(&t)
    }

    fn answer(&self, argv: &[&str]) -> Out {
        let line = argv.join(" ");
        self.calls.borrow_mut().push(line.clone());
        if let Some(o) = self.answers.get(&line) {
            return o.clone();
        }
        match argv {
            ["sysctl", "-n", "kern.disks"] => {
                let names: Vec<&str> = self.disks.iter().map(|d| d.name.as_str()).collect();
                Out::text(&format!("cd0 da0 {}\n", names.join(" ")))
            }
            ["sysctl", "-n", "kern.geom.conftxt"] => Out::text(&self.conftxt()),
            ["diskinfo", "-v", name] => match self.disks.iter().find(|d| d.name == *name) {
                Some(d) => Out::text(&format!(
                    "{name}\n\t512         \t# sectorsize\n\t{}\t# mediasize in bytes (4.0M)\n\t{}\t# Disk descr.\n\tSER-{name}\t# Disk ident.\n\t{}\t# Attachment\n",
                    d.image.len(),
                    d.descr,
                    d.at
                )),
                None => out_err(1, &format!("diskinfo: {name}: Device not configured")),
            },
            ["swapctl", "-l"] => Out::text("Device:       512-blocks      Used:\n"),
            ["mount", "-p"] => {
                let mut t = "/dev/ufs/BACKOTTER-bcb1496d\t/\t\t\tufs\tro\t\t1 1\ndevfs\t\t\t/dev\t\t\tdevfs\trw\t\t0 0\n".to_string();
                for (s, at, ty, _) in self.mounts.borrow().iter() {
                    // (FreeBSD's own way with an accent.)
                    let at = at.replace(|c: char| !c.is_ascii(), "\u{fffd}");
                    t += &format!("{s}\t{at}\t{ty}\tro,noatime\t0 0\n");
                }
                let fits = crate::fsstat::agreed(|| Some(t.clone()), || self.table());
                fits.map_or_else(|| out_err(1, "no fit"), |t| Out::text(&t))
            }
            ["zfsbootcfg", "-z", _, "-n", "freebsd:nvstore", "-p"] => {
                out_err(1, "zfsbootcfg: no such nvstore")
            }
            ["mount", "-t", ty, "-o", o, source, target] => {
                assert!(o.split(',').any(|x| x == "ro"), "{line}");
                self.mount(source, target, ty)
            }
            ["umount", target] => self.umount(target),
            ["bectl", "-r", _, "list", "-H"] => {
                Out::text("default\tR\t-\t561M\t2026-11-02 06:30\n")
            }
            ["zfs", "mount", ds] => {
                let mp = self.datasets.iter().find(|d| d.0 == *ds).map(|d| d.2);
                let at = mp.unwrap().trim_end_matches('/');
                self.mount(ds, &format!("{ALT}{at}"), "zfs")
            }
            ["zfs", "list", "-H", "-p", "-r", "-t", of, "-o", cols, pool] => {
                self.zfs_list(of, cols, pool)
            }
            ["zpool", "list", "-H", "-o", "name"] => Out::text(
                &self
                    .imported
                    .borrow()
                    .iter()
                    .map(|p| format!("{}\n", p.1))
                    .collect::<String>(),
            ),
            ["zpool", "list", "-H", "-o", "guid", pool] => {
                match self.imported.borrow().iter().find(|p| p.1 == *pool) {
                    Some(p) => Out::text(&format!("{}\n", p.0)),
                    None => out_err(1, &format!("cannot open '{pool}': no such pool")),
                }
            }
            ["zpool", "import", "-d", ..] => {
                if self.scan.is_empty() {
                    return out_err(1, "no pools available to import");
                }
                Out::text(&self.scan)
            }
            ["zpool", "import", rest @ ..] => {
                for w in ["-N", "readonly=on", "cachefile=none", ALT] {
                    assert!(rest.contains(&w), "{line}");
                }
                if self.wants_force && !rest.contains(&"-f") {
                    return out_err(1, OTHER_SYSTEM);
                }
                let id = rest.last().unwrap();
                let p = self.pools.iter().find(|p| p.0 == *id).unwrap();
                self.imported.borrow_mut().push((p.0.into(), p.1.into()));
                Out::text("")
            }
            ["zpool", "export", pool] => {
                self.imported.borrow_mut().retain(|p| p.1 != *pool);
                Out::text("")
            }
            ["zpool", "get", "-H", "-o", "value", "readonly", _] => Out::text("on\n"),
            ["zpool", "get", "-H", "-o", "value", "bootfs", _] => {
                Out::text(&format!("{}\n", self.bootfs))
            }
            ["zpool", "status", "-P", pool] => Out::text(&format!(
                "  pool: {pool}\n state: ONLINE\nconfig:\n\n\tNAME           STATE     READ WRITE CKSUM\n\t{pool}          ONLINE       0     0     0\n\t  /dev/vtbd0p3  ONLINE       0     0     0\n\nerrors: No known data errors\n"
            )),
            _ => out_err(127, &format!("no answer for: {line}")),
        }
    }
}

impl Host for Model {
    fn run(&self, argv: &[&str]) -> Out {
        self.answer(argv)
    }
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.p(path)).ok()
    }
    fn mounted(&self, target: &str) -> Result<bool, String> {
        Ok(self.mounts.borrow().iter().any(|m| m.1 == target))
    }
    fn mount_table(&self) -> Result<Vec<Mounted>, String> {
        self.table()
    }
    fn stopped(&self) -> Option<&'static str> {
        let at = self.stop_at?;
        let come = self.calls.borrow().iter().any(|c| c.contains(at));
        come.then_some("SIGTERM")
    }
    fn read_dev(&self, _path: &str, _len: usize) -> Option<Vec<u8>> {
        None
    }
    fn direct(&self, _path: &str) -> Option<Box<dyn crate::bytes::ByteSource>> {
        None
    }
    fn lexists(&self, path: &str) -> bool {
        std::fs::symlink_metadata(self.p(path)).is_ok()
    }
    fn is_real_dir(&self, path: &str) -> bool {
        std::fs::symlink_metadata(self.p(path)).is_ok_and(|m| m.is_dir())
    }
    fn readlink(&self, path: &str) -> Option<String> {
        let to = std::fs::read_link(self.p(path)).ok()?;
        Some(to.to_string_lossy().into_owned())
    }
    fn realpath(&self, path: &str) -> Option<String> {
        self.lexists(path).then(|| path.to_string())
    }
    fn list(&self, path: &str) -> Vec<String> {
        let of = std::fs::read_dir(self.p(path))
            .into_iter()
            .flatten()
            .flatten();
        of.map(|e| e.file_name().to_string_lossy().into_owned())
            .collect()
    }
    fn only_dirs(&self, path: &str) -> Option<bool> {
        crate::source::host::only_dirs(&self.p(path))
    }
    fn mkdir(&self, path: &str) -> Result<(), String> {
        std::fs::create_dir_all(self.p(path)).map_err(|e| e.to_string())
    }
    fn write_private(&self, path: &str, text: &str, new: bool) -> Result<(), String> {
        if new && self.lexists(path) {
            return Err("File exists".into());
        }
        std::fs::write(self.p(path), text).map_err(|e| e.to_string())
    }
    fn remove(&self, path: &str) {
        std::fs::remove_file(self.p(path)).unwrap();
    }
    fn lock(&self, _path: &str) -> Result<Option<Box<dyn std::any::Any>>, String> {
        Ok((!self.lock_held).then(|| Box::new(()) as Box<dyn std::any::Any>))
    }
    fn key_problem(&self, _path: &str) -> Option<String> {
        None
    }
    fn sleep(&self, _secs: u64) {}
    fn log(&self, _line: &str) {}
}

/// The same machine for `Sys`'s commands.
struct Cmds(Rc<Model>);

impl crate::sys::Runner for Cmds {
    fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        let argv: Vec<&str> = std::iter::once(prog).chain(args.iter().copied()).collect();
        let o = self.0.answer(&argv);
        o.ok().then_some(o.stdout)
    }
}

/// `zpool import -N ... zroot` of a pool another system had last.
const OTHER_SYSTEM: &str = "cannot import 'zroot': pool was previously in use from another system.\nLast accessed by otherpc (hostid=12345678) at Sun Dec 27 17:56:22 2026\nThe pool can be imported, use 'zpool import -f' to import the pool.\n";

const SCAN: &str = "  pool: zroot\n    id: 3202631417349012367\n state: ONLINE\naction: The pool can be imported using its name or numeric identifier.\nconfig:\n\n\tzroot       ONLINE\n\t  vtbd0p3   ONLINE\n";

/// The same pool with a feature this ZFS doesn't know.
const SCAN_FEATURE: &str = "  pool: zroot\n    id: 3202631417349012367\n state: UNAVAIL\nstatus: The pool can only be accessed in read-only mode on this system. It\n\tcannot be accessed in read-write mode because it uses the following\n\tfeature(s) not supported on this system:\n\torg.backotter:readsome (zhack injected)\naction: The pool cannot be imported in read-write mode. Import the pool with\n\t'-o readonly=on', access the pool on a system that supports the\n\trequired feature(s), or recreate the pool from backup.\nconfig:\n\n\tzroot       UNAVAIL  unsupported feature(s)\n\t  vtbd0p3   ONLINE\n";

/// A mirror with one of its two disks away.
/// `zpool status -P` of the same pool, open.
const STATUS_DEGRADED: &str = "  pool: zroot\n state: DEGRADED\nstatus: One or more devices could not be opened.\nconfig:\n\n\tNAME                      STATE     READ WRITE CKSUM\n\tzroot                     DEGRADED     0     0     0\n\t  mirror-0                DEGRADED     0     0     0\n\t    /dev/vtbd0p3          ONLINE       0     0     0\n\t    13835058055282163712  UNAVAIL      0     0     0  was /dev/vtbd1p3\n\nerrors: No known data errors\n";
const SCAN_DEGRADED: &str = "  pool: zroot\n    id: 3202631417349012367\n state: DEGRADED\nstatus: One or more devices are missing from the system.\naction: The pool can be imported despite missing or damaged devices.  The\n\tfault tolerance of the pool may be compromised if imported.\n   see: https://openzfs.github.io/openzfs-docs/msg/ZFS-8000-2Q\nconfig:\n\n\tzroot        DEGRADED\n\t  mirror-0   DEGRADED\n\t    vtbd0p3  ONLINE\n\t    vtbd1p3  UNAVAIL  cannot open\n";

const POOL_ID: u64 = 3_202_631_417_349_012_367;

fn put(img: &mut [u8], sector: usize, bytes: &[u8]) {
    img[sector * 512..sector * 512 + bytes.len()].copy_from_slice(bytes);
}

fn gpt(disk: u32, parts: &[(&str, u64, u64)]) -> Vec<u8> {
    let guid = |n: usize| format!("bc000000-0000-4000-8000-{disk:08x}{n:04x}");
    let guids: Vec<String> = (0..=parts.len()).map(guid).collect();
    let mut img = vec![0u8; SECTORS * 512];
    let parts = parts
        .iter()
        .zip(&guids[1..])
        .map(|(&(ty, first, last), g)| (ty, g.as_str(), first, last, 0, ""))
        .collect();
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: &guids[0],
            parts,
        },
    );
    img
}

/// A UFS that was shut down properly, or not.
fn ufs(clean: bool) -> Vec<u8> {
    let mut img = crate::probe::ufs::sample::image("");
    img[65536 + 209] = u8::from(clean);
    img
}

/// One half of a mirror, vtbd0p3, whose other half was vtbd1p3.
fn half(pool: &str, id: u64) -> Vec<u8> {
    let leaf = |i: u8, guid: u64| {
        format!(r#"{{"type": "disk", "id": {i}, "guid": {guid}, "path": "/dev/vtbd{i}p3"}}"#)
    };
    let cfg = crate::json::parse(&format!(
        r#"{{"version": 5000, "name": "{pool}", "state": 0, "txg": 469, "pool_guid": {id}, "top_guid": 76, "guid": 77, "vdev_children": 1, "vdev_tree": {{"type": "mirror", "id": 0, "guid": 76, "ashift": 12, "children": [{}, {}]}}}}"#,
        leaf(0, 77),
        leaf(1, 13_835_058_055_282_163_712)
    ))
    .unwrap();
    crate::probe::zfs::pack::vdev(2 << 20, &cfg)
}

/// A pool's only device, GUID its own.
fn vdev(pool: &str, id: u64, guid: u64, state: u64) -> Vec<u8> {
    let cfg = crate::json::parse(&format!(
        r#"{{"version": 5000, "name": "{pool}", "state": {state}, "txg": 469, "pool_guid": {id}, "top_guid": {guid}, "guid": {guid}, "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": {guid}, "path": "/dev/vtbd0p3", "ashift": 12}}}}"#
    ))
    .unwrap();
    crate::probe::zfs::pack::vdev(2 << 20, &cfg)
}

fn disk(name: &str, image: Vec<u8>) -> Disk {
    Disk {
        name: name.into(),
        image,
        at: "virtio_pci0",
        descr: "",
    }
}

fn files(of: &[(&str, &str)]) -> Files {
    of.iter()
        .map(|(p, t)| ((*p).to_string(), (*t).to_string()))
        .collect()
}

/// A FreeBSD's `/`, with FSTAB.
fn system(fstab: &str) -> Files {
    files(&[
        ("/sbin/init", ""),
        ("/etc/rc", ""),
        ("/etc/fstab", fstab),
        (
            "/etc/os-release",
            "NAME=FreeBSD\nVERSION_ID=\"15.1\"\nID=freebsd\nPRETTY_NAME=\"FreeBSD 15.1-RELEASE-p8\"\n",
        ),
        ("/etc/defaults/rc.conf", "zfs_enable=\"NO\"\n"),
        ("/etc/rc.conf", "zfs_enable=\"YES\"\nhostname=\"pc\"\n"),
        ("/boot/loader.conf", "zfs_load=\"YES\"\n"),
        ("/home/", ""),
        ("/data/", ""),
        ("/boot/efi/", ""),
        ("/zroot/", ""),
    ])
}

struct Pc {
    /// Holds the temporary directory.
    _tree: Tree,
    m: Rc<Model>,
    o: Opts,
}

impl Pc {
    fn new(mut m: Model) -> Self {
        let tree = Tree::new("fsb-source");
        for d in &m.disks {
            tree.file(&format!("/dev/{}", d.name), &d.image);
        }
        tree.dir(ALT).dir("/var/run/bko-holt");
        m.root = tree.root().to_path_buf();
        let o = Opts {
            altroot: ALT.into(),
            state_path: STATE.into(),
            work: WORK.into(),
            ..Opts::default()
        };
        Self {
            _tree: tree,
            m: Rc::new(m),
            o,
        }
    }

    fn open(&self) -> (u8, Value) {
        let sys = |dir: &str| {
            let s = Sys::new(self.m.root.clone(), Box::new(Cmds(self.m.clone())), true);
            if dir.is_empty() { s } else { s.with_tree(dir) }
        };
        let r = open(&*self.m, &self.o, &sys);
        self.only_reading();
        r
    }

    fn close(&self) -> (u8, Value) {
        close_doc(&*self.m, STATE)
    }

    /// Every command that ran is one that writes nothing to a disk.
    fn only_reading(&self) {
        for c in self.m.calls.borrow().iter() {
            let ok = [
                "sysctl -n ",
                "diskinfo ",
                "swapctl -l",
                "mount -p",
                "umount /",
                "bectl -r zroot/ROOT list -H",
                "zfs list ",
                "zfs mount ",
                "zpool list ",
                "zpool status ",
                "zpool get ",
                "zpool export ",
                "zpool import -d ",
            ]
            .iter()
            .any(|s| c.starts_with(s))
                || c == "kenv"
                || c.starts_with("zfsbootcfg ") && c.ends_with(" -p") && !c.contains(" -v")
                || c.starts_with("mount -t ") && c.contains(" -o ro")
                || c.starts_with("zpool import ") && c.contains(" -o readonly=on ");
            assert!(ok, "{c}");
        }
    }

    /// Nothing is left open.
    fn all_closed(&self) {
        assert_eq!(*self.m.mounts.borrow(), []);
        // (One that was imported before isn't this open's.)
        assert!(!self.m.imported.borrow().iter().any(|p| p.1 != "other"));
        assert!(!self.m.lexists(STATE));
    }

    /// The open is refused with CODE, naming HINT, and all is closed again.
    fn refused(&self, what: &str, code: &str, hint: &str) {
        let (rc, doc) = self.open();
        let r = doc.arr_at(&["refused"]);
        assert_eq!((rc, r.len()), (1, 1), "{what}: {}", doc.compact());
        assert_eq!(
            r[0].get_str("code"),
            Some(code),
            "{what}: {}",
            r[0].compact()
        );
        let text = r[0].get_str("text").unwrap();
        assert!(text.contains(hint), "{what}: {text}");
        assert_eq!(doc.arr_at(&["close_problems"]).len(), 0, "{what}");
        self.all_closed();
    }

    fn opened(&self) -> Value {
        let (rc, doc) = self.open();
        assert_eq!(rc, 0, "{}", doc.get("refused").unwrap().compact());
        doc
    }
}

fn mounts_of(doc: &Value) -> Vec<String> {
    let one = |m: &Value| {
        format!(
            "{} {}",
            m.get_str("target").unwrap(),
            m.get_str("source").unwrap()
        )
    };
    doc.arr_at(&["mounts"]).iter().map(one).collect()
}

/// The names of what isn't saved, `!` before one that makes the backup
/// PARTIAL, less the swap that nearly every PC has.
fn unsaved(doc: &Value) -> Vec<String> {
    let one = |u: &Value| {
        let mark = if u.get_bool("partial") == Some(true) {
            "!"
        } else {
            ""
        };
        format!(
            "{mark}{} {}",
            u.get_str("kind").unwrap(),
            u.get_str("name").unwrap()
        )
    };
    let mut all: Vec<String> = doc.arr_at(&["unmounted"]).iter().map(one).collect();
    all.retain(|u| !u.starts_with("swap "));
    all
}

const UFS_FSTAB: &str =
    "/dev/vtbd0p3 / ufs rw,acls 1 1\n/dev/vtbd0p2 none swap sw 0 0\nproc /proc procfs rw 0 0\n";

/// A UEFI PC with FreeBSD on UFS: EFI, swap, UFS.
fn ufs_pc() -> Model {
    let mut img = gpt(1, &[(ESP, 40, 1039), (SWAP, 1040, 2047), (UFS, 2048, 6143)]);
    put(&mut img, 2048, &ufs(true));
    let mut m = Model {
        disks: vec![disk("vtbd0", img)],
        ..Model::default()
    };
    m.content.insert("/dev/vtbd0p3".into(), system(UFS_FSTAB));
    m
}

/// The user's PC: the installer's ZFS layout.
fn zfs_pc() -> Model {
    let mut img = gpt(
        1,
        &[(BOOT, 40, 1063), (SWAP, 1064, 2047), (ZFS, 2048, 6143)],
    );
    put(&mut img, 2048, &vdev("zroot", POOL_ID, 77, 0));
    let mut m = Model {
        disks: vec![disk("vtbd0", img)],
        scan: SCAN.into(),
        pools: vec![("3202631417349012367", "zroot")],
        bootfs: "zroot/ROOT/default",
        datasets: vec![
            ("zroot", "on", "/zroot", "off", "off"),
            ("zroot/ROOT", "on", "none", "off", "off"),
            ("zroot/ROOT/default", "noauto", "/", "off", "off"),
            ("zroot/home", "on", "/home", "off", "off"),
            ("zroot/var", "off", "/var", "off", "off"),
        ],
        ..Model::default()
    };
    for d in ["zroot", "zroot/ROOT", "zroot/home", "zroot/var"] {
        m.content.insert(d.into(), Files::new());
    }
    m.content.insert(
        "zroot/ROOT/default".into(),
        system("/dev/vtbd0p2 none swap sw 0 0\n"),
    );
    m
}

#[test]
fn a_ufs_pc_is_opened_and_closed() {
    let mut m = ufs_pc();
    let mut usb = disk("da1", vec![0; 1 << 20]);
    usb.at = "umass-sim1";
    let mut card = disk("mmcsd0", vec![0; 1 << 20]);
    card.descr = "SDHC SD16G 8.0 SN 0123 MFG 01/2020 by 3 SD";
    m.disks.extend([usb, card]);
    m.answers.insert(
        "sysctl -n kern.disks".into(),
        Out::text("da2 mmcsd0 da1 cd0 da0 vtbd0\n"),
    );
    let pc = Pc::new(m);
    let doc = pc.opened();
    assert_eq!(mounts_of(&doc), ["/ /dev/vtbd0p3"]);
    assert!(pc.m.calls.borrow().contains(&format!(
        "mount -t ufs -o ro,noatime,acls /dev/vtbd0p3 {ALT}"
    )));
    assert_eq!(doc.str_at(&["root", "dev"]), Some("/dev/vtbd0p3"));
    assert_eq!(doc.str_at(&["root", "os", "id"]), Some("freebsd"));
    assert_eq!(doc.arr_at(&["disks"]).len(), 1);
    // The reader without a card isn't a disk that dump knows.
    let names = |k: &str| -> Vec<String> {
        let of = doc.arr_at(&[k]).iter();
        of.map(|d| {
            d.as_str()
                .or_else(|| d.get_str("name"))
                .unwrap()
                .to_string()
        })
        .collect()
    };
    assert_eq!(names("left_out"), ["da1", "da2", "mmcsd0"]);
    assert_eq!(names("dump_exclude"), ["da1", "mmcsd0"]);
    assert_eq!(unsaved(&doc), Vec::<String>::new());

    let (rc, doc) = pc.open();
    assert_eq!(rc, 1);
    assert_eq!(
        doc.arr_at(&["refused"])[0].get_str("code"),
        Some("already_open")
    );
    assert_eq!(pc.m.mounts.borrow().len(), 1);

    let (rc, doc) = pc.close();
    assert_eq!((rc, doc.arr_at(&["closed"]).len()), (0, 1));
    pc.all_closed();
    let (rc, doc) = pc.close();
    assert_eq!((rc, doc.get_bool("nothing_open")), (0, Some(true)));
}

#[test]
fn a_zfs_pc_is_opened_and_closed() {
    let pc = Pc::new(zfs_pc());
    let doc = pc.opened();
    assert_eq!(
        mounts_of(&doc),
        ["/ zroot/ROOT/default", "/home zroot/home", "/zroot zroot"]
    );
    assert_eq!(doc.str_at(&["root", "dataset"]), Some("zroot/ROOT/default"));
    assert_eq!(unsaved(&doc), ["dataset zroot/ROOT", "dataset zroot/var"]);
    assert_eq!(doc.arr_at(&["notes"]).len(), 0);
    assert!(!pc.m.calls.borrow().iter().any(|c| c.contains("import -f")));
    let (rc, _) = pc.close();
    assert_eq!(rc, 0);
    pc.all_closed();
    let calls = pc.m.calls.borrow();
    assert_eq!(calls.last().unwrap(), "zpool export zroot");
}

/// What the PC doesn't mount is named, with whether it holds files (D6).
#[test]
fn what_is_not_saved_is_named() {
    let mut m = zfs_pc();
    m.datasets.extend([
        ("zroot/ROOT/default/opt", "noauto", "/opt", "off", "off"),
        (
            "zroot/ROOT/default/x",
            "noauto",
            "/zroot/ROOT/default/data",
            "off",
            "off",
        ),
        ("zroot/ROOT/old", "noauto", "/", "off", "off"),
        ("zroot/ROOT/old/opt", "noauto", "/opt", "off", "off"),
        ("zroot/jail", "on", "/jails/a", "on", "off"),
        ("zroot/spare", "noauto", "/spare", "off", "off"),
        ("zroot/raw", "on", "legacy", "off", "off"),
    ]);
    m.volumes = "zroot/vm\t68719476736\t-\nzroot/swap\t2147483648\ton\n".into();
    m.snapshots = "zroot/home@a\t0\nzroot/home@b\t1\n".into();
    m.bookmarks = "zroot/home#a\n".into();
    for d in [
        "zroot/ROOT/default/opt",
        "zroot/ROOT/default/x",
        "zroot/jail",
    ] {
        m.content.insert(d.into(), Files::new());
    }
    m.content
        .insert("zroot/spare".into(), files(&[("/photo", "x")]));
    let mut root = system("/dev/vtbd0p2 none swap sw 0 0\n");
    root.push(("/opt/".into(), String::new()));
    m.content.insert("zroot/ROOT/default".into(), root);
    let doc = Pc::new(m).opened();
    assert_eq!(
        mounts_of(&doc),
        [
            "/ zroot/ROOT/default",
            "/opt zroot/ROOT/default/opt",
            "/data zroot/ROOT/default/x",
            "/home zroot/home",
            "/zroot zroot"
        ]
    );
    assert_eq!(
        unsaved(&doc),
        [
            "!boot_environment zroot/ROOT/old",
            "dataset zroot/ROOT",
            "dataset zroot/var",
            "dataset zroot/jail",
            "!dataset zroot/spare",
            // (One that won't mount: it can't be told.)
            "!dataset zroot/raw",
            "!volume zroot/vm",
            "volume zroot/swap",
            "snapshots zroot",
            "holds zroot",
            "bookmarks zroot",
            "clones zroot"
        ]
    );
    let of = |n: usize| &doc.arr_at(&["unmounted"])[n];
    assert_eq!(of(0).get_u64("size_bytes"), Some(2 * 98304));
    let sets = of(0).arr_at(&["datasets"]);
    assert_eq!(
        sets.iter().filter_map(Value::as_str).collect::<Vec<_>>(),
        ["zroot/ROOT/old", "zroot/ROOT/old/opt"]
    );
    assert_eq!(
        (of(4).get_bool("holds_files"), of(4).get_u64("size_bytes")),
        (Some(true), Some(98304))
    );
    assert_eq!(of(5).get("holds_files"), Some(&Value::Null));
    assert_eq!(of(8).get_u64("count"), Some(2));
    assert_eq!(of(9).get_u64("count"), Some(1));
    assert_eq!(of(12).get_str("name"), Some("/dev/vtbd0p2"));
}

/// The places where others are mounted stay in a dataset that isn't mounted
/// itself: nothing is missing.
#[test]
fn a_dataset_with_only_folders_holds_no_files() {
    let mut m = zfs_pc();
    for (name, content) in [
        ("zroot/var", &[("/data/", ""), ("/a/b/c/", "")][..]),
        ("zroot/t1", &[("/data/", ""), ("/a/b/c", "x")]),
        ("zroot/t2", &[("/a/link", "->b")]),
        // (snapdir=visible)
        ("zroot/t3", &[("/.zfs/snapshot/a/file", "x"), ("/a/", "")]),
        ("zroot/t4", &[("/a/.zfs/file", "x")]),
    ] {
        if name != "zroot/var" {
            m.datasets.push((name, "off", "/t", "off", "off"));
        }
        m.content.insert(name.into(), files(content));
    }
    let doc = Pc::new(m).opened();
    let sets: Vec<String> = unsaved(&doc)
        .into_iter()
        .filter(|u| u.contains("dataset "))
        .collect();
    assert_eq!(
        sets,
        [
            "dataset zroot/ROOT",
            "dataset zroot/var",
            "!dataset zroot/t1",
            "!dataset zroot/t2",
            "dataset zroot/t3",
            "!dataset zroot/t4"
        ]
    );
    let var = &doc.arr_at(&["unmounted"])[1];
    assert_eq!(var.get_bool("holds_files"), Some(false));
    assert!(var.get_str("why").unwrap().ends_with(": it holds no files"));
}

/// A mirror without one of its disks is read as it is, and marked.
#[test]
fn a_degraded_pool_is_opened_with_a_warning() {
    let pc = |fstab: &str| {
        let mut m = zfs_pc();
        m.scan = SCAN_DEGRADED.into();
        m.answers
            .insert("zpool status -P zroot".into(), Out::text(STATUS_DEGRADED));
        m.answers
            .insert("zpool list -H -o health".into(), Out::text("DEGRADED\n"));
        put(&mut m.disks[0].image, 2048, &half("zroot", POOL_ID));
        m.content.get_mut("zroot/ROOT/default").unwrap()[2].1 = fstab.into();
        Pc::new(m)
    };
    // (The swap of the disk that isn't here: the PC starts without it.)
    let swap = "/dev/vtbd0p2 none swap sw 0 0\n/dev/vtbd1p2 none swap sw 0 0\n";
    let doc = pc(swap).opened();
    let notes = doc.arr_at(&["notes"]);
    let note = notes[1].as_str().unwrap();
    assert!(
        notes.len() == 2 && note.contains("/dev/vtbd1p2 (swap) has no device in the dump"),
        "{note}"
    );
    // Swap that the missing disk doesn't explain.
    for spec in ["/dev/vtbd7p2", "/dev/gpt/swap9"] {
        pc(&format!("{swap}{spec} none swap sw 0 0\n")).refused(spec, "fstab_unsure", spec);
    }
    let d = &doc.arr_at(&["degraded"])[0];
    assert_eq!(
        (d.get_str("kind"), d.get_str("name"), d.get_str("health")),
        (Some("zfs"), Some("zroot"), Some("DEGRADED"))
    );
    // (The stick's backup reads it: stick/backup/tests.rs.)
    crate::testutil::golden_json("source-freebsd", "degraded", d);
    let v = &d.arr_at(&["vdevs"])[1];
    assert_eq!(
        (v.get_str("vdev"), v.get_str("state")),
        (Some("13835058055282163712"), Some("UNAVAIL"))
    );
    let note = doc.arr_at(&["notes"])[0].as_str().unwrap().to_string();
    assert!(
        note.starts_with("WARNING: the ZFS pool zroot is DEGRADED"),
        "{note}"
    );

    // One that lacks only its cache has all its data.
    let mut m = zfs_pc();
    let t = "  pool: zroot\n state: ONLINE\nconfig:\n\tNAME STATE\n\tzroot ONLINE\n\t  /dev/vtbd0p3 ONLINE\n\tcache\n\t  1234 UNAVAIL 0 0 0 was /dev/vtbd1p1\nerrors: none\n";
    m.answers
        .insert("zpool status -P zroot".into(), Out::text(t));
    let doc = Pc::new(m).opened();
    assert_eq!(doc.arr_at(&["degraded"]).len(), 0);
    let note = doc.arr_at(&["notes"])[0].as_str().unwrap().to_string();
    assert!(note.contains("not every device: 1234 UNAVAIL"), "{note}");
}

/// A mount point that is a link is followed in the tree, not out of it.
#[test]
fn a_mount_point_that_is_a_link() {
    let mut m = zfs_pc();
    let root = m.content.get_mut("zroot/ROOT/default").unwrap();
    root.retain(|f| f.0 != "/home/");
    root.push(("/home".into(), "->/usr/home".into()));
    root.push(("/usr/home/".into(), String::new()));
    let pc = Pc::new(m);
    let doc = pc.opened();
    assert_eq!(
        mounts_of(&doc),
        [
            "/ zroot/ROOT/default",
            "/usr/home zroot/home",
            "/zroot zroot"
        ]
    );
    let calls = pc.m.calls.borrow();
    assert!(
        calls.iter().any(|c| c.starts_with("mount -t zfs -o ro ")
            && c.ends_with("zroot/home /mnt/bko-src/usr/home"))
    );
}

/// A device that was taken out of the pool: the PC doesn't use it.
#[test]
fn a_device_left_behind_is_named() {
    let mut m = zfs_pc();
    let mut img = gpt(2, &[(ZFS, 40, 4000)]);
    put(&mut img, 40, &vdev("zroot", POOL_ID, 88, 0));
    m.disks.push(disk("vtbd1", img));
    let doc = Pc::new(m).opened();
    let u = &doc.arr_at(&["unmounted"])[0];
    assert_eq!(u.get_str("name"), Some("/dev/vtbd1p1"));
    assert_eq!(u.get_bool("partial"), Some(false));
    let why = u.get_str("why").unwrap();
    assert!(why.contains("once in the ZFS pool zroot"), "{why}");
}

/// `-f` only when ZFS says that another system used the pool last.
#[test]
fn a_pool_of_another_host_id_is_forced_read_only() {
    let mut m = zfs_pc();
    m.wants_force = true;
    let pc = Pc::new(m);
    pc.opened();
    let calls = pc.m.calls.borrow();
    let imports: Vec<&String> = calls
        .iter()
        .filter(|c| c.starts_with("zpool import") && c.contains("-N"))
        .collect();
    let tail =
        "-N -o readonly=on -o cachefile=none -R /mnt/bko-src -d /dev/vtbd0p3 3202631417349012367";
    assert_eq!(
        imports,
        [
            &format!("zpool import {tail}"),
            &format!("zpool import -f {tail}")
        ]
    );
}

#[test]
fn nothing_of_another_kind_is_opened() {
    type Edit = fn(&mut Model);
    fn part(m: &mut Model, ty: &str, bytes: &[u8]) {
        // The PC's own three partitions, and a fourth.
        let mut img = gpt(
            1,
            &[
                (ESP, 40, 1039),
                (SWAP, 1040, 2047),
                (UFS, 2048, 6143),
                (ty, 6144, 8100),
            ],
        );
        put(&mut img, 2048, &ufs(true));
        put(&mut img, 6144, bytes);
        m.disks[0].image = img;
        m.content.insert("/dev/vtbd0p4".into(), Files::new());
    }
    let cases: &[(&str, Edit, &str, &str)] = &[
        (
            "unclean UFS",
            |m| put(&mut m.disks[0].image, 2048, &ufs(false)),
            "unclean",
            "/dev/vtbd0p3 wasn't shut down properly",
        ),
        (
            "UFS that wants fsck",
            |m| m.disks[0].image[2048 * 512 + 65536 + 1312] = 4,
            "unclean",
            "Start this PC normally",
        ),
        (
            "GELI",
            |m| {
                let end = 6144 * 512;
                m.disks[0].image[end - 512..end].copy_from_slice(
                    &crate::probe::geli::sample::sector(
                        7,
                        0x282,
                        22,
                        256,
                        0,
                        4096 * 512,
                        4096,
                        1,
                        100,
                        9,
                    ),
                );
            },
            "encrypted",
            "/dev/vtbd0p3 is encrypted (GELI)",
        ),
        (
            "gmirror of a disk",
            |m| put(&mut m.disks[0].image, SECTORS - 1, b"GEOM::MIRROR\0\0\0\0"),
            "geom_class",
            "/dev/vtbd0 is part of a GEOM mirror set (gmirror)",
        ),
        (
            "gstripe of a partition",
            |m| put(&mut m.disks[0].image, 6143, b"GEOM::STRIPE\0\0\0\0"),
            "geom_class",
            "/dev/vtbd0p3 is part of a GEOM stripe set",
        ),
        (
            "Intel's firmware RAID",
            |m| {
                put(
                    &mut m.disks[0].image,
                    SECTORS - 2,
                    b"Intel Raid ISM Cfg Sig. 1.3.00",
                )
            },
            "firmware_raid",
            "Intel",
        ),
        (
            "a GEOM class at work",
            |m| {
                m.geom =
                    "0 DISK vtbd0 4194304 512 hd 16 sc 63\n1 MULTIPATH multipath/a 4193792 512\n"
                        .into()
            },
            "geom_class",
            "multipath/a",
        ),
        (
            "MBR with a BSD label",
            |m| {
                let mut img = vec![0; SECTORS * 512];
                mbr_entry(&mut img, 0, 0x80, 0xa5, 63, 8000);
                m.disks[0].image = img;
            },
            "bsd_label",
            "MBR partition table with a BSD label",
        ),
        (
            "a data disk with UFS and no table",
            |m| {
                let mut img = vec![0; SECTORS * 512];
                put(&mut img, 0, &ufs(true));
                m.disks.push(disk("vtbd1", img));
            },
            "no_gpt",
            "/dev/vtbd1 has a UFS file system on a disk without a GPT",
        ),
        (
            "Linux by its type",
            |m| part(m, LINUX, b""),
            "linux",
            "/dev/vtbd0p4 belongs to Linux (Linux filesystem)",
        ),
        (
            "Linux by LUKS",
            |m| part(m, BASIC, &crate::probe::luks::sample::luks2("x", "")),
            "linux",
            "crypto_LUKS",
        ),
        (
            "BitLocker",
            |m| part(m, BASIC, b"\xeb\x58\x90-FVE-FS-"),
            "windows",
            "BitLocker",
        ),
        (
            "Windows' reserved partition",
            |m| part(m, "e3c9e316-0b5c-4db8-817d-f92df00215ae", b""),
            "windows",
            "Microsoft reserved",
        ),
        (
            "NetBSD",
            |m| part(m, "49f48d5a-b10e-11dc-b99b-0019d1879648", b""),
            "other_system",
            "NetBSD",
        ),
        (
            "a UFS nobody mounts",
            |m| part(m, UFS, &ufs(true)),
            "uncovered",
            "/dev/vtbd0p4 has a file system (ufs)",
        ),
        (
            "two systems",
            |m| {
                part(m, UFS, &ufs(true));
                m.content
                    .insert("/dev/vtbd0p4".into(), system("/dev/vtbd0p4 / ufs rw 1 1\n"));
            },
            "two_roots",
            "/dev/vtbd0p3, /dev/vtbd0p4",
        ),
        (
            "no system",
            |m| {
                m.content.insert("/dev/vtbd0p3".into(), Files::new());
            },
            "no_root",
            "no installed FreeBSD",
        ),
        (
            "a BSD bko-holt doesn't know",
            |m| {
                let mut f = system(UFS_FSTAB);
                f[3].1 = "ID=somebsd\nVERSION_ID=1\nPRETTY_NAME=\"SomeBSD 1\"\n".into();
                m.content.insert("/dev/vtbd0p3".into(), f);
            },
            "unsupported_system",
            "SomeBSD 1",
        ),
        (
            "a FreeBSD that is too old",
            |m| {
                let mut f = system(UFS_FSTAB);
                f[3].1 = "ID=freebsd\nVERSION_ID=12.4\n".into();
                m.content.insert("/dev/vtbd0p3".into(), f);
            },
            "unsupported_system",
            "VERSION_ID=12.4",
        ),
        (
            "no internal disk",
            |m| m.disks[0].at = "umass-sim1",
            "no_disk",
            "no internal disk",
        ),
        (
            "a dying disk",
            |m| {
                m.answers.insert(
                    "diskinfo -v vtbd0".into(),
                    out_err(1, "diskinfo: vtbd0: Input/output error"),
                );
            },
            "disk_unreadable",
            "Input/output error",
        ),
        (
            "a disk mounted here",
            |m| {
                let t =
                    "/dev/ufs/BACKOTTER-bcb1496d / ufs ro 1 1\n/dev/vtbd0p3 /media ufs rw 0 0\n";
                m.answers.insert("mount -p".into(), Out::text(t));
            },
            "in_use",
            "mounted at /media",
        ),
        (
            "swap here",
            |m| {
                m.answers.insert(
                    "swapctl -l".into(),
                    Out::text("Device: 512-blocks Used:\n/dev/vtbd0p2 1008 0\n"),
                );
            },
            "in_use",
            "/dev/vtbd0p2 is in use on this rescue system (swap)",
        ),
        (
            "a stick that can't be told",
            |m| {
                m.answers
                    .insert("mount -p".into(), Out::text("tmpfs / tmpfs rw 0 0\n"));
            },
            "stick_unknown",
            "which disk this rescue system runs from",
        ),
    ];
    for (what, edit, code, hint) in cases {
        let mut m = ufs_pc();
        edit(&mut m);
        Pc::new(m).refused(what, code, hint);
    }
}

#[test]
fn fstab_lines_that_cannot_be_opened_are_refused() {
    let with = |line: &str| {
        let mut m = ufs_pc();
        let mut usb = disk("da1", gpt(9, &[(UFS, 40, 1000)]));
        usb.at = "umass-sim1";
        m.disks.push(usb);
        m.content.insert(
            "/dev/vtbd0p3".into(),
            system(&format!("{UFS_FSTAB}{line}\n")),
        );
        m.content.insert("/dev/vtbd0p1".into(), Files::new());
        Pc::new(m)
    };
    for (line, code, hint) in [
        (
            "/dev/ada7p1 /data ufs rw 2 2",
            "fstab_device_missing",
            "/dev/ada7p1 at /data",
        ),
        (
            "/dev/da1p1 /data ufs rw,failok 2 2",
            "not_internal",
            "/dev/da1",
        ),
        ("/dev/ada7p1 /data ext2fs rw 2 2", "fs_unhandled", "ext2fs"),
        (
            "/dev/vtbd0p1 /nothere msdosfs rw 2 2",
            "target_unsafe",
            "a folder that isn't there",
        ),
        (
            "/dev/vtbd0p1 /my\\011disk msdosfs rw 2 2",
            "target_unsafe",
            "can't be shown",
        ),
        ("/dev/da0p1 none swap sw 0 0", "fstab_unsure", "/dev/da0p1"),
    ] {
        with(line).refused(line, code, hint);
    }
    // Lines that the PC starts without, or that are on no disk of its own.
    for (line, mounts, not) in [
        ("/dev/vtbd0p1 /boot/efi msdosfs rw,longnames 2 2", 2, 0),
        ("/dev/vtbd0p1 /boot/efi msdosfs rw,noauto 2 2", 1, 0),
        ("/dev/ada7p1 /data ufs rw,failok 2 2", 1, 0),
        ("/home /data nullfs rw 0 0", 1, 0),
        ("nas:/x /data nfs rw 0 0", 1, 1),
        ("tmpfs /tmp tmpfs rw,late 0 0", 1, 0),
    ] {
        let doc = with(line).opened();
        assert_eq!(
            (mounts_of(&doc).len(), unsaved(&doc).len()),
            (mounts, not),
            "{line}"
        );
    }
}

#[test]
fn pools_that_cannot_be_opened_whole_are_refused() {
    type Edit = fn(&mut Model);
    fn second(m: &mut Model, bytes: &[u8]) {
        let mut img = gpt(2, &[(ZFS, 2048, 6143)]);
        put(&mut img, 2048, bytes);
        m.disks.push(disk("vtbd1", img));
    }
    let cases: &[(&str, Edit, &str, &str)] = &[
        (
            "features",
            |m| m.scan = SCAN_FEATURE.into(),
            "pool_features",
            "(org.backotter:readsome)",
        ),
        (
            "missing disks",
            |m| m.scan = SCAN_DEGRADED.replace("DEGRADED", "UNAVAIL"),
            "missing_disk",
            "its state is UNAVAIL; not in order: mirror-0, vtbd1p3",
        ),
        (
            "two pools of one name",
            |m| {
                second(m, &vdev("zroot", 5, 88, 0));
                m.scan = format!("{SCAN}\n{}", SCAN.replace("3202631417349012367", "5"));
            },
            "pool_names",
            "two ZFS pools on this PC's disks have the name zroot",
        ),
        (
            "a copy of the disk",
            |m| second(m, &vdev("zroot", POOL_ID, 77, 0)),
            "disk_copies",
            "/dev/vtbd0p3 and /dev/vtbd1p1",
        ),
        (
            "labels ZFS doesn't take",
            |m| m.scan = String::new(),
            "pool_unreadable",
            "/dev/vtbd0p3 is of the ZFS pool zroot",
        ),
        (
            "a pool imported here",
            |m| m.imported = RefCell::new(vec![("9".into(), "other".into())]),
            "pool_imported",
            "zpool export other",
        ),
        (
            "encryption",
            |m| m.datasets[3].4 = "aes-256-gcm",
            "encrypted",
            "zroot/home is encrypted",
        ),
        (
            "an import that fails",
            |m| {
                let k = "zpool import -N -o readonly=on -o cachefile=none -R /mnt/bko-src -d /dev/vtbd0p3 3202631417349012367";
                m.answers
                    .insert(k.into(), out_err(1, "cannot import 'zroot': I/O error"));
            },
            "pool_import_failed",
            "I/O error",
        ),
        (
            "a pool that isn't read-only",
            |m| {
                m.answers.insert(
                    "zpool get -H -o value readonly zroot".into(),
                    Out::text("off\n"),
                );
            },
            "not_read_only",
            "zroot",
        ),
        (
            "two datasets in one place",
            |m| m.datasets[4] = ("zroot/var", "on", "/home", "off", "off"),
            "target_unsafe",
            "both mounted at /home",
        ),
        (
            "a dataset over another",
            |m| {
                let root = m.content.get_mut("zroot/ROOT/default").unwrap();
                root[2].1 = "zroot/var /home/x zfs rw 0 0\n".into();
                root.push(("/home/x/".into(), String::new()));
            },
            "target_unsafe",
            "zroot/home is mounted at /home on this PC, after zroot/var at /home/x",
        ),
        (
            "ZFS not started",
            |m| {
                m.content.get_mut("zroot/ROOT/default").unwrap()[5]
                    .1
                    .clear()
            },
            "uncovered",
            "zfs_enable isn't YES",
        ),
        (
            "the loader starts another one",
            |m| {
                m.content.get_mut("zroot/ROOT/default").unwrap()[6].1 =
                    "vfs.root.mountfrom=\"zfs:zroot/ROOT/old\"\n".into()
            },
            "root_elsewhere",
            "zfs:zroot/ROOT/old",
        ),
        (
            "a pool that isn't opened at the start",
            |m| {
                second(m, &vdev("tank", 5, 88, 0));
                m.scan = format!(
                    "{SCAN}\n{}",
                    SCAN.replace("3202631417349012367", "5")
                        .replace("zroot", "tank")
                );
                m.pools.push(("5", "tank"));
                m.datasets.push(("tank", "on", "/data", "off", "off"));
                m.content.insert("tank".into(), Files::new());
                m.answers
                    .insert("zpool get -H -o value bootfs tank".into(), Out::text("-\n"));
                let t =
                    "config:\n\tNAME STATE\n\ttank ONLINE\n\t  /dev/vtbd1p1 ONLINE\nerrors: none\n";
                m.answers
                    .insert("zpool status -P tank".into(), Out::text(t));
            },
            "uncovered",
            "the ZFS pool tank",
        ),
    ];
    for (what, edit, code, hint) in cases {
        let mut m = zfs_pc();
        edit(&mut m);
        Pc::new(m).refused(what, code, hint);
    }
    // One that was destroyed holds nothing to save.
    let mut m = zfs_pc();
    second(&mut m, &vdev("old", 5, 88, 2));
    let doc = Pc::new(m).opened();
    assert!(
        doc.arr_at(&["notes"])[0]
            .as_str()
            .unwrap()
            .contains("destroyed (old)")
    );
}

/// A run that was killed: the next open closes what it left and goes on; a
/// close does it too.
#[test]
fn what_a_killed_open_left_is_closed() {
    let killed = || {
        let pc = Pc::new(zfs_pc());
        pc.opened();
        let mut st = State::load(&*pc.m, STATE).unwrap().unwrap();
        st.opening = true;
        // It was about to mount one more.
        st.steps.push(Step::Mount {
            target: format!("{ALT}/data"),
        });
        st.save(&*pc.m, false).unwrap();
        pc
    };
    let pc = killed();
    let doc = pc.opened();
    assert_eq!(doc.arr_at(&["notes"]).len(), 1);
    assert_eq!(mounts_of(&doc).len(), 3);
    assert_eq!(pc.m.imported.borrow().len(), 1);
    assert!(!State::load(&*pc.m, STATE).unwrap().unwrap().opening);
    let pc = killed();
    assert_eq!(pc.close().0, 0);
    pc.all_closed();
}

/// A stop signal at any command: everything is closed again.
#[test]
fn a_stop_signal_closes_everything() {
    for at in [
        "diskinfo",
        "zpool import -d",
        "zpool import -N",
        "/source/look",
        "zfs mount zroot/ROOT",
        "zfs mount zroot/home",
        "-t snapshot",
    ] {
        let mut m = zfs_pc();
        m.stop_at = Some(at);
        Pc::new(m).refused(at, "stopped", "SIGTERM");
    }
}

#[test]
fn one_open_at_a_time() {
    let mut m = ufs_pc();
    m.lock_held = true;
    Pc::new(m).refused("lock", "busy", "another bko-holt source");
}

/// What can't be unmounted stays in the state file, for another close.
#[test]
fn a_busy_file_system_stays_recorded() {
    let pc = Pc::new(ufs_pc());
    pc.opened();
    *pc.m.stuck.borrow_mut() = Some(ALT.into());
    let (rc, doc) = pc.close();
    assert_eq!((rc, doc.arr_at(&["left"]).len()), (1, 1));
    let why = doc.arr_at(&["close_problems"])[0]
        .get_str("why")
        .unwrap()
        .to_string();
    assert!(why.contains("Device busy"), "{why}");
    *pc.m.stuck.borrow_mut() = None;
    assert_eq!(pc.close().0, 0);
    pc.all_closed();
}

/// A PC that was upgraded from FreeBSD 13: its fstab says nvd0, the disk is
/// nda0, and the stick has a link.
#[test]
fn an_nvme_disk_by_its_old_name() {
    let pc = |two: bool| {
        let mut m = ufs_pc();
        m.disks[0].name = "nda0".into();
        if two {
            m.disks.push(disk("nda1", vec![0; 1 << 20]));
        }
        m.content.clear();
        m.content.insert(
            "/dev/nda0p3".into(),
            system("/dev/nda0p3 / ufs rw 1 1\n/dev/nvd0p1 /boot/efi msdosfs rw 2 2\n"),
        );
        m.content.insert("/dev/nda0p1".into(), Files::new());
        let pc = Pc::new(m);
        std::os::unix::fs::symlink("nda0p1", pc.m.p("/dev/nvd0p1")).unwrap();
        pc
    };
    pc(true).refused("two disks", "fstab_device_missing", "/dev/nvd0p1");
    let doc = pc(false).opened();
    assert_eq!(mounts_of(&doc), ["/ /dev/nda0p3", "/boot/efi /dev/nda0p1"]);
}

#[test]
fn where_a_disk_is() {
    for (name, at, descr, is) in [
        (
            "nda0",
            Some("nvme0"),
            Some("Samsung SSD 980"),
            Place::Internal,
        ),
        ("ada0", Some("ahcich0"), None, Place::Internal),
        (
            "da0",
            Some("umass-sim0"),
            Some("USB Flash Drive"),
            Place::Usb,
        ),
        ("da1", Some("mps0"), Some("SEAGATE ST600"), Place::Internal),
        ("mmcsd0", None, Some("SDXC SD64G 8.0 SN 1"), Place::Sd),
        (
            "mmcsd0",
            None,
            Some("MMCHC HBG4a2 5.2 SN 1"),
            Place::Internal,
        ),
        (
            "mmcsd0boot0",
            None,
            Some("MMCHC HBG4a2 5.2 SN 1"),
            Place::EmmcArea,
        ),
        ("mmcsd0", None, None, Place::Sd),
    ] {
        assert_eq!(place(name, at, descr), is, "{name} {at:?} {descr:?}");
    }
}

#[test]
fn a_list_of_pools_is_taken_apart() {
    let p = disks::listed(&format!("{SCAN}\n{SCAN_DEGRADED}"));
    assert_eq!(p.len(), 2);
    assert_eq!(
        (p[0].name.as_str(), p[0].id.as_str(), p[0].state.as_str()),
        ("zroot", "3202631417349012367", "ONLINE")
    );
    assert_eq!(p[0].check(), Ok(()));
    assert_eq!(p[1].state, "DEGRADED");
    // A pool of another host is whole.
    let other = SCAN.replace(
        "action:",
        "status: The pool was last accessed by another system.\naction:",
    );
    assert_eq!(disks::listed(&other)[0].check(), Ok(()));
}

/// What keeps a file system busy is named (real output of FreeBSD 15.1).
#[test]
fn what_holds_a_mount_is_named() {
    let table = "zroot/ROOT/default\t/mnt/bko-src\tzfs\tro\t0 0\nzroot/home\t/mnt/bko-src/home\tzfs\tro\t0 0\n/mnt/bko-src/home\t/tmp/view\tnullfs\tro\t0 0\n";
    let open = "USER     CMD          PID   FD MOUNT              INUM MODE         SZ|DV R/W\nroot     sleep       1733   wd /mnt/bko-src/home     34 drwxr-xr-x       3  r\nroot     sleep       1733    3 /mnt/bko-src/home     35 -rw-r--r--       3  r\n";
    assert_eq!(
        super::holders(table, open, "/mnt/bko-src/home").as_deref(),
        Some("/mnt/bko-src/home is mounted at /tmp/view, in use by sleep (process 1733)")
    );
    assert_eq!(
        super::holders(table, "", "/mnt/bko-src").as_deref(),
        Some(
            "zroot/home is mounted at /mnt/bko-src/home, /mnt/bko-src/home is mounted at /tmp/view"
        )
    );
    assert_eq!(super::holders(table, "", "/tmp/view"), None);

    let all = "USER     CMD          PID   FD MOUNT              INUM MODE         SZ|DV R/W\nroot     sleep       2407    0 /dev                 122 crw-r-----  zvol/zroot/vol  r\nroot     sleep       2407   wd /                      2 drwxr-xr-x     512  r\n";
    assert_eq!(
        super::volume_holders(all, "zvol/zroot").as_deref(),
        Some("in use by sleep (process 2407)")
    );
    assert_eq!(super::volume_holders(all, "zvol/zroot2"), None);
}

/// The pools that a zpool.cache lists; none for a damaged one.
#[test]
fn the_pools_of_a_zpool_cache() {
    let v = crate::json::parse(r#"{"zroot": {"version": 5000}, "data": {"version": 5000}}"#);
    let b = crate::probe::zfs::pack::packed(&v.unwrap());
    assert_eq!(disks::cached_pools(&b), ["zroot", "data"]);
    assert!(disks::cached_pools(&b[..20]).is_empty());
    assert!(disks::cached_pools(b"").is_empty());
}

/// The loader's other files count too, and those of a /boot of its own.
#[test]
fn the_loader_starts_another_system() {
    let from = |d: &str| format!("vfs.root.mountfrom=\"{d}\"\n");
    let zfs = |files: &[(&str, String)]| {
        let mut m = zfs_pc();
        let root = m.content.get_mut("zroot/ROOT/default").unwrap();
        root.extend(files.iter().map(|(p, t)| ((*p).to_string(), t.clone())));
        Pc::new(m)
    };
    let (x, y) = ("/boot/loader.conf.d/x.conf", "/boot/loader.conf.d/y.conf");
    let old = "zfs:zroot/ROOT/old";
    zfs(&[(x, from(old))]).refused("loader.conf.d", "root_elsewhere", old);
    zfs(&[("/boot/loader.conf.local", from(old))]).refused("local", "root_elsewhere", old);
    let own = "zfs:zroot/ROOT/default";
    zfs(&[(x, from(own)), (y, from(old))]).refused("two files", "root_elsewhere", "no fixed order");
    zfs(&[(x, from(own))]).opened();

    // /boot on the first partition, which hides the /boot of the root.
    let mut m = ufs_pc();
    m.content.insert(
        "/dev/vtbd0p3".into(),
        system(&format!("{UFS_FSTAB}/dev/vtbd0p1 /boot msdosfs rw 2 2\n")),
    );
    let boot = files(&[("/loader.conf", "vfs.root.mountfrom=\"ufs:/dev/vtbd0p4\"\n")]);
    m.content.insert("/dev/vtbd0p1".into(), boot);
    Pc::new(m).refused("a /boot of its own", "root_elsewhere", "ufs:/dev/vtbd0p4");

    // The loader's own variables for its root; the usual one is no other.
    for k in ["rootdev", "currdev"] {
        for (v, same) in [
            ("zfs:zroot/ROOT/old:", false),
            ("disk1p2:", false),
            ("zfs:zroot/ROOT/default:", true),
        ] {
            let pc = zfs(&[("/boot/loader.conf.local", format!("{k}=\"{v}\"\n"))]);
            if same {
                pc.opened();
            } else {
                pc.refused(k, "root_elsewhere", &format!("{v} ({k} in"));
            }
        }
    }
    // Files that the usual ones name, and one that can't be followed.
    let more = |f: &str| {
        (
            "/boot/loader.conf.local",
            format!("loader_conf_files=\"{f}\"\n"),
        )
    };
    zfs(&[more("/boot/mine"), ("/boot/mine", from(old))]).refused("more", "root_elsewhere", old);
    zfs(&[more("/boot/x.lua"), ("/boot/x.lua", "x = 1".into())]).refused(
        "lua",
        "root_elsewhere",
        "/boot/x.lua is a program",
    );
    // With vfs.root.mountfrom set, the other two don't count; the loader's
    // own device may be named by its variable.
    let boot = "currdev=\"zfs:bootpool:\"\n";
    zfs(&[("/boot/loader.conf.local", format!("{boot}{}", from(own)))]).opened();
    zfs(&[("/boot/loader.conf.local", boot.into())]).refused(
        "bootpool",
        "root_elsewhere",
        "bootpool",
    );
    zfs(&[(
        "/boot/loader.conf.local",
        format!("rootdev=\"{own}:\"\n{}", from(old)),
    )])
    .refused("both", "root_elsewhere", old);
    zfs(&[("/boot/loader.conf.local", "rootdev=\"${currdev}\"\n".into())]).opened();
    // The kernel's own file in the root.
    zfs(&[("/.mount.conf", format!("# mine\n.timeout 3\n{own} ro\n"))]).opened();
    zfs(&[(
        "/.mount.conf",
        format!(".onfail continue\n{own}\n{old} ro\n"),
    )])
    .refused(
        "/.mount.conf",
        "root_elsewhere",
        &format!("{old} ro in its /.mount.conf"),
    );
    zfs(&[("/.mount.conf", ".ask\n".into())]).refused(".ask", "root_elsewhere", "can't be told");

    zfs(&[("/boot.config", "-D -S115200\n".into())]).opened();
    zfs(&[("/boot.config", "zfs:zroot/ROOT/old:\n".into())]).refused(
        "boot.config",
        "root_elsewhere",
        "/boot.config",
    );
}

/// loader.efi's own file, on an EFI partition that fstab mounts or not.
#[test]
fn the_efi_partition_names_another_system() {
    let pc = |mounted: bool, env: &str| {
        let mut m = ufs_pc();
        put(
            &mut m.disks[0].image,
            40,
            &crate::probe::fat::sample::fat16(1000, 1, "EFI"),
        );
        let line = if mounted {
            "/dev/vtbd0p1 /boot/efi msdosfs rw 2 2\n"
        } else {
            ""
        };
        m.content
            .insert("/dev/vtbd0p3".into(), system(&format!("{UFS_FSTAB}{line}")));
        m.content.insert(
            "/dev/vtbd0p1".into(),
            files(&[("/efi/freebsd/loader.env", env)]),
        );
        Pc::new(m)
    };
    for mounted in [true, false] {
        pc(mounted, "boot_multicons=YES rootdev=disk1p2:\n").refused(
            "loader.env",
            "root_elsewhere",
            "loader.env on /dev/vtbd0p1",
        );
        let own = pc(mounted, "boot_multicons=YES\nrootdev=ufs:/dev/vtbd0p3\n");
        assert_eq!(own.opened().arr_at(&["notes"]).len(), 0);
        assert_eq!(own.close().0, 0);
        own.all_closed();
        // The root by the loader's own name for it, as loader.efi(8) has it.
        for v in ["disk0p3", "disk0p3:"] {
            pc(mounted, &format!("rootdev={v}\n")).opened();
        }
        for (v, text) in [
            (
                "rootdev=disk0p2",
                "starts the system from disk0p2 (rootdev in",
            ),
            ("rootdev=disk1p3:", "can't be told"),
            ("rootdev=disk0:", "can't be told"),
            ("uefi_rootdev=HD(3,GPT)", "can't be told"),
        ] {
            pc(mounted, v).refused(v, "root_elsewhere", text);
        }
    }
    // It chooses which /boot is read, whatever vfs.root.mountfrom says there.
    let from = "vfs.root.mountfrom=ufs:/dev/vtbd0p3";
    pc(true, from).opened();
    pc(true, &format!("{from} rootdev=disk0p2:")).refused("both", "root_elsewhere", "disk0p2");
    // With two disks the loader's number doesn't say which one.
    let mut two = ufs_pc();
    two.disks.push(disk("vtbd1", gpt(2, &[(SWAP, 40, 2047)])));
    let root = two.content.get_mut("/dev/vtbd0p3").unwrap();
    root.push(("/boot/loader.conf".into(), "rootdev=\"disk0p3:\"\n".into()));
    Pc::new(two).refused("two disks", "root_elsewhere", "can't be told");
}

/// nextboot(8): named, but only while it is still to come.
#[test]
fn another_system_for_one_start_is_named() {
    let notes = |file: &str, store: &str| {
        let mut m = zfs_pc();
        let root = m.content.get_mut("zroot/ROOT/default").unwrap();
        root.push(("/boot/nextboot.conf".into(), file.into()));
        let ask = "zfsbootcfg -z zroot -n freebsd:nvstore -p";
        m.answers.insert(ask.into(), Out::text(store));
        let doc = Pc::new(m).opened();
        let notes = doc.arr_at(&["notes"]);
        notes
            .iter()
            .map(|n| n.as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    let old = "vfs.root.mountfrom=\"zfs:zroot/ROOT/old\"\n";
    let yes = "nvlist version: 0\n\tnextboot_enable = YES\n";
    let n = notes(old, yes);
    assert!(n.len() == 1 && n[0].starts_with("WARNING: this PC is set to start another system the next time, and only then (nextboot: zfs:zroot/ROOT/old)"), "{n:?}");
    assert_eq!(
        notes(&format!("nextboot_enable=\"YES\"\n{old}"), "").len(),
        1
    );
    for (file, store) in [
        (old, "nvlist version: 0\n\tnextboot_enable = NO\n"),
        (
            "nextboot_enable=\"NO\" \nvfs.root.mountfrom=\"zfs:zroot/ROOT/old\"\n",
            "",
        ),
        ("kernel=\"mine\"\n", yes),
        ("vfs.root.mountfrom=\"zfs:zroot/ROOT/default\"\n", yes),
    ] {
        assert_eq!(notes(file, store).len(), 0, "{file} {store}");
    }
}

/// A boot environment that starts once is named; the usual one is opened.
#[test]
fn a_boot_environment_for_one_start_is_named() {
    let with = |list: Out| {
        let mut m = zfs_pc();
        m.answers.insert("bectl -r zroot/ROOT list -H".into(), list);
        let doc = Pc::new(m).opened();
        assert_eq!(doc.str_at(&["root", "dataset"]), Some("zroot/ROOT/default"));
        let notes = doc.arr_at(&["notes"]);
        assert_eq!(notes.len(), 1);
        notes[0].as_str().unwrap().to_string()
    };
    let t = "default\tR\t-\t561M\t2026-11-02 06:30\nnew\tT\t-\t8K\t2026-12-27 22:44\n";
    let note = with(Out::text(t));
    assert!(
        note.starts_with("WARNING: this PC is set to start the boot environment new the next time"),
        "{note}"
    );
    let note = with(out_err(1, "libbe_init failed."));
    assert!(note.contains("can't be told: exit 1: libbe_init"), "{note}");
}

/// The kernel took the other half of a mirror from a USB disk.
#[test]
fn a_pool_that_took_a_usb_disk_is_refused() {
    let status = "  pool: zroot\n state: ONLINE\nconfig:\n\n\tNAME                            STATE     READ WRITE CKSUM\n\tzroot                           ONLINE       0     0     0\n\t  mirror-0                      ONLINE       0     0     0\n\t    /dev/vtbd0p3                ONLINE       0     0     0\n\t    /dev/diskid/DISK-BKOUSB2p3  ONLINE       0     0     0\n\nerrors: No known data errors\n";
    let mut m = zfs_pc();
    let mut usb = disk("da1", vec![0; 1 << 20]);
    usb.at = "umass-sim1";
    m.disks.push(usb);
    m.geom = "1 LABEL diskid/DISK-BKOUSB2 1048576 512 i 0 o 0\n2 PART diskid/DISK-BKOUSB2p3 1 512 i 3 o 1 ty freebsd-zfs xs GPT xt x\n".into();
    m.answers
        .insert("zpool status -P zroot".into(), Out::text(status));
    Pc::new(m).refused(
        "a half on USB",
        "not_internal",
        "/dev/diskid/DISK-BKOUSB2p3, which is on /dev/da1, a USB disk or a memory card",
    );
    // A stripe: ZFS can't open it with the internal disk alone.
    let mut m = zfs_pc();
    let mut usb = disk("da1", gpt(3, &[(ZFS, 40, 4000)]));
    put(&mut usb.image, 40, &vdev("zroot", POOL_ID, 88, 0));
    usb.at = "umass-sim1";
    m.disks.push(usb);
    m.scan = SCAN.replace("ONLINE", "UNAVAIL");
    Pc::new(m).refused("a stripe with USB", "not_internal", "/dev/da1");
}

/// Mount points and datasets with a space or an accent.
#[test]
fn names_with_a_space_or_an_accent() {
    let mut m = zfs_pc();
    m.datasets
        .push(("zroot/My Files", "on", "/Bücher é", "off", "off"));
    m.content
        .insert("zroot/My Files".into(), files(&[("/f", "x")]));
    let root = m.content.get_mut("zroot/ROOT/default").unwrap();
    root.push(("/Bücher é/".into(), String::new()));
    let pc = Pc::new(m);
    let doc = pc.opened();
    assert!(mounts_of(&doc).contains(&"/Bücher é zroot/My Files".to_string()));
    assert_eq!(pc.close().0, 0);
    pc.all_closed();

    let ufs = |line: &str| {
        let mut m = ufs_pc();
        let mut root = system(&format!("{UFS_FSTAB}{line}\n"));
        root.push(("/My Disk/".into(), String::new()));
        m.content.insert("/dev/vtbd0p3".into(), root);
        m.content.insert("/dev/vtbd0p1".into(), Files::new());
        Pc::new(m)
    };
    let pc = ufs("/dev/vtbd0p1 /My\\040Disk msdosfs rw 2 2");
    assert_eq!(mounts_of(&pc.opened())[1], "/My Disk /dev/vtbd0p1");
    assert_eq!(pc.close().0, 0);
    pc.all_closed();
    // (vis(3) has other ways to write one.)
    ufs("/dev/vtbd0p1 /My\\sDisk msdosfs rw 2 2").refused("\\s", "fstab_unsure", "/My\\sDisk");
}

/// A close undoes its own mount and no other's.
#[test]
fn a_mount_of_somebody_else_is_left_alone() {
    let home = format!("{ALT}/home");
    let pc = Pc::new(zfs_pc());
    pc.opened();
    // Over ours: ours can't be undone, and it says why.
    pc.m.calls.borrow_mut().push("a person's mount".into());
    pc.m.over("/tmp/x", &home, "nullfs");
    let (rc, doc) = pc.close();
    assert_eq!(rc, 1);
    let problems = doc.arr_at(&["close_problems"]);
    let why = problems[0].get_str("why").unwrap();
    assert!(why.contains("/tmp/x was mounted over it there"), "{why}");
    assert!(pc.m.mounts.borrow().iter().any(|m| m.0 == "zroot/home"));
    assert!(pc.m.lexists(STATE));
    assert!(
        !pc.m
            .calls
            .borrow()
            .iter()
            .any(|c| c.starts_with("zpool export"))
    );
    pc.m.umount(&home);
    assert_eq!(pc.close().0, 0);
    pc.all_closed();

    // In the place of ours, which somebody unmounted: another source, another
    // file system of that name, and ours again.
    for (source, other, left) in [
        ("/tmp/x", false, 1),
        ("/dev/vtbd0p3", true, 1),
        ("/dev/vtbd0p3", false, 0),
    ] {
        let pc = Pc::new(ufs_pc());
        pc.opened();
        pc.m.umount(ALT);
        if other {
            pc.m.swapped.borrow_mut().push(source.into());
        }
        pc.m.calls.borrow_mut().push("a person's mount".into());
        pc.m.over(source, ALT, "ufs");
        let (rc, _) = pc.close();
        assert_eq!((rc, pc.m.mounts.borrow().len()), (0, left), "{source}");
    }
}

/// `zpool export` would unmount what a person mounted elsewhere.
#[test]
fn a_dataset_mounted_by_hand_stops_the_export() {
    for (source, ty) in [("zroot/spare", "zfs"), ("/dev/zvol/zroot/vm", "ufs")] {
        let pc = Pc::new(zfs_pc());
        pc.opened();
        pc.m.over(source, "/tmp/mine", ty);
        pc.m.mounts.borrow_mut().rotate_right(1);
        let (rc, doc) = pc.close();
        assert_eq!((rc, doc.arr_at(&["left"]).len()), (1, 1));
        let why = doc.arr_at(&["close_problems"])[0].get_str("why").unwrap();
        assert!(why.contains(&format!("{source} at /tmp/mine")), "{why}");
        assert!(
            !pc.m
                .calls
                .borrow()
                .iter()
                .any(|c| c.starts_with("zpool export"))
        );
        pc.m.umount("/tmp/mine");
        assert_eq!(pc.close().0, 0);
        pc.all_closed();
    }
}

/// MidnightBSD is refused by its name, though `osrel` has it: bko-holt dumps it
/// when it runs there, not yet from the stick.
#[test]
fn midnightbsd_is_refused_by_name() {
    assert!(crate::osrel::supported("midnightbsd", "4.1"));
    let mut m = ufs_pc();
    let mut f = system(UFS_FSTAB);
    f[3].1 = "NAME=MidnightBSD\nID=midnightbsd\nVERSION_ID=4.1\nPRETTY_NAME=\"MidnightBSD 4.1\"\n"
        .into();
    m.content.insert("/dev/vtbd0p3".into(), f);
    Pc::new(m).refused("MidnightBSD", "unsupported_system", "MidnightBSD 4.1");
}
