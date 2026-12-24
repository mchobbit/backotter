//! Tests only: "The marks" of docs/design/layload.md, walked through on two
//! stand-in disks.  A restore, each stage of it run by load, stopped in it or
//! done by hand, and then whatever somebody may run on the disk next: without
//! --erase nothing that was finished is made anew, and two backups' files
//! never come together.

use super::*;
use crate::load::Stage;
use crate::load::commands::Cmd;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What / is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum On {
    /// Partition 3 itself.
    Partition,
    /// An md array that holds what it held when it is made again.
    Array,
    /// A LUKS container, whose content is noise once it is made again.
    Luks,
}

const ON: [On; 3] = [On::Partition, On::Array, On::Luks];
const JSON: [&[&str]; 2] = [&[], &["--json"]];
const DISKS: [&str; 2] = ["vdb", "vdc"];
/// How much of a container is its header, and where the data of an array
/// starts on its member here: FAR, as far as the partition stage's wipe goes
/// (`Disks::work`), would only make the tests slow.
const HEADER: usize = 32 << 10;
const DATA: usize = 96 << 10;

/// Two target disks, and a machine's backups A and B to restore onto them.
/// The commands are stood in for, and by hand it's the same ones.
struct Disks {
    t: Tree,
    s: Sys,
    lay: Layout,
    on: On,
    parts: &'static [(u32, u32, u32)],
    /// What is where each partition (vdb1) is, whatever the table says.
    raw: RefCell<BTreeMap<String, Vec<u8>>>,
    /// What the array or the container on a disk (vdb) holds.
    inside: RefCell<BTreeMap<String, Vec<u8>>>,
    /// The disk whose array or container is open, and the one mounted.
    open: RefCell<Option<String>>,
    mounted: RefCell<Option<String>>,
    /// Where a run stops, once: the first command with this in it, before
    /// its work or (true) after some of it.
    stop: Cell<Option<(&'static str, bool)>>,
    /// Counts what was made, as no two file systems are the same.
    made: Cell<u8>,
}

impl Disks {
    /// Each disk used, by an older restore, where USED.
    fn new(name: &str, on: On, serials: [&str; 2], used: bool) -> Self {
        let r = match on {
            On::Partition => Rescue::plain(name),
            On::Array => Rescue::array(name, DATA as u64),
            On::Luks => {
                let l = sample::luks_keyfile().replacen(
                    r#""key_file": "/etc/keys/root.key""#,
                    r#""key_file": null"#,
                    1,
                );
                Rescue::new(name, &l, &PARTS, 0)
            }
        };
        let r = r.with_serials();
        r.t.file("/usr/sbin/cryptsetup", "");
        let d = Self {
            t: r.t,
            s: r.s,
            lay: r.lay,
            on,
            parts: if on == On::Array { &PARTS[2..] } else { &PARTS },
            raw: RefCell::default(),
            inside: RefCell::default(),
            open: RefCell::default(),
            mounted: RefCell::default(),
            stop: Cell::default(),
            made: Cell::default(),
        };
        for (i, (disk, serial)) in DISKS.into_iter().zip(serials).enumerate() {
            d.t.disk(disk, &format!("253:{}", 16 * (i + 1)), &[], 512)
                .file(&format!("/sys/block/{disk}/size"), "33554432\n")
                .file(&format!("/sys/block/{disk}/serial"), format!("{serial}\n"));
            d.table(disk, used);
            if used {
                for s in [Stage::Assemble, Stage::Format, Stage::Mount] {
                    d.by_hand(disk, s);
                }
                d.copy(disk, "O", true);
                d.by_hand(disk, Stage::Close);
            }
        }
        d
    }

    /// Writes DISK's table, or (not THERE) wipes it.
    fn table(&self, disk: &str, there: bool) {
        let mut table = vec![0u8; 512];
        if there {
            table[440..444].copy_from_slice(&0x1f2e_3d4cu32.to_le_bytes());
            for &(n, start, len) in self.parts {
                let at = n as usize - 1;
                crate::parttable::build::mbr_entry(&mut table, at, 0, 0x83, start, len);
            }
        }
        self.t.file(&format!("/dev/{disk}"), &table);
        let major = 16 * (1 + DISKS.iter().position(|d| *d == disk).unwrap());
        for &(n, start, len) in self.parts {
            let p = format!("{disk}{n}");
            if there {
                let dev = format!("253:{}", major + n as usize);
                self.t
                    .partition(disk, &p, &dev, n, start.into(), len.into(), &table);
                let is = self.raw.borrow().get(&p).cloned().unwrap_or_default();
                self.t.file(&format!("/dev/{p}"), is);
            } else {
                let _ = std::fs::remove_file(self.t.p(&format!("/dev/{p}")));
                let _ = std::fs::remove_dir_all(self.t.p(&format!("/sys/block/{disk}/{p}")));
            }
        }
    }

    /// The disks come up under each other's names; SERIALS were theirs.
    fn swap(&self, serials: [&str; 2]) {
        let other = |p: &str| match p.strip_prefix("vdb") {
            Some(n) => format!("vdc{n}"),
            None => p.replacen("vdc", "vdb", 1),
        };
        for all in [&self.raw, &self.inside] {
            let was = all.take();
            all.replace(was.into_iter().map(|(p, is)| (other(&p), is)).collect());
        }
        let there = DISKS.map(|d| self.s.exists(&format!("/dev/{d}3")));
        for (i, disk) in DISKS.into_iter().enumerate() {
            let serial = format!("{}\n", serials[1 - i]);
            self.t.file(&format!("/sys/block/{disk}/serial"), serial);
            self.table(disk, there[1 - i]);
        }
    }

    /// BYTES are what is in partition P (vdb1).
    fn put(&self, p: &str, bytes: Vec<u8>) {
        if self.s.exists(&format!("/dev/{p}")) {
            self.t.file(&format!("/dev/{p}"), &bytes);
        }
        self.raw.borrow_mut().insert(p.into(), bytes);
    }

    /// What / holds on DISK, open or not.
    fn root(&self, disk: &str) -> Vec<u8> {
        let (from, key) = match self.on {
            On::Partition => (&self.raw, format!("{disk}3")),
            _ => (&self.inside, disk.to_string()),
        };
        from.borrow().get(&key).cloned().unwrap_or_default()
    }

    /// BYTES are what / holds on DISK.
    fn set_root(&self, disk: &str, bytes: Vec<u8>) {
        if self.on == On::Partition {
            return self.put(&format!("{disk}3"), bytes);
        }
        // Encrypted, nothing of it is recognised, but it is there.
        let (head, key) = match self.on {
            On::Luks => (HEADER, 0x5a),
            _ => (DATA, 0),
        };
        let p = format!("{disk}3");
        let mut is = self.raw.borrow()[&p].clone();
        is.resize(head, 0);
        is.extend(bytes.iter().map(|b| b ^ key));
        self.put(&p, is);
        self.inside.borrow_mut().insert(disk.into(), bytes);
        self.show(disk);
    }

    /// DISK's array or container shows what it holds, where it is open.
    fn show(&self, disk: &str) {
        if self.open.borrow().as_deref() == Some(disk) {
            self.t
                .file(&format!("/dev/{}", self.kname()), self.root(disk));
        }
    }

    /// The kernel's name for the array or the container, once it is open.
    fn kname(&self) -> &'static str {
        if self.on == On::Array {
            "md127"
        } else {
            "dm-0"
        }
    }

    /// DISK's array or container (None: neither's) is the one that is open,
    /// as the kernel and udev show it: its node a link to the device, which
    /// has the partition under it.
    fn opened(&self, disk: Option<&str>) {
        if self.on == On::Partition {
            return;
        }
        let (node, name) = (self.node(DISKS[0]), self.kname());
        let block = format!("/sys/block/{name}");
        for d in DISKS {
            let _ = std::fs::remove_file(self.t.p(&holder(d, name)));
        }
        for p in [node.as_str(), &format!("/dev/{name}")] {
            let _ = std::fs::remove_file(self.t.p(p));
        }
        let _ = std::fs::remove_dir_all(self.t.p(&block));
        *self.open.borrow_mut() = disk.map(Into::into);
        let Some(disk) = disk else { return };
        let array = self.on == On::Array;
        self.t
            .disk(name, if array { "9:127" } else { "252:0" }, &[], 512)
            .file(&format!("{block}/size"), "27000000\n")
            .file(&format!("{block}/slaves/{disk}3"), "")
            .file(&holder(disk, name), "")
            .symlink(&node, &format!("../{name}"));
        if !array {
            let uuid = "CRYPT-LUKS2-a3a3a3a3000040008000000000000003-cryptroot\n";
            self.t
                .file(&format!("{block}/dm/name"), "cryptroot\n")
                .file(&format!("{block}/dm/uuid"), uuid);
        }
        self.show(disk);
    }

    /// The device / is on, on DISK.
    fn node(&self, disk: &str) -> String {
        match self.on {
            On::Partition => format!("/dev/{disk}3"),
            On::Array => "/dev/md/0".into(),
            On::Luks => "/dev/mapper/cryptroot".into(),
        }
    }

    /// The disk that has NODE, where it's there.
    fn disk_of(&self, node: &str) -> Result<String, String> {
        let gone = || format!("{node}: No such file or directory");
        if !self.s.exists(node) {
            return Err(gone());
        }
        let by_name = DISKS.iter().find(|d| node[5..].starts_with(**d));
        let open = self.open.borrow().clone();
        by_name.map(ToString::to_string).or(open).ok_or_else(gone)
    }

    /// IMG, unlike any made before.
    fn unlike(&self, mut img: Vec<u8>, at: usize) -> Vec<u8> {
        self.made.set(self.made.get().wrapping_add(1));
        img[at] = self.made.get();
        img
    }

    /// What the command C does here.
    fn step(&self, c: &Cmd) -> Result<Vec<String>, String> {
        let w = c.argv.join(" ");
        let stop = self.stop.get().filter(|(at, _)| w.contains(at));
        if stop.is_some() {
            self.stop.set(None);
        }
        if let Some((_, false)) = stop {
            return Err("it failed".into());
        }
        self.work(c, &w, stop.is_some())?;
        match stop {
            None => Ok(Vec::new()),
            Some(_) => Err("it failed part way".into()),
        }
    }

    /// `step`'s work; only some of a copy's when STOPS.
    fn work(&self, c: &Cmd, w: &str, stops: bool) -> Result<(), String> {
        let last = w.rsplit(' ').next().unwrap_or_default();
        let busy = |disk: &str| {
            let on = [&self.open, &self.mounted];
            if on.iter().any(|x| x.borrow().as_deref() == Some(disk)) {
                return Err(format!("/dev/{disk}: Device or resource busy"));
            }
            Ok(())
        };
        let prog = c.argv.first().map_or("", String::as_str);
        match prog {
            "wipefs" => {
                let disk = self.disk_of(last)?;
                busy(&disk)?;
                self.table(&disk, false);
            }
            "sfdisk" => self.table(&self.disk_of(last)?, true),
            "dd" if w.contains("if=/dev/zero of=/dev/vd") => {
                let n = |k: &str| {
                    let x = c.argv.iter().find_map(|x| x.strip_prefix(k))?;
                    let (x, by) = x.strip_suffix('M').map_or((x, 1), |x| (x, 1 << 20));
                    Some(x.parse::<u64>().unwrap() * by)
                };
                let disk = c.argv.iter().find_map(|x| x.strip_prefix("of=/dev/"));
                let (disk, bs) = (disk.unwrap(), n("bs=").unwrap());
                let from = n("seek=").unwrap_or(0) * bs;
                let zeroed = from..from + n("count=").unwrap() * bs;
                for &(i, start, _) in self.parts {
                    let at = u64::from(start) * 512;
                    if zeroed.contains(&at) {
                        self.put(&format!("{disk}{i}"), Vec::new());
                    }
                    let data = if self.on == On::Array { FAR } else { 0 };
                    if i == 3 && zeroed.contains(&(at + data)) {
                        self.inside.borrow_mut().remove(disk);
                    }
                }
            }
            "mdadm" if w.contains("--create") => {
                let disk = self.disk_of(last)?;
                busy(&disk)?;
                if self.open.borrow().is_some() {
                    return Err("another disk's is open".into());
                }
                let mut sb = crate::probe::md::sample::v1(DATA, 4096, "deb13:0", 1, 0, 0);
                let sectors = DATA as u64 / 512;
                sb[4096 + 128..][..8].copy_from_slice(&sectors.to_le_bytes());
                let sb = self.unlike(with_uuid(sb, 4096 + 16, MD), 0);
                self.put(&format!("{disk}3"), sb);
                self.set_root(&disk, self.root(&disk));
                if !stops {
                    self.opened(Some(&disk));
                }
            }
            "cryptsetup" if w.contains("luksFormat") => {
                let disk = self.disk_of(last)?;
                busy(&disk)?;
                let uuid = "a3a3a3a3-0000-4000-8000-000000000003";
                let mut img = crate::probe::luks::sample::luks2(uuid, "");
                img.truncate(HEADER);
                self.inside.borrow_mut().remove(&disk);
                self.put(&format!("{disk}3"), self.unlike(img, HEADER - 1));
            }
            _ if w.contains("mdadm --assemble") || w.contains("cryptsetup open") => {
                let part = w.split("/dev/vd").nth(1).unwrap();
                let disk = format!("vd{}", &part[..1]);
                if self.raw.borrow()[&format!("{disk}3")].is_empty() {
                    return Err("nothing is there to open".into());
                }
                let is_open = self.open.borrow().clone();
                if is_open.is_some_and(|x| x != disk) {
                    return Err("another disk's is open".into());
                }
                self.opened(Some(&disk));
            }
            "mke2fs" | "mkswap" | "mkfs.btrfs" => {
                let node = c.argv.iter().rfind(|x| x.starts_with("/dev/")).unwrap();
                let disk = self.disk_of(node)?;
                if self.mounted.borrow().as_deref() == Some(disk.as_str()) {
                    return Err(format!("{node} is mounted"));
                }
                if prog == "mke2fs" {
                    let img = crate::probe::ext::sample::image(0, 0, 0, "");
                    let uuid = "0b0e2c6e-1111-4222-8333-444455556666";
                    let img = self.unlike(with_uuid(img, 1024 + 104, uuid), 0);
                    self.put(&node[5..], img);
                } else if prog == "mkswap" {
                    let img = crate::probe::misc::sample::swap(16, "");
                    let uuid = "5e5e5e5e-0000-4000-8000-000000000002";
                    self.put(&node[5..], with_uuid(img, 1036, uuid));
                } else {
                    let mut img = crate::probe::btrfs::sample::image("", 0);
                    img.truncate(0x11000);
                    self.set_root(&disk, self.unlike(with_uuid(img, 0x10020, ROOT), 0));
                }
            }
            "mount" if last == "/mnt/bko-target" => {
                let node = &c.argv[c.argv.len() - 2];
                self.mount(&self.disk_of(node)?, node);
            }
            _ if w.contains("umount") && last == "/mnt/bko-target"
                || w.contains("then umount --recursive /mnt/bko-target;") =>
            {
                self.t.file("/proc/self/mountinfo", "");
                let _ = std::fs::remove_dir_all(self.t.p("/mnt/bko-target"));
                *self.mounted.borrow_mut() = None;
            }
            _ if w.contains("mdadm --stop") || w.contains("cryptsetup close") => {
                if let Some(disk) = self.open.borrow().as_ref() {
                    busy_tree(&self.mounted, disk)?;
                }
                self.opened(None);
            }
            _ if c.archiver && !w.contains(" restore --help ") => {
                let disk = self.mounted.borrow().clone().ok_or("nothing is mounted")?;
                self.copy(&disk, if w.contains(B) { "B" } else { "A" }, !stops);
            }
            _ => {}
        }
        Ok(())
    }

    fn mount(&self, disk: &str, node: &str) {
        let boot = match self.on {
            On::Array => String::new(),
            _ => format!("37 36 253:1 / /mnt/bko-target/boot rw,relatime - ext4 /dev/{disk}1 rw\n"),
        };
        self.t.file(
            "/proc/self/mountinfo",
            format!("36 35 0:44 / /mnt/bko-target rw,relatime - btrfs {node} rw\n{boot}"),
        );
        *self.mounted.borrow_mut() = Some(disk.into());
        self.t
            .dir("/mnt/bko-target/boot")
            .dir("/mnt/bko-target/etc");
        self.add(disk, "[mounted]");
    }

    /// Writes TEXT into DISK's file systems.
    fn add(&self, disk: &str, text: &str) {
        let boot = self.boot(disk);
        if let Some(boot) = boot.filter(|_| self.on != On::Array) {
            self.put(&format!("{disk}1"), [&boot, text.as_bytes()].concat());
        }
        self.set_root(disk, [&self.root(disk), text.as_bytes()].concat());
        self.tree(disk);
    }

    /// The tree shows what / holds on DISK, mounted there.
    fn tree(&self, disk: &str) {
        for x in self.files(disk).chars() {
            self.t.file(&format!("/mnt/bko-target/etc/of-{x}"), "x");
        }
        if self.whole(disk) {
            self.t
                .file("/mnt/bko-target/etc/fstab", "")
                .file("/mnt/bko-target/etc/os-release", "ID=debian\n");
        }
    }

    /// The backup X is copied into DISK's /, or (not WHOLE) some of it.
    fn copy(&self, disk: &str, x: &str, whole: bool) {
        let all = if whole { "[all]" } else { "" };
        self.add(disk, &format!("[files of {x}]{all}"));
    }

    fn has(&self, disk: &str, what: &str) -> bool {
        let root = self.root(disk);
        root.windows(what.len()).any(|w| w == what.as_bytes())
    }

    fn whole(&self, disk: &str) -> bool {
        self.has(disk, "[all]")
    }

    /// Whose files DISK's / holds: "O" the older restore's.
    fn files(&self, disk: &str) -> String {
        let of = |x: &&str| self.has(disk, &format!("[files of {x}]"));
        ["O", "A", "B"].into_iter().filter(of).collect()
    }

    /// What S does on DISK, done by hand: the backup copied is A.
    fn by_hand(&self, disk: &str, s: Stage) {
        let run = |w: &str| {
            let c = Cmd::new(&w.split(' ').collect::<Vec<_>>());
            self.work(&c, w, false)
                .unwrap_or_else(|e| panic!("{w}: {e}"));
        };
        let is_open = self.open.borrow().is_some();
        match s {
            Stage::Partition => {
                run(&format!("dd if=/dev/zero of=/dev/{disk} bs=1M count=16384"));
                run(&format!("sfdisk /dev/{disk}"));
            }
            Stage::Assemble if is_open => {}
            Stage::Assemble if self.on == On::Luks => {
                let p = format!("{disk}3");
                if self.raw.borrow().get(&p).is_none_or(Vec::is_empty) {
                    run(&format!("cryptsetup luksFormat /dev/{p}"));
                }
                run(&format!("cryptsetup open /dev/{p} cryptroot"));
            }
            Stage::Assemble if self.on == On::Array => {
                run(&format!("mdadm --create /dev/md/0 /dev/{disk}3"));
            }
            Stage::Format => {
                if self.on != On::Array {
                    run(&format!("mke2fs /dev/{disk}1"));
                    run(&format!("mkswap /dev/{disk}2"));
                }
                run(&format!("mkfs.btrfs {}", self.node(disk)));
            }
            Stage::Mount => run(&format!("mount {} /mnt/bko-target", self.node(disk))),
            Stage::Restore => self.copy(disk, "A", true),
            Stage::Close => {
                run("umount /mnt/bko-target");
                run("mdadm --stop /dev/md/0");
            }
            _ => {}
        }
    }

    /// `load` onto DISK, with --snapshot SNAP and A: its exit, its output and
    /// standard error, and the commands it ran.
    fn go(&self, disk: &str, snap: &str, a: &[&str]) -> (u8, String, Vec<String>) {
        let mut o = opts(snap, a);
        o.maps = vec![("vda".into(), disk.into())];
        if self.on == On::Luks {
            let key = opts(snap, &["--key-file", "cryptroot=/k/pw"]);
            o.key_files = key.key_files;
        }
        let ran = RefCell::new(Vec::new());
        let (code, out, err) = run_with(&self.lay, &o, &self.s, &o.stages(), &|c, _, _| {
            ran.borrow_mut().push(c.argv.join(" "));
            self.step(c)
        });
        (code, out + &err, ran.into_inner())
    }

    fn ok(&self, disk: &str, snap: &str, a: &[&str]) -> Result<(), String> {
        let (code, text, _) = self.go(disk, snap, a);
        right(code == EXIT_OK, || {
            format!("{disk} {a:?}: exit {code}: {text}")
        })
    }

    /// `load` onto DISK without --erase, whatever it ends with: what was
    /// finished there stays as it was, a copy adds its own backup's files to
    /// nobody else's, and a snapshot to go on with is the one there.
    fn try_it(&self, disk: &str, snap: &str, a: &[&str]) -> Result<(), String> {
        let was = DISKS.map(|d| (d, self.finished(d), self.root(d), self.boot(d)));
        let (code, text, ran) = self.go(disk, snap, a);
        let say = |what: &str| format!("{disk} {} {a:?}: exit {code}: {what}: {text}", &snap[..4]);
        for (d, finished, root, boot) in was {
            let files = self.files(d);
            right(files.len() < 2, || say(&format!("{files} on {d}")))?;
            let same = self.root(d) == root && self.boot(d) == boot;
            let grew = |now: &[u8], was: &[u8]| now.starts_with(was);
            let kept = grew(&self.root(d), &root)
                && grew(&self.boot(d).unwrap_or_default(), &boot.unwrap_or_default());
            right(same || d == disk && (kept || !finished), || {
                say(&format!("{d} made anew"))
            })?;
        }
        let there = self.files(disk);
        let of = if snap == B { "B" } else { "A" };
        right(code != EXIT_OK || !copied(&ran) || there == of, || {
            say(&format!("{there} there"))
        })?;
        for (id, x) in [(A, "A"), (B, "B")] {
            let named = text.contains(&format!("--snapshot {}", &id[..8]));
            right(!named || there == x, || say(&format!("{there} there")))?;
        }
        Ok(())
    }

    /// Whether a restore since the older one's finished on DISK.
    fn finished(&self, disk: &str) -> bool {
        self.whole(disk) && self.files(disk) != "O"
    }

    /// What /boot holds on DISK.
    fn boot(&self, disk: &str) -> Option<Vec<u8>> {
        self.raw.borrow().get(&format!("{disk}1")).cloned()
    }

    /// Lets go of what is open on the disks, as somebody would by hand.
    fn let_go(&self) {
        let (open, mounted) = (self.open.borrow().clone(), self.mounted.borrow().clone());
        if let Some(disk) = mounted.or(open) {
            self.by_hand(&disk, Stage::Close);
        }
    }
}

fn right(ok: bool, say: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(say()) }
}

/// Where DISK's third partition has the device NAME among its holders.
fn holder(disk: &str, name: &str) -> String {
    format!("/sys/block/{disk}/{disk}3/holders/{name}")
}

/// Whether the tree of DISK is still MOUNTED.
fn busy_tree(mounted: &RefCell<Option<String>>, disk: &str) -> Result<(), String> {
    if mounted.borrow().as_deref() == Some(disk) {
        return Err("the array or the container is mounted".into());
    }
    Ok(())
}

/// How a stage came to its end.
#[derive(Clone, Copy, Debug)]
enum By {
    Load,
    Hand,
    /// Load's stopped at this command, before its work or after some; then
    /// load's again.
    Again(&'static str, bool),
    /// The same, and the rest by hand.
    Rest(&'static str, bool),
}

/// The ways through a restore's stages.
fn ways(on: On) -> [Vec<By>; 7] {
    use By::{Again, Hand, Load, Rest};
    [
        vec![
            Load,
            Hand,
            Again("sfdisk ", true),
            Rest("sfdisk ", false),
            Rest("sfdisk ", true),
        ],
        match on {
            On::Partition => vec![Load],
            On::Array => vec![Load, Hand, Rest("mdadm --create", true)],
            On::Luks => vec![
                Load,
                Hand,
                Again("cryptsetup open", false),
                Rest("cryptsetup open", false),
                Rest("cryptsetup open", true),
            ],
        },
        vec![
            Load,
            Hand,
            Again("mkfs.btrfs", false),
            Again("mkfs.btrfs", true),
            Rest("mkfs.btrfs", false),
        ],
        vec![Load, Hand],
        vec![
            Load,
            Hand,
            Again("rustic-bko", true),
            Rest("rustic-bko", false),
            Rest("rustic-bko", true),
        ],
        vec![Load, Hand],
        vec![Load, Hand],
    ]
}

const STAGES: [Stage; 7] = [
    Stage::Partition,
    Stage::Assemble,
    Stage::Format,
    Stage::Mount,
    Stage::Restore,
    Stage::Boot,
    Stage::Close,
];

/// A's restore onto vdb, each of STAGES the way HOW says, with JSON.  --erase
/// names the disk where load can't know for its own what is there: where its
/// partition stage hasn't run, and in an array that somebody else made.
fn restore(d: &Disks, how: &[By], json: &[&str]) -> Result<(), String> {
    let by_hand = |i: usize| matches!(how[i], By::Hand | By::Rest(..));
    for (s, by) in STAGES.into_iter().zip(how) {
        let run = [&["--only", s.name(), "--commit"][..], json].concat();
        let mut unknown = matches!(how[0], By::Hand);
        let is_load = !matches!(by, By::Hand);
        if s == Stage::Format && d.on == On::Array && by_hand(1) && is_load {
            let (code, text, _) = d.go("vdb", A, &run);
            let refused = code == EXIT_PLAN_PROBLEMS;
            right(refused || code == EXIT_OK, || {
                format!("{s:?}: exit {code}: {text}")
            })?;
            unknown |= refused;
        }
        let erase = [&["--erase", "/dev/vdb"][..], &run].concat();
        if let By::Again(at, after) | By::Rest(at, after) = *by {
            d.stop.set(Some((at, after)));
            let first = if unknown || s == Stage::Partition {
                &erase
            } else {
                &run
            };
            let (code, text, _) = d.go("vdb", A, first);
            right(code == EXIT_FAILED, || {
                format!("{s:?}: exit {code}: {text}")
            })?;
        }
        match by {
            By::Hand | By::Rest(..) => d.by_hand("vdb", s),
            By::Load if s == Stage::Partition => d.ok("vdb", A, &erase)?,
            // (Its partition stage isn't done, so neither is close.)
            By::Load if s == Stage::Close && by_hand(0) => _ = d.go("vdb", A, &erase),
            _ => d.ok("vdb", A, if unknown { &erase } else { &run })?,
        }
    }
    right(d.files("vdb") == "A" && d.open.borrow().is_none(), || {
        format!("{} there, {:?} open", d.files("vdb"), d.open)
    })
}

/// Every stage that writes, and open.
const LOADS: [&str; 8] = [
    "partition",
    "assemble",
    "format",
    "mount",
    "restore",
    "boot",
    "close",
    "open",
];

/// What somebody may run next, without --erase.
const NEXT: [[&str; 2]; 12] = [
    ["--through", "mount"],
    ["--only", "assemble"],
    ["--only", "format"],
    ["--only", "partition"],
    ["--only", "close"],
    ["--through", "restore"],
    ["--through", "close"],
    ["--only", "open"],
    ["--only", "format"],
    ["--only", "mount"],
    ["--only", "restore"],
    ["--only", "close"],
];

/// Runs CASE with every STEP-th number below ALL, and lists what went wrong.
fn each(all: usize, step: usize, case: impl Fn(usize) -> Result<(), String> + Sync) {
    let next = AtomicUsize::new(0);
    let wrong = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(step, Ordering::Relaxed);
                    if i >= all {
                        break;
                    }
                    if let Err(e) = case(i) {
                        wrong.lock().unwrap().push(e);
                    }
                }
            });
        }
    });
    let wrong = wrong.into_inner().unwrap();
    let lines: Vec<&str> = wrong.iter().filter_map(|x| x.lines().next()).collect();
    let first = wrong.first().map_or("", String::as_str);
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}\n\n{first}",
        wrong.len(),
        all.div_ceil(step),
        lines.join("\n")
    );
}

/// Every way through a restore, one in STEP of them, and then each of `NEXT`:
/// with either backup and with --json and without, or (not the whole) one
/// of these each way.
fn walk(on: On, step: usize) {
    let ways = ways(on);
    each(ways.iter().map(Vec::len).product(), step, |i| {
        let mut left = i;
        let mut nth = |w: &Vec<By>| {
            let by = w[left % w.len()];
            left /= w.len();
            by
        };
        let how: Vec<By> = ways.iter().map(&mut nth).collect();
        let runs = [(A, false), (B, true), (A, true), (B, false)];
        let runs = if step == 1 {
            &runs[..]
        } else {
            &runs[i % 4..=i % 4]
        };
        walked(on, &how, runs).map_err(|e| format!("{on:?} {how:?} {runs:?}: {e}"))
    });
}

/// RUNS: the snapshot of each round of `NEXT`, and whether it's with --json;
/// the restore's stages go by the first.
fn walked(on: On, how: &[By], runs: &[(&str, bool)]) -> Result<(), String> {
    let with = |json: bool| JSON[usize::from(json)];
    let d = Disks::new("again-table", on, ["TARGET-1", "TARGET-2"], true);
    restore(&d, how, with(runs[0].1))?;
    // On a disk load made nothing on, nobody can tell whose files are there.
    let unseen = matches!(how[..3], [By::Hand, By::Hand, By::Hand]);
    for (snap, json) in runs.iter().filter(|(snap, _)| *snap == A || !unseen) {
        for next in NEXT {
            d.try_it(
                "vdb",
                snap,
                &[&next[..], &["--commit"], with(*json)].concat(),
            )?;
            if next[1] == "partition" || next[1] == "restore" {
                d.let_go();
            }
        }
        d.let_go();
    }
    // The ways on that the refusals name.
    for s in ["open", "mount"] {
        d.ok("vdb", A, &["--only", s, "--commit"])?;
    }
    d.try_it("vdb", A, &["--only", "close", "--commit"])
}

/// How far one restore onto a disk came, before another onto the other one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fate {
    Partitioned,
    /// Format stopped part way.
    Formatting,
    Formatted,
    /// The copy stopped part way.
    Half,
    Whole,
    /// Every stage after load's partition stage by hand.
    ByHand,
}

const FATES: [Fate; 6] = [
    Fate::Partitioned,
    Fate::Formatting,
    Fate::Formatted,
    Fate::Half,
    Fate::Whole,
    Fate::ByHand,
];

/// SNAP's restore onto DISK, with JSON, comes as far as FATE, and is let go of.
fn onto(d: &Disks, disk: &str, snap: &str, fate: Fate, json: &[&str]) -> Result<(), String> {
    let dev = format!("/dev/{disk}");
    let (run, stop) = match fate {
        Fate::Partitioned | Fate::ByHand => (["--only", "partition"], None),
        Fate::Formatting => (["--through", "close"], Some(("mkfs.btrfs", false))),
        Fate::Formatted => (["--through", "format"], None),
        Fate::Half => (["--through", "close"], Some(("rustic-bko", true))),
        Fate::Whole => (["--through", "close"], None),
    };
    d.stop.set(stop);
    let erase = ["--erase", dev.as_str()];
    let (code, text, _) = d.go(
        disk,
        snap,
        &[&erase, &run, &["--commit"][..], json].concat(),
    );
    let want = if stop.is_some() { EXIT_FAILED } else { EXIT_OK };
    right(code == want, || {
        format!("{disk} {fate:?}: exit {code}: {text}")
    })?;
    if fate == Fate::ByHand {
        for s in &STAGES[1..4] {
            d.by_hand(disk, *s);
        }
        d.copy(disk, if snap == B { "B" } else { "A" }, true);
    }
    d.let_go();
    Ok(())
}

/// A onto one disk and B onto the other, each as far as it came, and then
/// whatever somebody may run on either.  The disks share a serial (USB
/// bridges that all give one), have none, or have each its own, and then may
/// come up again under each other's names.
fn two_disks(on: On, step: usize) {
    const OWN: [&str; 2] = ["TARGET-1", "TARGET-2"];
    const HOW: [([&str; 2], bool); 4] = [
        (["BRIDGE"; 2], false),
        ([""; 2], false),
        (OWN, false),
        (OWN, true),
    ];
    let n = FATES.len();
    each(2 * HOW.len() * n * n, step, |i| {
        let (json, i) = (JSON[i % 2], i / 2);
        let (how, a, b) = (HOW[i / n / n], FATES[i / n % n], FATES[i % n]);
        on_two(on, how, a, b, json).map_err(|e| format!("{on:?} {how:?} {a:?} {b:?} {json:?}: {e}"))
    });
}

fn on_two(
    on: On,
    (serials, swap): ([&str; 2], bool),
    a: Fate,
    b: Fate,
    json: &[&str],
) -> Result<(), String> {
    let d = Disks::new("again-table-two", on, serials, true);
    onto(&d, "vdb", A, a, json)?;
    onto(&d, "vdc", B, b, json)?;
    let mut both = [("vdb", A, B), ("vdc", B, A)];
    if swap {
        d.swap(serials);
        both = [("vdc", A, B), ("vdb", B, A)];
    }
    for (disk, own, other) in both {
        for snap in [other, own] {
            for next in NEXT {
                d.try_it(disk, snap, &[&next[..], &["--commit"], json].concat())?;
                d.let_go();
            }
        }
    }
    Ok(())
}

/// A run stopped in any stage goes on when it is given again, without --erase
/// too, on two disks with one serial: only its own marks count.
fn stopped_runs(step: usize) {
    const STOPS: [(bool, &str, bool); 11] = [
        (true, "sfdisk ", false),
        (true, "sfdisk ", true),
        (true, "mdadm --create", true),
        (true, "cryptsetup open", false),
        (true, "mkfs.btrfs", false),
        (true, "mkfs.btrfs", true),
        (true, " /mnt/bko-target", false),
        (true, "rustic-bko", false),
        (true, "rustic-bko", true),
        (true, "update-initramfs", false),
        (false, "mkfs.btrfs", true),
    ];
    each(2 * ON.len() * STOPS.len(), step, |i| {
        let (json, i) = (JSON[i % 2], i / 2);
        let (on, stop) = (ON[i / STOPS.len()], STOPS[i % STOPS.len()]);
        goes_on(on, stop, json).map_err(|e| format!("{on:?} {stop:?} {json:?}: {e}"))
    });
}

fn goes_on(
    on: On,
    (used, at, after): (bool, &'static str, bool),
    json: &[&str],
) -> Result<(), String> {
    let d = Disks::new("again-table-on", on, ["BRIDGE"; 2], used);
    onto(&d, "vdc", B, Fate::Whole, json)?;
    d.stop.set(Some((at, after)));
    let close = [&["--through", "close", "--commit"][..], json].concat();
    let erase = if used {
        &["--erase", "/dev/vdb"][..]
    } else {
        &[]
    };
    let (code, text, _) = d.go("vdb", A, &[erase, &close].concat());
    // (Not each has each command.)
    let stopped = d.stop.take().is_none();
    let want = if stopped { EXIT_FAILED } else { EXIT_OK };
    right(code == want, || format!("exit {code}: {text}"))?;
    if stopped {
        d.ok("vdb", A, &close)?;
    } else {
        d.try_it("vdb", A, &close)?;
    }
    right(d.files("vdb") == "A" && d.whole("vdb"), || {
        format!("{} there", d.files("vdb"))
    })?;
    right(d.files("vdc") == "B" && d.whole("vdc"), || {
        format!("{} on the other", d.files("vdc"))
    })
}

/// Two disks with one serial, and A's copy on one of them: whose it is goes
/// by the disk's name, so it isn't named, as a snapshot to go on with.
#[test]
fn whose_copy_goes_by_a_name() {
    let d = Disks::new("again-table-twins", On::Partition, ["BRIDGE"; 2], true);
    onto(&d, "vdb", A, Fate::Half, &[]).unwrap();
    onto(&d, "vdc", B, Fate::Whole, &[]).unwrap();
    let close = ["--through", "close", "--commit"];
    let (code, text, ran) = d.go("vdb", B, &close);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    let by_name = "going by its name (another disk has its serial number)";
    assert!(text.contains(&format!("vda -> /dev/vdb: the copy this session's restore began on it is of another backup, {by_name}, not b70d52e4, and a copy deletes nothing, so files of both would be there; to start again, run --only partition with --erase /dev/vdb, which wipes it first\n")), "{text}");
    let mut o = opts(B, &["--only", "status", "--json"]);
    o.maps = vec![("vda".into(), "vdb".into())];
    let v = crate::json::parse(&status::json_run(&d.lay, &o, &d.s).1).unwrap();
    assert!(v.at(&["marks", "snapshot"]).unwrap().is_null());
    assert_eq!(
        v.arr_at(&["resume", "why"])[0].as_str(),
        Some(
            "the copy on these disks is of another backup (going by its name: another disk has its serial number)"
        )
    );
    d.ok("vdb", A, &close).unwrap();
    assert_eq!(["vdb", "vdc"].map(|x| d.files(x)), ["A", "B"]);
}

/// A container that assemble made to its end isn't made anew: what somebody
/// put into it since may be too far in to show.  One it stopped after is.
#[test]
fn a_container_made_to_its_end_is_not_made_anew() {
    for (stop, want) in [
        (None, EXIT_PLAN_PROBLEMS),
        (Some(("cryptsetup open", false)), EXIT_OK),
    ] {
        let d = Disks::new("again-table-ended", On::Luks, ["BRIDGE"; 2], true);
        let erase = ["--erase", "/dev/vdb"];
        let run = ["--only", "assemble", "--commit"];
        d.ok(
            "vdb",
            A,
            &[&erase[..], &["--only", "partition", "--commit"]].concat(),
        )
        .unwrap();
        d.stop.set(stop);
        d.go("vdb", A, &run);
        d.let_go();
        let (code, text, _) = d.go("vdb", A, &run);
        assert_eq!(code, want, "{text}");
    }
}

/// A disk that comes later with the serial of one load wrote to has none of
/// that one's marks, and a restore onto it takes none of them away.
#[test]
fn a_twin_that_comes_later_has_marks_of_its_own() {
    let d = Disks::new(
        "again-table-later",
        On::Partition,
        ["BRIDGE", "OTHER"],
        true,
    );
    onto(&d, "vdb", A, Fate::Whole, &[]).unwrap();
    d.t.file("/sys/block/vdc/serial", "BRIDGE\n");
    onto(&d, "vdc", B, Fate::Whole, &[]).unwrap();
    let (code, text, ran) = d.go("vdb", B, &["--through", "restore", "--commit"]);
    assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{text}");
    assert_eq!(["vdb", "vdc"].map(|x| d.files(x)), ["A", "B"]);
}

/// Another disk's array or container that is open under the name the layout
/// gives its own is neither made here nor what was here before: whatever is
/// asked of load, it runs nothing until that one is closed, as it says how.
#[test]
fn another_disks_open_container_is_left_alone() {
    const V: [&str; 2] = ["--erase", "/dev/vdb"];
    for (on, node, name, stop) in [
        (
            On::Array,
            "/dev/md/0 (md0",
            "md127",
            "mdadm --stop /dev/md127",
        ),
        (
            On::Luks,
            "/dev/mapper/cryptroot (dm-1",
            "dm-0",
            "cryptsetup close cryptroot",
        ),
    ] {
        for (who, mounted) in [("open", false), ("boot", true), ("somebody", false)] {
            // Somebody's: an older system's, which load hasn't touched.
            let d = Disks::new(
                "again-table-other",
                on,
                ["TARGET-1", "TARGET-2"],
                who == "somebody",
            );
            match who {
                "open" => {
                    onto(&d, "vdb", A, Fate::Whole, &[]).unwrap();
                    d.ok("vdb", A, &["--only", "open", "--commit"]).unwrap();
                }
                "boot" => d
                    .ok(
                        "vdb",
                        A,
                        &[&V[..], &["--through", "boot", "--commit"]].concat(),
                    )
                    .unwrap(),
                _ => d.by_hand("vdb", Stage::Assemble),
            }
            let was = (d.root("vdb"), d.boot("vdb"));
            let say = format!(
                "{node} of the layout) is here already, as {name} on /dev/vdb, which is no target: "
            );
            let close = if mounted {
                format!("umount --recursive /mnt/bko-target, then {stop}")
            } else {
                stop.into()
            };
            let runs = LOADS
                .map(|s| ["--only", s])
                .into_iter()
                .chain(LOADS.map(|s| ["--through", s]));
            for run in runs.filter(|r| *r != ["--through", "open"]) {
                for (erase, json) in [(false, false), (false, true), (true, false), (true, true)] {
                    let erase = if erase {
                        &["--erase", "/dev/vdc"][..]
                    } else {
                        &[]
                    };
                    let a = [erase, &run, &["--commit"], JSON[usize::from(json)]].concat();
                    let (code, text, ran) = d.go("vdc", B, &a);
                    assert_eq!(
                        (code, ran.len()),
                        (EXIT_PLAN_PROBLEMS, 0),
                        "{who} {a:?}: {ran:#?}\n{text}"
                    );
                    assert!(
                        text.contains(&say) && text.contains(&format!("close it ({close})")),
                        "{a:?}: {text}"
                    );
                }
            }
            assert!((d.root("vdb"), d.boot("vdb")) == was, "{who}");
            for w in close.split(", then ") {
                let c = Cmd::new(&w.split(' ').collect::<Vec<_>>());
                d.work(&c, w, false).unwrap();
            }
            d.ok(
                "vdc",
                B,
                &["--erase", "/dev/vdc", "--through", "close", "--commit"],
            )
            .unwrap();
            let older = if who == "somebody" { "O" } else { "A" };
            assert_eq!(["vdb", "vdc"].map(|x| d.files(x)), [older, "B"], "{who}");
        }
    }
}

/// Blank disks need no --erase, whichever way the stages are run.
#[test]
fn a_blank_disk_needs_no_erase() {
    for on in ON {
        for json in JSON {
            let d = Disks::new("again-table-blank", on, ["BRIDGE"; 2], false);
            for s in STAGES {
                let run = ["--only", s.name(), "--commit"];
                d.ok("vdb", A, &[&run[..], json].concat()).unwrap();
            }
            let close = ["--through", "close", "--commit"];
            d.ok("vdc", B, &[&close[..], json].concat()).unwrap();
            assert_eq!(["vdb", "vdc"].map(|x| d.files(x)), ["A", "B"]);
        }
    }
}

#[test]
fn a_restore_on_a_partition() {
    walk(On::Partition, 97);
}

#[test]
fn a_restore_on_an_array() {
    walk(On::Array, 251);
}

#[test]
fn a_restore_in_a_container() {
    walk(On::Luks, 419);
}

#[test]
fn two_disks_with_partitions() {
    two_disks(On::Partition, 29);
}

#[test]
fn two_disks_with_arrays() {
    two_disks(On::Array, 29);
}

#[test]
fn two_disks_with_containers() {
    two_disks(On::Luks, 29);
}

#[test]
fn a_stopped_restore_goes_on() {
    stopped_runs(7);
}

/// All of the ways, of which the tests above take some.
#[test]
#[ignore = "a quarter of an hour with --release, hours without"]
fn every_way() {
    stopped_runs(1);
    for on in ON {
        two_disks(on, 1);
        walk(on, 1);
    }
}
