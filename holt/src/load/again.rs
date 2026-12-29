//! Tests only: load run again and again in one session, each run a process of
//! its own, as when a second backup of a machine is restored over the first.
//! The commands are stood in for.  What the root file system holds stays on
//! the disk while its md array is closed, and goes when a command writes
//! over it.

use super::exec::run_with;
use super::layout::{Layout, sample};
use super::{
    EXIT_FAILED, EXIT_OK, EXIT_PLAN_PROBLEMS, Options, Parsed, RUN_DIR, parse_args, status,
};
use crate::bugreport;
use crate::json::{Obj, Value};
use crate::sys::{Runner, Sys};
use crate::testutil::Tree;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

mod mirror;
mod random;
mod table;

/// Two backups of the machine.
const A: &str = "3a91f0c27be845d1a6c2f9e07d4b8153c6e2a07f9d1b4c8e5f30a7b2d9c4e611";
const B: &str = "b70d52e49f1c38a6e5d2c4b7a90f6e1328d5c7a4f3b19e60d8c2a5f7e1b4963d";
const ROOT: &str = "b7b7b7b7-0000-4000-8000-000000000003";
const MD: &str = "a1a1a1a1-0000-4000-8000-000000000001";
const PARTS: [(u32, u32, u32); 3] = [
    (1, 2048, 1_953_792),
    (2, 1_955_840, 3_905_536),
    (3, 5_861_376, 27_693_056),
];
/// Where mdadm starts the data of a large array (debian13-stack's,
/// ubuntu26-raid's, rocky10-raid5's): past what the partition stage zeroes.
const FAR: u64 = 9 << 20;

const ERASE: [&str; 2] = ["--erase", "/dev/vdb"];
const PARTITION: [&str; 5] = ["--erase", "/dev/vdb", "--only", "partition", "--commit"];
const CLOSE: [&str; 5] = ["--erase", "/dev/vdb", "--through", "close", "--commit"];

/// IMG with the 16 bytes at AT UUID's.
fn with_uuid(mut img: Vec<u8>, at: usize, uuid: &str) -> Vec<u8> {
    let hex: String = uuid.chars().filter(|c| *c != '-').collect();
    for i in 0..16 {
        img[at + i] = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap();
    }
    img
}

/// The sample with its / on md0, a RAID1 of vda3 alone whose data starts OFF
/// bytes into it, and no other partition (a swap file, GRUB in the MBR).
fn on_an_array(off: u64) -> String {
    let mut v = crate::json::parse(&beside_an_array(off)).unwrap();
    for (at, key, keep) in [
        (&["storage", "disks", "0", "partitions"][..], "name", "vda3"),
        (&["storage", "fstab"], "file", "/"),
    ] {
        let Some(Value::Arr(a)) = v.at_mut(at) else {
            panic!("{at:?}")
        };
        a.retain(|x| x.get_str(key) == Some(keep));
        assert_eq!(a.len(), 1, "{at:?}");
    }
    v.compact()
}

/// The same with /boot and the swap space in partitions beside it.
fn beside_an_array(off: u64) -> String {
    let fs = format!(r#"{{"type": "btrfs", "usage": "filesystem", "uuid": "{ROOT}""#);
    let content = format!(
        r#"{fs}, "label": null, "node_size": 16384, "sector_size": 4096, "checksum": "crc32c", "devid": 1, "features": [], "compat_ro_features": []}}"#
    );
    let member = format!(
        r#"{{"type": "linux_raid_member", "usage": "raid", "uuid": "{MD}", "label": "deb13:0", "metadata": "1.2", "level": "raid1", "super_offset_bytes": 4096, "data_offset_bytes": {off}}}"#
    );
    let array = format!(
        r#"{{"name": "md0", "kind": "md", "size_bytes": 14177796096, "slaves": ["vda3"], "partitions": [], "content": {content}, "mounted_at": [],
            "md": {{"level": "raid1", "raid_disks": 1, "metadata_version": "1.2", "uuid": "a1a1a1a1:00004000:80000000:00000001", "name": "deb13:0",
                    "members": [{{"device": "vda3", "slot": "0", "state": "in_sync"}}]}}}}"#
    );
    sample::bios_mbr()
        .replacen(
            &format!(r#""content": {fs}"#),
            &format!(r#""content": {member}, "was": {fs}"#),
            1,
        )
        .replacen(
            r#""md_arrays": []"#,
            &format!(r#""md_arrays": [{array}]"#),
            1,
        )
        .replace(r#""devices": ["vda3"]"#, r#""devices": ["md0"]"#)
        .replace(r#""resolves_to": "vda3""#, r#""resolves_to": "md0""#)
}

/// The sample's /boot, with the features COMPAT and INCOMPAT.
fn boot(compat: u32, incompat: u32) -> Vec<u8> {
    let img = crate::probe::ext::sample::image(compat, incompat, 0, "");
    with_uuid(img, 1024 + 104, "0b0e2c6e-1111-4222-8333-444455556666")
}

/// The same as an ext4 made at TIME (with a journal and extents).
fn boot_made_at(time: u32) -> Vec<u8> {
    let mut img = boot(0x4, 0x40);
    img[1024 + 264..][..4].copy_from_slice(&time.to_le_bytes());
    img
}

/// An XFS as big as vda1, and its log.
fn xfs_and_log() -> [Vec<u8>; 2] {
    use crate::probe::xfs::sample;
    let mut fs = sample::image("");
    fs[8..16].copy_from_slice(&244_224_u64.to_be_bytes());
    [fs, sample::log_record(0xa0)]
}

/// An F2FS as big as vda1, of 8 segments to a zone: its checkpoints are from
/// 16 MiB on.
fn f2fs() -> Vec<u8> {
    let mut fs = crate::probe::f2fs::sample::image("", 0);
    for (at, n) in [(24, 8u32), (36, 244_224), (76, 4096), (80, 5120)] {
        fs[1024 + at..][..4].copy_from_slice(&n.to_le_bytes());
    }
    fs.resize(24 << 20, 0);
    fs
}

/// `load`'s options with --snapshot SNAP (none if empty) and A.
fn opts(snap: &str, a: &[&str]) -> Options {
    let base = [
        "l.json",
        "--map",
        "vda=vdb",
        "--repo",
        "/srv/r",
        "--password-file",
        "/k/pw",
    ];
    let snap = ["--snapshot", snap];
    let snap = if snap[1].is_empty() { &[][..] } else { &snap };
    let v: Vec<String> = [&base[..], snap, a]
        .concat()
        .iter()
        .map(ToString::to_string)
        .collect();
    match parse_args(&v).unwrap() {
        Parsed::Run(o) => o,
        Parsed::Help => unreachable!(),
    }
}

/// The bytes of a disk that C, a dd of zeros, writes.
fn zeroed(c: &super::commands::Cmd) -> std::ops::Range<u64> {
    let n = |k: &str| {
        let x = c.argv.iter().find_map(|x| x.strip_prefix(k))?;
        let (x, by) = x.strip_suffix('M').map_or((x, 1), |x| (x, 1 << 20));
        Some(x.parse::<u64>().unwrap() * by)
    };
    let (bs, seek) = (n("bs=").unwrap(), n("seek=").unwrap_or(0));
    seek * bs..(seek + n("count=").unwrap()) * bs
}

/// What the archiver says when asked which snapshot a word names, or why it
/// doesn't, and what it was asked.
struct Says {
    answer: Result<String, String>,
    asked: Vec<String>,
}

impl Says {
    /// The newest backup, where the archiver says.
    fn latest(&self) -> Option<&'static str> {
        let text = self.answer.as_ref().ok()?;
        [A, B].into_iter().find(|id| text.contains(id))
    }
}

/// rustic-bko, asked but for the stages' own commands (`Rescue::step`), and
/// an LVM that works (plan.rs, `failing_tools`).
struct Archiver(Rc<RefCell<Says>>);

impl Runner for Archiver {
    fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        let says = match (prog, args) {
            ("/usr/sbin/rustic-bko", ["--version"]) => "rustic 0.12.0+backotter.4\n",
            ("lvm", ["version"]) => "  LVM version:     2.03.31(2) (2025-02-27)\n",
            _ => return None,
        };
        Some(says.into())
    }

    fn run_archiver(
        &self,
        path: &str,
        args: &[&str],
        _: &[(String, String)],
        _: bool,
    ) -> Result<String, String> {
        // Whether the backup can be read (inbackup.rs): it can.
        if args.contains(&"ls") {
            return Ok("fstab\n".into());
        }
        let mut says = self.0.borrow_mut();
        says.asked.push(format!("{path} {}", args.join(" ")));
        says.answer.clone()
    }
}

/// `snapshots --json`'s answer for the snapshot ID, as rustic-bko prints it.
fn listing(id: &str) -> String {
    format!(
        r#"[{{"group_key": {{"hostname": "deb13"}}, "snapshots": [{{"time": "2026-12-01T02:00:00Z", "paths": ["/"], "id": "{id}"}}]}}]"#
    )
}

/// A rescue system, and vdb with the sample's table.
struct Rescue {
    t: Tree,
    s: Sys,
    lay: Layout,
    /// The name vdb has now (`replug`).
    name: Cell<&'static str>,
    /// Where the root file system starts on vdb, in bytes.
    root_at: u64,
    /// What it holds: its image, then the files copied to it.
    root: RefCell<Vec<u8>>,
    /// What mke2fs makes on vdb1.
    boot: Vec<u8>,
    /// Its node, once made: the array's or vdb3.
    node: RefCell<Option<String>>,
    /// The command that fails, once: the first with this in it.
    fails: RefCell<Option<&'static str>>,
    says: Rc<RefCell<Says>>,
}

impl Rescue {
    /// / on vda3 itself.
    fn plain(name: &str) -> Self {
        Self::new(name, &sample::bios_mbr(), &PARTS, 0)
    }

    /// / on an array whose data starts OFF bytes into vda3 (`on_an_array`).
    fn array(name: &str, off: u64) -> Self {
        Self::new(name, &on_an_array(off), &PARTS[2..], off)
    }

    fn new(name: &str, layout: &str, parts: &[(u32, u32, u32)], off: u64) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new(name);
        let mut table = vec![0u8; 512];
        table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
        for &(n, start, len) in parts {
            crate::parttable::build::mbr_entry(&mut table, n as usize - 1, 0, 0x83, start, len);
        }
        t.disk("vdb", "253:16", &table, 512)
            .file("/sys/block/vdb/size", "33554432\n");
        for &(n, start, len) in parts {
            let dev = format!("253:{}", 16 + n);
            t.partition(
                "vdb",
                &format!("vdb{n}"),
                &dev,
                n,
                start.into(),
                len.into(),
                &table,
            );
        }
        t.file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        for p in [
            "wipefs",
            "dd",
            "sfdisk",
            "udevadm",
            "mke2fs",
            "tune2fs",
            "mkswap",
            "mkfs.btrfs",
            "btrfs",
            "mkdir",
            "mount",
            "umount",
            "chroot",
            "cp",
            "sh",
            "bash",
            "mdadm",
            "blockdev",
            "grub-install",
            "update-grub",
            "rustic-bko",
        ] {
            t.file(&format!("/usr/sbin/{p}"), "");
        }
        t.bko_holt();
        t.file("/k/pw", "pw");
        for (p, mode) in [("/k/pw", 0o600), ("/k", 0o700)] {
            std::fs::set_permissions(t.p(p), std::fs::Permissions::from_mode(mode)).unwrap();
        }
        // The newest backup is A.
        let says = Rc::new(RefCell::new(Says {
            answer: Ok(listing(A)),
            asked: Vec::new(),
        }));
        Self {
            s: Sys::new(t.root(), Box::new(Archiver(Rc::clone(&says))), true),
            says,
            t,
            lay: Layout::from_json(crate::json::parse(layout).unwrap()).unwrap(),
            name: Cell::new("vdb"),
            root_at: u64::from(PARTS[2].1) * 512 + off,
            root: RefCell::default(),
            boot: boot(0, 0),
            node: RefCell::default(),
            fails: RefCell::default(),
        }
    }

    fn rm(&self, p: &str) {
        let _ = std::fs::remove_file(self.t.p(p));
    }

    /// With a serial for the source's disk, and for vdb.
    fn with_serials(mut self) -> Self {
        self.t.file("/sys/block/vdb/serial", "TARGET-1\n");
        let mut v = self.lay.v.clone();
        let disk = v.at_mut(&["storage", "disks", "0"]).unwrap();
        disk.put("serial", "SOURCE-1");
        self.lay = Layout::from_json(v).unwrap();
        self
    }

    /// With a subvolume of / mounted at /data too: the tree shows it twice,
    /// and the restore stage first checks what options the archiver has.
    fn with_alias(mut self) -> Self {
        let subvolume = r#"{"id": 257, "top_level": 256, "path": "<FS_TREE>/@rootfs/srv"}"#;
        let mount = format!(
            r#"{{"spec": "UUID={ROOT}", "file": "/data", "type": "btrfs", "options": "subvol=@rootfs/srv", "resolves_to": "vda3"}}"#
        );
        let mut v = self.lay.v.clone();
        for (at, new) in [
            (&["storage", "btrfs", "0", "subvolumes"][..], subvolume),
            (&["storage", "fstab"], &mount),
        ] {
            let Some(Value::Arr(a)) = v.at_mut(at) else {
                panic!("{at:?}")
            };
            a.push(crate::json::parse(new).unwrap());
        }
        self.lay = Layout::from_json(v).unwrap();
        self
    }

    /// The disk unplugged, and back as NAME.
    fn replug(&self, name: &'static str) {
        let from = self.name.replace(name);
        let mv = |a: &str, b: &str| std::fs::rename(self.t.p(a), self.t.p(b)).unwrap();
        mv(&format!("/sys/block/{from}"), &format!("/sys/block/{name}"));
        mv(&format!("/dev/{from}"), &format!("/dev/{name}"));
        for (n, _, _) in PARTS {
            let (was, is) = (format!("{from}{n}"), format!("{name}{n}"));
            if self.s.exists(&format!("/dev/{was}")) {
                let sys = |p: &str| format!("/sys/block/{name}/{p}");
                mv(&sys(&was), &sys(&is));
                mv(&format!("/dev/{was}"), &format!("/dev/{is}"));
            }
        }
    }

    /// The root file system's device, where it's open, shows what it holds.
    fn show(&self) {
        if let Some(n) = self.node.borrow().as_ref() {
            self.t.file(n, &*self.root.borrow());
        }
    }

    /// What the command C does here.
    fn step(&self, c: &super::commands::Cmd) -> Result<Vec<String>, String> {
        let w = c.argv.join(" ");
        if self.fails.borrow().is_some_and(|f| w.contains(f)) {
            *self.fails.borrow_mut() = None;
            return Err("it failed".into());
        }
        // Close's, not boot's of what it bound into the tree.
        let unmount = w.contains("umount") && w.ends_with(" /mnt/bko-target")
            || w.contains("then umount --recursive /mnt/bko-target;");
        match c.argv.first().map_or("", String::as_str) {
            // The partition stage: the partitions' own signatures, and what
            // its zeroing covers of the root file system's (btrfs's, at
            // 64 KiB).
            "wipefs" if w.ends_with(" /dev/vdb") => {
                for (n, _, _) in PARTS {
                    if self.s.exists(&format!("/dev/vdb{n}")) {
                        self.t.file(&format!("/dev/vdb{n}"), "");
                    }
                }
            }
            "dd" if w.contains("if=/dev/zero of=/dev/vdb ") => {
                if zeroed(c).contains(&(self.root_at + 0x10000)) {
                    self.root.borrow_mut().clear();
                }
            }
            "mdadm" if w.contains("--create") => {
                let mut sb = crate::probe::md::sample::v1(65536, 4096, "deb13:0", 1, 0, 0);
                let off = self.root_at / 512 - u64::from(PARTS[2].1);
                sb[4096 + 128..][..8].copy_from_slice(&off.to_le_bytes());
                self.t.file("/dev/vdb3", with_uuid(sb, 4096 + 16, MD));
                *self.node.borrow_mut() = Some(c.argv[2].clone());
                self.show();
            }
            _ if w.contains("mdadm --assemble") => self.show(),
            _ if w.contains("mdadm") && w.contains("--stop") => {
                if let Some(n) = self.node.borrow().as_ref() {
                    self.rm(n);
                }
            }
            "mke2fs" => {
                self.t.file("/dev/vdb1", &*self.boot);
            }
            "mkswap" => {
                let img = crate::probe::misc::sample::swap(16, "");
                self.t.file(
                    "/dev/vdb2",
                    with_uuid(img, 1036, "5e5e5e5e-0000-4000-8000-000000000002"),
                );
            }
            "mkfs.xfs" => {
                let [fs, log] = xfs_and_log();
                self.t.file("/dev/vdb1", fs).file("/dev/vdb2", log);
            }
            "mkfs.f2fs" => {
                self.t.file("/dev/vdb1", f2fs());
            }
            "mkfs.btrfs" => {
                *self.node.borrow_mut() = c.argv.last().cloned();
                *self.root.borrow_mut() =
                    with_uuid(crate::probe::btrfs::sample::image("", 0), 0x10020, ROOT);
                self.show();
            }
            "mount" if w.contains("/mnt/bko-target") => {
                let n = self.node.borrow().clone().unwrap_or("/dev/vdb3".into());
                let mut data = String::new();
                let there = self.s.read("/proc/self/mountinfo").unwrap();
                if format!("{w} {there}").contains("/mnt/bko-target/data ") {
                    data = format!(
                        "38 36 0:44 /@rootfs/srv /mnt/bko-target/data rw,relatime - btrfs {n} rw\n"
                    );
                }
                self.t.file("/proc/self/mountinfo", format!("36 35 0:44 / /mnt/bko-target rw,relatime - btrfs {n} rw\n37 36 253:17 / /mnt/bko-target/boot rw,relatime - ext4 /dev/vdb1 rw\n{data}"));
                if !self.files().is_empty() {
                    self.tree();
                }
            }
            _ if unmount => {
                self.t.file("/proc/self/mountinfo", "");
                self.rm("/mnt/bko-target/etc/fstab");
                self.rm("/mnt/bko-target/etc/os-release");
            }
            _ if c.archiver && !w.contains(" restore --help ") => {
                let newest = w.contains(" latest") && self.latest() == Some(B);
                let of = if newest || w.contains(B) { "B" } else { "A" };
                self.root
                    .borrow_mut()
                    .extend(format!("[files of {of}]").as_bytes());
                self.show();
                self.tree();
            }
            _ => {}
        }
        Ok(Vec::new())
    }

    fn latest(&self) -> Option<&'static str> {
        self.says.borrow().latest()
    }

    /// A restored system in the tree.
    fn tree(&self) {
        self.t
            .file("/mnt/bko-target/etc/fstab", "")
            .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
    }

    /// Whose files the root file system holds: "", "A", "B" or "AB".
    fn files(&self) -> String {
        let root = self.root.borrow();
        let of = |x: &&str| {
            let mark = format!("[files of {x}]");
            root.windows(mark.len()).any(|w| w == mark.as_bytes())
        };
        ["A", "B"].iter().filter(|x| of(x)).copied().collect()
    }

    /// `opts`, onto the disk by the name it has now.
    fn opts(&self, snap: &str, a: &[&str]) -> Options {
        let mut o = opts(snap, a);
        o.maps = vec![("vda".into(), self.name.get().into())];
        o
    }

    /// `load` with --snapshot SNAP and A: its exit, its output and standard
    /// error, and the commands it ran.
    fn go(&self, snap: &str, a: &[&str]) -> (u8, String, Vec<String>) {
        let o = self.opts(snap, a);
        let ran = RefCell::new(Vec::new());
        let (code, out, err) = run_with(&self.lay, &o, &self.s, &o.stages(), &|c, _, _| {
            ran.borrow_mut().push(c.argv.join(" "));
            self.step(c)
        });
        (code, out + &err, ran.into_inner())
    }

    fn ok(&self, snap: &str, a: &[&str]) -> Vec<String> {
        let (code, text, ran) = self.go(snap, a);
        assert_eq!(code, EXIT_OK, "{a:?}: {text}");
        ran
    }

    /// Status's text, and its document.
    fn status(&self, snap: &str) -> (String, Value) {
        let o = self.opts(snap, &["--only", "status"]);
        let (code, text, err) = status::run(&self.lay, &o, &self.s);
        assert_eq!(code, EXIT_OK, "{text}{err}");
        let o = self.opts(snap, &["--only", "status", "--json"]);
        (
            text,
            crate::json::parse(&status::json_run(&self.lay, &o, &self.s).1).unwrap(),
        )
    }
}

/// How often RAN made the root file system.
fn made(ran: &[String]) -> usize {
    ran.iter().filter(|w| w.starts_with("mkfs.btrfs ")).count()
}

/// bko-rescue's Start again: `--only partition`, then `--through close`, each
/// a process of its own.  An array whose data starts past what the partition
/// stage zeroes gives A's file system back as it's made again, by its UUID:
/// format still runs, and once.
#[test]
fn start_again_formats_what_an_array_gives_back() {
    for (name, off, json) in [
        ("again-far", FAR, &[][..]),
        ("again-far-json", FAR, &["--json"]),
        ("again-near", 1 << 20, &[]),
    ] {
        let r = Rescue::array(name, off);
        let and = |a: &[&'static str]| [a, json].concat();
        r.ok(A, &and(&CLOSE));
        assert_eq!(r.files(), "A");
        r.ok(B, &and(&PARTITION));
        assert_eq!(r.files() == "A", off == FAR);
        // (The record of B's partition stage does for --erase.)
        assert_eq!(made(&r.ok(B, &and(&CLOSE[2..]))), 1, "{name}");
        assert_eq!(r.files(), "B", "{name}");
        // Run through once more, B's own file system stays.
        assert_eq!(made(&r.ok(B, &CLOSE)), 0, "{name}");
        assert_eq!(r.files(), "B", "{name}");
    }
}

/// The same whichever processes run the stages, and however often format is
/// stopped: status says so, and nothing but a format that ended is enough.
#[test]
fn format_is_due_until_one_has_ended() {
    let r = Rescue::array("again-due", FAR);
    r.ok(A, &CLOSE);
    r.ok(B, &PARTITION);
    r.ok(B, &["--only", "assemble", "--commit"]);
    let due = "format     not done       (the file systems there are from before this session's partition stage)\n";
    let (text, v) = r.status(B);
    assert!(
        text.contains(due) && text.ends_with("next: format\n"),
        "{text}"
    );
    assert_eq!(v.get_str("next"), Some("format"));
    assert_eq!(
        v.at(&["resume"]).unwrap().compact(),
        r#"{"go_on":true,"why":[],"stages":["format","mount","restore","boot","close"]}"#
    );
    // Another backup's layout, with a dump time of its own, says the same.
    let mut other = r.lay.v.clone();
    other.put("generated", "2026-12-02T02:00:00Z");
    let o = opts(B, &["--only", "status"]);
    let text = status::run(&Layout::from_json(other).unwrap(), &o, &r.s).1;
    assert!(text.contains(due), "{text}");
    *r.fails.borrow_mut() = Some("mkfs.btrfs ");
    let (code, text, _) = r.go(B, &["--through", "close", "--commit"]);
    assert_eq!((code, r.files().as_str()), (EXIT_FAILED, "A"), "{text}");
    assert_eq!(made(&r.ok(B, &["--through", "format", "--commit"])), 1);
    let (text, _) = r.status(B);
    assert!(text.contains("\nformat     done"), "{text}");
    assert_eq!(made(&r.ok(B, &["--through", "close", "--commit"])), 0);
    assert_eq!(r.files(), "B");
}

/// Nor is what an array gives back mounted: it would count as made then.  Nor
/// does it for being mounted by hand as close ends.
#[test]
fn what_is_older_than_the_partition_stage_is_not_mounted() {
    let r = Rescue::array("again-older", FAR);
    r.ok(A, &CLOSE);
    r.ok(B, &PARTITION);
    for json in [&[][..], &["--json"]] {
        let only = |s: &'static str| [&["--only", s, "--commit"], json].concat();
        r.ok(B, &only("assemble"));
        let (code, text, ran) = r.go(B, &only("mount"));
        assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
        assert!(text.ends_with("bko-holt load: what is on /dev/md/0 is older than this session's partition stage: format makes it anew\nbko-holt load: nothing was mounted; run --only format\n"), "{text}");
        let by_hand = ["mount", "/dev/md/0", "/mnt/bko-target"];
        r.step(&super::commands::Cmd::new(&by_hand)).unwrap();
        r.ok(B, &only("close"));
    }
    for s in ["assemble", "format", "mount"] {
        r.ok(B, &["--only", s, "--commit"]);
    }
    assert_eq!(r.files(), "");
}

/// Older too is what shows only in the new partitions, as on systems whose
/// partition stage wipes none of them: format is due, though by their UUIDs
/// the file systems are this backup's.
#[test]
fn what_shows_in_the_new_partitions_is_older() {
    let r = Rescue::plain("again-shows");
    let o = opts(A, &PARTITION);
    let old = [&["mke2fs"][..], &["mkswap"], &["mkfs.btrfs", "/dev/vdb3"]];
    let (code, _, err) = run_with(&r.lay, &o, &r.s, &o.stages(), &|c, _, _| {
        r.step(c)?;
        for w in old {
            r.step(&super::commands::Cmd::new(w))?;
        }
        Ok(Vec::new())
    });
    assert_eq!(code, EXIT_OK, "{err}");
    let (code, text, ran) = r.go(A, &["--only", "mount", "--commit"]);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    // Nor does format's refusal name mount, where one of them was made since.
    let was = std::fs::read(r.t.p("/dev/vdb1")).unwrap();
    let mut by_hand = was.clone();
    by_hand[2048] = 1;
    r.t.file("/dev/vdb1", by_hand);
    let format = ["--through", "format", "--commit"];
    let (code, text, ran) = r.go(A, &format);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    assert!(text.contains("format would make /dev/vdb1 (ext2) anew, and as far as load can tell a restore may be in it; what is on /dev/vdb3 is older than this session's partition stage, so there is no going on with it; to start again, run --only partition with --erase /dev/vdb, which wipes it first"), "{text}");
    r.t.file("/dev/vdb1", was);
    assert_eq!(made(&r.ok(A, &format)), 1);
}

/// A partition stage that is killed leaves word first that what is there is
/// older: an earlier session's restore isn't mounted, to be copied over.
#[test]
fn a_killed_partition_stage_has_said_what_is_older() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    let r = Rescue::plain("again-killed");
    r.ok(A, &CLOSE);
    std::fs::remove_dir_all(r.t.p(super::RUN_DIR)).unwrap();
    let o = opts(B, &PARTITION);
    let run = || run_with(&r.lay, &o, &r.s, &o.stages(), &|_, _, _| panic!("killed"));
    assert!(catch_unwind(AssertUnwindSafe(run)).is_err());
    let (code, text, ran) = r.go(B, &["--only", "mount", "--commit"]);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    assert!(text.contains("what is on /dev/vdb1 is older than this session's partition stage: format makes it anew"), "{text}");
}

/// Haiku sees the new partitions only after a restart: what is in them then
/// is older while they begin as the restart mark says, and it's formatted.
/// Once something was written there it isn't, without --erase, nor once format
/// has begun, though what it made may begin the same.
#[test]
fn after_haikus_restart_format_is_due() {
    const BOOT: u64 = 2048 * 512;
    let through = ["--through", "close", "--commit"];
    for written in [false, true] {
        let r = Rescue::plain(&format!("again-haiku-{written}"));
        let raw = |at: u64, bytes: &[u8]| {
            use std::os::unix::fs::FileExt;
            let p = r.t.p("/dev/disk/vdb/raw");
            let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
            f.set_len(33_554_432 * 512).unwrap();
            f.write_all_at(bytes, at).unwrap();
        };
        r.ok(B, &PARTITION);
        // An older file system, where one of the new partitions starts now.
        let old = crate::probe::ext::sample::image(0, 0, 0, "old");
        r.t.file("/dev/vdb1", &old).file("/dev/disk/vdb/raw", "");
        raw(BOOT, &old);
        let o = opts(B, &through);
        let m = super::target::prepare(&r.lay, &o, &r.s).mapping;
        let record = r.s.read(&super::target::table_record("vdb")).unwrap();
        let heads = super::target::partition_heads(&record, "vdb", 512, &r.s).unwrap();
        let boot = crate::sys::BootId::parse(&"a".repeat(32)).unwrap();
        let mark = status::restart_mark_text(&r.lay, &m, &boot, None, &[("vdb".into(), heads)]);
        r.t.file(&status::restart_marker(), mark);
        if written {
            raw(BOOT + 4096, b"a restore's");
        }
        let (code, out, err) = run_with(&r.lay, &o, &r.s, &o.stages(), &|c, _, _| {
            let done = r.step(c);
            raw(BOOT, &std::fs::read(r.t.p("/dev/vdb1")).unwrap());
            done
        });
        let text = out + &err;
        if written {
            assert_eq!(
                (code, r.files().as_str()),
                (EXIT_PLAN_PROBLEMS, ""),
                "{text}"
            );
            assert!(text.contains("vda -> /dev/vdb: format would make /dev/vdb1 (ext2) anew, and as far as load can tell a restore may be in it"), "{text}");
            continue;
        }
        assert_eq!((code, r.files().as_str()), (EXIT_OK, "B"), "{text}");
        raw(BOOT, &old);
        assert!(r.status(B).0.contains("\nformat     not done"));
        r.t.file(&status::format_began_marker(), "");
        assert_eq!(made(&r.ok(B, &through)), 0);
        assert_eq!(r.files(), "B");
    }
}

/// Closed before format ended, the array holds A's file system: Go on, which
/// would open it and make nothing, isn't offered (bko-rescue's runs).
#[test]
fn no_going_on_by_opening_what_format_never_made() {
    let r = Rescue::array("again-due-closed", FAR);
    let ok = |snap: &str, a: &[&'static str]| r.ok(snap, &[a, &["--json"]].concat());
    let resume = |snap: &str| r.status(snap).1.at(&["resume"]).unwrap().compact();
    ok(A, &CLOSE);
    ok(B, &PARTITION);
    ok(B, &["--through", "assemble", "--commit"]);
    ok(B, &["--only", "close", "--commit"]);
    assert_eq!(
        resume(B),
        r#"{"go_on":false,"why":["no format stage has ended since this session's partition stage, and Go on opens what's there without making anything; start again"],"stages":[]}"#
    );
    // After a format stage that ended it is offered, as before.
    ok(B, &PARTITION);
    ok(B, &["--through", "format", "--commit"]);
    ok(B, &["--only", "close", "--commit"]);
    assert_eq!(
        resume(B),
        r#"{"go_on":true,"why":[],"stages":["open","mount","restore","boot","close"]}"#
    );
}

/// Where another disk has its serial, the mark may be that one's: Go on is
/// offered as after a reboot, and mount goes by the contents.
#[test]
fn a_twins_mark_does_not_say_that_format_is_due() {
    let r = Rescue::array("again-due-twin", FAR).with_serials();
    r.t.disk("vdd", "253:48", &[], 512)
        .file("/sys/block/vdd/size", "33554432\n")
        .file("/sys/block/vdd/serial", "TARGET-1\n");
    r.ok(A, &CLOSE);
    r.ok(B, &PARTITION);
    for s in ["assemble", "close"] {
        r.ok(B, &["--only", s, "--commit"]);
    }
    let resume = r.status(B).1.at(&["resume"]).unwrap().compact();
    assert!(resume.contains(r#""go_on":true"#), "{resume}");
    r.ok(B, &["--only", "open", "--commit"]);
    let (code, text, ran) = r.go(B, &["--only", "mount", "--commit"]);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
}

/// A disk that came loose and is back under another name is the same disk, by
/// its size, serial and WWID: format is due on it still.  Another disk of its
/// size has no mark.
#[test]
fn a_disk_back_under_another_name_keeps_its_mark() {
    let r = Rescue::array("again-replug", FAR).with_serials();
    r.ok(A, &CLOSE);
    r.ok(B, &PARTITION);
    r.ok(B, &["--through", "assemble", "--commit"]);
    r.ok(B, &["--only", "close", "--commit"]);
    r.replug("vdc");
    let resume = || r.status(B).1.at(&["resume"]).unwrap().compact();
    assert_eq!(
        resume(),
        r#"{"go_on":false,"why":["no format stage has ended since this session's partition stage, and Go on opens what's there without making anything; start again"],"stages":[]}"#
    );
    r.t.file("/sys/block/vdc/serial", "TARGET-2\n");
    assert!(resume().contains(r#""go_on":true"#), "{}", resume());
}

/// Nor does its mark stay under the name it had, for when it has that again:
/// format is due no more once load has made the file system under the other
/// name, or it was made by hand and load mounted it.
#[test]
fn a_disk_has_no_mark_under_the_name_it_had() {
    for by_load in [true, false] {
        let r = Rescue::array(&format!("again-replug-twice-{by_load}"), FAR).with_serials();
        r.ok(B, &PARTITION);
        for s in ["assemble", "close"] {
            r.ok(B, &["--only", s, "--commit"]);
        }
        r.replug("vdc");
        r.ok(B, &["--only", "open", "--commit"]);
        if by_load {
            r.ok(B, &["--only", "format", "--commit"]);
        } else {
            let mkfs = super::commands::Cmd::new(&["mkfs.btrfs", "/dev/md/0"]);
            r.step(&mkfs).unwrap();
            r.ok(B, &["--only", "mount", "--commit"]);
        }
        r.ok(B, &["--only", "close", "--commit"]);
        r.replug("vdb");
        let resume = r.status(B).1.at(&["resume"]).unwrap().compact();
        assert!(resume.contains(r#""go_on":true"#), "{by_load}: {resume}");
        let marks =
            r.s.list(&format!("{}/{}", super::RUN_DIR, super::anew::LEFT));
        assert_eq!(marks.len(), 1, "{by_load}: {marks:?}");
    }
}

/// Whose copy a disk holds is still known once another disk was partitioned,
/// or restored to, in the session: B isn't taken as done there, nor copied
/// over A.  A goes on, and B once the disk is erased.
#[test]
fn another_disk_leaves_whose_copy_is_there() {
    for (kind, far) in [("plain", false), ("far", true)] {
        for restored in [false, true] {
            let name = format!("again-second-{kind}{restored}");
            let r = if far {
                Rescue::array(&name, FAR)
            } else {
                Rescue::plain(&name)
            };
            r.ok(A, &CLOSE);
            let marks = [
                status::restore_started_marker(),
                status::restore_done_marker(),
            ];
            let were = marks.clone().map(|m| r.s.read(&m).unwrap());
            r.t.disk("vdc", "253:32", &[0; 512], 512)
                .file("/sys/block/vdc/size", "33554432\n");
            let mut o = opts(
                B,
                &["--erase", "/dev/vdc", "--only", "partition", "--commit"],
            );
            o.maps = vec![("vda".into(), "vdc".into())];
            let _ = run_with(&r.lay, &o, &r.s, &o.stages(), &|_, _, _| Ok(Vec::new()));
            assert!(!marks.iter().any(|m| r.s.exists(m)));
            if restored {
                for (m, was) in marks.iter().zip(were) {
                    r.t.file(m, was.replace("target vda vdb", "target vda vdc"));
                }
            }
            for a in [&CLOSE[..], &CLOSE[2..]] {
                let (code, text, ran) = r.go(B, a);
                assert_eq!(code, EXIT_PLAN_PROBLEMS, "{name} {a:?}: {text}");
                assert!(
                    text.contains("began on it is of snapshot 3a91f0c2, not b70d52e4"),
                    "{name}: {text}"
                );
                assert!(!copied(&ran), "{name}: {ran:?}");
            }
            let v = r.status(B).1;
            assert_eq!(
                v.at(&["marks", "snapshot"]).and_then(Value::as_str),
                Some(A),
                "{name}"
            );
            assert_eq!(
                v.at(&["resume", "go_on"]).and_then(Value::as_bool),
                Some(false),
                "{name}"
            );
            r.ok(A, &CLOSE[2..]);
            assert_eq!(r.files(), "A", "{name}");
            r.ok(B, &PARTITION);
            r.ok(B, &CLOSE);
            assert_eq!(r.files(), "B", "{name}");
        }
    }
}

/// B over a closed array that holds A's copy: nothing in the plan tells, as
/// format is to run, and it reads done once the array is made again.
/// Refused where the restore stage would begin; A's stays.  The ways on.
#[test]
fn another_backup_is_not_copied_over_what_an_array_gives_back() {
    for (i, stage) in ["restore", "close"].into_iter().enumerate() {
        for erase in [&ERASE[..], &[]] {
            let r = Rescue::array(&format!("again-closed-{i}{}", erase.len()), FAR);
            r.ok(A, &CLOSE);
            let through = [erase, &["--through", stage, "--commit"]].concat();
            let (code, text, ran) = r.go(B, &through);
            assert_eq!(
                (code, r.files().as_str()),
                (EXIT_PLAN_PROBLEMS, "A"),
                "{text}"
            );
            assert!(
                text.contains("the copy this session's restore began on it is of snapshot 3a91f0c2, not b70d52e4"),
                "{text}"
            );
            assert!(
                text.ends_with("nothing was copied; run --only close before --only partition\n"),
                "{text}"
            );
            assert!(!ran.iter().any(|w| w.starts_with("rustic-bko")), "{ran:?}");
            // A's own goes on, and B's once the disks are erased.
            r.ok(A, &through);
            assert!(!r.files().contains('B'));
            r.ok(B, &["--only", "close", "--commit"]);
            r.ok(B, &PARTITION);
            r.ok(B, &CLOSE);
            assert_eq!(r.files(), "B");
        }
    }
}

/// A restore that finished isn't formatted without --erase or a partition
/// stage of the run's own, whatever its file systems look like by then: made
/// by hand between the stages, or given another UUID since.
#[test]
fn a_finished_restore_is_not_formatted() {
    let only = |s: &'static str| ["--only", s, "--commit"];
    let mount = ["--through", "mount", "--commit"];
    let r = Rescue::plain("again-own-mkfs");
    r.ok(A, &PARTITION);
    for c in [
        ["mke2fs", "/dev/vdb1"],
        ["mkswap", "/dev/vdb2"],
        ["mkfs.btrfs", "/dev/vdb3"],
    ] {
        r.step(&super::commands::Cmd::new(&c)).unwrap();
    }
    for s in ["mount", "restore", "boot", "close"] {
        r.ok(A, &only(s));
    }
    assert_eq!(made(&r.ok(A, &mount)), 0);
    assert_eq!(r.files(), "A");

    let refused = |r: &Rescue, a: &[&str]| -> Vec<String> {
        let (code, text, ran) = r.go(A, a);
        assert_eq!(
            (code, r.files().as_str()),
            (EXIT_PLAN_PROBLEMS, "A"),
            "{a:?}: {text}"
        );
        assert!(
            text.contains("vda -> /dev/vdb: format would make /dev/"),
            "{a:?}: {text}"
        );
        assert_eq!(made(&ran), 0, "{a:?}: {ran:?}");
        ran
    };
    let another_uuid = |r: &Rescue| {
        let img = r.root.take();
        *r.root.borrow_mut() = with_uuid(img, 0x10020, MD);
    };
    let r = Rescue::plain("again-finished");
    r.ok(A, &CLOSE);
    another_uuid(&r);
    r.show();
    for a in [&mount[..], &CLOSE[2..], &only("format")] {
        assert_eq!(refused(&r, a), Vec::<String>::new());
    }
    let said = |a: &[&str]| -> Vec<String> {
        let p = super::plan::check(&r.lay, &opts(A, a), &r.s).problems;
        p.iter().map(|x| format!("{:?} {x}", x.code)).collect()
    };
    let problem = said(&[]);
    assert_eq!(
        problem,
        [
            "RemakeAfterRestore vda -> /dev/vdb: format would make /dev/vdb1 (ext2) anew, and as far as load can tell a restore may be in it; to go on with it, run --only mount and the stages after it; to start again, run --only partition with --erase /dev/vdb, which wipes it first"
        ]
    );
    // Under --json too, where a restore onto another disk has begun since.
    let started = status::restore_started_marker();
    let mark = std::fs::read(r.t.p(&started)).unwrap();
    r.t.file(&started, "layout other -\ntarget sda vdc\n");
    assert_eq!(said(&["--json"]), problem);
    r.t.file(&started, mark);
    // Named, or partitioned anew, it's formatted as ever, and again.
    r.ok(A, &[&ERASE[..], &only("format")].concat());
    assert_eq!(r.files(), "");
    assert_eq!(made(&r.ok(A, &only("format"))), 1);
    r.ok(A, &CLOSE);
    another_uuid(&r);
    r.show();
    let (code, text, ran) = r.go(A, &only("partition"));
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    r.ok(A, &PARTITION);
    assert_eq!(made(&r.ok(A, &CLOSE[2..])), 1);
    assert_eq!(r.files(), "A");

    // Closed, an array doesn't show it before it's made again.
    let r = Rescue::array("again-finished-far", FAR);
    r.ok(A, &CLOSE);
    another_uuid(&r);
    let ran = refused(&r, &mount);
    assert!(ran.iter().any(|w| w.starts_with("mdadm --create ")));
    r.ok(A, &only("close"));
    assert_eq!(made(&r.ok(A, &CLOSE)), 1);
    assert_eq!(r.files(), "A");
}

/// Closed, an array made by hand as the source's is made again and holds what
/// it held.  With its data elsewhere, or of another level, it wouldn't.
#[test]
fn an_array_made_by_hand_otherwise_is_not_made_anew() {
    for (name, off, level) in [
        ("same", FAR, 1),
        ("elsewhere", 2 << 20, 1),
        ("striped", FAR, 0),
    ] {
        let r = Rescue::array(&format!("again-array-{name}"), FAR);
        r.ok(A, &PARTITION);
        let by_hand = |c: &[&str]| r.step(&super::commands::Cmd::new(c)).unwrap();
        by_hand(&["mdadm", "--create", "/dev/md/0", "/dev/vdb3"]);
        let mut member = std::fs::read(r.t.p("/dev/vdb3")).unwrap();
        member[4096 + 128..][..8].copy_from_slice(&u64::to_le_bytes(off / 512));
        member[4096 + 72..][..4].copy_from_slice(&i32::to_le_bytes(level));
        r.t.file("/dev/vdb3", member);
        by_hand(&["mkfs.btrfs", "/dev/md/0"]);
        for s in ["mount", "restore", "boot", "close"] {
            r.ok(A, &["--only", s, "--commit"]);
        }
        let (code, text, ran) = r.go(A, &["--through", "mount", "--commit"]);
        assert_eq!((r.files().as_str(), made(&ran)), ("A", 0), "{text}");
        if name == "same" {
            assert_eq!(code, EXIT_OK, "{text}");
            assert!(ran.iter().any(|w| w.starts_with("mdadm --create ")));
        } else {
            assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
            assert!(text.contains("vda -> /dev/vdb: assemble would make /dev/vdb3 (linux_raid_member) anew, and as far as load can tell a restore may be in it; to go on with it, run --only open, then --only mount and the stages after it; to start again, run --only partition with --erase /dev/vdb, which wipes it first"), "{text}");
        }
    }
}

/// The file system that an array gives back to an assemble with --erase that
/// then stopped isn't load's own: the restore that finished is in it.
#[test]
fn what_an_array_gave_back_as_assemble_stopped_is_not_made_anew() {
    let r = Rescue::array("again-given-back", FAR);
    r.ok(A, &CLOSE);
    let assemble = [&ERASE[..], &["--only", "assemble", "--commit"]].concat();
    let o = opts(A, &assemble);
    let (code, _, err) = run_with(&r.lay, &o, &r.s, &o.stages(), &|c, _, _| {
        r.step(c)?;
        Err("it stopped, the array there".into())
    });
    assert_eq!(code, EXIT_FAILED, "{err}");
    let (code, text, ran) = r.go(A, &["--only", "format", "--commit"]);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    assert_eq!(r.files(), "A");
}

/// What is put by hand into a partition that the backup doesn't restore isn't
/// wiped without --erase either.  What the partition stage left there is.
#[test]
fn a_partition_filled_by_hand_is_not_wiped() {
    let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
    let content = ["storage", "disks", "0", "partitions", "1", "content"];
    *v.at_mut(&content).unwrap() = Obj::new()
        .set("type", "ntfs")
        .set("usage", "filesystem")
        .set("uuid", "1A2B3C4D5E6F7081")
        .build();
    let Some(Value::Arr(fstab)) = v.at_mut(&["storage", "fstab"]) else {
        panic!()
    };
    fstab.retain(|x| x.get_str("type") != Some("swap"));
    let r = Rescue::new("again-ntfs", &v.compact(), &PARTS, 0);
    let ntfs = |of: u8| {
        let mut n = vec![of; 4096];
        n[3..11].copy_from_slice(b"NTFS    ");
        n[11..13].copy_from_slice(&512u16.to_le_bytes());
        n[13] = 8;
        n[510..512].copy_from_slice(&[0x55, 0xaa]);
        r.t.file("/dev/vdb2", n);
    };
    let again = ["--only", "partition", "--commit"];
    r.ok(A, &PARTITION);
    r.ok(A, &again);
    ntfs(1);
    let (code, text, ran) = r.go(A, &again);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    assert!(text.contains("vda -> /dev/vdb: as far as load can tell, a restore may be in /dev/vdb2 (ntfs); give --erase /dev/vdb to wipe it"), "{text}");
    // It keeps no other stage from its work, nor is it gone by that.
    r.ok(A, &["--through", "format", "--commit"]);
    assert_eq!(r.go(A, &again).0, EXIT_PLAN_PROBLEMS);
    r.ok(A, &PARTITION);
    // One that the partition stage left there, as on systems whose stage
    // wipes none, is no obstacle, before format and after it.
    ntfs(2);
    crate::load::anew::all_older(&r.lay, &opts(A, &again), &r.s);
    r.ok(A, &["--only", "format", "--commit"]);
    r.ok(A, &again);
}

/// Nor is a partition that the backup doesn't have, added by hand.
#[test]
fn a_partition_added_by_hand_is_not_wiped() {
    let r = Rescue::plain("again-added");
    r.ok(A, &PARTITION);
    let mut table = std::fs::read(r.t.p("/dev/vdb")).unwrap();
    let (start, len) = (PARTS[2].1 + PARTS[2].2, 4096);
    crate::parttable::build::mbr_entry(&mut table, 3, 0, 0x83, start, len);
    let (of, at) = ("253:20", (start.into(), len.into()));
    r.t.file("/dev/vdb", &table);
    r.t.partition("vdb", "vdb4", of, 4, at.0, at.1, &table);
    let again = ["--only", "partition", "--commit"];
    let by_hand = crate::probe::ext::sample::image(0, 0, 0, "by-hand");
    r.t.file("/dev/vdb4", &by_hand);
    r.ok(A, &["--through", "format", "--commit"]);
    let (code, text, ran) = r.go(A, &again);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    assert!(text.contains("vda -> /dev/vdb: as far as load can tell, a restore may be in /dev/vdb4 (ext2); give --erase /dev/vdb to wipe it"), "{text}");
    assert_eq!(std::fs::read(r.t.p("/dev/vdb4")).unwrap(), by_hand);
    // An empty one is no obstacle.
    r.t.file("/dev/vdb4", vec![0u8; 4096]);
    r.ok(A, &again);
}

/// Nor is a file system that format made and that was filled by hand, where
/// using it shows only past its first 8 MiB, as in an F2FS of big zones.
#[test]
fn an_f2fs_filled_by_hand_is_not_made_anew() {
    let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
    let content = ["storage", "disks", "0", "partitions", "0", "content"];
    let fs = crate::probe::probe_all(&crate::bytes::MemSource(f2fs()));
    *v.at_mut(&content).unwrap() = fs[0].to_json();
    let Some(Value::Arr(fstab)) = v.at_mut(&["storage", "fstab"]) else {
        panic!()
    };
    fstab.retain(|x| x.get_str("type") == Some("btrfs"));
    let r = Rescue::new("again-f2fs", &v.compact(), &PARTS, 0);
    r.t.file("/usr/sbin/mkfs.f2fs", "");
    let format = ["--only", "format", "--commit"];
    r.ok(A, &PARTITION);
    for _ in 0..2 {
        let ran = r.ok(A, &format);
        assert!(
            ran.iter()
                .any(|w| w.starts_with("mkfs.f2fs ") && w.contains(" -s 8 ")),
            "{ran:?}"
        );
    }
    // The second checkpoint is the first that is written.
    let mut used = f2fs();
    used[18 << 20] = 1;
    r.t.file("/dev/vdb1", used);
    let (code, text, ran) = r.go(A, &format);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    assert!(
        text.contains("format would make /dev/vdb1 (f2fs) anew"),
        "{text}"
    );
    let (code, text, ran) = r.go(A, &["--only", "partition", "--commit"]);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    assert!(
        text.contains("a restore may be in /dev/vdb1 (f2fs)"),
        "{text}"
    );
}

/// Nor is one of the backup's file systems made by hand on the whole disk,
/// which by its UUID is this backup's.
#[test]
fn a_disk_without_partitions_filled_by_hand_is_not_wiped() {
    let r = Rescue::plain("again-whole").with_serials();
    r.ok(A, &PARTITION);
    for (n, _, _) in PARTS {
        r.rm(&format!("/dev/vdb{n}"));
        std::fs::remove_dir_all(r.t.p(&format!("/sys/block/vdb/vdb{n}"))).unwrap();
    }
    let img = crate::probe::btrfs::sample::image("", 0);
    r.t.file("/dev/vdb", with_uuid(img, 0x10020, ROOT));
    let again = ["--only", "partition", "--commit"];
    let (code, text, ran) = r.go(A, &again);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    assert!(text.contains("vda -> /dev/vdb: as far as load can tell, a restore may be in /dev/vdb (btrfs); give --erase /dev/vdb to wipe it"), "{text}");
}

/// What format makes in a partition besides the file systems, an XFS's log, is
/// load's own: the partition stage may wipe it.
#[test]
fn a_log_that_format_made_is_wiped() {
    use crate::bytes::MemSource;
    use crate::probe::probe_all;
    let mut v = crate::json::parse(&sample::bios_mbr()).unwrap();
    for (n, img) in ["0", "1"].into_iter().zip(xfs_and_log()) {
        let content = ["storage", "disks", "0", "partitions", n, "content"];
        *v.at_mut(&content).unwrap() = probe_all(&MemSource(img))[0].to_json();
    }
    let id = "a0a1a2a3-a4a5-a6a7-a8a9-aaabacadaeaf";
    let logs = Obj::new()
        .set("filesystem_uuid", id)
        .set("log_device", "vda2");
    *v.at_mut(&["storage", "xfs_external_logs"]).unwrap() = Value::Arr(vec![logs.build()]);
    let Some(Value::Arr(fstab)) = v.at_mut(&["storage", "fstab"]) else {
        panic!()
    };
    fstab.retain(|x| x.get_str("type") == Some("btrfs"));
    let r = Rescue::new("again-xfs-log", &v.compact(), &PARTS, 0);
    r.t.file("/usr/sbin/mkfs.xfs", "");
    r.ok(A, &PARTITION);
    let ran = r.ok(A, &["--only", "format", "--commit"]);
    assert!(
        ran.iter()
            .any(|w| w.starts_with("mkfs.xfs ") && w.contains("logdev=/dev/vdb2")),
        "{ran:?}"
    );
    r.ok(A, &["--only", "partition", "--commit"]);
}

/// Files that this session's load didn't copy may be another backup's, copied
/// by hand: nothing is copied over them, and the plan says so.  What mkfs and
/// mount leave is none.
#[test]
fn nothing_is_copied_over_files_put_there_by_hand() {
    for json in [&[][..], &["--json"]] {
        let r = Rescue::plain(&format!("again-by-hand{}", json.len()));
        let mount = ["--through", "mount", "--commit"];
        r.ok(A, &[&ERASE[..], &mount, json].concat());
        r.t.dir("/mnt/bko-target/boot/lost+found")
            .file("/mnt/bko-target/.nilfs", "x")
            .file("/mnt/bko-target/boot/etc/hostname", "deb13\n");
        let restore = [&["--only", "restore", "--commit"], json].concat();
        let (code, text, ran) = r.go(B, &restore);
        assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
        assert!(text.ends_with("bko-holt load: vda -> /dev/vdb: /mnt/bko-target/boot/etc/hostname is there, and this session's load didn't copy it; a copy deletes nothing, so files of two backups might be there; if the backup was copied by hand, go on with --only boot, then --only close; to start again, run --only partition with --erase /dev/vdb, which wipes it first\nbko-holt load: nothing was written; `bko-holt load LAYOUT ...` without a stage shows the whole plan\n"), "{text}");
        r.rm("/mnt/bko-target/boot/etc/hostname");
        r.ok(B, &restore);
        // Its own files are there now, and it's copied again over them.
        r.ok(B, &restore);
        assert_eq!(r.files(), "B");
    }
}

/// File systems made anew hold nothing of A's copy, so B's is no other one's
/// there (text mode's `--only format` over a finished restore, its disk named
/// with --erase).  After a format that stopped part way it still is.
#[test]
fn a_format_that_ended_leaves_no_copy() {
    let only = |s: &'static str| ["--erase", "/dev/vdb", "--only", s, "--commit"];
    let r = Rescue::plain("again-formatted");
    r.ok(A, &CLOSE);
    *r.fails.borrow_mut() = Some("mkfs.btrfs ");
    let (code, text, _) = r.go(B, &only("format"));
    assert_eq!((code, r.files().as_str()), (EXIT_FAILED, "A"), "{text}");
    let (code, text, _) = r.go(B, &only("restore"));
    assert_eq!(
        (code, r.files().as_str()),
        (EXIT_PLAN_PROBLEMS, "A"),
        "{text}"
    );
    for s in ["format", "mount", "restore"] {
        r.ok(B, &only(s));
    }
    assert_eq!(r.files(), "B");
}

/// What the archiver is asked: which snapshot `latest` is.
const ASKED: &str = "/usr/sbin/rustic-bko -P /run/bko-holt/archiver-profile.toml --repository /srv/r --password-file /k/pw --no-progress snapshots --json latest";

/// Whether RAN copied anything.
fn copied(ran: &[String]) -> bool {
    ran.iter().any(|w| w.starts_with("rustic-bko"))
}

/// A copy that wrote nothing (a mistyped ID, which the archiver refused) is
/// no snapshot's, and the right one goes on, where the archiver's options were
/// checked before it too.  One that failed part way is, and stays so after
/// another run that wrote nothing.
#[test]
fn a_copy_that_wrote_nothing_is_no_snapshots() {
    let marks = |r: &Rescue| {
        let v = r.status(A).1.at(&["marks"]).unwrap().clone();
        assert_eq!(v.get_bool("restore_started"), Some(true));
        v.get_str("snapshot").map(str::to_string)
    };
    for (i, wrong) in ["3a91f0d2", "newest", B].into_iter().enumerate() {
        for (json, checks) in [
            (&[][..], false),
            (&["--json"], false),
            (&[], true),
            (&["--json"], true),
        ] {
            let name = format!("again-typo-{i}{}{checks}", json.len());
            let mut r = Rescue::plain(&name);
            if checks {
                r = r.with_alias();
            }
            *r.fails.borrow_mut() = Some(" --repository /srv/r");
            let close = [&CLOSE[..], json].concat();
            let (code, text, ran) = r.go(wrong, &close);
            assert_eq!(code, EXIT_FAILED, "{text}");
            let checked = ran.iter().any(|w| w.contains(" restore --help "));
            assert_eq!(checked, checks, "{ran:?}");
            assert_eq!(marks(&r), None, "{wrong} {json:?} {checks}");
            // Nor by the disk's own mark, all that a run onto another disk
            // leaves.
            let started = status::restore_started_marker();
            let was = r.s.read(&started).unwrap();
            r.rm(&started);
            let v = r.status(A).1;
            assert!(v.at(&["marks", "snapshot"]).unwrap().is_null());
            r.t.file(&started, was);
            r.ok(A, &close);
            assert_eq!(r.files(), "A");
        }
    }
    let part_way = |r: &Rescue, snap: &str| {
        let o = opts(snap, &CLOSE);
        let (code, _, _) = run_with(&r.lay, &o, &r.s, &o.stages(), &|c, _, _| {
            let done = r.step(c);
            if c.archiver {
                Err("no space left".into())
            } else {
                done
            }
        });
        assert_eq!(code, EXIT_FAILED);
    };
    let r = Rescue::plain("again-part-way");
    part_way(&r, B);
    assert_eq!(marks(&r).as_deref(), Some(B));
    let (code, text, _) = r.go(A, &CLOSE);
    assert_eq!(
        (code, r.files().as_str()),
        (EXIT_PLAN_PROBLEMS, "B"),
        "{text}"
    );
    let r = Rescue::plain("again-part-way-latest");
    r.says.borrow_mut().answer = Err("no answer".into());
    part_way(&r, "");
    *r.fails.borrow_mut() = Some("rustic-bko");
    assert_eq!(r.go("3a91f0d2", &CLOSE).0, EXIT_FAILED);
    assert_eq!(marks(&r).as_deref(), Some("latest"));
}

/// `latest` is the backup it was when its copy began: another's ID after it is
/// refused, as two IDs are, on an array that gives the first one's files back
/// too, and its own ID goes on.  The same the other way round.
#[test]
fn latest_is_the_backup_it_was_as_the_copy_began() {
    let through = ["--through", "close", "--commit"];
    for (kind, far) in [("plain", false), ("far", true)] {
        let new = |name: &str| {
            let name = format!("again-latest-{kind}-{name}");
            if far {
                Rescue::array(&name, FAR)
            } else {
                Rescue::plain(&name)
            }
        };
        let refused = |r: &Rescue, snap: &str, not: &str| {
            let (code, text, ran) = r.go(snap, &through);
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{kind}: {text}");
            assert!(
                text.contains(&format!("began on it is of snapshot {not}, and a copy")),
                "{kind}: {text}"
            );
            assert!(!copied(&ran), "{kind}: {ran:?}");
        };
        // `latest`, which was A; then B's ID, and A's.
        let r = new("then-b");
        r.ok("", &CLOSE);
        refused(&r, B, "3a91f0c2, not b70d52e4");
        assert_eq!(r.files(), "A", "{kind}");
        r.ok(A, &through);
        assert_eq!(r.files(), "A", "{kind}");
        assert_eq!(
            r.status(A).1.str_at(&["marks", "snapshot"]),
            Some(A),
            "{kind}"
        );
        // Asked once, and never for a run that gives an ID.
        assert_eq!(r.says.borrow().asked, [ASKED], "{kind}");
        // B's ID, and then `latest`, which is A; and once it's B.
        let r = new("b-first");
        r.ok(B, &CLOSE);
        refused(&r, "", "b70d52e4, not latest (3a91f0c2)");
        assert_eq!(r.files(), "B", "{kind}");
        r.says.borrow_mut().answer = Ok(listing(B));
        r.ok("latest", &through);
        assert_eq!(r.files(), "B", "{kind}");
        // `latest` twice, a newer backup made in between.
        let r = new("newer");
        r.ok("", &CLOSE);
        r.says.borrow_mut().answer = Ok(listing(B));
        refused(&r, "", "3a91f0c2, not latest (b70d52e4)");
        assert_eq!(r.files(), "A", "{kind}");
    }
}

/// Where the archiver doesn't say which backup `latest` is, the restore runs,
/// and `latest` and an ID count as one backup; the run says so, whichever came
/// first, and status too.
#[test]
fn what_latest_is_may_not_be_known() {
    let through = ["--through", "close", "--commit"];
    let odd = |s: &str| Ok(s.to_string());
    let two = format!("[{0},{0}]", listing(A));
    for (i, answer) in [
        Err("/usr/sbin/rustic-bko exited 2: error: unexpected argument".to_string()),
        odd(""),
        odd("[]"),
        odd("null"),
        odd(&two),
        odd(&listing(&A[..8])),
        odd("ID        Time\n3a91f0c2  2026-12-01"),
    ]
    .into_iter()
    .enumerate()
    {
        let why = answer.clone().err();
        let why = why.unwrap_or("/usr/sbin/rustic-bko gave no answer bko-holt can read".into());
        let said = |text: &str, what: &str| {
            // On standard output, and once more at the end.
            assert_eq!(
                text.matches(&format!("WARNING: {what}")).count(),
                2,
                "{text}"
            );
        };
        let r = Rescue::plain(&format!("again-unknown-{i}"));
        r.says.borrow_mut().answer = answer;
        let (code, text, _) = r.go("", &CLOSE);
        assert_eq!((code, r.files().as_str()), (EXIT_OK, "A"), "{text}");
        said(
            &text,
            &format!(
                "which snapshot latest is isn't known ({why}), so a later run can't tell another backup from it; to restore another one onto the disks, wipe them first (--only partition with --erase /dev/vdb)\n"
            ),
        );
        let of_latest = "this session's copy there is of snapshot latest, and whether b70d52e4 is that one isn't known (the archiver didn't say which it was as that copy began)";
        let (code, text, ran) = r.go(B, &through);
        assert_eq!((code, r.files().as_str()), (EXIT_OK, "A"), "{text}");
        assert!(!copied(&ran), "{ran:?}");
        said(&text, of_latest);
        let r = Rescue::plain(&format!("again-unknown-after-{i}"));
        let answer = r.says.replace(Says {
            answer: Err(why.clone()),
            asked: Vec::new(),
        });
        assert_eq!(answer.asked.len(), 0);
        r.ok(
            B,
            &[&ERASE[..], &["--through", "restore", "--commit"]].concat(),
        );
        let of_b = format!(
            "this session's copy there is of snapshot b70d52e4, and whether latest is that one isn't known ({why})"
        );
        let (text, v) = r.status("");
        assert!(
            text.contains(&format!("\nrestore    done           ({of_b})\n")),
            "{text}"
        );
        assert_eq!(v.str_at(&["marks", "snapshot"]), Some(B));
        let (code, text, ran) = r.go("", &through);
        assert_eq!((code, r.files().as_str()), (EXIT_OK, "B"), "{text}");
        assert!(!copied(&ran), "{ran:?}");
        said(&text, &of_b);
        // Its ID stays in the marks, so another's is still refused.
        r.ok(&"", &["--only", "mount", "--commit"]);
        r.ok(&"", &["--only", "restore", "--commit"]);
        let (code, text, _) = r.go(A, &through);
        assert_eq!(code, EXIT_PLAN_PROBLEMS, "{text}");
    }
}

/// report-bug plans the last run by its record, which has `REDACTED` for the
/// password in the repository's address (QA 30).  No archiver is asked with
/// that which backup `latest` is, and the report says that it isn't known.
#[test]
fn a_report_asks_no_archiver_without_the_password() {
    for (name, repo, hidden) in [
        ("again-report", "rest:https://hyrule/castle", false),
        (
            "again-report-hidden",
            "rest:https://zelda:Tr1f0rce@hyrule/castle",
            true,
        ),
    ] {
        let r = Rescue::plain(name);
        let restore = ["--through", "restore", "--commit"];
        r.ok(A, &[&ERASE[..], &restore].concat());
        r.says.borrow_mut().answer = Ok(listing(B));
        r.t.file("/srv/l/layout.json", r.lay.v.compact());
        let args = [
            "layout.json",
            "--map",
            "vda=vdb",
            "--repo",
            repo,
            "--password-file",
            "/k/pw",
            "--through",
            "close",
            "--commit",
        ]
        .map(String::from);
        let run = bugreport::load_run_record(&args, EXIT_FAILED, "", "/srv/l", None);
        let last = format!("{RUN_DIR}/{}", bugreport::LAST_RUN);
        r.t.file(&last, run.pretty());
        let a = bugreport::Args::default();
        let report = bugreport::build(&r.s, &a, "2026-12-24T02:00:00Z").text;
        let there = "this session's copy there is of snapshot 3a91f0c2";
        let (asked, row) = if hidden {
            let why = "the repository's address here has REDACTED for its password";
            (
                vec![],
                format!(
                    "\nrestore    done           ({there}, and whether latest is that one isn't known ({why}))\n"
                ),
            )
        } else {
            (
                vec![ASKED.replace("/srv/r", repo)],
                format!("\nrestore    partly         ({there})\n"),
            )
        };
        assert_eq!(r.says.borrow().asked, asked, "{report}");
        assert!(report.contains(&row), "{report}");
    }
}

/// A restore onto the source's own disk that stopped after it made the
/// filesystems, one of which no backup has (vda1's ext4, mounted nowhere when
/// the dump was made): what it made there itself is no only copy, so going on,
/// or starting again, asks for no second --accept-empty.  The source's own is
/// asked about whatever an earlier restore left: at first, after one that
/// stopped before it wiped, and put back since (after a restart).
#[test]
fn what_a_stopped_restore_made_empty_is_no_only_copy() {
    const MINE: u32 = 1_700_000_000;
    const YES: [&str; 2] = ["--accept-empty", "vda1"];
    let unmounted = |mut r: Rescue| {
        let mut v = r.lay.v.clone();
        let c = v.at_mut(&["storage", "disks", "0", "partitions", "0"]);
        let c = c.unwrap();
        c.put("mounted_at", Value::Arr(Vec::new()));
        c.at_mut(&["content"])
            .unwrap()
            .put("mkfs_time", u64::from(MINE));
        let Some(Value::Arr(a)) = v.at_mut(&["storage", "fstab"]) else {
            panic!()
        };
        a.retain(|x| x.get_str("file") != Some("/boot"));
        let source = r#"[{"path": "/", "fstype": "btrfs", "device": "vda3"}]"#;
        let storage = v.at_mut(&["storage"]).unwrap();
        storage.put("backup_sources", crate::json::parse(source).unwrap());
        r.lay = Layout::from_json(v).unwrap();
        r.boot = boot_made_at(1_798_000_000);
        r.t.file("/dev/vdb1", boot_made_at(MINE));
        r
    };
    let asks = |r: &Rescue, a: &[&str]| {
        let (code, text, ran) = r.go(A, a);
        assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{a:?}: {text}");
        assert!(text.contains("--accept-empty vda1"), "{a:?}: {text}");
    };
    for (i, fails) in ["mkswap", "mkfs.btrfs", "mount", "rustic-bko"]
        .into_iter()
        .enumerate()
    {
        for reboot in [false, true] {
            let what = format!("{fails} {reboot}");
            let r = unmounted(Rescue::plain(&format!("again-only-copy-{i}{reboot}")));
            asks(&r, &CLOSE);
            asks(&r, &PARTITION);
            // It stops before it wipes: nothing is changed.
            *r.fails.borrow_mut() = Some("wipefs");
            let (code, text, _) = r.go(A, &[&CLOSE[..], &YES].concat());
            assert_eq!(code, EXIT_FAILED, "{what}: {text}");
            asks(&r, &CLOSE);

            *r.fails.borrow_mut() = Some(fails);
            let (code, text, _) = r.go(A, &[&CLOSE[..], &YES].concat());
            assert_eq!(code, EXIT_FAILED, "{what}: {text}");
            r.t.file("/proc/self/mountinfo", "");
            if reboot {
                let _ = std::fs::remove_dir_all(r.t.p(RUN_DIR));
            }
            let went_on = |a: &[&str], makes: bool| {
                let ran = r.ok(A, a);
                let made = ran.iter().any(|w| w.starts_with("mke2fs "));
                assert_eq!(made, makes, "{what} {a:?}: {ran:?}");
            };
            if reboot {
                // No session knows the disk: the source's own is asked about.
                let made = std::fs::read(r.t.p("/dev/vdb1")).unwrap();
                r.t.file("/dev/vdb1", boot_made_at(MINE));
                asks(&r, &CLOSE);
                asks(&r, &PARTITION);
                r.t.file("/dev/vdb1", made);
            }
            if i % 2 == 0 {
                went_on(&CLOSE, true);
            } else {
                // Start again.
                went_on(&PARTITION, false);
                went_on(&CLOSE, true);
            }
            assert_eq!(r.files(), "A", "{what}");
            // Once it is finished, nothing is made, so nothing is asked.
            went_on(&CLOSE[2..], false);
        }
    }
}
