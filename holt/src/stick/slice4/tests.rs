//! Slice 4 on a made-up FreeBSD stick: a sparse disk file, and commands that
//! answer as 15.1's did in QEMU and change that file as the real ones do.
//! `Lab::cut` stops everything after any write, as a power cut does.

use super::tasks::Write;
use super::*;
use crate::bytes::MemSource;
use crate::fatfs::testimg::{Node, dir, fat16, file};
use crate::stick::sample;
use crate::sys::Runner;
use crate::testutil::Tree;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;

type Files = BTreeMap<String, Vec<u8>>;

const GIB: u64 = 1 << 30;
/// Slices 2 and 3 of the made-up image, in sectors.
const ROOT: (u32, u32) = (4096, 4096);
const CONFIG: (u32, u32) = (8192, 32768);
/// Entry 4 as gpart wrote it on an 8 GiB stick.
const ENTRY: [u8; 16] = [
    0x00, 0x2a, 0xa1, 0x0a, 0xa5, 0xff, 0xff, 0xff, 0, 0, 0x80, 0, 0, 0, 0x80, 0,
];
/// A soft-updates journalled `BKOBACKUP`'s superblock, off a real slice.
const SUJ: &[u8] = include_bytes!("../../../tests/fixtures/ufs/superblock-suj.bin");
/// `kern.geom.conftxt` with the stick mounted and slice 4 there.
const CONFTXT: &str = "0 DISK da0 8589934592 512 hd 255 sc 63
1 LABEL diskid/DISK-BKOSTICK0 8589934592 512 i 0 o 0
2 PART diskid/DISK-BKOSTICK0s3 268435456 512 i 3 o 950129152 ty fat16 xs MBR xt 6
2 PART diskid/DISK-BKOSTICK0s2 916037632 512 i 2 o 34091520 ty freebsd xs MBR xt 165
3 PART diskid/DISK-BKOSTICK0s2a 916029440 512 i 1 o 8192 ty freebsd-ufs xs BSD xt 7
1 PART da0s4 4294967296 512 i 4 o 4294967296 ty freebsd xs MBR xt 165
2 LABEL ufs/BKOBACKUP 4294967296 512 i 0 o 0
1 PART da0s3 268435456 512 i 3 o 950129152 ty fat16 xs MBR xt 6
2 LABEL msdosfs/BACKOTTER 268435456 512 i 0 o 0
1 PART da0s2 916037632 512 i 2 o 34091520 ty freebsd xs MBR xt 165
2 PART da0s2a 916029440 512 i 1 o 8192 ty freebsd-ufs xs BSD xt 7
3 LABEL ufs/BACKOTTER-bcb1496d 916029440 512 i 0 o 0
1 PART da0s1 34091008 512 i 1 o 512 ty efi xs MBR xt 239
2 LABEL msdosfs/EFISYS 34091008 512 i 0 o 0
0 DISK cd0 0 2048 hd 0 sc 0
";

/// What a power cut leaves of the files written since a mount.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Left {
    Nothing,
    Half,
    All,
}

#[derive(Default)]
struct Fake {
    root: PathBuf,
    /// Name, serial, bytes.
    disks: Vec<(String, String, u64)>,
    /// Device, place, type, for writing.
    mounts: Vec<(String, String, String, bool)>,
    config: Files,
    slice4: Files,
    dirty: bool,
    calls: Vec<String>,
    /// Steps that wrote a disk so far, and the one the power goes at.
    steps: usize,
    cut_at: Option<usize>,
    dead: bool,
    /// Command (its start) and how it fails.
    fails: Vec<(String, i32, String)>,
    /// `gpart add` also changes this byte of sector 0.
    spoils: Option<usize>,
    /// `gpart delete` does nothing.
    keeps_entry: bool,
    /// newfs doesn't mind `-c` and `-i`.
    many_inodes: bool,
    /// The kernel doesn't show slice 4.
    blind: bool,
    /// The disk's serial changes after this many steps, or when this command
    /// (its start) runs.
    swaps_at: Option<usize>,
    swaps_on: Option<String>,
    /// Somebody else changes sector 0 when this command (its start) runs.
    scribbles_on: Option<String>,
    /// Commands (their start) that give no answer.
    hangs: Vec<String>,
    /// How many `fsck_ffs -y` it takes until `-p` is content.
    broken: u32,
    /// A broken file system can't even be mounted read-only.
    no_mount: bool,
    /// The files a repair takes the names from.
    loses: Vec<String>,
    /// A SIGTERM comes after this many steps.
    signal_at: Option<usize>,
}

/// What 15.1 said when it gave up in QEMU.
const GAVE_UP: &str = "/dev/da0s4: DIRECTORY CORRUPTED  I=33792  OWNER=root MODE=40755
/dev/da0s4: UNEXPECTED INCONSISTENCY; RUN fsck_ffs MANUALLY.
";
/// Where newfs put the first copies of the superblock, by its own list: 192,
/// 262336, 524480, ...
const COPIES: [u64; 3] = [192, 262_336, 524_480];

impl Fake {
    fn path(&self, abs: &str) -> PathBuf {
        self.root.join(abs.trim_start_matches('/'))
    }

    fn write(&self, disk: &str, at: u64, b: &[u8]) {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .open(self.path(&format!("/dev/{disk}")))
            .unwrap();
        f.seek(SeekFrom::Start(at)).unwrap();
        f.write_all(b).unwrap();
    }

    fn read(&self, disk: &str, at: u64, len: usize) -> Vec<u8> {
        let mut f = std::fs::File::open(self.path(&format!("/dev/{disk}"))).unwrap();
        f.seek(SeekFrom::Start(at)).unwrap();
        let mut b = vec![0; len];
        f.read_exact(&mut b).unwrap();
        b
    }

    /// One step that writes a disk is done: whether the power goes now.
    fn step(&mut self) -> bool {
        self.steps += 1;
        self.dead |= self.cut_at == Some(self.steps);
        if self.swaps_at == Some(self.steps) {
            self.disks[0].1 = "ANOTHER".into();
        }
        self.dead
    }

    fn conftxt(&self) -> String {
        let mut out = String::new();
        for (d, _, size) in &self.disks {
            out += &format!("0 DISK {d} {size} 512 hd 255 sc 63\n");
            let s = self.read(d, 0, 512);
            for n in (1..=4).rev() {
                let e = &s[430 + 16 * n..446 + 16 * n];
                let (start, len) = (u64::from(le32(e, 8)) * 512, u64::from(le32(e, 12)) * 512);
                if e[4] == 0 || (n == 4 && self.blind) {
                    continue;
                }
                out += &format!(
                    "1 PART {d}s{n} {len} 512 i {n} o {start} ty x xs MBR xt {}\n",
                    e[4]
                );
                if n == 2 && d == "da0" {
                    out += &format!(
                        "2 PART {d}s2a {} 512 i 1 o 8192 ty freebsd-ufs xs BSD xt 7\n",
                        len - 8192
                    );
                    out += &format!(
                        "3 LABEL ufs/BACKOTTER-6f1c2c1e {} 512 i 0 o 0\n",
                        len - 8192
                    );
                }
            }
        }
        out
    }

    fn superblock(&self) -> Vec<u8> {
        self.read("da0", START * 512 + 65536, 1536)
    }

    fn put_superblock(&self, b: &[u8]) {
        self.write("da0", START * 512 + 65536, b);
    }

    /// The files under PLACE, as the file system there keeps them.
    fn taken(&self, place: &str) -> Files {
        fn walk(dir: &Path, under: &str, out: &mut Files) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let name = format!("{under}{}", e.file_name().to_string_lossy());
                if e.path().is_dir() {
                    walk(&e.path(), &format!("{name}/"), out);
                } else {
                    out.insert(name, std::fs::read(e.path()).unwrap());
                }
            }
        }
        let mut out = Files::new();
        walk(&self.path(place), "", &mut out);
        out
    }

    /// Puts FILES on the disk as slice 3.
    fn set_config(&mut self, files: Files) {
        fn nodes(files: &Files, under: &str) -> Vec<Node> {
            let mut out = Vec::new();
            let mut done = Vec::new();
            for (p, b) in files {
                let Some(rest) = p.strip_prefix(under) else {
                    continue;
                };
                match rest.split_once('/') {
                    None => out.push(file(rest, b)),
                    Some((d, _)) if !done.contains(&d) => {
                        done.push(d);
                        out.push(dir(d, nodes(files, &format!("{under}{d}/"))));
                    }
                    _ => {}
                }
            }
            out
        }
        let img = fat16(
            CONFIG.1 as u16,
            0x3f2a_9c71,
            "BACKOTTER",
            &nodes(&files, ""),
        );
        self.write("da0", u64::from(CONFIG.0) * 512, &img);
        self.config = files;
    }

    fn unmounted(&mut self, i: usize, left: Left) {
        let (dev, at, _, rw) = self.mounts.remove(i);
        let now = self.taken(&at);
        let top = self.path(&at);
        std::fs::remove_dir_all(&top).unwrap();
        std::fs::create_dir_all(&top).unwrap();
        if !rw {
            return;
        }
        let was = if dev == "/dev/da0s4" {
            &self.slice4
        } else {
            &self.config
        };
        let changed: Vec<String> = now
            .keys()
            .filter(|k| was.get(*k) != now.get(*k))
            .cloned()
            .collect();
        let gone: Vec<String> = was
            .keys()
            .filter(|k| !now.contains_key(*k))
            .cloned()
            .collect();
        let mut files = was.clone();
        let n = match left {
            Left::Nothing => 0,
            Left::Half => changed.len().div_ceil(2),
            Left::All => changed.len(),
        };
        for k in &changed[..n] {
            files.insert(k.clone(), now[k].clone());
        }
        if left == Left::All {
            gone.iter().for_each(|k| drop(files.remove(k)));
        }
        if dev == "/dev/da0s4" {
            self.slice4 = files;
        } else {
            self.set_config(files);
        }
    }

    fn mount(&mut self, args: &[&str]) -> (i32, String) {
        let ["-t", ty, "-o", opts, dev, at] = args else {
            panic!("mount {args:?}");
        };
        let rw = opts.split(',').any(|o| o == "rw");
        let files = match (*ty, *dev) {
            ("ufs", "/dev/da0s4") => {
                if probe::probe_all(&MemSource(self.read("da0", START * 512, 131_072))).is_empty()
                    || (self.broken > 0 && self.no_mount)
                {
                    return (1, format!("mount: {dev}: Invalid argument"));
                }
                if rw && self.dirty {
                    return (
                        1,
                        format!(
                            "mount: {dev}: R/W mount of {at} denied. Filesystem is not clean - run fsck.: Operation not permitted"
                        ),
                    );
                }
                self.dirty |= rw;
                self.slice4.clone()
            }
            ("msdosfs", "/dev/da0s3") => self.config.clone(),
            _ => panic!("mount of {dev} as {ty}"),
        };
        for (p, b) in &files {
            let f = self.path(at).join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, b).unwrap();
        }
        self.mounts
            .push(((*dev).into(), (*at).into(), (*ty).into(), rw));
        if rw {
            self.step();
        }
        (0, String::new())
    }

    fn tunefs(&mut self, args: &[&str]) -> (i32, String) {
        let mut b = self.superblock();
        let flags = le32(&b, 1312);
        let word = |on: u32| {
            if flags & on != 0 {
                "enabled"
            } else {
                "disabled"
            }
        };
        if let ["-p", _] = args {
            return (
                0,
                format!(
                    "tunefs: soft updates: (-n)                                 {}\ntunefs: soft update journaling: (-j)                       {}\ntunefs: gjournal: (-J)                                     disabled\n",
                    word(2),
                    word(8)
                ),
            );
        }
        if self.dirty {
            return (1, "tunefs: /dev/da0s4 is not clean - run fsck.\n".into());
        }
        let off = match args {
            ["-n", "disable", "/dev/da0s4"] => 2,
            ["-j", "disable", "/dev/da0s4"] => 8,
            _ => panic!("tunefs {args:?}"),
        };
        b[1312..1316].copy_from_slice(&(flags & !off).to_le_bytes());
        self.put_superblock(&b);
        self.step();
        (0, "tunefs: soft updates cleared\n".into())
    }

    fn gpart(&mut self, args: &[&str]) -> (i32, String) {
        let mut s = self.read("da0", 0, 512);
        match args {
            ["backup", "da0"] => return (0, "MBR 4\n1        efi       1   66584  \n".into()),
            [
                "add",
                "-t",
                "freebsd",
                "-a",
                "1m",
                "-b",
                "8388608",
                "-s",
                n,
                "-i",
                "4",
                "da0",
            ] => {
                assert!(crate::bytes::is_zero(&s[ENTRY4]), "entry 4 is in use");
                s[ENTRY4].copy_from_slice(&ENTRY);
                s[506..510].copy_from_slice(&n.parse::<u32>().unwrap().to_le_bytes());
                if let Some(at) = self.spoils {
                    s[at] ^= 0x40;
                }
            }
            ["delete", "-i", "4", "da0"] => {
                if !self.keeps_entry {
                    s[ENTRY4].fill(0);
                    if let Some(at) = self.spoils {
                        s[at] ^= 0x40;
                    }
                }
            }
            _ => panic!("gpart {args:?}"),
        }
        self.write("da0", 0, &s);
        self.step();
        (0, "da0s4 added\n".into())
    }

    /// Slice 4's length in bytes, by the table.
    fn slice_len(&self) -> u64 {
        u64::from(le32(&self.read("da0", 0, 512), 506)) * 512
    }

    fn newfs(&mut self) {
        self.slice4.clear();
        let mut b = SUJ.to_vec();
        b[1312..1316].copy_from_slice(&0x202u32.to_le_bytes());
        b[184..188].copy_from_slice(&(if self.many_inodes { 80128u32 } else { 256 }).to_le_bytes());
        b[188..192].copy_from_slice(&32768u32.to_le_bytes());
        let len = self.slice_len();
        b[1080..1088].copy_from_slice(&(len / 4096).to_le_bytes());
        b[1024..1032].copy_from_slice(&(len / 524_288).to_le_bytes());
        // (FS_BAD_MAGIC until it is done, as in 15.1.)
        let mut bad = b.clone();
        bad[1372..1376].copy_from_slice(&0x1996_0408u32.to_le_bytes());
        self.put_superblock(&bad);
        if self.step() {
            return;
        }
        for n in 0..len >> 27 {
            self.write("da0", START * 512 + (n << 27) + 98_304, &b);
        }
        if !self.step() {
            self.put_superblock(&b);
            (self.dirty, self.broken) = (false, 0);
            self.step();
        }
    }

    fn fsck(&mut self, args: &[&str]) -> (i32, String) {
        assert!(
            !self.mounts.iter().any(|m| m.0 == "/dev/da0s4"),
            "fsck of a mounted file system"
        );
        let good = |b: &[u8]| le32(b, 1372) == 0x1954_0119;
        let whole = good(&self.superblock());
        let from = match args {
            ["-p" | "-y", "/dev/da0s4"] | ["-f", "-p", "/dev/da0s4"] => None,
            ["-y", "-b", at, "/dev/da0s4"] => Some(at.parse::<u64>().unwrap()),
            _ => panic!("fsck_ffs {args:?}"),
        };
        if args[0] != "-y" {
            if !whole || self.broken > 0 {
                return (8, GAVE_UP.into());
            }
        } else {
            if let Some(at) = from {
                let b = self.read("da0", START * 512 + at * 512, 1536);
                assert!(good(&b), "no superblock at {at}");
                self.put_superblock(&b);
            } else if !whole {
                return (8, GAVE_UP.into());
            }
            self.broken = self.broken.saturating_sub(1);
            for f in std::mem::take(&mut self.loses) {
                if let Some(b) = self.slice4.remove(&f) {
                    let n = self.slice4.len();
                    self.slice4.insert(format!("lost+found/#{n}"), b);
                }
            }
        }
        self.dirty = false;
        self.step();
        (0, "/dev/da0s4: FILE SYSTEM CLEAN; SKIPPING CHECKS\n".into())
    }

    fn run(&mut self, prog: &str, args: &[&str]) -> Option<(i32, String)> {
        if self.dead {
            return None;
        }
        let cmd = format!("{prog} {}", args.join(" "));
        self.calls.push(cmd.clone());
        if self.swaps_on.as_ref().is_some_and(|c| cmd.starts_with(c)) {
            self.disks[0].1 = "ANOTHER".into();
        }
        if self
            .scribbles_on
            .take_if(|c| cmd.starts_with(c.as_str()))
            .is_some()
        {
            self.write("da0", 3, &[0x99]);
        }
        if self.hangs.iter().any(|c| cmd.starts_with(c)) {
            return None;
        }
        if let Some((_, n, said)) = self.fails.iter().find(|f| cmd.starts_with(&f.0)) {
            return Some((*n, said.clone()));
        }
        let ok = |s: String| (0, s);
        let r = match (prog, args) {
            ("sysctl", ["-n", "kern.disks"]) => ok(self
                .disks
                .iter()
                .rev()
                .map(|d| format!("{} ", d.0))
                .collect::<String>()
                + "cd0\n"),
            ("sysctl", ["-n", "kern.geom.conftxt"]) => ok(self.conftxt()),
            ("diskinfo", ["-v", d]) => {
                let (n, serial, size) = self.disks.iter().find(|x| x.0 == *d)?;
                ok(format!(
                    "{n}\n\t512         \t# sectorsize\n\t{size}  \t# mediasize in bytes (8.0G)\n\tQEMU QEMU HARDDISK\t# Disk descr.\n\t{serial}\t# Disk ident.\n"
                ))
            }
            ("mount", ["-p"]) => {
                let mut s = String::from(
                    "/dev/ufs/BACKOTTER-6f1c2c1e /\t\t\tufs\tro,noatime\t1 1\ndevfs\t/dev\tdevfs\trw\t0 0\n",
                );
                for (dev, at, ty, rw) in &self.mounts {
                    s += &format!(
                        "{dev}\t{at}\t{ty}\t{},noatime\t2 2\n",
                        if *rw { "rw" } else { "ro" }
                    );
                }
                ok(s)
            }
            ("mount", _) => self.mount(args),
            ("umount", [at]) => {
                let i = self.mounts.iter().position(|m| m.1 == *at)?;
                let (rw, s4) = (self.mounts[i].3, self.mounts[i].0 == "/dev/da0s4");
                self.unmounted(i, Left::All);
                if rw {
                    self.dirty &= !s4;
                    self.step();
                }
                ok(String::new())
            }
            ("tunefs", _) => self.tunefs(args),
            ("gpart", _) => self.gpart(args),
            ("fsck_ffs", _) => self.fsck(args),
            ("df", ["-ki", AT]) => ok(format!(
                "Filesystem 1024-blocks Used Avail Capacity iused ifree %iused  Mounted on\n/dev/da0s4    29330556  136 26984032     0%       9 57333    0%   {AT}\n"
            )),
            (
                "newfs",
                [
                    "-O",
                    "2",
                    "-c",
                    "32768",
                    "-i",
                    "524288",
                    "-L",
                    "BKOBACKUP",
                    "/dev/da0s4",
                ],
            ) => {
                self.newfs();
                ok(String::new())
            }
            ("dd", ["if=/dev/zero", "of=/dev/da0s4", "bs=1m", "count=1", at]) => {
                let n: u64 = at.strip_prefix("oseek=").unwrap().parse().unwrap();
                let len = self.slice_len();
                assert!((n + 1) << 20 <= len, "dd past the slice");
                self.write("da0", START * 512 + (n << 20), &vec![0; 1 << 20]);
                self.step();
                ok(String::new())
            }
            _ => panic!("unexpected command: {cmd}"),
        };
        (!self.dead).then_some(r)
    }
}

struct Sim(Rc<RefCell<Fake>>);

impl Runner for Sim {
    fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
        self.0
            .borrow_mut()
            .run(prog, args)
            .filter(|r| r.0 == 0)
            .map(|r| r.1)
    }
    fn run_both(&self, prog: &str, args: &[&str]) -> Option<(String, String)> {
        self.run(prog, args).map(|o| (String::new(), o))
    }
    fn run_said(&self, prog: &str, args: &[&str], _: std::time::Duration) -> Option<(i32, String)> {
        self.0.borrow_mut().run(prog, args)
    }
    fn stopped(&self) -> Option<i32> {
        let st = self.0.borrow();
        st.signal_at.is_some_and(|n| st.steps >= n).then_some(15)
    }
}

struct Lab {
    tree: Tree,
    st: Rc<RefCell<Fake>>,
}

impl Lab {
    /// A stick da0 of GIBS GiB, fresh from the image, and the PC's own disk
    /// ada0.
    fn new(gibs: u64) -> Self {
        let tree = Tree::new("slice4");
        tree.dir("/dev").dir("/mnt").file(
            "/.disk/backotter.json",
            sample::marker(3).replace("\"linux\"", "\"freebsd\""),
        );
        let st = Fake {
            root: tree.root().to_path_buf(),
            ..Fake::default()
        };
        let lab = Self {
            tree,
            st: Rc::new(RefCell::new(st)),
        };
        lab.disk("da0", "STICK0", gibs * GIB);
        lab.disk("ada0", "PC0", 8 << 20);
        lab.write_image("da0");
        lab.st.borrow_mut().set_config(shipped());
        lab
    }

    fn disk(&self, name: &str, serial: &str, size: u64) {
        let f = std::fs::File::create(self.tree.p(&format!("/dev/{name}"))).unwrap();
        f.set_len(size).unwrap();
        self.st
            .borrow_mut()
            .disks
            .push((name.into(), serial.into(), size));
    }

    /// The image's first three slices on DISK, but for slice 3's files.
    fn write_image(&self, disk: &str) {
        let mut s = vec![0u8; 512];
        s[..4].copy_from_slice(b"boot");
        let slices = [
            (0u8, T_EFI, 1u32, 2000u32),
            (0x80, T_FREEBSD, ROOT.0, ROOT.1),
            (0, T_FAT16, CONFIG.0, CONFIG.1),
        ];
        for (i, (flag, ty, start, len)) in slices.into_iter().enumerate() {
            let e = &mut s[446 + 16 * i..462 + 16 * i];
            (e[0], e[4]) = (flag, ty);
            e[8..12].copy_from_slice(&start.to_le_bytes());
            e[12..].copy_from_slice(&len.to_le_bytes());
        }
        s[510..].copy_from_slice(&[0x55, 0xaa]);
        let mut l = vec![0u8; 512];
        for at in [0, 132] {
            l[at..at + 4].copy_from_slice(&0x8256_4557u32.to_le_bytes());
        }
        l[40..44].copy_from_slice(&512u32.to_le_bytes());
        l[138..140].copy_from_slice(&8u16.to_le_bytes());
        for (i, (size, off)) in [(0, (ROOT.1 - 16, 16u32)), (2, (ROOT.1, 0))] {
            l[148 + 16 * i..152 + 16 * i].copy_from_slice(&size.to_le_bytes());
            l[152 + 16 * i..156 + 16 * i].copy_from_slice(&off.to_le_bytes());
        }
        let root = u64::from(ROOT.0) * 512;
        let st = self.st.borrow();
        st.write(disk, 0, &s);
        st.write(disk, root + 512, &l);
        st.write(
            disk,
            root + 8192,
            &probe::ufs::sample::image("BACKOTTER-6f1c2c1e"),
        );
    }

    fn sys(&self) -> Sys {
        Sys::new(self.tree.root(), Box::new(Sim(self.st.clone())), true)
    }

    fn look(&self, wipe: bool) -> Result<Plan, Refusal> {
        BootStick::find(&self.sys())?.look(&self.sys(), wipe)
    }

    fn open(&self, wipe: bool) -> Result<Store, Failed> {
        self.try_open(wipe).map(ready)
    }

    fn try_open(&self, wipe: bool) -> Result<Opened, Failed> {
        self.look(wipe).unwrap().carry_out(&self.sys(), &mut |_| {})
    }

    fn needs_repair(&self) -> Repair {
        match self.try_open(false).unwrap() {
            Opened::NeedsRepair(r) => {
                assert!(self.st.borrow().mounts.is_empty());
                assert_eq!(self.calls("fsck_ffs -y"), 0);
                r
            }
            Opened::Ready(_) => panic!("needs no repair"),
        }
    }

    /// Zeroes slice 4's first BYTES from its superblock on.
    fn lose_superblock(&self, bytes: usize) {
        let st = self.st.borrow();
        st.write("da0", START * 512 + 65536, &vec![0; bytes]);
    }

    /// `open`, a file saved as the backup would, and `close`.
    fn back_up(&self, name: &str) -> String {
        let store = self.open(false).unwrap();
        std::fs::write(self.tree.p(AT).join(name), name).unwrap();
        let id = store.stick_id().to_string();
        store.close(&self.sys()).unwrap();
        id
    }

    /// The power goes, and the stick starts again.
    fn restart(&self, left: Left) {
        let mut st = self.st.borrow_mut();
        while !st.mounts.is_empty() {
            st.unmounted(0, left);
        }
        (st.steps, st.cut_at, st.dead) = (0, None, false);
        st.calls.clear();
    }

    /// The same image written over the stick again.
    fn reflash(&self) {
        self.write_image("da0");
        self.st.borrow_mut().set_config(shipped());
    }

    fn sector0(&self) -> Vec<u8> {
        self.st.borrow().read("da0", 0, 512)
    }

    fn set_entry4(&self, ptype: u8, start: u32, n: u32) {
        let mut s = self.sector0();
        s[ENTRY4].copy_from_slice(&ENTRY);
        s[498] = ptype;
        s[502..506].copy_from_slice(&start.to_le_bytes());
        s[506..510].copy_from_slice(&n.to_le_bytes());
        self.st.borrow().write("da0", 0, &s);
    }

    fn refused(&self, wipe: bool) -> Refusal {
        let before = self.sector0();
        let r = self.look(wipe).expect_err("should be refused");
        assert_eq!(self.sector0(), before);
        self.nothing_written();
        r
    }

    fn nothing_written(&self) {
        let st = self.st.borrow();
        assert_eq!(st.steps, 0, "{:#?}", st.calls);
        assert!(st.mounts.is_empty());
    }

    fn calls(&self, start: &str) -> usize {
        self.st
            .borrow()
            .calls
            .iter()
            .filter(|c| c.starts_with(start))
            .count()
    }

    fn soft_updates(&self, flags: u32) {
        let st = self.st.borrow();
        let mut b = st.superblock();
        b[1312..1316].copy_from_slice(&(0x200 | flags).to_le_bytes());
        st.put_superblock(&b);
    }
}

fn ready(o: Opened) -> Store {
    match o {
        Opened::Ready(s) => s,
        Opened::NeedsRepair(r) => panic!("{:#?}", r.says()),
    }
}

fn shipped() -> Files {
    let stick = sample::stick_json().replace("\"9d8c7b6a-0000-4000-8000-000000000001\"", "null");
    let mut f = Files::new();
    f.insert("README.txt".into(), b"BackOtter\n".to_vec());
    f.insert("backotter/stick.json".into(), stick.into_bytes());
    f.insert(
        "backotter/settings.json".into(),
        sample::SETTINGS_SHIPPED.into(),
    );
    f
}

fn mark_id(files: &Files) -> String {
    let v = json_of(&files[MARK]).unwrap();
    assert_eq!(v.get_str("format"), Some("backotter-stick-backup"));
    assert_eq!(v.get_str("image_id"), Some(sample::IMAGE_ID));
    v.get_str("stick_id").unwrap().to_string()
}

#[test]
fn the_first_run_adds_partition_4_and_a_second_uses_it() {
    let lab = Lab::new(16);
    let before = lab.sector0();
    let plan = lab.look(false).unwrap();
    assert_eq!(plan.state(), &State::None);
    assert_eq!(plan.slice_bytes(), 12 * GIB);
    let says = plan.says().join("\n");
    assert!(
        says.contains("Partition 4 will be added to the stick for the backups (12.0 GiB)"),
        "{says}"
    );
    assert!(
        says.contains("da0 (QEMU QEMU HARDDISK, 16.0 GiB)"),
        "{says}"
    );
    lab.nothing_written();

    let id = lab.back_up("first");
    assert!(crate::stick::is_uuid(&id), "{id}");
    let after = lab.sector0();
    assert_eq!(after[..494], before[..494]);
    assert_eq!(after[510..], before[510..]);
    assert_eq!(entry4(&after), Some((0, 0xa5, 8_388_608, 12 << 21)));
    {
        let st = lab.st.borrow();
        assert_eq!(mark_id(&st.slice4), id);
        assert_eq!(
            le32(&st.superblock(), 1312) & 0x4a,
            0,
            "soft updates or a journal"
        );
        let json = json_of(&st.config["backotter/stick.json"]).unwrap();
        assert_eq!(json.get_str("stick_id"), Some(id.as_str()));
        assert_eq!(json.get_str("image_id"), Some(sample::IMAGE_ID));
        let saved: Vec<&String> = st
            .config
            .keys()
            .filter(|k| k.starts_with(SAVED_DIR))
            .collect();
        assert_eq!(saved.len(), 3, "{saved:?}");
        let sector = saved.iter().find(|k| k.ends_with("/sector0")).unwrap();
        assert_eq!(st.config[*sector], before);
        // What the image shipped is as it was.
        for k in ["README.txt", "backotter/settings.json"] {
            assert_eq!(st.config[k], shipped()[k]);
        }
        // The two disk tools' order.
        let at = |c: &str| st.calls.iter().position(|x| x.starts_with(c)).unwrap();
        assert!(at("mount -t msdosfs") < at("gpart add") && at("gpart add") < at("newfs"));
        assert!(at("newfs") < at("tunefs -n") && at("tunefs -n") < at("fsck_ffs"));
        assert!(at("fsck_ffs") < at("mount -t ufs"));
    }
    lab.restart(Left::All);

    let plan = lab.look(false).unwrap();
    assert_eq!(plan.state(), &State::Ours);
    assert!(plan.says().iter().any(|l| l.contains("are kept")));
    assert_eq!(lab.back_up("second"), id);
    let st = lab.st.borrow();
    assert!(st.slice4.contains_key("first") && st.slice4.contains_key("second"));
    for c in ["gpart", "newfs", "dd", "tunefs", "mount -t msdosfs"] {
        assert!(
            !st.calls.iter().any(|x| x.starts_with(c)),
            "{c}: {:#?}",
            st.calls
        );
    }
    assert_eq!(
        st.calls
            .iter()
            .filter(|c| *c == "fsck_ffs -p /dev/da0s4")
            .count(),
        1
    );
    drop(st);
    assert_eq!(lab.sector0(), after);
}

#[test]
fn a_store_can_be_read_again_from_the_stick() {
    let lab = Lab::new(16);
    let store = lab.open(false).unwrap();
    assert_eq!((store.at(), store.stick().node()), (AT, "da0"));
    std::fs::write(lab.tree.p(AT).join("a"), "a").unwrap();
    let n = lab.calls("umount /mnt/bko-stick");
    store.reopen(&lab.sys()).unwrap();
    assert_eq!(lab.calls("umount /mnt/bko-stick"), n + 1);
    assert_eq!(std::fs::read(lab.tree.p(AT).join("a")).unwrap(), b"a");
    store.close(&lab.sys()).unwrap();
    assert!(lab.st.borrow().mounts.is_empty());
}

/// The steps of a run on what PREPARE made, by cutting the power at each,
/// with all three things a cut can leave; CHECK sees each next run's end.
fn cut_everywhere(prepare: &dyn Fn(&Lab), check: &dyn Fn(&Lab, &str)) -> usize {
    cut_from(6, prepare, check)
}

fn cut_everywhere_from(steps: usize, prepare: &dyn Fn(&Lab)) {
    cut_from(steps, prepare, &|_, _| {});
}

/// STEPS: the least such a run has.
fn cut_from(steps: usize, prepare: &dyn Fn(&Lab), check: &dyn Fn(&Lab, &str)) -> usize {
    let mut done = 0;
    for left in [Left::Nothing, Left::Half, Left::All] {
        for at in 1.. {
            let lab = Lab::new(9);
            prepare(&lab);
            lab.restart(Left::All);
            lab.st.borrow_mut().cut_at = Some(at);
            let r = lab.open(false);
            if !lab.st.borrow().dead {
                r.unwrap();
                assert!(at >= steps, "only {at} steps");
                break;
            }
            drop(r);
            lab.restart(left);
            let what = format!("power cut at step {at}, {left:?} left");
            // Before the next run: only entry 4 may have changed.
            let s = lab.sector0();
            assert!(s[446..494] != [0; 48] && s[510..] == [0x55, 0xaa], "{what}");
            let plan = lab.look(false).unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(
                !matches!(plan.state(), State::Foreign(_)),
                "{what}: {:?}",
                plan.state()
            );
            let store = plan
                .carry_out(&lab.sys(), &mut |_| {})
                .map(ready)
                .unwrap_or_else(|e| panic!("{what}: {e:?}"));
            assert!(
                !lab.st
                    .borrow()
                    .config
                    .contains_key(&format!("{SAVED_DIR}/{KEEP}")),
                "{what}"
            );
            assert!(
                json_of(&lab.st.borrow().config["backotter/stick.json"]).is_some(),
                "{what}"
            );
            let id = store.stick_id().to_string();
            store.close(&lab.sys()).unwrap();
            assert_eq!(mark_id(&lab.st.borrow().slice4), id, "{what}");
            assert_eq!(lab.look(false).unwrap().state(), &State::Ours, "{what}");
            check(&lab, &what);
            done += 1;
        }
    }
    done
}

#[test]
fn a_run_stopped_at_any_write_is_finished_by_the_next() {
    let n = cut_everywhere(&|_| {}, &|_, _| {});
    assert!(n >= 30, "{n}");
}

#[test]
fn backups_from_before_a_new_image_outlive_a_stop_at_any_write() {
    let n = cut_everywhere(
        &|lab| {
            lab.back_up("precious");
            lab.reflash();
        },
        &|lab, what| {
            assert_eq!(
                lab.st.borrow().slice4.get("precious").map(Vec::as_slice),
                Some(&b"precious"[..]),
                "{what}"
            )
        },
    );
    assert!(n >= 15, "{n}");
}

#[test]
fn a_new_image_over_the_stick_keeps_the_backups() {
    let lab = Lab::new(16);
    let old = lab.back_up("precious");
    lab.reflash();
    lab.restart(Left::All);
    // --wipe-old-backups doesn't mean BackOtter's own.
    for wipe in [false, true] {
        let plan = lab.look(wipe).unwrap();
        assert_eq!(plan.state(), &State::Older);
        assert!(
            plan.says()
                .iter()
                .any(|l| l.contains("This stick has older backups.  They will be kept"))
        );
    }
    let store = lab.open(true).unwrap();
    let id = store.stick_id().to_string();
    store.close(&lab.sys()).unwrap();
    assert_ne!(id, old);
    assert_eq!(
        (lab.calls("newfs"), lab.calls("dd"), lab.calls("gpart add")),
        (0, 0, 1)
    );
    let st = lab.st.borrow();
    assert_eq!(mark_id(&st.slice4), id);
    assert_eq!(st.slice4["precious"], b"precious");
    assert!(!st.config.keys().any(|k| k.ends_with(KEEP)));
}

#[test]
fn soft_updates_put_on_by_hand_are_turned_off_and_the_backups_kept() {
    for flags in [0x2, 0xa] {
        let lab = Lab::new(16);
        lab.back_up("precious");
        lab.soft_updates(flags);
        let plan = lab.look(false).unwrap();
        assert_eq!(plan.state(), &State::Ours);
        assert!(
            plan.says()
                .iter()
                .any(|l| l.contains("soft updates will be turned off"))
        );
        lab.back_up("second");
        let st = lab.st.borrow();
        assert_eq!(le32(&st.superblock(), 1312) & 0x4a, 0);
        assert!(st.slice4.contains_key("precious") && st.slice4.contains_key("second"));
    }
}

#[test]
fn soft_updates_that_stay_on_are_not_used() {
    let lab = Lab::new(16);
    lab.st
        .borrow_mut()
        .fails
        .push(("tunefs -n disable".into(), 0, String::new()));
    let e = lab.open(false).unwrap_err();
    assert!(e.why.contains("stay on"), "{e:?}");
    assert!(lab.st.borrow().mounts.is_empty());
}

/// The inodes a power cut can lose (`tasks::GROUP`).
#[test]
fn a_file_system_with_unprepared_inodes_is_not_used() {
    let lab = Lab::new(16);
    lab.st.borrow_mut().many_inodes = true;
    let e = lab.open(false).unwrap_err();
    assert!(e.why.contains("newfs didn't make"), "{e:?}");
    assert!(!lab.st.borrow().slice4.contains_key(MARK));
}

#[test]
fn a_foreign_file_system_is_left_alone_unless_told() {
    let other = fat16(CONFIG.1 as u16, 1, "PHOTOS", &[file("a.jpg", "a")]);
    for entry in [false, true] {
        let lab = Lab::new(16);
        lab.st.borrow().write("da0", START * 512, &other);
        if entry {
            lab.set_entry4(0xa5, 8_388_608, 12 << 21);
        }
        let r = lab.refused(false);
        assert_eq!(r.code, "foreign");
        assert!(
            r.why.contains("PHOTOS") && r.why.contains(WIPE_FLAG),
            "{r:?}"
        );
        let plan = lab.look(true).unwrap();
        assert!(plan.says().iter().any(|l| l.contains("LOST")));
        lab.nothing_written();
        plan.carry_out(&lab.sys(), &mut |_| {})
            .map(ready)
            .unwrap()
            .close(&lab.sys())
            .unwrap();
        assert_eq!(lab.look(false).unwrap().state(), &State::Ours);
    }
}

#[test]
fn a_partition_4_of_another_kind_is_never_touched() {
    for (ty, start, n) in [
        (0x83, 8_388_608, 4096),
        (0xa5, 8_390_656, 4096),
        (0xa5, 8_388_608, 13 << 21),
        (0x0c, 60_000, 2048),
    ] {
        let lab = Lab::new(16);
        lab.set_entry4(ty, start, n);
        for wipe in [false, true] {
            let r = lab.refused(wipe);
            assert!(["foreign", "table"].contains(&r.code), "{r:?}");
        }
    }
}

#[test]
fn a_linux_sticks_backups_are_seen_under_this_image() {
    use crate::parttable::build::{GptSpec, write_gpt};
    let mut img = vec![0u8; 8 << 20];
    let part = (
        "0fc63daf-8483-4772-8e79-3d69d8477de4",
        "cafe0000-0000-4000-8000-000000000001",
        4096,
        12_287,
        0,
        NAME,
    );
    let spec = GptSpec {
        disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
        parts: vec![part],
    };
    write_gpt(&mut img, 512, &spec);
    img[..34 * 512].fill(0);
    assert_eq!(linux_backups(&MemSource(img.clone())), None);
    let fs = fat16(4096, 1, "OLD", &[]);
    img[4096 * 512..4096 * 512 + fs.len()].copy_from_slice(&fs);
    let w = linux_backups(&MemSource(img)).unwrap();
    assert!(
        w.contains("Linux BackOtter stick's backups") && w.contains("OLD"),
        "{w}"
    );
}

#[test]
fn a_file_system_that_is_not_provably_ours_is_refused() {
    // Another stick's marker.
    let lab = Lab::new(16);
    lab.back_up("a");
    let mark = lab.st.borrow().slice4[MARK].clone();
    let other = String::from_utf8(mark)
        .unwrap()
        .replace("\"stick_id\": \"", "\"stick_id\": \"f");
    lab.st
        .borrow_mut()
        .slice4
        .insert(MARK.into(), other.into_bytes());
    lab.restart(Left::All);
    assert_eq!(lab.refused(true).code, "other_stick");
    // Files, and no marker.
    lab.st.borrow_mut().slice4.remove(MARK);
    assert_eq!(lab.refused(true).code, "foreign");
    // The same after a new image: found out once the entry is back, and the
    // table is put back as it was.
    lab.reflash();
    let before = lab.sector0();
    let e = lab.open(true).unwrap_err();
    assert!(
        e.why.contains("isn't provably BackOtter's") && e.why.contains("table is as it was"),
        "{e:?}"
    );
    assert_eq!(lab.sector0(), before);
    assert_eq!(lab.st.borrow().slice4["a"], b"a");
}

#[test]
fn two_sticks_are_refused() {
    let lab = Lab::new(16);
    lab.disk("da1", "STICK1", 9 * GIB);
    lab.write_image("da1");
    let r = lab.refused(false);
    assert_eq!(r.code, "two_sticks");
    assert!(r.why.contains("da0 (") && r.why.contains("da1 ("), "{r:?}");
    // One whose root is gone, known by its BACKOTTER partition alone.
    let lab = Lab::new(16);
    lab.disk("da1", "STICK1", 9 * GIB);
    lab.write_image("da1");
    let st = lab.st.borrow();
    st.write("da1", u64::from(ROOT.0) * 512, &[0; 65536 + 8192 + 1536]);
    st.write(
        "da1",
        u64::from(CONFIG.0) * 512,
        &fat16(CONFIG.1 as u16, 7, "BACKOTTER", &[]),
    );
    drop(st);
    assert_eq!(lab.refused(true).code, "two_sticks");
}

#[test]
fn a_small_stick_is_refused() {
    let r = Lab::new(7).refused(false);
    assert_eq!(r.code, "too_small");
    assert!(
        r.why.contains("7.0 GiB") && r.why.contains("Use a 16 GB stick or larger"),
        "{r:?}"
    );
    assert_eq!(Lab::new(8).look(false).unwrap().slice_bytes(), 4 * GIB);
    assert_eq!(room(u64::MAX) % ALIGN, 0);
    assert!(START + room(u64::MAX) <= u64::from(u32::MAX));
}

#[test]
fn every_table_but_the_images_own_is_refused() {
    // Byte of sector 0, and what it becomes.
    for (at, to) in [
        (450, 0x0c),
        (466, 0x83),
        (482, 0x0b),
        (462, 0),
        (446, 0x80),
        (490, 1),
        (471, 0x21),
        (454, 0),
        (510, 0),
        (489, 1),
    ] {
        let lab = Lab::new(16);
        let mut s = lab.sector0();
        assert_ne!(s[at], to, "{at}");
        s[at] = to;
        lab.st.borrow().write("da0", 0, &s);
        let r = lab.refused(true);
        assert!(["table", "no_stick"].contains(&r.code), "byte {at}: {r:?}");
    }
}

#[test]
fn only_the_images_own_root_will_do() {
    let lab = Lab::new(16);
    lab.st.borrow().write(
        "da0",
        u64::from(ROOT.0) * 512 + 8192 + 65536 + 680,
        b"BACKOTTER-00000000",
    );
    assert_eq!(lab.refused(true).code, "no_stick");
    let lab = Lab::new(16);
    let sys = Sys::new(lab.tree.root(), Box::new(Sim(lab.st.clone())), false);
    assert_eq!(BootStick::find(&sys).unwrap_err().code, "not_root");
    lab.tree.file("/.disk/backotter.json", sample::marker(3));
    assert_eq!(lab.refused(true).code, "no_stick");
}

#[test]
fn a_mounted_partition_is_refused() {
    for dev in ["/dev/da0s3", "/dev/da0s4"] {
        let lab = Lab::new(16);
        lab.st
            .borrow_mut()
            .mounts
            .push((dev.into(), "/mnt/x".into(), "ufs".into(), true));
        let r = lab.look(false).unwrap_err();
        assert_eq!(r.code, "mounted");
        assert!(r.why.contains("umount /mnt/x"), "{r:?}");
    }
}

#[test]
fn a_kernel_that_sees_another_table_stops_it() {
    let lab = Lab::new(16);
    lab.back_up("a");
    lab.restart(Left::All);
    lab.st.borrow_mut().blind = true;
    assert_eq!(lab.refused(false).code, "table");
    let lab = Lab::new(16);
    lab.st.borrow_mut().blind = true;
    let e = lab.open(false).unwrap_err();
    assert!(e.why.contains("reboot from the stick"), "{e:?}");
    assert_eq!(lab.calls("newfs") + lab.calls("dd"), 0);
}

#[test]
fn a_table_that_comes_out_wrong_is_put_back() {
    for spoils in [3, 450, 511] {
        let lab = Lab::new(16);
        let before = lab.sector0();
        lab.st.borrow_mut().spoils = Some(spoils);
        let e = lab.open(false).unwrap_err();
        assert!(e.why.contains("It was put back as it was"), "{e:?}");
        assert_eq!(lab.sector0(), before);
        assert_eq!(lab.calls("newfs") + lab.calls("dd"), 0);
    }
    // And when that fails too, nothing more is written, and the person is
    // told where the old sector is.
    let lab = Lab::new(16);
    let before = lab.sector0();
    lab.st.borrow_mut().spoils = Some(3);
    lab.st.borrow_mut().keeps_entry = true;
    let e = lab.open(false).unwrap_err();
    assert!(
        e.why.contains("couldn't be put back") && e.why.contains(SAVED_DIR),
        "{e:?}"
    );
    assert_eq!(lab.calls("newfs") + lab.calls("dd"), 0);
    let st = lab.st.borrow();
    let saved = st
        .config
        .iter()
        .find(|(k, _)| k.ends_with("/sector0"))
        .unwrap();
    assert_eq!(saved.1, &before);
    let ram = st.path(&format!("{}/stick-slice/sector0", crate::load::RUN_DIR));
    assert_eq!(std::fs::read(ram).unwrap(), before);
}

#[test]
fn each_failing_command_stops_it_with_its_own_words() {
    for (cmd, said) in [
        ("gpart add", "gpart: autofill: No space left on device"),
        (
            "newfs",
            "newfs: /dev/da0s4: failed to open disk for writing",
        ),
        (
            "tunefs -n",
            "tunefs: /dev/da0s4: failed to write superblock",
        ),
        ("mount -t ufs -o rw", "mount: /dev/da0s4: Device busy"),
    ] {
        let lab = Lab::new(16);
        lab.st.borrow_mut().fails.push((cmd.into(), 8, said.into()));
        let e = lab.open(false).unwrap_err();
        assert!(e.why.contains(said), "{e:?}");
        assert!(lab.st.borrow().mounts.is_empty());
        lab.st.borrow_mut().fails.clear();
        lab.restart(Left::All);
        lab.back_up("a");
    }
}

/// Another disk that takes the stick's name gets no write, whenever it does.
#[test]
fn a_stick_that_changes_under_it_gets_no_more_writes() {
    let lab = Lab::new(16);
    let plan = lab.look(false).unwrap();
    lab.st.borrow_mut().disks[0].1 = "ANOTHER".into();
    let e = plan.carry_out(&lab.sys(), &mut |_| {}).unwrap_err();
    assert!(e.why.contains("nothing was written"), "{e:?}");
    lab.nothing_written();
    for at in 1.. {
        let lab = Lab::new(9);
        lab.st.borrow_mut().swaps_at = Some(at);
        let Err(e) = lab.open(false) else {
            assert!(at > 8, "{at}");
            break;
        };
        assert!(e.why.contains("the stick changed"), "{at}: {e:?}");
        // (An unmount of what was mounted before is the only thing left.)
        let st = lab.st.borrow();
        let left = st
            .calls
            .iter()
            .rev()
            .take_while(|c| !c.starts_with("umount"))
            .count();
        // (newfs is three steps here, and one command.)
        assert!(st.steps <= at + 2, "{at}: {} steps, {left}", st.steps);
    }
}

#[test]
fn no_write_names_any_disk_but_the_stick() {
    let all = [
        Write::Add(4096),
        Write::Delete,
        Write::Zero(7),
        Write::Newfs,
        Write::JournalOff,
        Write::SoftUpdatesOff,
        Write::Fsck,
        Write::FsckAll,
        Write::Repair(None),
        Write::Repair(Some(192)),
        Write::Mount,
    ];
    for w in all {
        let argv = w.argv("da7");
        let devs: Vec<&String> = argv
            .iter()
            .filter(|a| a.contains("da7") || (a.contains("/dev/") && !a.contains("/dev/zero")))
            .collect();
        assert_eq!(devs.len(), 1, "{argv:?}");
        assert!(
            devs[0].ends_with("da7") || devs[0].ends_with("/dev/da7s4"),
            "{argv:?}"
        );
        // The disk's own device is never written: the root would go.
        assert!(!argv.iter().any(|a| a.ends_with("/dev/da7")), "{argv:?}");
    }
    // The PC's own disk is as it was after a whole run.
    let lab = Lab::new(16);
    lab.st.borrow().write("ada0", 0, &[0x5a; 4096]);
    let read =
        |lab: &Lab| crate::bytes::sha256_hex(&std::fs::read(lab.tree.p("/dev/ada0")).unwrap());
    let before = read(&lab);
    lab.back_up("a");
    assert_eq!(read(&lab), before);
}

#[test]
fn real_outputs_are_read() {
    assert_eq!(
        kernel_slice(CONFTXT, "da0", "da0s4"),
        Some((START, 4 << 21))
    );
    assert_eq!(kernel_slice(CONFTXT, "da1", "da0s4"), None);
    assert_eq!(disks_under(CONFTXT, "ufs/BACKOTTER-bcb1496d"), ["da0"]);
    assert_eq!(disks_under(CONFTXT, "ufs/BKOBACKUP"), ["da0"]);
    let mut img = vec![0u8; 131_072];
    img[65536..65536 + SUJ.len()].copy_from_slice(SUJ);
    assert_eq!(
        ufs_of(&MemSource(img.clone())),
        Some(Ufs {
            size: 2 * GIB,
            free_inodes: 262_651,
            soft_updates: true,
            journal: true,
            inodes_ready: false
        })
    );
    // Too large for where it is.
    assert!(
        matches!(held(&MemSource(img)), Held::Damaged(d) if d.what.contains("larger stick") && d.copy.is_none())
    );
}

#[test]
fn half_a_marker_is_no_file_of_anyones() {
    let t = Tree::new("slice4-names");
    t.file("/s/.snap/x", "")
        .file(&format!("/s/{MARK}.new"), "{");
    assert_eq!(tasks::names(&t.p("/s")).unwrap(), Vec::<String>::new());
    assert_eq!(tasks::marker_of(&t.p("/s")), Ok(None));
    t.file(&format!("/s/{MARK}"), "{}").file("/s/a", "");
    assert_eq!(tasks::names(&t.p("/s")).unwrap().len(), 2);
    assert!(tasks::marker_of(&t.p("/s")).is_err());
}

/// The main superblock gone, by one sector or with the first copy too, with
/// entry 4 and after a new image: never "it holds nothing".
#[test]
fn backups_without_their_main_superblock_are_not_formatted() {
    for (lost, copy) in [(8192, COPIES[0]), (40_000, COPIES[1])] {
        for reflash in [false, true] {
            let lab = Lab::new(16);
            lab.back_up("precious");
            lab.lose_superblock(lost);
            if reflash {
                lab.reflash();
            }
            lab.restart(Left::All);
            let plan = lab.look(false).unwrap();
            assert!(
                matches!(plan.state(), State::Damaged(d) if d.copy == Some(copy)),
                "{:?}",
                plan.state()
            );
            assert_eq!(plan.free_inodes(), None);
            let says = plan.says().join("\n");
            assert!(
                says.contains("damaged") && !says.contains("formatted"),
                "{says}"
            );
            lab.nothing_written();
            // Not repaired: asked again the next time, even twice.
            for _ in 0..2 {
                let r = lab.needs_repair();
                assert!(r.declined().contains("the deeper repair wasn't done"));
                assert!(r.says().iter().any(|l| l.contains("fsck_ffs -y")));
            }
            assert_eq!(lab.calls("newfs") + lab.calls("dd"), 0);
            assert_eq!(lab.calls("fsck_ffs"), 0);
            let done = lab.needs_repair().run(&lab.sys(), &mut |_| {}).unwrap();
            assert_eq!(lab.calls(&format!("fsck_ffs -y -b {copy} ")), 1);
            let (store, bad) = done
                .check(&lab.sys(), |t| Ok(tasks::unreadable(t)))
                .unwrap();
            assert_eq!(bad, Vec::<String>::new());
            let id = store.stick_id().to_string();
            store.close(&lab.sys()).unwrap();
            let st = lab.st.borrow();
            assert_eq!(st.slice4["precious"], b"precious");
            assert_eq!(mark_id(&st.slice4), id);
            // The copy brought newfs's soft updates back.
            assert_eq!(le32(&st.superblock(), 1312) & 0x4a, 0);
            assert!(!st.config.contains_key(&format!("{SAVED_DIR}/{KEEP}")));
            drop(st);
            assert_eq!(lab.look(false).unwrap().state(), &State::Ours);
        }
    }
}

#[test]
fn only_the_flag_wipes_damaged_backups_and_says_so() {
    let lab = Lab::new(16);
    lab.back_up("precious");
    lab.lose_superblock(8192);
    lab.restart(Left::All);
    let plan = lab.look(true).unwrap();
    let says = plan.says().join("\n");
    assert!(
        says.contains("WARNING") && says.contains("BackOtter backups, damaged"),
        "{says}"
    );
    assert!(says.contains("LOST") && !says.contains("nothing to wipe"));
    lab.open(true).unwrap().close(&lab.sys()).unwrap();
    assert!(!lab.st.borrow().slice4.contains_key("precious"));
    // Stopped before newfs, they are damaged backups still.
    let lab = Lab::new(16);
    lab.back_up("precious");
    lab.lose_superblock(8192);
    lab.restart(Left::All);
    lab.st.borrow_mut().cut_at = Some(1);
    assert!(lab.open(true).is_err());
    lab.restart(Left::All);
    assert_eq!(lab.look(false).unwrap().state().name(), "damaged");
}

/// Backups with another signature beside theirs, or larger than their place,
/// are `BackOtter`'s and damaged, not something foreign.
#[test]
fn damaged_backups_without_a_known_repair_are_refused_by_name() {
    let lab = Lab::new(16);
    lab.back_up("a");
    let fat = fat16(CONFIG.1 as u16, 1, "PHOTOS", &[]);
    lab.st.borrow().write("da0", START * 512, &fat[..512]);
    lab.restart(Left::All);
    let r = lab.refused(false);
    assert_eq!(r.code, "damaged");
    assert!(
        r.why.contains("BackOtter backups") && r.why.contains("PHOTOS"),
        "{r:?}"
    );
    for copy in [false, true] {
        let lab = Lab::new(16);
        lab.back_up("a");
        let st = lab.st.borrow();
        for at in COPIES.into_iter().chain([128]) {
            let mut b = st.superblock();
            b[1080..1088].copy_from_slice(&(1u64 << 40).to_le_bytes());
            st.write("da0", (START + at) * 512, &b);
        }
        for n in 3..96 {
            st.write("da0", START * 512 + (n << 27) + 98_304, &[0; 1536]);
        }
        drop(st);
        if copy {
            lab.lose_superblock(8192);
        }
        lab.restart(Left::All);
        let r = lab.refused(false);
        assert_eq!(r.code, "damaged");
        assert!(r.why.contains("larger stick's"), "{r:?}");
    }
}

#[test]
fn when_the_quick_repair_gives_up_the_deeper_one_waits_for_a_yes() {
    for (no_mount, rounds) in [(false, 1), (true, 1), (false, 2)] {
        let lab = Lab::new(16);
        let id = lab.back_up("precious");
        lab.back_up("spoilt");
        lab.restart(Left::All);
        {
            let mut st = lab.st.borrow_mut();
            (st.broken, st.no_mount) = (rounds, no_mount);
            st.loses = vec!["spoilt".into()];
        }
        let before = lab.st.borrow().slice4.clone();
        let r = lab.needs_repair();
        assert!(r.says().iter().any(|l| l.contains("RUN fsck_ffs MANUALLY")));
        drop(r);
        assert_eq!(lab.st.borrow().slice4, before);
        let done = lab.needs_repair().run(&lab.sys(), &mut |_| {}).unwrap();
        assert_eq!(lab.calls("fsck_ffs -y"), rounds as usize);
        assert_eq!(done.lost_found(), 1);
        assert!(done.says().iter().any(|l| l.contains("lost+found")));
        assert!(!done.output().is_empty());
        // The check sees the older backups, mounted, before anyone gets the
        // store.
        let (store, bad) = done
            .check(&lab.sys(), |top| {
                assert!(top.join("precious").is_file());
                Ok(vec!["spoilt".into()])
            })
            .unwrap();
        assert_eq!(bad, ["spoilt"]);
        assert_eq!(store.stick_id(), id);
        store.close(&lab.sys()).unwrap();
        assert_eq!(lab.calls("newfs"), 0);
    }
}

#[test]
fn a_repair_that_does_not_help_or_cannot_be_checked_gives_no_store() {
    let broken = |n| {
        let lab = Lab::new(16);
        lab.back_up("precious");
        lab.restart(Left::All);
        lab.st.borrow_mut().broken = n;
        lab
    };
    let lab = broken(9);
    let e = lab.needs_repair().run(&lab.sys(), &mut |_| {}).unwrap_err();
    assert!(e.why.contains("still damaged"), "{e:?}");
    assert_eq!(lab.calls("fsck_ffs -y"), 3);
    // The marker lost: no longer provably ours.
    let lab = broken(1);
    lab.st.borrow_mut().loses = vec![MARK.into()];
    let e = lab.needs_repair().run(&lab.sys(), &mut |_| {}).unwrap_err();
    assert!(e.why.contains("lost+found"), "{e:?}");
    assert!(lab.st.borrow().mounts.is_empty());
    // The caller's check fails.
    let lab = broken(1);
    let e = lab
        .needs_repair()
        .run(&lab.sys(), &mut |_| {})
        .unwrap()
        .check(&lab.sys(), |_| Err("no password".into()))
        .unwrap_err();
    assert!(e.why.contains("no password"), "{e:?}");
    assert!(lab.st.borrow().mounts.is_empty());
}

#[test]
fn another_disk_with_the_sticks_name_is_not_repaired() {
    let lab = Lab::new(16);
    lab.back_up("a");
    lab.restart(Left::All);
    lab.st.borrow_mut().broken = 1;
    let r = lab.needs_repair();
    lab.st.borrow_mut().disks[0].1 = "ANOTHER".into();
    let e = r.run(&lab.sys(), &mut |_| {}).unwrap_err();
    assert!(e.why.contains("the stick changed"), "{e:?}");
    assert_eq!(lab.calls("fsck_ffs -y"), 0);
}

/// Only fsck's own verdict on this stick is damage.
#[test]
fn a_swapped_or_silent_stick_is_not_called_damaged() {
    for (hangs, says) in [(true, "gave no answer"), (false, "the stick changed")] {
        let lab = Lab::new(16);
        lab.back_up("a");
        lab.restart(Left::All);
        {
            let mut st = lab.st.borrow_mut();
            if hangs {
                st.hangs.push("fsck_ffs".into());
            } else {
                st.broken = 1;
                st.swaps_on = Some("fsck_ffs".into());
            }
        }
        let e = lab.try_open(false).unwrap_err();
        assert!(e.why.contains(says), "{e:?}");
        for no in ["damage", "da0", "Nothing was backed up", "fsck_ffs -"] {
            assert!(!e.why.contains(no), "{no}: {e:?}");
        }
    }
    // One that can't be read isn't offered a repair.
    let lab = Lab::new(16);
    lab.back_up("a");
    lab.restart(Left::All);
    lab.st
        .borrow_mut()
        .fails
        .push(("fsck_ffs".into(), 8, "CANNOT READ BLK: 1234".into()));
    let e = lab.try_open(false).unwrap_err();
    assert!(e.why.contains("may be failing"), "{e:?}");
    // After a backup, nothing says that none was made.
    let lab = Lab::new(16);
    let store = lab.open(false).unwrap();
    lab.st.borrow_mut().broken = 1;
    let e = store.reopen(&lab.sys()).unwrap_err();
    assert!(
        e.why.contains("Don't rely") && !e.why.contains("No"),
        "{e:?}"
    );
}

#[test]
fn the_table_of_a_swapped_stick_is_not_put_back() {
    // Swapped while gpart ran, and its first sector isn't as it should be.
    let lab = Lab::new(16);
    lab.st.borrow_mut().spoils = Some(3);
    lab.st.borrow_mut().swaps_on = Some("gpart add".into());
    let e = lab.open(false).unwrap_err();
    assert!(e.why.contains("couldn't be looked at again"), "{e:?}");
    assert_eq!((lab.calls("gpart add"), lab.calls("gpart delete")), (1, 0));
    // Swapped before gpart ran: that stick's sector 0 is its own.
    let lab = Lab::new(16);
    lab.st.borrow_mut().swaps_on = Some("umount".into());
    let s = lab.sector0();
    lab.look(false).unwrap();
    let e = lab.open(false).unwrap_err();
    assert!(e.why.contains("the stick changed"), "{e:?}");
    assert_eq!((lab.calls("gpart add"), lab.calls("gpart delete")), (0, 0));
    assert_eq!(lab.sector0(), s);
    // The same stick, whose table somebody else changed before gpart ran.
    let lab = Lab::new(16);
    lab.st.borrow_mut().scribbles_on = Some("umount".into());
    let e = lab.open(false).unwrap_err();
    assert!(e.why.contains("the stick changed"), "{e:?}");
    assert_eq!((lab.calls("gpart add"), lab.calls("gpart delete")), (0, 0));
}

/// Formatting an empty `BKOBACKUP` again, stopped anywhere, doesn't leave
/// what looks like damaged backups.
#[test]
fn an_empty_partition_4_can_be_stopped_while_it_is_formatted_again() {
    cut_everywhere_from(5, &|lab| {
        lab.back_up("a");
        lab.st.borrow_mut().slice4.clear();
        lab.restart(Left::All);
        assert_eq!(lab.look(false).unwrap().state(), &State::Stopped);
    });
}

#[test]
fn a_stick_json_that_is_missing_is_written_again() {
    // A cut between FAT's two halves of the rename, in a stick in use.
    let cut = |lab: &Lab, file: Option<&[u8]>| {
        lab.restart(Left::All);
        let mut c = lab.st.borrow().config.clone();
        let json = c.remove("backotter/stick.json").unwrap();
        c.insert("backotter/stick.json.new".into(), json);
        if let Some(f) = file {
            c.insert("backotter/stick.json".into(), f.to_vec());
        }
        lab.st.borrow_mut().set_config(c);
    };
    for half in [None, Some(&b"{\"form"[..])] {
        let lab = Lab::new(16);
        let id = lab.back_up("a");
        cut(&lab, half);
        assert_eq!(lab.back_up("b"), id);
        let st = lab.st.borrow();
        let json = json_of(&st.config["backotter/stick.json"]).unwrap();
        assert_eq!(json.get_str("stick_id"), Some(id.as_str()));
        assert!(!st.config.contains_key("backotter/stick.json.new"));
    }
    // When that fails, the good one is as it was.
    let lab = Lab::new(16);
    cut(&lab, None);
    let mut c = lab.st.borrow().config.clone();
    c.insert("backotter/stick.json/in-the-way".into(), b"x".to_vec());
    lab.st.borrow_mut().set_config(c.clone());
    let e = lab.open(false).unwrap_err();
    assert!(e.why.contains("stick.json can't be written"), "{e:?}");
    let new = "backotter/stick.json.new";
    assert_eq!(lab.st.borrow().config[new], c[new]);
    // And a cut at any write of that leaves a good one.
    cut_everywhere_from(1, &|lab| {
        lab.back_up("a");
        cut(lab, None);
    });
}

#[test]
fn the_note_about_older_backups_goes_when_they_are_taken_over() {
    let lab = Lab::new(16);
    let id = lab.back_up("a");
    // Stopped after the marker was written and before the note went.
    let note = format!("{{\"format\": \"{KEEP_FORMAT}\", \"schema\": 1, \"stick_id\": \"{id}\"}}");
    let mut c = lab.st.borrow().config.clone();
    c.insert(format!("{SAVED_DIR}/{KEEP}"), note.into_bytes());
    lab.st.borrow_mut().set_config(c);
    lab.restart(Left::All);
    assert_eq!(lab.look(false).unwrap().state(), &State::Ours);
    lab.back_up("b");
    let st = lab.st.borrow();
    assert!(!st.config.keys().any(|k| k.ends_with(KEEP)));
    assert!(st.slice4.contains_key("a"));
}

#[test]
fn a_stop_signal_at_any_write_closes_everything_and_the_next_run_goes_on() {
    for at in 1.. {
        let lab = Lab::new(9);
        lab.st.borrow_mut().signal_at = Some(at);
        let sys = lab.sys();
        let (r, sig, closed) = guarded(&sys, || lab.try_open(false));
        closed.unwrap();
        assert!(lab.st.borrow().mounts.is_empty(), "{at}");
        if sig.is_none() {
            r.unwrap();
            assert!(at > 8, "{at}");
            break;
        }
        assert_eq!(sig, Some(15));
        if let Err(e) = r {
            assert!(e.why.contains("SIGTERM"), "{at}: {e:?}");
        }
        lab.st.borrow_mut().signal_at = None;
        lab.back_up("a");
    }
    // What F left open is closed.
    let lab = Lab::new(16);
    let (store, sig, closed) = guarded(&lab.sys(), || lab.open(false).unwrap());
    assert_eq!((sig, closed), (None, Ok(())));
    assert_eq!(store.at(), AT);
    assert!(lab.st.borrow().mounts.is_empty());
}

#[test]
fn the_room_for_more_files_is_counted() {
    let lab = Lab::new(16);
    // 12 GiB, one inode for 512 KiB.
    assert_eq!(lab.look(false).unwrap().free_inodes(), Some(24_576));
    let store = lab.open(false).unwrap();
    assert_eq!(
        store.free(&lab.sys()),
        Some(Free {
            bytes: 26_984_032 * 1024,
            inodes: 57_333
        })
    );
    store.close(&lab.sys()).unwrap();
    let st = lab.st.borrow();
    let mut b = st.superblock();
    b[1024..1032].copy_from_slice(&7u64.to_le_bytes());
    st.put_superblock(&b);
    drop(st);
    let plan = lab.look(false).unwrap();
    assert_eq!(plan.free_inodes(), Some(7));
    let doc = plan.document().build();
    assert_eq!(
        doc.at(&["slice", "free_inodes"]).and_then(Value::as_u64),
        Some(7)
    );
}

/// A child of `run_said` doesn't get the terminal's Ctrl-C.
#[test]
fn a_command_that_writes_has_its_own_process_group() {
    let r = crate::sys::RealRunner {
        timeout: std::time::Duration::from_secs(30),
    };
    let line = "ps -o pgid= -p $$; echo $$";
    let (n, said) = r
        .run_said("sh", &["-c", line], std::time::Duration::from_secs(30))
        .unwrap();
    let w: Vec<&str> = said.split_whitespace().collect();
    assert_eq!((n, w.len()), (0, 2), "{said}");
    assert_eq!(w[0], w[1]);
}
