//! Tests only: "The marks" of docs/design/layload.md, walked through on two
//! stand-in disks.  A restore, each stage of it run by load, stopped in it or
//! done by hand, and then whatever somebody may run on the disk next: without
//! --erase nothing that was finished is made anew, and two backups' files
//! never come together.

use super::*;
use crate::load::commands::Cmd;
use crate::load::{Stage, anew};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

mod random;

/// What / is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum On {
    /// Partition 3 itself.
    Partition,
    /// An md array that holds what it held when it is made again.
    Array,
    /// The same, with /boot and the swap space in partitions beside it.
    Beside,
    /// A LUKS container, whose content is noise once it is made again.
    Luks,
    /// A logical volume behind the swap one, further in than what is looked
    /// at of any container (`SHORT`).
    Volume,
    /// The same in a LUKS container.
    LuksVolume,
    /// The same, opened as `vg0`, the group's own name (LMDE's installer
    /// names them alike): LVM takes the mapping for an active volume of the
    /// group (load/vgname.rs).
    LuksAlike,
    /// The same in an array of stripes, which holds what it held: where on
    /// its member that is can't be told.
    ArrayVolume,
}

const ON: [On; 8] = [
    On::Partition,
    On::Array,
    On::Beside,
    On::Luks,
    On::Volume,
    On::LuksVolume,
    On::LuksAlike,
    On::ArrayVolume,
];

impl On {
    fn md(self) -> bool {
        matches!(self, On::Array | On::Beside | On::ArrayVolume)
    }

    fn luks(self) -> bool {
        matches!(self, On::Luks | On::LuksVolume | On::LuksAlike)
    }

    fn lvm(self) -> bool {
        matches!(self, On::Volume | On::LuksVolume | On::LuksAlike | On::ArrayVolume)
    }

    /// Where what is in the array or the container starts in its partition.
    fn inner(self) -> usize {
        match self {
            On::Partition | On::Volume => 0,
            On::Array | On::Beside | On::ArrayVolume => DATA,
            On::Luks | On::LuksVolume | On::LuksAlike => HEADER,
        }
    }

    /// Where / starts in its partition on a volume, as the layout has it.
    fn volume(self) -> usize {
        let on = match self {
            On::LuksVolume | On::LuksAlike => 16 << 20,
            On::ArrayVolume => DATA,
            _ => 0,
        };
        on + (1 << 20) + (64 << 10)
    }

    /// Whether two disks may have a restore each: not where that is a volume
    /// group each that LVM sees, as both have one name.
    fn on_both(self) -> bool {
        self != On::Volume
    }

    /// The name a container is opened under.
    fn mapping(self) -> &'static str {
        if self == On::LuksAlike { "vg0" } else { "cryptroot" }
    }

    /// In the command that makes the file system of /.
    fn mkfs(self) -> &'static str {
        if self.lvm() {
            "/dev/mapper/vg0-root"
        } else {
            "mkfs.btrfs"
        }
    }
}

/// How far the command that a run stops at has come.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Far {
    Before,
    PartWay,
    Done,
}
use Far::{Before, Done, PartWay};
const JSON: [&[&str]; 2] = [&[], &["--json"]];
const DISKS: [&str; 2] = ["vdb", "vdc"];
/// How much of a container is its header, and where the data of an array
/// starts on its member here: FAR, as far as the partition stage's wipe goes
/// (`Disks::work`), would only make the tests slow.
const HEADER: usize = 32 << 10;
const DATA: usize = 96 << 10;
/// How much is looked at of a container with volumes in it.
const SHORT: u64 = 256 << 10;
/// Where a physical volume says where its group's metadata is.
const META: usize = 4096 + 40;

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
    /// Whether the disk's third partition, or the container in it, is a
    /// physical volume (false: in no group yet).
    volumes: RefCell<BTreeMap<String, bool>>,
    /// The disk whose array, container or group is open, and the one mounted.
    open: RefCell<Option<String>>,
    /// Its volume group's too.
    active: Cell<bool>,
    mounted: RefCell<Option<String>>,
    /// By hand /boot is left as format made it, and the swap volume as it is.
    boot_left: Cell<bool>,
    swap_left: Cell<bool>,
    /// Where a run stops, once: the first command with this in it, or a
    /// later one, so many further.
    stop: Cell<Option<(&'static str, Far)>>,
    later: Cell<usize>,
    /// It is killed there.
    killed: Cell<bool>,
    /// Counts what was made, as no two file systems are the same.
    made: Cell<u8>,
    says: Rc<RefCell<Says>>,
}

impl Disks {
    /// Each disk used, by an older restore, where USED.
    fn new(name: &str, on: On, serials: [&str; 2], used: bool) -> Self {
        let r = match on {
            On::Partition => Rescue::plain(name),
            On::Array => Rescue::array(name, DATA as u64),
            On::Beside => Rescue::new(name, &beside_an_array(DATA as u64), &PARTS, DATA as u64),
            On::Luks => {
                let l = sample::luks_keyfile().replacen(
                    r#""key_file": "/etc/keys/root.key""#,
                    r#""key_file": null"#,
                    1,
                );
                Rescue::new(name, &l, &PARTS, 0)
            }
            On::Volume | On::LuksVolume | On::LuksAlike | On::ArrayVolume => {
                anew::SHORT_HEAD.set(Some(SHORT));
                let mut l = sample::fittable_lvm(on.luks());
                // The swap volume first, and extents of 64 KiB.
                for (was, is) in [
                    (r#""stripes": ["pv0", 0]"#, r#""stripes": ["pv0", 1]"#),
                    (r#""stripes": ["pv0", 3252]"#, r#""stripes": ["pv0", 0]"#),
                    (
                        r#""extent_size_bytes": 4194304"#,
                        r#""extent_size_bytes": 65536"#,
                    ),
                    (r#""extent_count": 3252"#, r#""extent_count": 208128"#),
                    (r#""extent_count": 128"#, r#""extent_count": 1"#),
                    (r#""size_bytes": 536870912"#, r#""size_bytes": 65536"#),
                    (r#""pe_count": 3380"#, r#""pe_count": 216320"#),
                    (r#""pe_count": 3376"#, r#""pe_count": 216064"#),
                    (r#""key_file": "/etc/keys/root.key""#, r#""key_file": null"#),
                ] {
                    l = l.replace(was, is);
                }
                let l = if on.md() { striped(&l) } else { l };
                let l = l.replace("cryptroot", on.mapping());
                Rescue::new(name, &l, &PARTS, 0)
            }
        };
        let r = r.with_serials();
        for p in ["cryptsetup", "pvcreate", "vgcfgrestore", "vgchange", "vgs"] {
            r.t.file(&format!("/usr/sbin/{p}"), "");
        }
        let d = Self {
            t: r.t,
            s: r.s,
            lay: r.lay,
            on,
            parts: if on == On::Array { &PARTS[2..] } else { &PARTS },
            raw: RefCell::default(),
            inside: RefCell::default(),
            volumes: RefCell::default(),
            open: RefCell::default(),
            active: Cell::default(),
            mounted: RefCell::default(),
            boot_left: Cell::default(),
            swap_left: Cell::default(),
            stop: Cell::default(),
            later: Cell::default(),
            killed: Cell::default(),
            made: Cell::default(),
            says: r.says,
        };
        for (i, (disk, serial)) in DISKS.into_iter().zip(serials).enumerate() {
            d.t.disk(disk, &format!("253:{}", 16 * (i + 1)), &[], 512)
                .file(&format!("/sys/block/{disk}/size"), "33554432\n")
                .file(&format!("/sys/block/{disk}/serial"), format!("{serial}\n"));
            // (An older group in an array comes back with that:
            // `an_older_group_comes_back_with_its_array`.)
            let used = used && (i == 0 || on.on_both()) && on != On::ArrayVolume;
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
                self.write(&p);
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
        let was = self.volumes.take().into_iter();
        self.volumes
            .replace(was.map(|(d, is)| (other(&d), is)).collect());
        let there = DISKS.map(|d| self.s.exists(&format!("/dev/{d}3")));
        for (i, disk) in DISKS.into_iter().enumerate() {
            let serial = format!("{}\n", serials[1 - i]);
            self.t.file(&format!("/sys/block/{disk}/serial"), serial);
            self.table(disk, there[1 - i]);
        }
    }

    /// BYTES are what is in partition P (vdb1), but for a volume there.
    fn put(&self, p: &str, bytes: Vec<u8>) {
        self.raw.borrow_mut().insert(p.into(), bytes);
        self.write(p);
    }

    /// Partition P's device, and the array's or the container's on it with
    /// volumes in it, have what is in it, where they are there.
    fn write(&self, p: &str) {
        use std::os::unix::fs::FileExt;
        let raw = self.raw.borrow().get(p).cloned().unwrap_or_default();
        let on = p.strip_suffix('3').filter(|_| self.on.lvm());
        let volume = on.and_then(|disk| self.inside.borrow().get(disk).cloned());
        let write = |dev: &str, from: usize, key: u8| {
            let is: Vec<u8> = raw.iter().skip(from).map(|b| b ^ key).collect();
            self.t.file(dev, is);
            if self.on.lvm() && p.ends_with('3') {
                let key = key ^ self.key();
                let volume: Vec<u8> = volume.iter().flatten().map(|b| b ^ key).collect();
                let f = std::fs::File::options().write(true).open(self.t.p(dev));
                let (f, at) = (f.unwrap(), (self.on.volume() - from) as u64);
                // (As long as it is, whether something is on the volume.)
                f.set_len(at + (128 << 10)).unwrap();
                f.write_all_at(&volume, at).unwrap();
            }
        };
        if self.s.exists(&format!("/dev/{p}")) {
            write(&format!("/dev/{p}"), 0, 0);
        }
        if on.is_some() && on == self.open.borrow().as_deref() {
            match self.on {
                On::ArrayVolume => write("/dev/md127", DATA, 0),
                On::LuksVolume | On::LuksAlike => write("/dev/dm-0", HEADER, self.key()),
                _ => {}
            }
        }
    }

    /// What is in a container is encrypted with.
    fn key(&self) -> u8 {
        if self.on.luks() { 0x5a } else { 0 }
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
        match self.on {
            On::Partition => return self.put(&format!("{disk}3"), bytes),
            _ if self.on.lvm() => {}
            _ => self.fill(disk, self.on.inner(), &bytes),
        }
        self.inside.borrow_mut().insert(disk.into(), bytes);
        self.write(&format!("{disk}3"));
        self.show(disk);
    }

    /// DISK's third partition has BYTES from AT on: encrypted, nothing of
    /// them is recognised, but they are there.
    fn fill(&self, disk: &str, at: usize, bytes: &[u8]) {
        let p = format!("{disk}3");
        let mut is = self.raw.borrow().get(&p).cloned().unwrap_or_default();
        is.resize(at, 0);
        is.extend(bytes.iter().map(|b| b ^ self.key()));
        self.put(&p, is);
    }

    /// The physical volume on DISK has BYTES at AT.
    fn change(&self, disk: &str, at: usize, bytes: &[u8]) {
        let p = format!("{disk}3");
        let mut is = self.raw.borrow()[&p].clone();
        for (x, b) in is[self.on.inner() + at..].iter_mut().zip(bytes) {
            *x = b ^ self.key();
        }
        self.put(&p, is);
    }

    /// DISK's array, container or volume shows what it holds, where it is
    /// open.
    fn show(&self, disk: &str) {
        let is_open = self.open.borrow().as_deref() == Some(disk);
        if is_open && (self.active.get() || !self.on.lvm()) {
            let at = self.s.p(&self.node(disk));
            std::fs::write(at, self.root(disk)).unwrap();
        }
    }

    /// DISK's array, container or group (None: neither's) is what is open,
    /// and its volumes where they are ACTIVE, as the kernel and udev show
    /// it: each node a link to the device, which has what it is on under it.
    fn opened(&self, disk: Option<&str>, active: bool) {
        let mapping = self.on.mapping();
        let (crypt, crypt_uuid) = (
            format!("/dev/mapper/{mapping}"),
            format!("CRYPT-LUKS2-a3a3a3a3000040008000000000000003-{mapping}"),
        );
        let devs: [(&str, &str, &str, &str); 4] = [
            ("md127", "9:127", "/dev/md/0", ""),
            (
                "dm-0",
                "252:0",
                &crypt,
                &crypt_uuid,
            ),
            (
                "dm-1",
                "252:1",
                "/dev/mapper/vg0-root",
                "LVM-bkoLVM00000000000000000000000002bkoLVM00000000000000000000000003",
            ),
            (
                "dm-2",
                "252:2",
                "/dev/mapper/vg0-swap",
                "LVM-bkoLVM00000000000000000000000002bkoLVM00000000000000000000000004",
            ),
        ];
        *self.open.borrow_mut() = disk.map(Into::into);
        self.active.set(active);
        for (name, _, node, _) in devs {
            for p in [node, &format!("/dev/{name}")] {
                let _ = std::fs::remove_file(self.t.p(p));
            }
            let _ = std::fs::remove_dir_all(self.t.p(&format!("/sys/block/{name}")));
            for d in DISKS {
                let _ = std::fs::remove_file(self.t.p(&holder(d, name)));
            }
        }
        let Some(disk) = disk else { return };
        let there = |name: &str| match name {
            "md127" => self.on.md(),
            "dm-0" => self.on.luks(),
            _ => active,
        };
        for (name, dev, node, uuid) in devs.into_iter().filter(|x| there(x.0)) {
            let block = format!("/sys/block/{name}");
            let on = match self.on {
                On::LuksVolume | On::LuksAlike => Some("dm-0"),
                On::ArrayVolume => Some("md127"),
                _ => None,
            };
            let (under, holder) = match on.filter(|on| *on != name) {
                Some(on) => (on.into(), format!("/sys/block/{on}/holders/{name}")),
                None => (format!("{disk}3"), holder(disk, name)),
            };
            self.t
                .disk(name, dev, &[], 512)
                .file(&format!("{block}/size"), "27000000\n")
                .file(&format!("{block}/slaves/{under}"), "")
                .file(&holder, "")
                .symlink(node, &format!("../{name}"));
            if !uuid.is_empty() {
                self.t
                    .file(&format!("{block}/dm/name"), format!("{}\n", &node[12..]))
                    .file(&format!("{block}/dm/uuid"), format!("{uuid}\n"));
            }
        }
        self.write(&format!("{disk}3"));
        self.show(disk);
    }

    /// The device / is on, on DISK.
    fn node(&self, disk: &str) -> String {
        match self.on {
            On::Partition => format!("/dev/{disk}3"),
            On::Array | On::Beside => "/dev/md/0".into(),
            On::Luks => "/dev/mapper/cryptroot".into(),
            _ => "/dev/mapper/vg0-root".into(),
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
        let mut stop = self.stop.get().filter(|(at, _)| w.contains(at));
        if stop.is_some() && self.later.get() > 0 {
            self.later.set(self.later.get() - 1);
            stop = None;
        }
        if stop.is_some() {
            self.stop.set(None);
        }
        let far = stop.map(|(_, far)| far);
        let is_killed = || {
            if far.is_some() && self.killed.get() {
                super::random::kill();
            }
        };
        if far == Some(Before) {
            is_killed();
            return Err("it failed".into());
        }
        self.work(c, &w, far == Some(PartWay))?;
        is_killed();
        match far {
            None => Ok(Vec::new()),
            Some(far) => Err(format!("it failed: {far:?}")),
        }
    }

    /// `step`'s work; only some of it when STOPS.
    fn work(&self, c: &Cmd, w: &str, stops: bool) -> Result<(), String> {
        let last = w.rsplit(' ').next().unwrap_or_default();
        let is_open = self.open.borrow().clone();
        let busy = |disk: &str| {
            let on = [&self.open, &self.mounted];
            if on.iter().any(|x| x.borrow().as_deref() == Some(disk)) {
                return Err(format!("/dev/{disk}: Device or resource busy"));
            }
            Ok(())
        };
        // Of the group: the disk it is on.
        let vg = || match w.split("/dev/vd").nth(1) {
            Some(part) => Ok(format!("vd{}", &part[..1])),
            None => is_open
                .clone()
                .ok_or("the container isn't open".to_string()),
        };
        let mut prog = c.argv.first().map_or("", String::as_str);
        // LVM goes by the mapping's name, and asks (load/vgname.rs).
        if let Some(argv) = crate::load::vgname::vgcfgrestore_of(c) {
            prog = argv[0].as_str();
            if self.on == On::LuksAlike && is_open.is_some() && argv.len() == c.argv.len() && !w.ends_with(" --yes") {
                return Err("Do you really want to proceed with restore of volume group \"vg0\", while 1 volume(s) are active? [y/n]: [n]\n  Restore aborted.".into());
            }
        }
        match prog {
            "wipefs" => {
                let disk = self.disk_of(last)?;
                busy(&disk)?;
                self.table(&disk, false);
            }
            "sfdisk" => self.table(&self.disk_of(last)?, true),
            "dd" if w.contains("if=/dev/zero of=/dev/vd") => {
                let disk = c.argv.iter().find_map(|x| x.strip_prefix("of=/dev/"));
                let (disk, zeroed) = (disk.unwrap(), zeroed(c));
                for &(i, start, _) in self.parts {
                    let at = u64::from(start) * 512;
                    let held = i == 3 && self.on == On::ArrayVolume;
                    if zeroed.contains(&at) {
                        let was = self.group(disk).filter(|_| held);
                        self.put(&format!("{disk}{i}"), Vec::new());
                        if let Some(was) = was {
                            self.fill(disk, DATA, &was);
                        }
                    }
                    let array = if self.on.md() { FAR } else { 0 };
                    let volume = if self.on.lvm() { self.on.volume() } else { 0 };
                    if i == 3 && zeroed.contains(&at) && !held {
                        self.volumes.borrow_mut().remove(disk);
                    }
                    if i == 3 && zeroed.contains(&(at + array + volume as u64)) {
                        self.inside.borrow_mut().remove(disk);
                        self.write(&format!("{disk}3"));
                    }
                }
            }
            "mdadm" if w.contains("--create") => {
                let disk = self.disk_of(last)?;
                busy(&disk)?;
                if is_open.is_some() {
                    return Err("another disk's is open".into());
                }
                let level = i32::from(self.on != On::ArrayVolume);
                let mut sb = crate::probe::md::sample::v1(DATA, 4096, "deb13:0", level, 0, 0);
                let sectors = DATA as u64 / 512;
                sb[4096 + 128..][..8].copy_from_slice(&sectors.to_le_bytes());
                let sb = self.unlike(with_uuid(sb, 4096 + 16, MD), 0);
                let was = self.group(&disk).filter(|x| !x.is_empty());
                let root = self.root(&disk);
                self.put(&format!("{disk}3"), sb);
                self.fill(&disk, DATA, &was.unwrap_or(vec![0; HEADER]));
                if !root.is_empty() {
                    self.set_root(&disk, root);
                }
                if !stops {
                    self.opened(Some(&disk), false);
                }
            }
            "cryptsetup" if w.contains("luksFormat") => {
                let disk = self.disk_of(last)?;
                busy(&disk)?;
                let uuid = "a3a3a3a3-0000-4000-8000-000000000003";
                let mut img = crate::probe::luks::sample::luks2(uuid, "");
                img.truncate(HEADER);
                self.inside.borrow_mut().remove(&disk);
                self.volumes.borrow_mut().remove(&disk);
                self.put(&format!("{disk}3"), self.unlike(img, HEADER - 1));
            }
            _ if w.contains("mdadm --assemble") || w.contains("cryptsetup open") => {
                let part = w.split("/dev/vd").nth(1).unwrap();
                let disk = format!("vd{}", &part[..1]);
                let part = self.raw.borrow().get(&format!("{disk}3")).cloned();
                let there = self.s.exists(&format!("/dev/{disk}3"));
                if !there || part.is_none_or(|x| x.is_empty()) {
                    return Err("nothing is there to open".into());
                }
                if is_open.is_some_and(|x| x != disk) {
                    return Err("another disk's is open".into());
                }
                self.opened(Some(&disk), self.active.get());
            }
            "pvcreate" => {
                let disk = self.disk_of(last)?;
                let was = self.volumes.borrow().get(&disk).copied();
                if was == Some(true) {
                    return Err("can't initialize a PV of vg0 without -ff".into());
                }
                let mut pv = crate::probe::lvm::sample::pv(512, 1 << 20);
                pv.truncate(HEADER);
                pv[544..576].copy_from_slice(b"bkoLVM00000000000000000000000001");
                let id = b"Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv";
                let at = pv.windows(id.len()).position(|x| x == id).unwrap();
                pv[at..at + id.len()].copy_from_slice(b"bkoLVM-0000-0000-0000-0000-0000-000002");
                // (It has no group's metadata.)
                pv[META..META + 16].fill(0);
                self.fill(&disk, self.on.inner(), &self.unlike(pv, 0));
                self.volumes.borrow_mut().insert(disk, false);
            }
            "vgcfgrestore" => {
                let disk = vg()?;
                if self.active.get() || !self.volumes.borrow().contains_key(&disk) {
                    return Err("vg0: active volumes, or no PV".into());
                }
                if !stops {
                    let pv = crate::probe::lvm::sample::pv(512, 1 << 20);
                    self.change(&disk, META, &pv[META..META + 16]);
                    self.volumes.borrow_mut().insert(disk, true);
                }
            }
            _ if w.contains("LVM2_member") => {
                // (Its container isn't open.)
                let Ok(disk) = vg() else { return Ok(()) };
                if self.active.get() {
                    return Err(format!("/dev/{disk}: Device or resource busy"));
                }
                if self.volumes.borrow_mut().remove(&disk).is_some() {
                    self.change(&disk, 536, &[0; 8]);
                }
            }
            _ if w.contains("vgchange") && w.contains("--activate y") => {
                let disk = vg()?;
                if self.volumes.borrow().get(&disk) != Some(&true) {
                    return Err("volume group vg0 not found".into());
                }
                if is_open.is_some_and(|x| x != disk) {
                    return Err("another disk's is open".into());
                }
                self.opened(Some(&disk), true);
            }
            _ if w.contains("vgchange") && w.contains("--activate n") => {
                if let Some(disk) = &is_open {
                    busy_tree(&self.mounted, disk)?;
                }
                let on = is_open.as_deref().filter(|_| self.on != On::Volume);
                self.opened(on, false);
            }
            "mke2fs" | "mkswap" | "mkfs.btrfs" => {
                let node = c.argv.iter().rfind(|x| x.starts_with("/dev/")).unwrap();
                let disk = self.disk_of(node)?;
                if self.mounted.borrow().as_deref() == Some(disk.as_str()) {
                    return Err(format!("{node} is mounted"));
                }
                let volume = node.strip_prefix("/dev/mapper/vg0-");
                if prog == "mke2fs" {
                    let img = crate::probe::ext::sample::image(0, 0, 0, "");
                    let uuid = match volume {
                        Some(_) => "e4e4e4e4-0000-4000-8000-000000000004",
                        None => "0b0e2c6e-1111-4222-8333-444455556666",
                    };
                    let img = self.unlike(with_uuid(img, 1024 + 104, uuid), 0);
                    if volume.is_some() {
                        self.set_root(&disk, img);
                    } else {
                        self.put(&node[5..], img);
                    }
                } else if volume.is_some() {
                    let img = crate::probe::misc::sample::swap(16, "");
                    let uuid = "5e5e5e5e-0000-4000-8000-000000000009";
                    let img = with_uuid(img, 1036, uuid);
                    let at = if self.on.md() { DATA } else { 0 };
                    self.fill(&disk, at + 3 * HEADER, &img);
                    self.t.file("/dev/dm-2", img);
                } else if prog == "mkswap" {
                    let img = crate::probe::misc::sample::swap(16, "");
                    let uuid = "5e5e5e5e-0000-4000-8000-000000000002";
                    self.put(&node[5..], with_uuid(img, 1036, uuid));
                } else {
                    let mut img = crate::probe::btrfs::sample::image("", 0);
                    img.truncate(0x11000);
                    let img = self.unlike(with_uuid(img, 0x10020, ROOT), 0xffff);
                    self.set_root(&disk, img);
                }
            }
            "mount" if last == "/mnt/bko-target" => {
                let node = &c.argv[c.argv.len() - 2];
                let disk = self.disk_of(node)?;
                if self.root(&disk).is_empty() {
                    return Err(format!("{node}: wrong fs type"));
                }
                self.mount(&disk, node);
            }
            "mount" if last == "/mnt/bko-target/boot" => {
                let disk = self.mounted.borrow().clone().ok_or("nothing is mounted")?;
                self.mount_boot(&disk);
            }
            _ if w.contains("umount") && last == "/mnt/bko-target"
                || w.contains("then umount --recursive /mnt/bko-target;") =>
            {
                self.t.file("/proc/self/mountinfo", "");
                let _ = std::fs::remove_dir_all(self.t.p("/mnt/bko-target"));
                *self.mounted.borrow_mut() = None;
            }
            _ if w.contains("mdadm --stop") || w.contains("cryptsetup close") => {
                if let Some(disk) = &is_open {
                    busy_tree(&self.mounted, disk)?;
                }
                if self.active.get() {
                    return Err("Device cryptroot is still in use".into());
                }
                self.opened(None, false);
            }
            _ if c.archiver && !w.contains(" restore --help ") => {
                let disk = self.mounted.borrow().clone().ok_or("nothing is mounted")?;
                let newest = w.contains(" latest") && self.says.borrow().latest() == Some(B);
                let of = if newest || w.contains(B) { "B" } else { "A" };
                self.copy(&disk, of, !stops);
            }
            _ => {}
        }
        Ok(())
    }

    fn mount(&self, disk: &str, node: &str) {
        let is = if self.on.lvm() {
            "252:1 / /mnt/bko-target rw,relatime - ext4"
        } else {
            "0:44 / /mnt/bko-target rw,relatime - btrfs"
        };
        self.t
            .file("/proc/self/mountinfo", format!("36 35 {is} {node} rw\n"));
        *self.mounted.borrow_mut() = Some(disk.into());
        // (It hides another disk's.)
        let _ = std::fs::remove_dir_all(self.t.p("/mnt/bko-target"));
        self.t
            .dir("/mnt/bko-target/boot")
            .dir("/mnt/bko-target/etc");
        self.add(disk, "[mounted]");
    }

    fn mount_boot(&self, disk: &str) {
        let there = self.s.read("/proc/self/mountinfo").unwrap();
        let boot =
            format!("37 36 253:1 / /mnt/bko-target/boot rw,relatime - ext4 /dev/{disk}1 rw\n");
        self.t.file("/proc/self/mountinfo", there + &boot);
        self.add_to_boot(disk, "[mounted]");
    }

    fn add_to_boot(&self, disk: &str, text: &str) {
        let boot = self.boot(disk).unwrap_or_default();
        self.put(&format!("{disk}1"), [&boot, text.as_bytes()].concat());
    }

    /// Writes TEXT into DISK's file systems that are mounted.
    fn add(&self, disk: &str, text: &str) {
        let there = self.s.read("/proc/self/mountinfo").unwrap();
        if there.contains(" /mnt/bko-target/boot ") {
            self.add_to_boot(disk, text);
        }
        self.set_root(disk, [&self.root(disk), text.as_bytes()].concat());
        self.tree(disk);
    }

    /// The tree shows what / holds on DISK, mounted there.
    fn tree(&self, disk: &str) {
        for x in self.files(disk).chars() {
            self.t.file(&format!("/mnt/bko-target/etc/of-{x}"), "x");
        }
        if self.whole(disk) || self.has(disk, "[etc]") {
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
        holds(&self.root(disk), what)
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
        self.hand(disk, s)
            .unwrap_or_else(|e| panic!("{disk} {s:?}: {e}"));
    }

    fn hand(&self, disk: &str, s: Stage) -> Result<(), String> {
        let run = |w: &str| {
            let c = Cmd::new(&w.split(' ').collect::<Vec<_>>());
            self.work(&c, w, false).map_err(|e| format!("{w}: {e}"))
        };
        let is_open = self.open.borrow().is_some();
        match s {
            Stage::Partition => {
                run(&format!("dd if=/dev/zero of=/dev/{disk} bs=1M count=16384"))?;
                run(&format!("sfdisk /dev/{disk}"))?;
            }
            Stage::Assemble => {
                let p = format!("{disk}3");
                if self.on.md() && !is_open {
                    run(&format!("mdadm --create /dev/md/0 /dev/{p}"))?;
                }
                if self.on.luks() && !is_open {
                    if self.raw.borrow().get(&p).is_none_or(Vec::is_empty) {
                        run(&format!("cryptsetup luksFormat /dev/{p}"))?;
                    }
                    run(&format!("cryptsetup open /dev/{p} {}", self.on.mapping()))?;
                }
                if self.on.lvm() && !self.active.get() {
                    let on = match self.on {
                        On::LuksVolume => "mapper/cryptroot",
                        On::LuksAlike => "mapper/vg0",
                        On::ArrayVolume => "md/0",
                        _ => &p,
                    };
                    if !self.volumes.borrow().contains_key(disk) {
                        run(&format!("pvcreate /dev/{on}"))?;
                    }
                    if !self.volumes.borrow()[disk] {
                        let yes = if self.on == On::LuksAlike { " --yes" } else { "" };
                        run(&format!("vgcfgrestore --devices /dev/{on} vg0{yes}"))?;
                    }
                    run(&format!("vgchange --devices /dev/{on} --activate y vg0"))?;
                }
            }
            Stage::Format => {
                if self.on != On::Array {
                    run(&format!("mke2fs /dev/{disk}1"))?;
                    run(&format!("mkswap /dev/{disk}2"))?;
                }
                if self.on.lvm() {
                    run("mke2fs /dev/mapper/vg0-root")?;
                    if !self.swap_left.get() {
                        run("mkswap /dev/mapper/vg0-swap")?;
                    }
                } else {
                    run(&format!("mkfs.btrfs {}", self.node(disk)))?;
                }
            }
            Stage::Mount => {
                run(&format!("mount {} /mnt/bko-target", self.node(disk)))?;
                if self.on != On::Array && !self.boot_left.get() {
                    run(&format!("mount /dev/{disk}1 /mnt/bko-target/boot"))?;
                }
            }
            Stage::Restore => self.copy(disk, "A", true),
            Stage::Close => {
                run("umount /mnt/bko-target")?;
                run("vgchange --activate n vg0")?;
                run("mdadm --stop /dev/md/0")?;
            }
            _ => {}
        }
        Ok(())
    }

    /// The options of `load` onto DISK, with --snapshot SNAP and A.
    fn opts(&self, disk: &str, snap: &str, a: &[&str]) -> Options {
        let mut o = opts(snap, a);
        o.maps = vec![("vda".into(), disk.into())];
        if self.on.luks() {
            let key = opts(snap, &["--key-file", &format!("{}=/k/pw", self.on.mapping())]);
            o.key_files = key.key_files;
        }
        o
    }

    /// Status's document for that, whose next stage is text mode's too.
    fn status(&self, disk: &str, snap: &str) -> Value {
        let o = self.opts(disk, snap, &["--only", "status", "--json"]);
        let v = crate::json::parse(&status::json_run(&self.lay, &o, &self.s).1).unwrap();
        let o = self.opts(disk, snap, &["--only", "status"]);
        let text = status::run(&self.lay, &o, &self.s).1;
        let said = text
            .lines()
            .find_map(|l| l.strip_prefix("next: "))
            .unwrap_or("-");
        let json = v.get_str("next").unwrap_or("none");
        // (With a problem the document names none, and text mode neither.)
        let none = json == "none" && (said.starts_with("nothing") || said == "-");
        assert!(
            said == json || none,
            "text mode: {said}, the document: {json}\n{text}"
        );
        v
    }

    /// `load` onto DISK, with --snapshot SNAP and A: its exit, its output and
    /// standard error, and the commands it ran.
    fn go(&self, disk: &str, snap: &str, a: &[&str]) -> (u8, String, Vec<String>) {
        let o = self.opts(disk, snap, a);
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
        let is = |d| (self.finished(d), self.root(d), self.boot(d), self.group(d));
        let was = DISKS.map(|d| (d, is(d)));
        let (code, text, ran) = self.go(disk, snap, a);
        let say = |what: &str| format!("{disk} {} {a:?}: exit {code}: {what}: {text}", &snap[..4]);
        for (d, (finished, root, boot, group)) in was {
            let files = self.files(d);
            right(files.len() < 2, || say(&format!("{files} on {d}")))?;
            let same = self.root(d) == root && self.boot(d) == boot && self.group(d) == group;
            let grew = |now: &[u8], was: &[u8]| now.starts_with(was);
            // (A /boot that was never mounted has nothing to lose.)
            let used = boot.unwrap_or_default();
            let used = if holds(&used, "[mounted]") {
                &used
            } else {
                &[][..]
            };
            let kept = grew(&self.root(d), &root)
                && grew(&self.boot(d).unwrap_or_default(), used)
                && self.group(d) == group;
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

    /// Whether an assemble or format stage of load's hasn't ended: what is
    /// there isn't mounted then, but by hand.
    fn unfinished(&self) -> bool {
        let mark = |s| self.s.exists(&status::unfinished_marker(s));
        mark(Stage::Assemble) || mark(Stage::Format)
    }

    /// Whether a restore since the older one's finished on DISK.
    fn finished(&self, disk: &str) -> bool {
        self.whole(disk) && self.files(disk) != "O"
    }

    /// What DISK's volume group is in, without which its volumes are lost.
    fn group(&self, disk: &str) -> Option<Vec<u8>> {
        let mut is = self.raw.borrow().get(&format!("{disk}3")).cloned();
        let is = is.as_mut().filter(|_| self.on.lvm())?;
        // (An array that is made again gets another superblock.)
        let from = if self.on.md() { DATA } else { 0 };
        Some(is.split_off(from.min(is.len())))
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

fn holds(bytes: &[u8], what: &str) -> bool {
    bytes.windows(what.len()).any(|w| w == what.as_bytes())
}

pub(super) fn right(ok: bool, say: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(say()) }
}

/// The layout L, whose volume group is on vda3, with it on md0, an array of
/// stripes over vda3 alone.
fn striped(l: &str) -> String {
    let pv = r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000001"}"#;
    let member = format!(
        r#"{{"type": "linux_raid_member", "usage": "raid", "uuid": "{MD}", "label": "deb13:0", "metadata": "1.2", "level": "raid0", "raid_disks": 1, "chunk_size": 65536, "super_offset_bytes": 4096, "data_offset_bytes": {DATA}, "data_size_bytes": 14177796096}}"#
    );
    let array = format!(
        r#"{{"name": "md0", "kind": "md", "size_bytes": 14177796096, "slaves": ["vda3"], "partitions": [], "content": {pv}, "mounted_at": [],
            "md": {{"level": "raid0", "raid_disks": 1, "chunk_size": 65536, "metadata_version": "1.2", "uuid": "a1a1a1a1:00004000:80000000:00000001", "name": "deb13:0",
                    "members": [{{"device": "vda3", "slot": "0", "state": "in_sync"}}]}}}}"#
    );
    let l = l.replacen(pv, &member, 1);
    l.replace(r#""slaves": ["vda3"]"#, r#""slaves": ["md0"]"#)
        .replace(r#""device": "vda3"}]"#, r#""device": "md0"}]"#)
        .replacen(
            r#""md_arrays": []"#,
            &format!(r#""md_arrays": [{array}]"#),
            1,
        )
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
    /// Load's stopped at this command; then load's again.
    Again(&'static str, Far),
    /// The same, and the rest by hand.
    Rest(&'static str, Far),
}

/// The ways through a restore's stages.
fn ways(on: On) -> [Vec<By>; 7] {
    use By::{Again, Hand, Load, Rest};
    [
        vec![
            Load,
            Hand,
            Again("sfdisk ", PartWay),
            Rest("sfdisk ", Before),
            Rest("sfdisk ", PartWay),
        ],
        match on {
            On::Partition => vec![Load],
            On::Array | On::Beside => vec![Load, Hand, Rest("mdadm --create", PartWay)],
            On::ArrayVolume => vec![
                Load,
                Hand,
                Again("pvcreate", Before),
                Rest("mdadm --create", PartWay),
                Rest("vgcfgrestore", Done),
            ],
            On::Luks => vec![
                Load,
                Hand,
                Again("cryptsetup open", Before),
                Rest("cryptsetup open", Before),
                Rest("cryptsetup open", Done),
            ],
            On::Volume => vec![
                Load,
                Hand,
                Again("pvcreate", Before),
                Rest("pvcreate", Done),
            ],
            On::LuksVolume | On::LuksAlike => vec![
                Load,
                Hand,
                Again("cryptsetup open", Before),
                Rest("pvcreate", Before),
                Rest("vgcfgrestore", Done),
            ],
        },
        vec![
            Load,
            Hand,
            Again(on.mkfs(), Before),
            Again(on.mkfs(), PartWay),
            Rest(on.mkfs(), Before),
        ],
        vec![Load, Hand],
        vec![
            Load,
            Hand,
            Again("rustic-bko", PartWay),
            Rest("rustic-bko", Before),
            Rest("rustic-bko", PartWay),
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
/// partition stage hasn't run, and in an array or a group that somebody else
/// made, as it holds what it held.
fn restore(d: &Disks, how: &[By], json: &[&str]) -> Result<(), String> {
    let by_hand = |i: usize| matches!(how[i], By::Hand | By::Rest(..));
    for (s, by) in STAGES.into_iter().zip(how) {
        let run = [&["--only", s.name(), "--commit"][..], json].concat();
        let mut unknown = matches!(how[0], By::Hand);
        let is_load = !matches!(by, By::Hand);
        let holds = d.on.md() || d.on == On::Volume;
        if s == Stage::Format && holds && by_hand(1) && is_load {
            let (code, text, _) = d.go("vdb", A, &run);
            let refused = code == EXIT_PLAN_PROBLEMS;
            right(refused || code == EXIT_OK, || {
                format!("{s:?}: exit {code}: {text}")
            })?;
            unknown |= refused;
        }
        let erase = [&["--erase", "/dev/vdb"][..], &run].concat();
        if let By::Again(at, far) | By::Rest(at, far) = *by {
            d.stop.set(Some((at, far)));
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
            By::Load if s == Stage::Mount && d.unfinished() => {
                not_mounted(d, if unknown { &erase } else { &run })?;
                d.by_hand("vdb", s);
            }
            _ => d.ok("vdb", A, if unknown { &erase } else { &run })?,
        }
    }
    right(d.files("vdb") == "A" && d.open.borrow().is_none(), || {
        format!("{} there, {:?} open", d.files("vdb"), d.open)
    })
}

/// A's restore on vdb isn't mounted by `load A` while a stage is
/// `unfinished`.
fn not_mounted(d: &Disks, a: &[&str]) -> Result<(), String> {
    let (code, text, ran) = d.go("vdb", A, a);
    let why = "stage stopped or failed before its end, and what it didn't come to may be missing";
    let refused = code == EXIT_PLAN_PROBLEMS && ran.is_empty() && text.contains(why);
    right(refused, || format!("mount: exit {code}: {text}"))
}

/// Every stage that writes, and open.
pub(super) const LOADS: [&str; 8] = [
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
        let d = Disks::new("again-table", on, ["TARGET-1", "TARGET-2"], true);
        walked(&d, &how, runs).map_err(|e| format!("{on:?} {how:?} {runs:?}: {e}"))
    });
}

/// RUNS: the snapshot of each round of `NEXT`, and whether it's with --json;
/// the restore's stages go by the first.
fn walked(d: &Disks, how: &[By], runs: &[(&str, bool)]) -> Result<(), String> {
    let with = |json: bool| JSON[usize::from(json)];
    restore(d, how, with(runs[0].1))?;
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
    if d.unfinished() {
        return not_mounted(d, &["--erase", "/dev/vdb", "--only", "mount", "--commit"]);
    }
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
        Fate::Formatting => (["--through", "close"], Some((d.on.mkfs(), Before))),
        Fate::Formatted => (["--through", "format"], None),
        Fate::Half => (["--through", "close"], Some(("rustic-bko", PartWay))),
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
    const STOPS: [(bool, &str, Far); 16] = [
        (true, "sfdisk ", Before),
        (true, "sfdisk ", PartWay),
        (true, "mdadm --create", PartWay),
        (true, "mdadm --create", Done),
        (true, "cryptsetup open", Before),
        (true, "cryptsetup open", Done),
        (true, "pvcreate", Done),
        (true, "vgcfgrestore", Done),
        (true, "--activate y", Done),
        (true, "mkfs", Before),
        (true, "mkfs", PartWay),
        (true, " /mnt/bko-target", Before),
        (true, "rustic-bko", Before),
        (true, "rustic-bko", PartWay),
        (true, "update-initramfs", Before),
        (false, "mkfs", PartWay),
    ];
    each(2 * ON.len() * STOPS.len(), step, |i| {
        let (json, i) = (JSON[i % 2], i / 2);
        let (on, stop) = (ON[i / STOPS.len()], STOPS[i % STOPS.len()]);
        goes_on(on, stop, json).map_err(|e| format!("{on:?} {stop:?} {json:?}: {e}"))
    });
}

fn goes_on(
    on: On,
    (used, at, far): (bool, &'static str, Far),
    json: &[&str],
) -> Result<(), String> {
    let d = Disks::new("again-table-on", on, ["BRIDGE"; 2], used);
    if on.on_both() {
        onto(&d, "vdc", B, Fate::Whole, json)?;
    }
    let at = if at == "mkfs" { on.mkfs() } else { at };
    d.stop.set(Some((at, far)));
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
    let other = if on.on_both() { "B" } else { "" };
    right(d.files("vdc") == other, || {
        format!("{} on the other", d.files("vdc"))
    })
}

/// Assemble stopped anywhere, its array, container or group open or not, goes
/// on with the same command, and stopped there again with the next.
#[test]
fn a_stopped_assemble_goes_on() {
    const STOPS: [(&str, Far); 9] = [
        ("mdadm --create", PartWay),
        ("mdadm --create", Done),
        ("cryptsetup open", Before),
        ("cryptsetup open", Done),
        ("pvcreate", Before),
        ("pvcreate", Done),
        ("vgcfgrestore", PartWay),
        ("vgcfgrestore", Done),
        ("--activate y", Done),
    ];
    let n = STOPS.len();
    each(ON.len() * n * n, 1, |i| {
        let (on, json) = (ON[i / n / n], JSON[i % 2]);
        let stops = [STOPS[i / n % n], STOPS[i % n]];
        let say = |e: String| format!("{on:?} {stops:?} {json:?}: {e}");
        let d = Disks::new("again-table-twice", on, ["TARGET-1", "TARGET-2"], true);
        let close = [&["--through", "close", "--commit"][..], json].concat();
        let mut erase = &ERASE[..];
        for stop in stops {
            d.stop.set(Some(stop));
            let (code, text, _) = d.go("vdb", A, &[erase, &close].concat());
            // (Not each has each command.)
            let stopped = d.stop.take().is_none();
            let want = if stopped { EXIT_FAILED } else { EXIT_OK };
            right(code == want, || say(format!("exit {code}: {text}")))?;
            if !stopped {
                break;
            }
            erase = &[];
        }
        if !d.finished("vdb") {
            d.ok("vdb", A, &close).map_err(say)?;
        }
        right(d.files("vdb") == "A" && d.whole("vdb"), || {
            say(format!("{} there", d.files("vdb")))
        })
    });
}

/// So does a run without --erase over a restore that ended, in an array that
/// is made again as it was.  (With --json it is refused, whatever it is in.)
#[test]
fn a_stopped_run_over_a_closed_array_goes_on() {
    for on in [On::Array, On::Beside] {
        for far in [PartWay, Done] {
            for through in ["assemble", "mount"] {
                let d = Disks::new("again-table-closed", on, ["TARGET-1", "TARGET-2"], true);
                onto(&d, "vdb", A, Fate::Whole, &[]).unwrap();
                let run = ["--through", through, "--commit"];
                for _ in 0..2 {
                    d.stop.set(Some(("mdadm --create", far)));
                    let (code, text, _) = d.go("vdb", A, &run);
                    assert_eq!(code, EXIT_FAILED, "{on:?} {far:?}: {text}");
                }
                d.ok("vdb", A, &run).unwrap();
                d.ok("vdb", A, &["--only", "mount", "--commit"]).unwrap();
                assert!(d.finished("vdb"), "{on:?} {far:?}");
            }
        }
    }
}

/// Nor is anything closed that was open as assemble began, however often
/// that fails at it: it says how to start again.
#[test]
fn what_was_open_before_assemble_stays_open() {
    for on in [On::Array, On::Luks, On::Volume, On::LuksVolume] {
        for json in JSON {
            let d = Disks::new("again-table-was-open", on, ["TARGET-1", "TARGET-2"], true);
            d.by_hand("vdb", Stage::Assemble);
            let is = || (d.open.borrow().clone(), d.active.get(), d.root("vdb"));
            let was = is();
            let run = [&ERASE[..], &["--only", "assemble", "--commit"], json].concat();
            for _ in 0..2 {
                let (code, text, _) = d.go("vdb", A, &run);
                assert_eq!(code, EXIT_FAILED, "{on:?}: {text}");
                let how = "assemble: it can't make again what an earlier run of it made; to start again, run --only partition with --erase /dev/vdb,";
                assert!(text.contains(how), "{on:?}: {text}");
                assert!(is() == was, "{on:?}: {text}");
            }
        }
    }
}

/// What somebody restored by hand into what a stopped assemble had made is
/// theirs, whether that is open still or closed.
#[test]
fn a_restore_by_hand_after_a_stopped_assemble_is_kept() {
    for (on, at) in [
        (On::Array, "mdadm --create"),
        (On::Beside, "mdadm --create"),
        (On::Luks, "cryptsetup open"),
        (On::Volume, "--activate y"),
        (On::LuksVolume, "--activate y"),
        (On::ArrayVolume, "--activate y"),
    ] {
        for (json, closed) in [(0, false), (1, true), (1, false), (0, true)] {
            let d = Disks::new("again-table-theirs", on, ["TARGET-1", "TARGET-2"], true);
            d.boot_left.set(true);
            d.swap_left.set(true);
            d.stop.set(Some((at, Done)));
            assert_eq!(d.go("vdb", A, &CLOSE).0, EXIT_FAILED);
            for s in &STAGES[2..5] {
                d.by_hand("vdb", *s);
            }
            d.work(&Cmd::new(&["umount"]), "umount /mnt/bko-target", false)
                .unwrap();
            if closed {
                d.let_go();
            }
            for snap in [A, B] {
                for next in [["--only", "assemble"], ["--through", "close"]].repeat(2) {
                    let run = [&next[..], &["--commit"], JSON[json]].concat();
                    d.try_it("vdb", snap, &run)
                        .unwrap_or_else(|e| panic!("{on:?} {closed}: {e}"));
                }
            }
            assert!(d.finished("vdb"), "{on:?} {closed}");
        }
    }
}

/// So it is on volumes of which load can't tell where on the members they
/// are.
#[test]
fn a_restore_by_hand_nobody_can_place_is_kept() {
    let serials = ["TARGET-1", "TARGET-2"];
    for closed in [false, true] {
        let mut d = Disks::new("again-table-far", On::ArrayVolume, serials, false);
        // (The array goes on where its smallest member has ended.)
        let l = d.lay.v.compact();
        let short = l.replace(
            "\"data_size_bytes\":14177796096",
            "\"data_size_bytes\":65536",
        );
        assert_ne!(l, short);
        d.lay = Layout::from_json(crate::json::parse(&short).unwrap()).unwrap();
        // Nor does it show in the array, where / is behind LVM's own and the
        // swap, nor on the disk, whose /boot was left alone.
        anew::SHORT_HEAD.set(Some(5 * HEADER as u64));
        d.stop.set(Some(("--activate y", Done)));
        assert_eq!(d.go("vdb", A, &CLOSE).0, EXIT_FAILED);
        let run = |w: &str| {
            let c = Cmd::new(&w.split(' ').collect::<Vec<_>>());
            d.work(&c, w, false).unwrap();
        };
        run("mke2fs /dev/mapper/vg0-root");
        run("mount /dev/mapper/vg0-root /mnt/bko-target");
        d.by_hand("vdb", Stage::Restore);
        run("umount /mnt/bko-target");
        if closed {
            d.let_go();
        }
        for next in ["assemble", "close"] {
            d.try_it("vdb", A, &["--through", next, "--commit"])
                .unwrap_or_else(|e| panic!("{closed} {next}: {e}"));
        }
        assert!(d.finished("vdb"), "{closed}");
    }
}

/// Nor is one older than this session that comes back in what assemble, given
/// --erase, has made again, also where only its file system shows that.
#[test]
fn a_restore_by_hand_that_comes_back_is_kept() {
    for (on, at, head) in [
        (On::Array, "mdadm --create", None),
        (On::Array, "mdadm --create", Some(4096)),
        (On::Beside, "mdadm --create", None),
        (On::Volume, "--activate y", Some(SHORT)),
        (On::ArrayVolume, "--activate y", Some(SHORT)),
    ] {
        for json in JSON {
            let d = Disks::new("again-table-back", on, ["TARGET-1", "TARGET-2"], true);
            anew::SHORT_HEAD.set(head);
            d.stop.set(Some((at, Done)));
            assert_eq!(d.go("vdb", A, &CLOSE).0, EXIT_FAILED);
            for s in &STAGES[2..5] {
                d.by_hand("vdb", *s);
            }
            d.work(&Cmd::new(&["umount"]), "umount /mnt/bko-target", false)
                .unwrap();
            let again = ["--only", "assemble", "--commit"];
            d.ok("vdb", A, &[&ERASE[..], &again, json].concat())
                .unwrap();
            for snap in [A, B] {
                let close = ["--through", "close", "--commit"];
                d.try_it("vdb", snap, &[&close, json].concat())
                    .unwrap_or_else(|e| panic!("{on:?}: {e}"));
            }
            assert!(d.finished("vdb"), "{on:?}");
        }
    }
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
    let v = d.status("vdb", B);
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

/// Files that this session's load didn't copy: the plan and status say so,
/// and no Go on leads to a copy over them, mounted, after a boot stage that
/// failed, or closed by load.  Once its boot stage has ended on them, the
/// restore is done.
#[test]
fn a_copy_by_hand_is_finished_by_hand() {
    let only = |s| ["--only", s, "--commit"];
    let close = ["--through", "close", "--commit", "--json"];
    let why = "a copy deletes nothing, so files of two backups might be there; if the backup was copied by hand,";
    let mounted = "go on with --only boot, then --only close";
    let done = "nothing is left to do";
    for on in [On::Partition, On::Array, On::Luks] {
        for boot in [true, false] {
            let d = Disks::new("again-table-hand", on, ["TARGET-1", "TARGET-2"], true);
            // No Go on: the next stage, and how it goes on by hand.
            let by_hand = |next: Option<&str>, way: &str| {
                let v = d.status("vdb", B);
                assert_eq!(v.get_str("next"), next, "{on:?} {boot} {way}");
                assert_eq!(v.get_bool("all_done"), Some(next.is_none()));
                let resume = v.at(&["resume"]).unwrap();
                let says = resume
                    .compact()
                    .contains(&format!("{why} {way}; to start again"));
                let refused = resume.get_bool("go_on") == Some(false);
                assert!(says && refused, "{on:?} {boot}: {}", resume.compact());
            };
            let resume = || d.status("vdb", B).at(&["resume"]).unwrap().compact();
            let refused = |a: &[&str], way: &str| {
                let (code, text, ran) = d.go("vdb", B, a);
                assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{on:?}: {text}");
                assert!(
                    text.contains(&format!("{why} {way}; to start again")),
                    "{on:?}: {text}"
                );
            };
            d.ok(
                "vdb",
                A,
                &["--erase", "/dev/vdb", "--through", "mount", "--commit"],
            )
            .unwrap();
            assert_eq!(
                resume(),
                r#"{"go_on":true,"why":[],"stages":["restore","boot","close"]}"#
            );
            d.by_hand("vdb", Stage::Restore);
            if on != On::Luks {
                // Closed by hand, they show once load has mounted them.
                d.let_go();
                let (code, text, ran) = d.go("vdb", B, &close);
                assert!(code == EXIT_PLAN_PROBLEMS && !ran.is_empty(), "{text}");
                assert!(
                    text.ends_with(
                        "nothing was copied; run --only close before --only partition\n"
                    ),
                    "{text}"
                );
                assert_eq!(d.files("vdb"), "A");
            }
            by_hand(Some("boot"), mounted);
            refused(&close, mounted);
            d.stop.set(Some(("grub-install", Before)));
            assert_eq!(d.go("vdb", A, &only("boot")).0, EXIT_FAILED);
            by_hand(Some("boot"), mounted);
            if boot {
                d.ok("vdb", A, &only("boot")).unwrap();
            }
            d.ok("vdb", A, &only("close")).unwrap();
            if !boot {
                by_hand(
                    Some(if on == On::Partition { "mount" } else { "open" }),
                    "go on with --only open, --only mount, --only boot, then --only close",
                );
                for s in ["open", "mount", "boot", "close"] {
                    d.ok("vdb", A, &only(s)).unwrap();
                }
            }
            by_hand(None, done);
            if on == On::Partition {
                refused(&close, done);
                refused(&close[..3], done);
            }
            // Nor does load say more of the copy where it isn't asked for one.
            let mut o = d.opts("vdb", "latest", &["--only", "status", "--json"]);
            o.repo = None;
            let v = crate::json::parse(&status::json_run(&d.lay, &o, &d.s).1).unwrap();
            let resume_without = v.at(&["resume"]).unwrap().compact();
            assert_eq!(resume_without, r#"{"go_on":true,"why":[],"stages":[]}"#);
            for s in ["open", "mount"] {
                d.ok("vdb", A, &only(s)).unwrap();
            }
            by_hand(Some("close"), mounted);
            d.ok("vdb", A, &only("close")).unwrap();
            assert_eq!(d.files("vdb"), "A");
            // Started again, it's load's.
            for s in [["--only", "partition"], ["--through", "close"]] {
                d.ok(
                    "vdb",
                    B,
                    &[&["--erase", "/dev/vdb"], &s[..], &["--commit"]].concat(),
                )
                .unwrap();
            }
            assert_eq!(resume(), r#"{"go_on":true,"why":[],"stages":[]}"#);
            assert_eq!(d.files("vdb"), "B");
        }
    }
}

/// bs1-restore --load-wipes starts over from the partition stage where all
/// that the JSON plan with --erase has against it is this session's own copy
/// (its remake_refusal).  Files copied by hand never look like that to it,
/// nor does the plan say that it would erase the disk.
#[test]
fn a_copy_by_hand_is_no_reason_to_start_over() {
    for on in [On::Partition, On::Array, On::Luks] {
        let d = Disks::new("again-table-over", on, ["TARGET-1", "TARGET-2"], true);
        // Whether the script would start over, whether the plan would erase
        // the disk, and what it has against it.
        let plan = |snap: &str| {
            let o = d.opts("vdb", snap, &["--erase", "/dev/vdb", "--json"]);
            let doc = crate::load::plan::json_run(&d.lay, &o, &d.s, &d.lay.v.compact()).1;
            let v = crate::json::parse(&doc).unwrap();
            let all = |k: &str| v.at(&[k]).and_then(Value::as_array).unwrap().to_vec();
            let problems = all("problems");
            let own = |p: &Value| match p.get_str("code") {
                Some("remake_after_restore") => true,
                Some("other_snapshot") => p.get_str("snapshot").is_some(),
                _ => false,
            };
            let mut mine = problems.iter();
            let over = mine.all(|p| p.get_str("target") == Some("vdb") && own(p));
            let will = all("disks")[0].at(&["target", "will_erase"]).cloned();
            let says: Vec<String> = problems.iter().map(Value::compact).collect();
            (over && !problems.is_empty(), will == Some(Value::from(true)), says)
        };
        let erase = |a: &[&'static str]| [&["--erase", "/dev/vdb", "--commit"], a].concat();
        let kept = |when: &str| {
            let (over, will, says) = plan(B);
            assert!(!over && !will, "{on:?}, {when}: {says:?}");
            assert_eq!(d.files("vdb"), "A", "{on:?}, {when}");
        };
        assert!(plan(A).1, "{on:?}: a new disk");
        d.ok("vdb", A, &erase(&["--through", "mount"])).unwrap();
        d.by_hand("vdb", Stage::Restore);
        kept("mounted");
        d.ok("vdb", A, &["--only", "boot", "--commit"]).unwrap();
        kept("bootable");
        d.ok("vdb", A, &["--only", "close", "--commit"]).unwrap();
        kept("closed");

        // Load's own, closed, or of another backup: that is for the script.
        d.ok("vdb", A, &erase(&["--only", "partition"])).unwrap();
        d.ok("vdb", A, &["--through", "close", "--commit"]).unwrap();
        let (over, will, says) = plan(B);
        assert!(over && !will, "{on:?}: {says:?}");
    }
}

/// Format run alone over a restore that had finished leaves one to be done,
/// its boot stage too, which a copy by hand gets as well: status doesn't say
/// that every stage is, also where the machine was restarted before that
/// restore, or the empty tree was mounted and closed.
#[test]
fn a_format_over_a_finished_restore_is_gone_on_with() {
    let only = |s| ["--only", s, "--commit"];
    for on in [On::Partition, On::Luks, On::Volume] {
        for (restarted, mounted) in [(false, false), (false, true), (true, false), (true, true)] {
            let say = |x: &str| format!("{on:?} {restarted} {mounted}: {x}");
            let d = Disks::new("again-table-anew", on, ["TARGET-1", "TARGET-2"], true);
            if restarted {
                for s in ["open", "mount", "restore", "boot", "close"] {
                    d.ok("vdb", "latest", &only(s)).unwrap();
                }
            } else {
                let all = ["--erase", "/dev/vdb", "--through", "close", "--commit"];
                d.ok("vdb", A, &all).unwrap();
            }
            let v = d.status("vdb", A);
            assert_eq!(v.get_bool("all_done"), Some(true), "{}", say(""));
            d.ok("vdb", A, &only("open")).unwrap();
            let format = [&["--erase", "/dev/vdb"], &only("format")[..]].concat();
            d.ok("vdb", A, &format).unwrap();
            if mounted {
                d.ok("vdb", A, &only("mount")).unwrap();
            }
            d.ok("vdb", A, &only("close")).unwrap();
            assert_eq!(d.files("vdb"), "", "{}", say(""));
            let v = d.status("vdb", A);
            let next = (v.get_str("next"), v.get_bool("all_done"));
            let first = if on == On::Partition { "mount" } else { "open" };
            assert_eq!(next, (Some(first), Some(false)), "{}", say(""));
            let (_, text, _) = d.go("vdb", A, &["--only", "status"]);
            assert!(!text.contains("every stage is done"), "{}", say(&text));
            let resume = v.at(&["resume"]).unwrap();
            let go_on = resume.get_bool("go_on");
            assert_eq!(go_on, Some(true), "{}", say(&resume.compact()));
            for s in resume.get_arr("stages").unwrap() {
                let s = ["--only", s.as_str().unwrap(), "--commit"];
                d.ok("vdb", A, &s).unwrap();
            }
            assert!(d.finished("vdb") && d.files("vdb") == "A", "{}", say(""));
            let v = d.status("vdb", A);
            assert_eq!(v.get_bool("all_done"), Some(true), "{}", say(&v.compact()));
            if mounted {
                continue;
            }
            d.ok("vdb", A, &only("open")).unwrap();
            d.ok("vdb", A, &format).unwrap();
            d.ok("vdb", A, &only("mount")).unwrap();
            d.by_hand("vdb", Stage::Restore);
            let (code, text, ran) = d.go("vdb", A, &["--through", "close", "--commit"]);
            assert_eq!(code, EXIT_OK, "{}", say(&text));
            let booted = ran.iter().any(|c| c.contains("grub-install"));
            assert!(booted && !copied(&ran), "{}", say(&text));
        }
    }
}

/// Another disk's restore, though the session's last, says nothing of this
/// one, which stopped in its copy, with the files there that tell a restored
/// tree, or before its boot stage: both are run to their end.
#[test]
fn a_restore_of_another_disk_is_not_its_own() {
    let close = ["--through", "close", "--commit"];
    for on in [On::Partition, On::Luks] {
        for (at, far) in [("rustic-bko", PartWay), ("grub-install", Before)] {
            for json in JSON {
                let d = Disks::new("again-table-other", on, ["TARGET-1", "TARGET-2"], true);
                let all = |dev| [&["--erase", dev][..], &close, json].concat();
                d.stop.set(Some((at, far)));
                assert_eq!(d.go("vdc", A, &all("/dev/vdc")).0, EXIT_FAILED);
                d.add("vdc", "[etc]");
                d.let_go();
                d.ok("vdb", A, &all("/dev/vdb")).unwrap();
                let open = ["--only", "open", "--commit"];
                d.ok("vdc", A, &[&open, json].concat()).unwrap();
                let (code, text, ran) = d.go("vdc", A, &[&close[..], json].concat());
                assert_eq!(code, EXIT_OK, "{on:?} {at} {json:?}: {text}");
                let booted = ran.iter().any(|c| c.contains("grub-install"));
                let ended = (d.finished("vdc"), booted);
                assert_eq!(ended, (true, true), "{on:?} {at} {json:?}: {text}");
            }
        }
    }
}

/// Where only the boot stage has run since the machine started (a loader
/// repaired), Go on, which copies the backup, runs it again after that.
#[test]
fn a_copy_that_goes_on_after_a_repair_gets_its_boot_stage() {
    for on in [On::Array, On::Luks] {
        let d = Disks::new("again-table-loader", on, ["TARGET-1", "TARGET-2"], true);
        for s in ["open", "mount", "boot", "close"] {
            d.ok("vdb", A, &["--only", s, "--commit"]).unwrap();
        }
        let resume = d.status("vdb", A).at(&["resume"]).unwrap().compact();
        let all = r#"{"go_on":true,"why":[],"stages":["open","mount","restore","boot","close"]}"#;
        assert_eq!(resume, all, "{on:?}");
    }
}

/// What bko-stick-restore goes by (its another_refusal): where another
/// backup's copy is all that load has against a run, seen in its plan or (on
/// an array) as the copy's turn came, its JSON plan has the code for that
/// alone, whatever the words are.
#[test]
fn another_backups_copy_has_a_code_of_its_own() {
    for on in [On::Partition, On::Array] {
        for serials in [["TARGET-1", "TARGET-2"], ["BRIDGE"; 2]] {
            let d = Disks::new("again-table-code", on, serials, true);
            let erase = |a: &[&'static str]| [&["--erase", "/dev/vdb"], a].concat();
            d.ok("vdb", A, &erase(&["--through", "close", "--commit"]))
                .unwrap();
            let (code, text, ran) = d.go("vdb", B, &erase(&["--through", "restore", "--commit"]));
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{on:?} {serials:?}: {text}");
            assert_eq!(ran.is_empty(), on == On::Partition);
            let o = d.opts("vdb", B, &erase(&["--json"]));
            let (code, plan, _) = crate::load::plan::json_run(&d.lay, &o, &d.s, "");
            assert_eq!(code, EXIT_PLAN_PROBLEMS, "{plan}");
            let plan = crate::json::parse(&plan).unwrap();
            let problems = plan.arr_at(&["problems"]).iter();
            let codes: Vec<_> = problems.map(|p| p.get_str("code")).collect();
            assert_eq!(codes, [Some("other_snapshot")], "{on:?} {serials:?}");
        }
    }
}

/// A container that assemble made to its end isn't made anew: what somebody
/// put into it since may be too far in to show.  One it stopped after is.
#[test]
fn a_container_made_to_its_end_is_not_made_anew() {
    for (stop, want) in [
        (None, EXIT_PLAN_PROBLEMS),
        (Some(("cryptsetup open", Before)), EXIT_OK),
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
        // (It has ended now, either way.)
        let marks = d.s.list("/run/bko-holt/left").into_iter();
        let mut says = marks.filter_map(|f| d.s.read(&format!("/run/bko-holt/left/{f}")));
        assert!(!says.any(|x| x.contains("begun")), "{stop:?}");
    }
}

/// Where what an assemble stage or a whole restore left is closed, a refusal
/// to make it anew names open first, and format while that is due.
#[test]
fn a_refusal_opens_what_is_closed() {
    for (on, to, run, then) in ON.into_iter().skip(1).flat_map(|on| {
        [
            (on, "assemble", ["--through", "close"], "format"),
            (on, "close", ["--only", "format"], "mount"),
        ]
    }) {
        // (Nothing but what is in the array shows whether format may run.)
        if (on, to) == (On::Array, "close") {
            continue;
        }
        let d = Disks::new("again-table-open", on, ["TARGET-1", "TARGET-2"], false);
        d.ok("vdb", A, &["--through", to, "--commit"]).unwrap();
        d.let_go();
        let (code, text, ran) = d.go("vdb", A, &[&run[..], &["--commit"]].concat());
        assert_eq!(
            (code, ran.len()),
            (EXIT_PLAN_PROBLEMS, 0),
            "{on:?} {to}: {text}"
        );
        let way = format!(
            "; to go on with it, run --only open, then --only {then} and the stages after it; "
        );
        assert!(text.contains(&way), "{on:?} {to}: {text}");
        let all = STAGES.iter().map(|s| s.name());
        for s in ["open"].into_iter().chain(all.skip_while(|s| *s != then)) {
            d.ok("vdb", A, &["--only", s, "--commit"]).unwrap();
        }
        assert!(d.finished("vdb"), "{on:?} {to}");
    }
}

/// Nor does it name mount once assemble, with --erase, has made a container
/// anew beside a file system that it didn't.
#[test]
fn a_refusal_names_no_mount_of_an_empty_container() {
    for on in [On::Luks, On::LuksVolume] {
        let d = Disks::new("again-table-bare", on, ["TARGET-1", "TARGET-2"], false);
        d.ok("vdb", A, &["--through", "close", "--commit"]).unwrap();
        let erase = ["--erase", "/dev/vdb", "--through", "assemble", "--commit"];
        d.ok("vdb", A, &erase).unwrap();
        let (code, text, ran) = d.go("vdb", A, &["--through", "close", "--commit"]);
        assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{on:?}: {text}");
        let node = d.node("vdb");
        let why = format!(
            "; there is no file system on {node}, so there is no going on with it; to start again, "
        );
        assert!(text.contains(&why), "{on:?}: {text}");
    }
}

/// What an assemble or format stage that stopped didn't come to is seen by
/// nothing else: what is there isn't mounted, nor does a refusal name mount.
/// Killed, the stage couldn't say what it had made: only --erase goes on, but
/// where that was an array, which holds what the partition stage saw there.
#[test]
fn nothing_is_mounted_while_a_stage_has_not_ended() {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    const V: [&str; 2] = ["--erase", "/dev/vdb"];
    let only = |s| ["--only", s, "--commit"];
    for (on, s, at) in [
        (On::Array, "assemble", "mdadm --create"),
        (On::Luks, "assemble", "luksFormat"),
        (On::Array, "format", "mkfs.btrfs"),
        (On::LuksVolume, "format", "mke2fs"),
    ] {
        for killed in [false, true] {
            let d = Disks::new("again-table-kill", on, ["TARGET-1", "TARGET-2"], true);
            let say = |x: &str| format!("{on:?} {s} {killed}: {x}");
            d.ok("vdb", A, &[&V[..], &only("partition")].concat())
                .unwrap();
            if s == "format" {
                d.ok("vdb", A, &only("assemble")).unwrap();
            }
            d.stop.set(Some((at, Done)));
            d.killed.set(killed);
            let end = catch_unwind(AssertUnwindSafe(|| d.go("vdb", A, &only(s)).0));
            let want = (!killed).then_some(EXIT_FAILED);
            assert_eq!(end.ok(), want, "{}", say(""));
            let refused = killed && (on, s) != (On::Array, "assemble");
            let started = "--only partition with --erase /dev/vdb";
            let (then, way) = if refused {
                let then = format!("to start again, run {started}, which wipes it first");
                (then, started.to_string())
            } else {
                (format!("run --only {s} again"), format!("--only {s}"))
            };
            let (code, text, ran) = d.go("vdb", A, &only("mount"));
            assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{}", say(&text));
            assert!(
                text.ends_with(&format!("bko-holt load: this session's {s} stage stopped or failed before its end, and what it didn't come to may be missing; {then}\nbko-holt load: nothing was mounted; run {way}\n")),
                "{}",
                say(&text)
            );
            let resume = d.status("vdb", A).at(&["resume"]).unwrap().compact();
            let go_on = resume.contains(&format!(r#""go_on":{},"#, !refused));
            assert!(
                go_on && !resume.contains("--only mount"),
                "{}",
                say(&resume)
            );
            d.let_go();
            if s == "format" {
                // Closed, it has to be opened first (/boot, made as load was
                // killed, shows all the same).
                let (code, text, ran) = d.go("vdb", A, &only("mount"));
                assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{}", say(&text));
                let (then, way) = if refused && on == On::LuksVolume {
                    (then, way)
                } else {
                    let way = "--only open, then --only format".to_string();
                    (format!("run {way} again"), way)
                };
                assert!(
                    text.ends_with(&format!(
                        "may be missing; {then}\nbko-holt load: nothing was mounted; run {way}\n"
                    )),
                    "{}",
                    say(&text)
                );
            }
            let close = ["--through", "close", "--commit"];
            let start = format!("; to start again, run {started}, which wipes it first");
            if (on, s) == (On::LuksVolume, "format") {
                // Closed, a container isn't made anew: what is in it shows
                // once it's open.
                let (code, text, ran) = d.go("vdb", A, &close);
                assert_eq!((code, ran.len()), (EXIT_PLAN_PROBLEMS, 0), "{}", say(&text));
                let on = "its end; to go on, run --only open, then --only format and the stages after it";
                assert!(text.contains(&format!("{on}{start}")), "{}", say(&text));
                d.ok("vdb", A, &only("open")).unwrap();
                if !killed {
                    d.ok("vdb", A, &only("format")).unwrap();
                }
            }
            if refused {
                let (code, text, ran) = d.go("vdb", A, &close);
                assert_eq!(code, EXIT_PLAN_PROBLEMS, "{}", say(&text));
                assert!(!ran.iter().any(|c| c.contains(at)), "{}", say(&text));
                assert!(
                    text.contains(&format!("anew, and as far as load can tell a restore may be in it; this session's {s} stage stopped or failed before its end, so there is no going on with it{start}")),
                    "{}",
                    say(&text)
                );
                d.let_go();
                d.ok("vdb", A, &[&V[..], &close].concat()).unwrap();
            } else {
                d.ok("vdb", A, &close).unwrap();
            }
            assert_eq!(d.files("vdb"), "A");
        }
    }
}

/// So it is where its first command stopped, on a disk that was blank too,
/// partitioned in the same run: what shows only then is the stage's.
#[test]
fn a_stage_that_stopped_in_its_first_command_has_not_ended() {
    for (on, at) in [
        (On::Partition, "mke2fs"),
        (On::Array, "mdadm --create"),
        (On::Array, "mkfs.btrfs"),
        (On::Luks, "luksFormat"),
        (On::Volume, "pvcreate"),
        (On::Volume, "mke2fs"),
    ] {
        for used in [false, true] {
            for (json, far) in JSON.into_iter().zip([PartWay, Done]) {
                let d = Disks::new("again-table-first", on, ["TARGET-1", "TARGET-2"], used);
                d.stop.set(Some((at, far)));
                let say = |x: &str| format!("{on:?} {at} {used} {far:?}: {x}");
                let (code, text, _) = d.go("vdb", A, &CLOSE);
                assert_eq!(code, EXIT_FAILED, "{}", say(&text));
                assert!(d.unfinished(), "{}", say(&text));
                not_mounted(&d, &[&["--only", "mount", "--commit"], json].concat())
                    .unwrap_or_else(|e| panic!("{}", say(&e)));
            }
        }
    }
}

/// One whose first command failed and changed nothing left nothing half done:
/// what was finished there is opened and mounted as before, and one from
/// before the machine started is gone on with to its end.
#[test]
fn a_stage_that_changed_nothing_leaves_nothing_half_done() {
    const MAKING: [(Stage, &str); 2] = [(Stage::Assemble, " /dev/vdb3"), (Stage::Format, "/dev/")];
    let all = [On::Array, On::Luks, On::Volume].map(|on| MAKING.map(|s| (on, s)));
    for (on, (s, at)) in all.into_iter().flatten() {
        for older in [false, true] {
            let d = Disks::new("again-table-still", on, ["TARGET-1", "TARGET-2"], true);
            if !older {
                onto(&d, "vdb", A, Fate::Whole, &[]).unwrap();
            }
            if s == Stage::Format {
                d.ok("vdb", A, &["--only", "open", "--commit"]).unwrap();
            }
            d.stop.set(Some((at, Before)));
            let run = ["--erase", "/dev/vdb", "--only", s.name(), "--commit"];
            let (code, text, mut ran) = d.go("vdb", A, &run);
            // (A group's metadata is written into a file first.)
            ran.retain(|c| !c.is_empty() && !c.starts_with("mkdir "));
            assert_eq!((code, ran.len()), (EXIT_FAILED, 1), "{on:?} {s:?}: {text}");
            assert!(!d.unfinished(), "{on:?} {s:?}");
            let then = ["open", "mount", "restore", "boot", "close"];
            for x in &then[..if older { 5 } else { 2 }] {
                d.ok("vdb", A, &["--only", x, "--commit"])
                    .unwrap_or_else(|e| panic!("{on:?} {s:?} {x}: {e}"));
            }
            assert!(d.finished("vdb"));
        }
    }
}

/// Nor has one changed nothing that opened a blank array, which nothing but
/// its node shows: the same command takes it down first.
#[test]
fn a_blank_array_that_the_first_command_opened_comes_down() {
    let d = Disks::new("again-table-opened", On::Array, ["BRIDGE"; 2], false);
    let run = |s| ["--erase", "/dev/vdb", "--only", s, "--commit"];
    for s in ["partition", "assemble"] {
        d.ok("vdb", A, &run(s)).unwrap();
    }
    d.let_go();
    d.stop.set(Some(("mdadm --create", Done)));
    assert_eq!(d.go("vdb", A, &run("assemble")).0, EXIT_FAILED);
    d.ok("vdb", A, &run("assemble")).unwrap();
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
                    d.ok("vdc", B, &["--only", "partition", "--commit"])
                        .unwrap();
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
                    let its_own = format!("would make {} ", node.split(' ').next().unwrap());
                    assert!(!text.contains(&its_own), "{a:?}: {text}");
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
            if on.on_both() {
                d.ok("vdc", B, &[&close[..], json].concat()).unwrap();
                assert_eq!(["vdb", "vdc"].map(|x| d.files(x)), ["A", "B"]);
            }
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
fn a_restore_on_an_array_beside_partitions() {
    walk(On::Beside, 251);
}

/// Closed, an array hides whether format is due, and gives back what it held:
/// the same command goes on, and format asks as its turn comes, of the file
/// systems beside it too.
#[test]
fn a_closed_array_beside_partitions_is_gone_on_with() {
    let mkfs = |c: &&String| {
        ["mke2fs", "mkswap", "mkfs"]
            .iter()
            .any(|p| c.starts_with(p))
    };
    let made = |ran: &[String]| ran.iter().filter(mkfs).count();
    for through in ["mount", "restore", "close"] {
        let d = Disks::new(
            "again-table-beside",
            On::Beside,
            ["TARGET-1", "TARGET-2"],
            true,
        );
        onto(&d, "vdb", A, Fate::Whole, &[]).unwrap();
        let run = ["--through", through, "--commit"];
        let (code, text, ran) = d.go("vdb", A, &run);
        assert_eq!((code, made(&ran)), (EXIT_OK, 0), "{through}: {text}");
        assert!(ran.iter().any(|c| c.contains("mdadm --create")), "{ran:?}");
        assert!(d.finished("vdb"));
        d.let_go();
        // One of them isn't the backup's any more.
        let boot = d.boot("vdb").unwrap();
        d.put("vdb1", with_uuid(boot.clone(), 1024 + 104, ROOT));
        let (code, text, ran) = d.go("vdb", A, &run);
        assert_eq!(
            (code, made(&ran)),
            (EXIT_PLAN_PROBLEMS, 0),
            "{through}: {text}"
        );
        assert!(text.contains("# ---- format ----\nbko-holt load: vda -> /dev/vdb: format would make /dev/vdb1 (ext2) anew"), "{text}");
        d.let_go();
        d.put("vdb1", boot);
        assert!(d.finished("vdb"));
    }
}

#[test]
fn a_restore_in_a_container() {
    walk(On::Luks, 419);
}

/// A copy by hand into a volume behind the swap one doesn't show in the
/// first 48 MiB of its partition, whether in a container or not: neither is
/// made anew once format has made file systems there.
#[test]
fn a_restore_behind_the_swap_volume() {
    use By::{Again, Hand, Load, Rest};
    for (on, stop) in [
        (On::Volume, Again("pvcreate", Before)),
        (On::LuksVolume, Again("cryptsetup open", Before)),
    ] {
        for (i, (assemble, format)) in [
            (Load, Load),
            (stop, Load),
            (Load, Again(on.mkfs(), PartWay)),
            (stop, Rest(on.mkfs(), Done)),
        ]
        .into_iter()
        .enumerate()
        {
            let how = [Load, assemble, format, Hand, Hand, Hand, Hand];
            let d = Disks::new("again-table-behind", on, ["TARGET-1", "TARGET-2"], true);
            d.boot_left.set(true);
            let json = on.luks() == (i % 2 == 0);
            walked(&d, &how, &[(A, json)]).unwrap_or_else(|e| panic!("{on:?} {how:?}: {e}"));
        }
    }
}

#[test]
fn a_restore_on_a_volume() {
    walk(On::Volume, 419);
}

#[test]
fn a_restore_on_a_volume_in_a_container() {
    walk(On::LuksVolume, 419);
}

#[test]
fn a_restore_on_a_volume_in_an_array() {
    walk(On::ArrayVolume, 419);
}

/// An older volume group comes back with its array, where the partition
/// stage doesn't reach it, and pvcreate takes no volume of a group: the same
/// command, given again, takes that one down first.
#[test]
fn an_older_group_comes_back_with_its_array() {
    for json in JSON {
        let d = Disks::new("again-table-group", On::ArrayVolume, ["BRIDGE"; 2], false);
        onto(&d, "vdb", A, Fate::Whole, json).unwrap();
        let close = [&ERASE[..], &["--through", "close", "--commit"], json].concat();
        d.ok("vdb", B, &[&PARTITION[..], json].concat()).unwrap();
        let (code, text, ran) = d.go("vdb", B, &close);
        assert_eq!(code, EXIT_FAILED, "{text}");
        assert!(ran.last().unwrap().contains("pvcreate"), "{ran:?}");
        assert!(
            text.contains("bko-holt load: assemble: run again, it first takes down what it made; to start again, run --only partition with --erase /dev/vdb, which lets go of that and wipes it\n"),
            "{text}"
        );
        d.ok("vdb", B, &close).unwrap();
        assert_eq!(d.files("vdb"), "B");
    }
}

/// Nor is the group its own that comes back with the array of a restore that
/// ended, when assemble run over that stops at it.
#[test]
fn a_group_that_comes_back_is_not_taken_for_a_stopped_assembles() {
    for json in JSON {
        let d = Disks::new("again-table-back", On::ArrayVolume, ["BRIDGE"; 2], false);
        onto(&d, "vdb", A, Fate::Whole, json).unwrap();
        let run = [&["--only", "assemble", "--commit"][..], json].concat();
        let codes = [(); 3].map(|()| {
            d.try_it("vdb", A, &run).unwrap();
            d.go("vdb", A, &run).0
        });
        assert_eq!(codes, [EXIT_PLAN_PROBLEMS; 3]);
        assert!(d.finished("vdb"));
    }
}

#[test]
fn two_disks_with_volumes() {
    two_disks(On::LuksVolume, 29);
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
#[ignore = "run by hand: a quarter of an hour with --release, hours without"]
fn every_way() {
    stopped_runs(1);
    for on in ON {
        if on.on_both() {
            two_disks(on, 1);
        }
        walk(on, 1);
    }
}
