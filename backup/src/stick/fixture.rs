//! A test's machine with rescue sticks plugged in (not cfg(test): the
//! integration tests use it too).
//!
//! Its sysfs, `/dev`, mount tables, swaps and udev records are a `Tree` that
//! bko-holt's `Sys` reads (privileged, so that `/dev` files are read as
//! devices).  The system's own disk is `nvme0n1`, with no ISO 9660.
//!
//! Each stick's config partition is a folder of its files, and a real FAT16
//! image of them in `/dev` (bko-holt's `testimg`), made again whenever the
//! fixture changes them.  A mount hands out the folder, and the unmount packs
//! it into the image again: what find.rs, `copy_of` and bko-holt's `stick`
//! document then read is what the write left, through the FAT reader.
//!
//! The whole disk in `/dev` is a file of its own, all zeros: `take` gives it to
//! `stick write`, and `reread` makes the partitions of a stick never written,
//! or none, by whether anything was written to its start.  (A `ReadOnly` one
//! keeps those it has.)

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::missing_panics_doc,
    reason = "test fixtures: a setup failure fails the test"
)]

use super::find::{Ask, Disk, Level, Stick};
use super::raw::{Raw, Taken};
use super::{Media, StickJsonStep};
use bko_holt::bytes::MemSource;
use bko_holt::fatfs::testimg::{Geometry, Node, dir, fat, fat16, file};
use bko_holt::fatfs::{Entry, Kind, Volume};
use bko_holt::sys::Sys;
use bko_holt::testutil::{TempDir, Tree};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The image that the marker and each `stick.json` name.
pub const IMAGE_ID: &str = bko_holt::stick::sample::IMAGE_ID;
/// The `install_id` of the machine `system` describes.
pub const LOVELACE: &str = bko_holt::stick::sample::LOVELACE;
/// Another machine's `install_id`.
pub const BABBAGE: &str = bko_holt::stick::sample::BABBAGE;
/// The `stick_id` the fixture's random source gives, every time.
pub const NEW_ID: &str = "5e1f7a2b-3c4d-4e5f-8a6b-7c8d9e0f1a2b";
/// A second stick's `stick_id`.
pub const STICK_B: &str = "9d8c7b6a-0000-4000-8000-000000000002";
/// The config partition's size in 512-byte sectors (the marker's).
pub const SECTORS: u64 = 32768;
/// The config partition's FAT serial (the marker's).
pub const SERIAL: u32 = 0x3f2a_9c71;
/// The config partition's FAT label (the marker's).
pub const LABEL: &str = "BACKOTTER";

/// The marker, as `sample::marker(3)` with a kernel and an `OpenZFS`.
pub fn marker() -> String {
    let platform = "\"platform\": \"linux\",";
    let kernel = "\"kernel\": \"7.0.0-30-generic\",";
    let zfs = "\"zfs\": {\"version\": \"2.4.1\", \"features\": [\"encryption\", \"draid\"]},";
    bko_holt::stick::sample::marker(3)
        .replace(platform, &format!("{platform}\n  {kernel}\n  {zfs}"))
}

/// lovelace's system.json (bko-holt's sample) as backup SEQ, EXTRA at
/// its end (`layout_of`'s, say).
pub fn system(seq: u64, extra: &str) -> String {
    bko_holt::stick::sample::system(LOVELACE, "lovelace", "", extra)
        .replace("\"sequence\": 42", &format!("\"sequence\": {seq}"))
}

/// system.json's tail carrying a dump of about N bytes as its `layout`.
pub fn layout_of(n: usize) -> String {
    let pad = "x".repeat(n);
    format!(", \"layout\": {{\"format\": \"bko-holt\", \"schema\": 1, \"pad\": \"{pad}\"}}")
}

/// How a stick is attached.  Only on USB does udev say that its partition 1
/// is an ISO 9660; any other's is found by the volume descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StickKind {
    /// On USB (its sysfs path through a USB host), not removable.
    Usb,
    /// A card reader's: removable, not on USB.
    Removable,
    /// A fixed disk (SATA): neither.
    Fixed,
    /// A loop device: no hardware behind it, so neither model nor serial.
    Loop,
}

/// How a disk is in use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    /// Its config partition mounted, in the tool's own namespace.
    Mounted,
    /// Its config partition held by a device-mapper device.
    Holder,
    /// Its partition 2 swapped to.
    Swap,
    /// Its partition 2 a ZFS member.
    Zfs,
    /// Mounted by the tool itself, under /run/bko-backup.
    Own,
    /// Mounted in the system's namespace only (`/proc/1/mountinfo`): the
    /// desktop's automount after the tool's namespace was made.
    SystemMounted,
    /// Claimed (`O_EXCL` fails), though no mount table shows it.  The only
    /// one that makes `claim` fail.
    Claimed,
}

/// How a disk takes what is written to it (`take`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flash {
    Good,
    /// Every write fails.
    ReadOnly,
    /// It takes all, and reads as zeros.
    Forgets,
}

/// How a config partition differs from the image's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BadFat {
    /// Another FAT serial.
    Serial,
    /// The label of a FAT that has none, `NO NAME`.
    Label,
    /// No `stick.json`.
    NoStickJson,
    /// A `stick.json` with another `image_id`.
    OtherImage,
    /// Zeros: no FAT, and not to be mounted.
    NotFat,
}

/// A config partition: what its image is made of.
struct Part {
    files: TempDir,
    serial: u32,
    label: String,
    /// Not a FAT at all (zeros).
    broken: bool,
}

/// What a test does to the machine in the middle of a call: while `stick
/// repair`'s prompt waits, or right after an unmount.
pub type AtConfirm = Box<dyn FnOnce(&mut Fixture)>;

/// What a test does to the taken disk right after a write or sync of `stick
/// update`.
pub type AtCall = Box<dyn FnOnce(&mut dyn Raw)>;

/// The machine: a `Media` whose sticks a test plugs in, damages and looks at.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a switch a test turns"
)]
pub struct Fixture {
    /// The machine's files, which `sys` reads.
    pub tree: Tree,
    sys: Sys,
    /// The marker on each partition 1, by its device; None when it has none.
    markers: BTreeMap<String, Option<String>>,
    /// The partitions whose marker was asked for.
    read: Vec<String>,
    /// The config partitions, by their devices.
    parts: BTreeMap<String, Part>,
    /// How each stick is attached, and its minor device number.
    disks: BTreeMap<String, (StickKind, u32)>,
    mounted: Option<String>,
    /// The mounts made.
    log: Vec<String>,
    /// statvfs's free bytes on a mounted config partition, whatever is on it.
    pub free: u64,
    /// What `fsck` exits with: with `-a`, then with `-n`.
    pub fsck: (i32, i32),
    /// Each `fsck` run: "-a DEV" or "-n DEV".
    pub fsck_log: Vec<String>,
    /// Each `mkfs` asked for: "DEV LABEL SERIAL".
    pub mkfs_log: Vec<String>,
    /// What `confirm` answers.
    pub yes: bool,
    /// The prompts asked.
    pub asked: Vec<String>,
    uuids: usize,
    /// The next stick's minor device number; its partitions' follow it.
    next_devno: u32,
    /// Partitions whose `claim` fails.
    pub claimed: Vec<String>,
    /// The partitions claimed, or tried.
    pub claims: Vec<String>,
    /// Run once, at the next `confirm`, before it answers (a stick swapped
    /// while the person reads the prompt).
    pub at_confirm: Option<AtConfirm>,
    /// The `stick.json` write's step that fails (every time), and how.
    pub stick_json_fails: Option<(StickJsonStep, std::io::ErrorKind)>,
    /// Before each step of a `stick.json` write, the partition's files: what
    /// a power cut there leaves.
    pub stick_json_steps: Vec<(StickJsonStep, BTreeMap<String, Vec<u8>>)>,
    /// `unmount` says it failed (the files written all the same, and nothing
    /// mounted any more).
    pub unmount_fails: bool,
    /// Run once, after the next unmount (a sector that doesn't keep what
    /// was written to it).
    pub after_unmount: Option<AtConfirm>,
    /// Whether a person is at the terminal.
    pub terminal: bool,
    /// The word that the last `confirm` asked for.
    pub word: String,
    /// Where `resolve` leads, by the link.
    pub links: BTreeMap<String, String>,
    /// The places `unmount_for_all` was asked for.
    pub closed: Vec<String>,
    /// What `unmount_for_all` fails with.
    pub close_fails: Option<String>,
    /// Run once, at the next `unmount_for_all`, before it does anything.
    pub at_close: Option<AtConfirm>,
    /// Run once, at the next `take`, when the disk is open.
    pub at_take: Option<AtConfirm>,
    pub flash: Flash,
    /// What `reread` fails with when it is to wait for partitions.
    pub reread_fails: Option<String>,
    /// Run once, at the next `reread` that is to wait for partitions.
    pub at_reread: Option<AtConfirm>,
    /// `reread` leaves the partitions as they are (`stick update`'s tests: a
    /// stick whose whole disk is real bytes).
    pub keeps_partitions: bool,
    /// What is on the backups' partition; None: it can't be mounted.
    pub backups: Option<PathBuf>,
    /// Run once, at the next `mount_backups`.
    pub at_backups: Option<AtConfirm>,
    /// The mounts of it, each by where it starts and its size.
    pub backup_mounts: Vec<(u64, u64)>,
    /// What is typed at each password prompt; "": Enter alone.  Once they are
    /// used up, the terminal gives no answer.
    pub passwords: std::collections::VecDeque<String>,
    /// The password prompts.
    pub password_prompts: Vec<String>,
    /// The file mounted by `mount_file`, and its files.
    file: Option<(PathBuf, TempDir)>,
    /// Where `stick update`'s writes are cut off, if they are.
    pub cut: Option<Cut>,
    /// The writes and syncs of `stick update` so far.
    pub calls: std::rc::Rc<std::cell::Cell<usize>>,
    /// Run once, right after this write or sync, counted from 1.
    pub at_call: std::rc::Rc<std::cell::RefCell<Option<(usize, AtCall)>>>,
    /// Whether `writer` was given a disk that is written past the cache, each
    /// time.
    pub past_cache: std::rc::Rc<std::cell::RefCell<Vec<bool>>>,
}

/// What of the writes since the last sync is on the stick after a cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Left {
    All,
    Nothing,
    /// The first half of each.
    Half,
    /// Every other sector of each.
    Odd,
}

/// A stick pulled out at its write or sync number AT, counted from 1.
#[derive(Debug, Clone, Copy)]
pub struct Cut {
    pub at: usize,
    pub left: Left,
}

/// A taken disk, for `stick update`, that is cut off.
struct Cutter<'a> {
    disk: &'a mut Taken,
    cut: Option<Cut>,
    calls: std::rc::Rc<std::cell::Cell<usize>>,
    at_call: std::rc::Rc<std::cell::RefCell<Option<(usize, AtCall)>>>,
    /// The writes since the last sync: where, and what was there.
    open: Vec<(u64, Vec<u8>)>,
}

impl Cutter<'_> {
    fn works(&mut self) -> std::io::Result<()> {
        self.calls.set(self.calls.get() + 1);
        let now = |(at, _): &mut (usize, AtCall)| *at == self.calls.get();
        let act = self.at_call.borrow_mut().take_if(now);
        if let Some((_, act)) = act {
            act(self.disk);
        }
        let Some(cut) = self.cut.filter(|cut| self.calls.get() >= cut.at) else {
            return Ok(());
        };
        for (at, was) in std::mem::take(&mut self.open).iter().rev() {
            for (n, old) in was.chunks(512).enumerate() {
                let lost = match cut.left {
                    Left::All => false,
                    Left::Nothing => true,
                    Left::Half => n * 1024 >= was.len(),
                    Left::Odd => n % 2 == 0,
                };
                if lost {
                    self.disk.write(at + n as u64 * 512, old)?;
                }
            }
        }
        Err(std::io::Error::other("no such device"))
    }
}

impl Raw for Cutter<'_> {
    fn size(&self) -> u64 {
        self.disk.size()
    }

    fn write(&mut self, at: u64, b: &[u8]) -> std::io::Result<()> {
        if self.cut.is_some_and(|cut| self.calls.get() >= cut.at) {
            return Err(std::io::Error::other("no such device"));
        }
        let was = self.disk.read(at, b.len()).unwrap();
        self.disk.write(at, b)?;
        self.open.push((at, was));
        self.works()
    }

    fn sync(&mut self) -> std::io::Result<()> {
        self.works()?;
        self.open.clear();
        self.disk.sync()
    }

    fn read(&mut self, at: u64, len: usize) -> Result<Vec<u8>, String> {
        match self.cut {
            Some(cut) if self.calls.get() >= cut.at => Err("no such device".into()),
            _ => self.disk.read(at, len),
        }
    }

    fn sees_a_swap(&self) -> bool {
        self.disk.sees_a_swap()
    }
}

/// The name of DISK's partition N: `sdc3`, but `loop7p3` after a digit.
fn part_name(disk: &str, n: u32) -> String {
    let after_digit = disk.ends_with(|c: char| c.is_ascii_digit());
    let p = if after_digit { "p" } else { "" };
    format!("{disk}{p}{n}")
}

/// What is in the folder P, for an image: in the order of the names, so that
/// the same files always give the same image.
fn nodes(p: &Path) -> Vec<Node> {
    // autorewritten
    let mut entries: Vec<_> = std::fs::read_dir(p).unwrap().flatten().collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    let node = |e: &std::fs::DirEntry| {
        let (path, name) = (e.path(), e.file_name());
        let name = name.to_string_lossy();
        if path.is_dir() {
            dir(&name, nodes(&path))
        } else {
            file(&name, std::fs::read(path).unwrap())
        }
    };
    entries.iter().map(node).collect()
}

/// NAME in the folder AT, itself a path from the partition's root ("").
fn path_in(at: &str, name: &str) -> String {
    if at.is_empty() {
        name.to_string()
    } else {
        format!("{at}/{name}")
    }
}

/// A small FAT12 of TOTAL sectors, for a partition 3 that is written often.
pub fn small_fat(total: u32, serial: u32, label: &str, nodes: &[Node]) -> Vec<u8> {
    let g = Geometry {
        kind: Kind::Fat12,
        total,
        spc: 1,
        reserved: 1,
        fatsz: 12,
        root_entries: 224,
        first: 2,
    };
    fat(g, serial, label, nodes)
}

/// Adds to OUT the files in VOL's folder AT (None: the root) and below:
/// path, bytes.  PATH is AT's own path.
fn walk(vol: &Volume<'_>, at: Option<&Entry>, path: &str, out: &mut BTreeMap<String, Vec<u8>>) {
    // autorewritten
    for e in vol.read_dir(at).unwrap() {
        let path = path_in(path, &e.name);
        if e.dir {
            walk(vol, Some(&e), &path, out);
        } else {
            // Any size: the whole partition is far smaller.
            out.insert(path, vol.read_file(&e, 1 << 30).unwrap());
        }
    }
}

/// Adds to OUT the files in the folder P and below: path, bytes.  AT is P's
/// own path on the partition.
fn folder_files(p: &Path, at: &str, out: &mut BTreeMap<String, Vec<u8>>) {
    for e in std::fs::read_dir(p).unwrap().flatten() {
        let path = path_in(at, &e.file_name().to_string_lossy());
        if e.path().is_dir() {
            folder_files(&e.path(), &path, out);
        } else {
            out.insert(path, std::fs::read(e.path()).unwrap());
        }
    }
}

/// Puts the system's own disk in TREE, its partition 1 mounted at `/`, and
/// an empty table of swaps.
fn add_system_disk(tree: &Tree) {
    // autorewritten
    let base = "/sys/block/nvme0n1";
    let p1 = format!("{base}/nvme0n1p1");
    tree.disk("nvme0n1", "259:0", &[0u8; 4096], 512)
        .file(&format!("{base}/device/model"), "Samsung SSD 990 PRO 1TB\n")
        .file(&format!("{p1}/dev"), "259:1\n")
        .file(&format!("{p1}/partition"), "1\n")
        .file(&format!("{p1}/size"), "4\n")
        .dir(&format!("{p1}/holders"))
        .file("/dev/nvme0n1p1", [0u8; 2048])
        .file(
            "/proc/self/mountinfo",
            "22 1 259:1 / / rw,relatime - ext4 /dev/nvme0n1p1 rw\n",
        )
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
}

/// The files of a config partition with no machine's folder, its
/// `stick.json`'s `stick_id` ID (null when None).
fn new_config_files(id: Option<&str>) -> TempDir {
    // autorewritten
    let files = TempDir::new("bko-backup-stick-config");
    let stick_id = id.map_or_else(|| "null".to_string(), |id| format!("\"{id}\""));
    let stick_json = bko_holt::stick::sample::stick_json()
        .replace("\"9d8c7b6a-0000-4000-8000-000000000001\"", &stick_id);
    let settings = bko_holt::stick::sample::SETTINGS_SHIPPED;

    let own = files.path().join("backotter");
    std::fs::create_dir(&own).unwrap();
    std::fs::write(own.join("stick.json"), stick_json).unwrap();
    std::fs::write(own.join("settings.json"), settings).unwrap();
    std::fs::write(files.path().join("README.txt"), "BackOtter\n").unwrap();
    std::fs::create_dir(own.join("machines")).unwrap();
    files
}

impl Fixture {
    /// A machine with one stick, DISK, attached as KIND, its `stick.json`'s
    /// `stick_id` null (never written).
    pub fn with_stick(disk: &str, kind: StickKind) -> Self {
        // autorewritten
        let tree = Tree::new("bko-backup-stick");
        add_system_disk(&tree);
        let mut fx = Fixture {
            sys: Sys::sysroot(tree.root(), true),
            tree,
            markers: BTreeMap::new(),
            read: Vec::new(),
            parts: BTreeMap::new(),
            disks: BTreeMap::new(),
            mounted: None,
            log: Vec::new(),
            free: 200 << 20,
            fsck: (0, 0),
            fsck_log: Vec::new(),
            mkfs_log: Vec::new(),
            yes: false,
            asked: Vec::new(),
            uuids: 0,
            next_devno: 32,
            claimed: Vec::new(),
            claims: Vec::new(),
            at_confirm: None,
            stick_json_fails: None,
            stick_json_steps: Vec::new(),
            unmount_fails: false,
            after_unmount: None,
            terminal: true,
            word: String::new(),
            links: BTreeMap::new(),
            closed: Vec::new(),
            close_fails: None,
            at_close: None,
            at_take: None,
            flash: Flash::Good,
            reread_fails: None,
            at_reread: None,
            keeps_partitions: false,
            backups: None,
            at_backups: None,
            backup_mounts: Vec::new(),
            passwords: std::collections::VecDeque::new(),
            password_prompts: Vec::new(),
            file: None,
            cut: None,
            calls: std::rc::Rc::default(),
            at_call: std::rc::Rc::default(),
            past_cache: std::rc::Rc::default(),
        };
        fx.add_stick(disk, kind, None);
        fx
    }

    /// Another stick, DISK, attached as KIND, with `stick_id` ID (null when
    /// None).  The first stick's serial is AA0001, every later one's BB0001;
    /// a loop device has none.
    pub fn add_stick(&mut self, disk: &str, kind: StickKind, id: Option<&str>) {
        // autorewritten
        let minor = self.next_devno;
        self.disks.insert(disk.into(), (kind, minor));
        let major = Self::major(kind);
        // Room for its partitions' numbers, as sd disks have it.
        self.next_devno += 16;
        let base = format!("/sys/block/{disk}");
        let tree = &self.tree;

        if kind == StickKind::Usb {
            // As in a real sysfs, a link to the disk's place below its bus:
            // find.rs sees by it that the disk is on USB.
            let place = format!(
                "devices/pci0000:00/0000:00:14.0/usb2/2-{minor}/2-{minor}:1.0/\
                 host6/target6:0:0/6:0:0:0/block/{disk}"
            );
            tree.dir(&format!("/sys/{place}"))
                .symlink(&base, &format!("../{place}"));
        }
        let sectors = 64 + 2048 + SECTORS + 2048;
        let removable = u8::from(kind == StickKind::Removable);
        tree.file(&format!("{base}/dev"), format!("{major}:{minor}\n"))
            .file(&format!("{base}/size"), format!("{sectors}\n"))
            .file(&format!("{base}/removable"), format!("{removable}\n"))
            .dir(&format!("{base}/holders"));
        self.zeros(&format!("/dev/{disk}"), sectors * 512);
        let tree = &self.tree;
        if kind != StickKind::Loop {
            let serial = if self.disks.len() == 1 {
                "AA0001"
            } else {
                "BB0001"
            };
            tree.file(&format!("{base}/device/model"), "Cruzer Blade    \n")
                .file(
                    &format!("/run/udev/data/b{major}:{minor}"),
                    format!("E:ID_SERIAL_SHORT={serial}\n"),
                );
        }
        self.add_partitions(disk, id);
    }

    fn major(kind: StickKind) -> u32 {
        if kind == StickKind::Loop { 7 } else { 8 }
    }

    /// The file P, BYTES zeros that take no room.
    fn zeros(&self, p: &str, bytes: u64) {
        self.tree.file(p, "");
        let file = std::fs::File::options().write(true).open(self.tree.p(p));
        file.unwrap().set_len(bytes).unwrap();
    }

    /// DISK's partitions, those of a new stick but for its `stick_id` ID.
    fn add_partitions(&mut self, disk: &str, id: Option<&str>) {
        let (kind, minor) = self.disks[disk];
        let (major, base) = (Self::major(kind), format!("/sys/block/{disk}"));
        let tree = &self.tree;
        // Puts partition N in sysfs, and gives its device number.
        let partition = |n: u32, sectors: u64| {
            let at = format!("{base}/{}", part_name(disk, n));
            let devno = format!("{major}:{}", minor + n);
            tree.file(&format!("{at}/dev"), format!("{devno}\n"))
                .file(&format!("{at}/partition"), format!("{n}\n"))
                .file(&format!("{at}/size"), format!("{sectors}\n"))
                .dir(&format!("{at}/holders"));
            devno
        };
        let devno = partition(1, 2048);
        // An ISO 9660 to udev, or by its volume descriptor (sector 16, of
        // 2048 bytes): never both, so that each way is tried alone.
        let mut iso = vec![0u8; 17 * 2048];
        if kind == StickKind::Usb {
            tree.file(
                &format!("/run/udev/data/b{devno}"),
                "E:ID_FS_TYPE=iso9660\n",
            );
        } else {
            iso[16 * 2048 + 1..][..5].copy_from_slice(b"CD001");
        }
        let p1 = format!("/dev/{}", part_name(disk, 1));
        tree.file(&p1, iso);
        self.markers.insert(p1, Some(marker()));
        partition(2, 1024);
        self.zeros(&format!("/dev/{}", part_name(disk, 2)), 1024 * 512);
        partition(3, SECTORS);

        let config = Part {
            files: new_config_files(id),
            serial: SERIAL,
            label: LABEL.into(),
            broken: false,
        };
        let dev = Self::config_dev(disk);
        self.parts.insert(dev.clone(), config);
        self.pack(&dev);
    }

    /// DISK's partitions gone, a test's own too, as `reread` finds a disk whose
    /// start is zeros.
    pub fn drop_partitions(&mut self, disk: &str) {
        let base = format!("/sys/block/{disk}");
        for name in self.sys.list(&base) {
            let at = format!("{base}/{name}");
            if !self.sys.exists(&format!("{at}/partition")) {
                continue;
            }
            let dev = format!("/dev/{name}");
            let devno = self.sys.read_trim(&format!("{at}/dev")).unwrap();
            let _ = std::fs::remove_file(self.tree.p(&format!("/run/udev/data/b{devno}")));
            let _ = std::fs::remove_file(self.tree.p(&dev));
            std::fs::remove_dir_all(self.tree.p(&at)).unwrap();
            self.markers.remove(&dev);
            self.parts.remove(&dev);
        }
    }

    /// DISK's partition N made to hold B, whatever is there now: no stick's.
    pub fn set_partition(&mut self, disk: &str, n: u32, b: &[u8]) {
        let (kind, minor) = self.disks[disk];
        let name = part_name(disk, n);
        let at = format!("/sys/block/{disk}/{name}");
        let devno = format!("{}:{}\n", Self::major(kind), minor + n);
        self.tree
            .file(&format!("{at}/dev"), devno)
            .file(&format!("{at}/partition"), format!("{n}\n"))
            .file(&format!("{at}/size"), format!("{}\n", b.len() / 512))
            .dir(&format!("{at}/holders"))
            .file(&format!("/dev/{name}"), b);
    }

    /// DISK's partition N mounted at AT, as TABLE (`self` or `1`) has it.
    pub fn mounted_at(&mut self, table: &str, disk: &str, n: u32, at: &str) {
        let table = format!("/proc/{table}/mountinfo");
        let (_, minor) = self.disks[disk];
        let dev = format!("/dev/{}", part_name(disk, n));
        let mounts = self.sys.read(&table).unwrap_or_default();
        let line = format!("77 22 8:{} / {at} rw - vfat {dev} rw\n", minor + n);
        self.tree.file(&table, mounts + &line);
    }

    /// The machine with another stick: DISK, removable and on USB, its one
    /// partition a FAT labelled LABEL that holds NODES.
    pub fn with_fat(disk: &str, label: &str, nodes: &[Node]) -> Self {
        let mut fx = Fixture::with_stick(disk, StickKind::Usb);
        fx.set_removable(disk, true);
        fx.drop_partitions(disk);
        fx.set_partition(disk, 1, &fat16(8192, 7, label, nodes));
        fx
    }

    /// DISK as sysfs has it: removable, or not.
    pub fn set_removable(&mut self, disk: &str, is: bool) {
        let at = format!("/sys/block/{disk}/removable");
        self.tree.file(&at, format!("{}\n", u8::from(is)));
    }

    /// The device of DISK's config partition.
    fn config_dev(disk: &str) -> String {
        format!("/dev/{}", part_name(disk, 3))
    }

    /// The image of the config partition DEV made again from its folder.
    fn pack(&self, dev: &str) {
        // autorewritten
        let part = &self.parts[dev];
        let image = if part.broken {
            vec![0u8; 4096]
        } else {
            let sectors = u16::try_from(SECTORS).unwrap();
            let nodes = nodes(part.files.path());
            fat16(sectors, part.serial, &part.label, &nodes)
        };
        self.tree.file(dev, image);
    }

    /// Makes CHANGE to the folder of DISK's config partition, then its image
    /// again.
    fn change(&self, disk: &str, change: impl FnOnce(&Path)) {
        let dev = Self::config_dev(disk);
        change(self.parts[&dev].files.path());
        self.pack(&dev);
    }

    /// The files on DISK's config partition, read through bko-holt's FAT
    /// reader: path, bytes.  What was written to a partition still mounted
    /// isn't among them.
    pub fn files(&self, disk: &str) -> BTreeMap<String, Vec<u8>> {
        let image = std::fs::read(self.tree.p(&Self::config_dev(disk))).unwrap();
        let image = MemSource(image);
        let vol = Volume::open(&image).unwrap();
        let mut files = BTreeMap::new();
        walk(&vol, None, "", &mut files);
        files
    }

    /// The file PATH, holding B, put on DISK's config partition, in folders
    /// made as needed.
    pub fn put(&mut self, disk: &str, path: &str, b: &[u8]) {
        self.change(disk, |folder| {
            let file = folder.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, b).unwrap();
        });
    }

    /// The file or folder PATH taken off DISK's config partition.
    pub fn remove(&mut self, disk: &str, path: &str) {
        self.change(disk, |folder| {
            let gone = folder.join(path);
            if gone.is_dir() {
                std::fs::remove_dir_all(gone).unwrap();
            } else {
                std::fs::remove_file(gone).unwrap();
            }
        });
    }

    /// DISK's config partition made to hold FILES, no other.  Its folders
    /// stay, empty or not.
    pub fn set_files(&mut self, disk: &str, files: &BTreeMap<String, Vec<u8>>) {
        for (path, b) in files {
            self.put(disk, path, b);
        }
        for path in self.files(disk).keys().filter(|p| !files.contains_key(*p)) {
            self.remove(disk, path);
        }
    }

    /// The stick find.rs takes, alone and passing.
    pub fn the_stick(&mut self) -> Stick {
        self.the_stick_at(Level::Write)
    }

    /// The stick find.rs takes at LEVEL, alone and passing.
    pub fn the_stick_at(&mut self, level: Level) -> Stick {
        let f = super::find::find(self, &Ask::default(), level);
        match super::find::choose(&f, None) {
            super::find::Choice::One(s) => s.clone(),
            other => panic!("no one stick: {other:?} {f:?}"),
        }
    }

    /// DISK put in use, as HOW says.  Each use is added to those there are.
    pub fn busy(&mut self, disk: &str, how: Busy) {
        // autorewritten
        let base = format!("/sys/block/{disk}");
        let (p2, p3) = (part_name(disk, 2), part_name(disk, 3));
        let devno = |p: &str| self.sys.read_trim(&format!("{base}/{p}/dev")).unwrap();
        let (devno3, devno2) = (devno(&p3), devno(&p2));
        let mounts = self.sys.read("/proc/self/mountinfo").unwrap();
        match how {
            Busy::Mounted | Busy::Own => {
                let at = if how == Busy::Own {
                    "/run/bko-backup/stick"
                } else {
                    "/media/m/BACKOTTER"
                };
                self.tree.file(
                    "/proc/self/mountinfo",
                    format!("{mounts}40 22 {devno3} / {at} rw - vfat /dev/{p3} rw\n"),
                );
            }
            Busy::SystemMounted => {
                let table = "/proc/1/mountinfo";
                let mounts = self.sys.read(table).unwrap_or_default();
                let (at, options) = ("/media/m/BACKOTTER", "rw,nosuid,nodev");
                self.tree.file(
                    table,
                    format!("{mounts}612 29 {devno3} / {at} {options} - vfat /dev/{p3} rw\n"),
                );
            }
            Busy::Claimed => self.claimed.push(format!("/dev/{p3}")),
            Busy::Holder => {
                self.tree.dir(&format!("{base}/{p3}/holders/dm-3"));
            }
            Busy::Swap => {
                let swaps = self.sys.read("/proc/swaps").unwrap();
                self.tree.file(
                    "/proc/swaps",
                    format!("{swaps}/dev/{p2}\tpartition\t524284\t0\t-2\n"),
                );
            }
            Busy::Zfs => {
                let record = format!("/run/udev/data/b{devno2}");
                self.tree.file(&record, "E:ID_FS_TYPE=zfs_member\n");
            }
        }
    }

    /// DISK's serial, as udev has it, made SERIAL (another disk given its
    /// kernel name and device number).
    pub fn set_serial(&mut self, disk: &str, serial: &str) {
        let devno = self.sys.read_trim(&format!("/sys/block/{disk}/dev"));
        self.tree.file(
            &format!("/run/udev/data/b{}", devno.unwrap()),
            format!("E:ID_SERIAL_SHORT={serial}\n"),
        );
    }

    /// DISK's config partition's `stick.json` given the `stick_id` ID
    /// (null when None).
    pub fn set_stick_id(&mut self, disk: &str, id: Option<&str>) {
        self.change(disk, |folder| {
            let path = folder.join("backotter/stick.json");
            let mut doc = bko_holt::json::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
            doc.put("stick_id", id);
            std::fs::write(&path, doc.pretty()).unwrap();
        });
    }

    /// DISK's config partition gone from sysfs, as on a stick written with a
    /// file-copying tool.  Its `/dev` file stays, and can be mounted.
    pub fn drop_config_partition(&mut self, disk: &str) {
        let p3 = part_name(disk, 3);
        let folder = self.tree.p(&format!("/sys/block/{disk}/{p3}"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    /// The size sysfs gives for DISK's config partition made SECTORS (of 512
    /// bytes); its image stays as it is.
    pub fn resize_config_partition(&mut self, disk: &str, sectors: u64) {
        let p3 = part_name(disk, 3);
        self.tree.file(
            &format!("/sys/block/{disk}/{p3}/size"),
            format!("{sectors}\n"),
        );
    }

    /// DISK's config partition made to differ from the image's as BAD says.
    pub fn bad_fat(&mut self, disk: &str, bad: BadFat) {
        // autorewritten
        let dev = Self::config_dev(disk);
        let p = self.parts.get_mut(&dev).unwrap();
        let stick_json = p.files.path().join("backotter/stick.json");
        match bad {
            BadFat::Serial => p.serial = 0x1234_5678,
            BadFat::Label => p.label = "NO NAME".into(),
            BadFat::NoStickJson => std::fs::remove_file(stick_json).unwrap(),
            BadFat::OtherImage => {
                let text = std::fs::read_to_string(&stick_json).unwrap();
                std::fs::write(&stick_json, text.replace(IMAGE_ID, BABBAGE)).unwrap();
            }
            BadFat::NotFat => p.broken = true,
        }
        self.pack(&dev);
    }

    /// The marker on DEV (a stick's partition 1) made TEXT.
    pub fn marker_text(&mut self, dev: &str, text: &str) {
        self.markers.insert(dev.into(), Some(text.into()));
    }

    /// DEV without a marker: some other image's ISO 9660.
    pub fn no_marker(&mut self, dev: &str) {
        self.markers.insert(dev.into(), None);
    }

    /// The partitions whose marker was read, once for each time.
    pub fn markers_read(&self) -> &[String] {
        &self.read
    }

    /// Each mount made: "DEV rw" or "DEV ro".
    pub fn mounts(&self) -> &[String] {
        &self.log
    }

    /// The partition mounted now.
    pub fn mounted(&self) -> Option<&str> {
        self.mounted.as_deref()
    }

    /// How many UUIDs were asked for.
    pub fn uuids_made(&self) -> usize {
        self.uuids
    }
}

impl Media for Fixture {
    fn sys(&self) -> &Sys {
        &self.sys
    }

    fn marker(&mut self, dev: &str) -> Result<Option<String>, String> {
        self.read.push(dev.into());
        Ok(self.markers.get(dev).cloned().flatten())
    }

    /// The partition's folder.  Nothing keeps a read-only mount from being
    /// written to: `mounts` tells which it was.
    fn mount(&mut self, dev: &str, rw: bool) -> Result<PathBuf, String> {
        // autorewritten
        assert!(self.mounted.is_none(), "one mount at a time");
        let Some(part) = self.parts.get(dev) else {
            return Err(format!("{dev}: no such partition"));
        };
        if part.broken {
            return Err(format!("{dev}: wrong fs type, bad superblock"));
        }
        let how = if rw { "rw" } else { "ro" };
        self.log.push(format!("{dev} {how}"));
        self.mounted = Some(dev.into());
        Ok(part.files.path().to_path_buf())
    }

    fn unmount(&mut self) -> Result<(), String> {
        // autorewritten
        if let Some((image, files)) = self.file.take() {
            let old = std::fs::read(&image).unwrap();
            let old = MemSource(old);
            let vol = Volume::open(&old).unwrap();
            let label = vol.boot_label.clone().unwrap();
            let total = u32::try_from(old.0.len() / 512).unwrap();
            let new = small_fat(total, vol.serial.unwrap(), &label, &nodes(files.path()));
            std::fs::write(&image, new).unwrap();
            return Ok(());
        }
        let dev = self.mounted.take().ok_or("nothing mounted")?;
        self.pack(&dev);
        if let Some(then) = self.after_unmount.take() {
            then(self);
        }
        if self.unmount_fails {
            return Err("umount: target is busy".into());
        }
        Ok(())
    }

    fn mount_file(&mut self, file: &Path) -> Result<PathBuf, String> {
        assert!(self.file.is_none() && self.mounted.is_none());
        let image = MemSource(std::fs::read(file).unwrap());
        let mut all = BTreeMap::new();
        walk(&Volume::open(&image)?, None, "", &mut all);
        let folder = TempDir::new("bko-backup-stick-file");
        for (path, b) in all {
            let to = folder.path().join(path);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, b).unwrap();
        }
        let at = folder.path().to_path_buf();
        self.file = Some((file.into(), folder));
        Ok(at)
    }

    fn btrfs(&mut self) -> bool {
        !self.sys.exists("/no-btrfs")
    }

    fn mount_backups(&mut self, _d: &Disk, start: u64, bytes: u64) -> Result<PathBuf, String> {
        if let Some(meanwhile) = self.at_backups.take() {
            meanwhile(self);
        }
        self.backup_mounts.push((start, bytes));
        self.backups.clone().ok_or_else(|| "bad superblock".into())
    }

    fn password(&mut self, prompt: &str) -> Result<Option<crate::setup::ask::Pw>, String> {
        self.password_prompts.push(prompt.into());
        let typed = self.passwords.pop_front().ok_or("no answer")?;
        if typed.is_empty() {
            return Ok(None);
        }
        crate::setup::ask::Pw::new(typed).map(Some)
    }

    fn writer<'a>(&self, t: &'a mut Taken) -> Box<dyn Raw + 'a> {
        self.past_cache.borrow_mut().push(t.is_by_sectors());
        Box::new(Cutter {
            disk: t,
            cut: self.cut,
            calls: self.calls.clone(),
            at_call: self.at_call.clone(),
            open: Vec::new(),
        })
    }

    fn stick_json_step(&mut self, step: StickJsonStep) -> std::io::Result<()> {
        if self.file.is_some() {
            return Ok(());
        }
        let dev = self.mounted.as_ref().expect("written while mounted");
        let mut files = BTreeMap::new();
        folder_files(self.parts[dev].files.path(), "", &mut files);
        self.stick_json_steps.push((step, files));
        match self.stick_json_fails {
            Some((at, how)) if at == step => Err(how.into()),
            _ => Ok(()),
        }
    }

    fn free(&self, _at: &Path) -> Option<u64> {
        Some(self.free)
    }

    fn fsck(&mut self, dev: &str, fix: bool) -> Result<i32, String> {
        let (fixed, checked) = self.fsck;
        let (option, status) = if fix { ("-a", fixed) } else { ("-n", checked) };
        self.fsck_log.push(format!("{option} {dev}"));
        Ok(status)
    }

    fn mkfs(&mut self, dev: &str, label: &str, serial: &str) -> Result<(), String> {
        // autorewritten
        self.mkfs_log.push(format!("{dev} {label} {serial}"));
        let part = self.parts.get_mut(dev).ok_or("no such partition")?;
        // The old files go first: a SERIAL that isn't hexadecimal leaves an
        // empty folder, and the image as it was.
        part.files = TempDir::new("bko-backup-stick-config");
        part.serial = u32::from_str_radix(serial, 16).map_err(|e| e.to_string())?;
        part.label = label.into();
        part.broken = false;
        self.pack(dev);
        Ok(())
    }

    fn at_terminal(&self) -> bool {
        self.terminal
    }

    fn resolve(&self, dev: &str) -> String {
        self.links.get(dev).map_or(dev, String::as_str).to_string()
    }

    fn unmount_for_all(&mut self, at: &str) -> Result<(), String> {
        if let Some(meanwhile) = self.at_close.take() {
            meanwhile(self);
        }
        self.closed.push(at.into());
        if let Some(why) = &self.close_fails {
            return Err(why.clone());
        }
        for table in ["/proc/self/mountinfo", "/proc/1/mountinfo"] {
            let Some(text) = self.sys.read(table) else {
                continue;
            };
            let is_there = |l: &&str| l.split(' ').nth(4) != Some(at);
            let left: Vec<&str> = text.lines().filter(is_there).collect();
            self.tree.file(table, left.join("\n") + "\n");
        }
        Ok(())
    }

    /// Refused, as by Linux's `O_EXCL`, while anything uses the disk.
    fn take(&mut self, d: &Disk) -> Result<Taken, String> {
        let dev = format!("/dev/{}", d.name);
        let now = super::find::disks(&self.sys, None);
        let used = now.iter().any(|n| n.name == d.name && !n.in_use.is_empty());
        if used || self.claimed.contains(&dev) {
            return Err("is in use: mounted or held".into());
        }
        let path = self.tree.p(&dev);
        let open = |write| std::fs::File::options().read(true).write(write).open(&path);
        let (lock, io) = (open(false), open(self.flash != Flash::ReadOnly));
        let (lock, io) = (lock.unwrap(), io.unwrap());
        lock.try_lock().unwrap();
        if let Some(meanwhile) = self.at_take.take() {
            meanwhile(self);
        }
        let back = if self.flash == Flash::Forgets {
            self.zeros("/forgotten", d.bytes);
            self.tree.p("/forgotten")
        } else {
            path
        };
        let seq = self.tree.p(&format!("/sys/block/{}/diskseq", d.name));
        Ok(Taken::new(lock, io, back, d.bytes, seq))
    }

    fn reread(&mut self, d: &Disk, parts: bool) -> Result<(), String> {
        if self.flash == Flash::ReadOnly {
            return Ok(());
        }
        if let Some(meanwhile) = self.at_reread.take_if(|_| parts) {
            meanwhile(self);
        }
        if self.keeps_partitions {
            return match &self.reread_fails {
                Some(why) if parts => Err(why.clone()),
                _ => Ok(()),
            };
        }
        let disk = std::fs::read(self.tree.p(&format!("/dev/{}", d.name))).unwrap();
        self.drop_partitions(&d.name);
        if disk[..4096].iter().any(|&b| b != 0) {
            self.add_partitions(&d.name, None);
        }
        match &self.reread_fails {
            Some(why) if parts => Err(why.clone()),
            _ => Ok(()),
        }
    }

    fn confirm(&mut self, prompt: &str, word: &str) -> bool {
        self.asked.push(prompt.into());
        self.word = word.into();
        if let Some(meanwhile) = self.at_confirm.take() {
            meanwhile(self);
        }
        self.yes
    }

    /// Doesn't look at the device number: a test that does wraps this.
    fn claim(&mut self, dev: &str, _devno: &str) -> Result<(), String> {
        self.claims.push(dev.into());
        if self.claimed.iter().any(|d| d == dev) {
            return Err("is in use: mounted or held".into());
        }
        Ok(())
    }

    fn new_uuid(&mut self) -> Result<String, String> {
        self.uuids += 1;
        Ok(NEW_ID.into())
    }
}

#[cfg(test)]
mod tests {
    use super::StickKind::{Fixed, Loop, Removable, Usb};
    use super::*;
    use bko_holt::json::parse;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    const P3: &str = "/dev/sdc3";
    const STICK_JSON: &str = "backotter/stick.json";
    /// A new stick's `stick.json`.
    const NO_ID: &str = "{\n  \"format\": \"backotter-stick\",\n  \"schema\": 1,\n  \"image_id\": \"6f1c2c1e-5b0e-4a51-9d8e-2a3c8f4e7b10\",\n  \"stick_id\": null\n}\n";

    fn stick(kind: StickKind) -> Fixture {
        Fixture::with_stick("sdc", kind)
    }

    /// The bytes DEV holds.
    fn device(fx: &Fixture, dev: &str) -> Vec<u8> {
        std::fs::read(fx.tree.p(dev)).unwrap()
    }

    /// The image of a config partition with SERIAL and LABEL that holds what
    /// a new stick does, TEXT its `stick.json` (none when None).
    fn image(serial: u32, label: &str, text: Option<&str>) -> Vec<u8> {
        let settings = bko_holt::stick::sample::SETTINGS_SHIPPED;
        let mut own = vec![dir("machines", vec![]), file("settings.json", settings)];
        own.extend(text.map(|text| file("stick.json", text)));
        let root = [file("README.txt", "BackOtter\n"), dir("backotter", own)];
        fat16(32768, serial, label, &root)
    }

    /// What is under FOLDER, called PATH: a line for each folder that holds
    /// a file, a link or an empty folder (`PATH: NAME=CONTENT NAME->TO NAME/`),
    /// a device's content by its size.
    fn listing(folder: &Path, path: &str) -> Vec<String> {
        // autorewritten
        let (mut here, mut lines) = (Vec::new(), Vec::new());
        for e in std::fs::read_dir(folder).unwrap() {
            let at = e.unwrap().path();
            let name = at.file_name().unwrap().to_str().unwrap();
            if let Ok(to) = std::fs::read_link(&at) {
                here.push(format!("{name}->{}", to.display()));
            } else if at.is_file() {
                let content = std::fs::read(&at).unwrap();
                here.push(match content.len() {
                    0..1000 => format!("{name}={:?}", String::from_utf8(content).unwrap()),
                    n => format!("{name}={n} bytes"),
                });
            } else {
                let below = listing(&at, &format!("{path}/{name}"));
                if below.is_empty() {
                    here.push(format!("{name}/"));
                }
                lines.extend(below);
            }
        }
        if !here.is_empty() {
            here.sort();
            lines.push(format!("{path}: {}", here.join(" ")));
        }
        lines.sort();
        lines
    }

    /// The lines of FX's tree that CHANGE made new.
    fn new_lines(fx: &mut Fixture, change: impl FnOnce(&mut Fixture)) -> Vec<String> {
        let before = listing(fx.tree.root(), "");
        change(fx);
        let mut after = listing(fx.tree.root(), "");
        after.retain(|line| !before.contains(line));
        after
    }

    /// What F panics with.
    fn panic_text<T>(f: impl FnOnce() -> T) -> String {
        let e = catch_unwind(AssertUnwindSafe(f)).err().expect("no panic");
        let text = e.downcast_ref::<&str>().map(ToString::to_string);
        text.unwrap_or_else(|| e.downcast_ref::<String>().unwrap().clone())
    }

    #[test]
    fn the_marker_and_system_json() {
        // autorewritten
        let added = "  \"platform\": \"linux\",\n  \"kernel\": \"7.0.0-30-generic\",\n  \
                     \"zfs\": {\"version\": \"2.4.1\", \
                     \"features\": [\"encryption\", \"draid\"]},\n";
        assert!(marker().contains(added) && parse(&marker()).is_ok());
        let layout = ", \"layout\": {\"format\": \"bko-holt\", \"schema\": 1, \"pad\": \"xxx\"}";
        assert_eq!(layout_of(3), layout);
        let text = system(7, layout);
        assert!(text.ends_with(&format!("{layout}}}")));
        let doc = parse(&text).unwrap();
        assert_eq!(doc.get_u64("sequence"), Some(7));
        let of = |key| doc.at(&["machine", key]).and_then(|v| v.as_str());
        assert_eq!(
            of("install_id"),
            Some("0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90")
        );
        assert_eq!(of("hostname"), Some("lovelace"));
    }

    #[test]
    fn the_machine_with_a_stick_of_each_kind() {
        // autorewritten
        let system = [
            r"/dev: nvme0n1=4096 bytes nvme0n1p1=2048 bytes sdc1=34816 bytes sdc2=524288 bytes sdc3=16777216 bytes sdc=18907136 bytes",
            r#"/proc/self: mountinfo="22 1 259:1 / / rw,relatime - ext4 /dev/nvme0n1p1 rw\n""#,
            r#"/proc: swaps="Filename\tType\tSize\tUsed\tPriority\n""#,
            r#"/sys/block/nvme0n1/device: model="Samsung SSD 990 PRO 1TB\n""#,
            r#"/sys/block/nvme0n1/nvme0n1p1: dev="259:1\n" holders/ partition="1\n" size="4\n""#,
            r#"/sys/block/nvme0n1/queue: logical_block_size="512\n" physical_block_size="512\n" rotational="0\n""#,
            r#"/sys/block/nvme0n1: dev="259:0\n" holders/ removable="0\n" ro="0\n" size="8\n" slaves/"#,
        ];
        let mut iso = vec![0; 34816];
        let mut sticks = Vec::new();
        for kind in [Usb, Removable, Fixed, Loop] {
            let mut fx = stick(kind);
            assert!(device(&fx, P3) == image(0x3f2a_9c71, "BACKOTTER", Some(NO_ID)));
            iso[32769..32774].copy_from_slice(if kind == Usb { &[0; 5] } else { b"CD001" });
            assert!(device(&fx, "/dev/sdc1") == iso, "{kind:?}");
            assert_eq!(fx.marker("/dev/sdc1"), Ok(Some(marker())));
            let (common, own): (Vec<_>, Vec<_>) = listing(fx.tree.root(), "")
                .into_iter()
                .partition(|line| system.contains(&line.as_str()));
            assert_eq!(common, system);
            sticks.extend(own.iter().map(|line| format!("{kind:?} {line}")));
        }
        assert_eq!(
            sticks,
            [
                r#"Usb /run/udev/data: b8:32="E:ID_SERIAL_SHORT=AA0001\n" b8:33="E:ID_FS_TYPE=iso9660\n""#,
                r"Usb /sys/block: sdc->../devices/pci0000:00/0000:00:14.0/usb2/2-32/2-32:1.0/host6/target6:0:0/6:0:0:0/block/sdc",
                r#"Usb /sys/devices/pci0000:00/0000:00:14.0/usb2/2-32/2-32:1.0/host6/target6:0:0/6:0:0:0/block/sdc/device: model="Cruzer Blade    \n""#,
                r#"Usb /sys/devices/pci0000:00/0000:00:14.0/usb2/2-32/2-32:1.0/host6/target6:0:0/6:0:0:0/block/sdc/sdc1: dev="8:33\n" holders/ partition="1\n" size="2048\n""#,
                r#"Usb /sys/devices/pci0000:00/0000:00:14.0/usb2/2-32/2-32:1.0/host6/target6:0:0/6:0:0:0/block/sdc/sdc2: dev="8:34\n" holders/ partition="2\n" size="1024\n""#,
                r#"Usb /sys/devices/pci0000:00/0000:00:14.0/usb2/2-32/2-32:1.0/host6/target6:0:0/6:0:0:0/block/sdc/sdc3: dev="8:35\n" holders/ partition="3\n" size="32768\n""#,
                r#"Usb /sys/devices/pci0000:00/0000:00:14.0/usb2/2-32/2-32:1.0/host6/target6:0:0/6:0:0:0/block/sdc: dev="8:32\n" holders/ removable="0\n" size="36928\n""#,
                r#"Removable /run/udev/data: b8:32="E:ID_SERIAL_SHORT=AA0001\n""#,
                r#"Removable /sys/block/sdc/device: model="Cruzer Blade    \n""#,
                r#"Removable /sys/block/sdc/sdc1: dev="8:33\n" holders/ partition="1\n" size="2048\n""#,
                r#"Removable /sys/block/sdc/sdc2: dev="8:34\n" holders/ partition="2\n" size="1024\n""#,
                r#"Removable /sys/block/sdc/sdc3: dev="8:35\n" holders/ partition="3\n" size="32768\n""#,
                r#"Removable /sys/block/sdc: dev="8:32\n" holders/ removable="1\n" size="36928\n""#,
                r#"Fixed /run/udev/data: b8:32="E:ID_SERIAL_SHORT=AA0001\n""#,
                r#"Fixed /sys/block/sdc/device: model="Cruzer Blade    \n""#,
                r#"Fixed /sys/block/sdc/sdc1: dev="8:33\n" holders/ partition="1\n" size="2048\n""#,
                r#"Fixed /sys/block/sdc/sdc2: dev="8:34\n" holders/ partition="2\n" size="1024\n""#,
                r#"Fixed /sys/block/sdc/sdc3: dev="8:35\n" holders/ partition="3\n" size="32768\n""#,
                r#"Fixed /sys/block/sdc: dev="8:32\n" holders/ removable="0\n" size="36928\n""#,
                r#"Loop /sys/block/sdc/sdc1: dev="7:33\n" holders/ partition="1\n" size="2048\n""#,
                r#"Loop /sys/block/sdc/sdc2: dev="7:34\n" holders/ partition="2\n" size="1024\n""#,
                r#"Loop /sys/block/sdc/sdc3: dev="7:35\n" holders/ partition="3\n" size="32768\n""#,
                r#"Loop /sys/block/sdc: dev="7:32\n" holders/ removable="0\n" size="36928\n""#,
            ]
        );
    }

    #[test]
    fn a_second_stick() {
        // autorewritten
        let mut fx = stick(Removable);
        let new = new_lines(&mut fx, |fx| {
            fx.add_stick("mmcblk0", Removable, Some(STICK_B));
        });
        for line in [
            r#"/run/udev/data: b8:32="E:ID_SERIAL_SHORT=AA0001\n" b8:48="E:ID_SERIAL_SHORT=BB0001\n""#,
            r#"/sys/block/mmcblk0/mmcblk0p3: dev="8:51\n" holders/ partition="3\n" size="32768\n""#,
        ] {
            assert!(new.iter().any(|l| l == line), "{line}: {new:#?}");
        }
        let stick_json = NO_ID.replace("null", "\"9d8c7b6a-0000-4000-8000-000000000002\"");
        assert!(device(&fx, "/dev/mmcblk0p3") == image(SERIAL, LABEL, Some(&stick_json)));
        let text = panic_text(|| fx.the_stick());
        assert!(text.starts_with("no one stick: Several(["), "{text}");
    }

    #[test]
    fn a_disk_in_use() {
        // autorewritten
        use Busy::{Claimed, Holder, Mounted, Own, Swap, SystemMounted, Zfs};
        let mut shows = Vec::new();
        for how in [Mounted, Own, SystemMounted, Holder, Swap, Zfs, Claimed] {
            let mut fx = stick(Removable);
            let new = new_lines(&mut fx, |fx| fx.busy("sdc", how));
            shows.extend(new.iter().map(|line| format!("{how:?} {line}")));
            let refused = fx.claim(P3, "8:35").err();
            let why = (how == Claimed).then_some("is in use: mounted or held");
            assert_eq!(refused.as_deref(), why, "{how:?}");
            assert_eq!(fx.claim("/dev/sdc1", "8:33"), Ok(()));
            assert_eq!(fx.claims, [P3, "/dev/sdc1"]);
        }
        assert_eq!(
            shows,
            [
                r#"Mounted /proc/self: mountinfo="22 1 259:1 / / rw,relatime - ext4 /dev/nvme0n1p1 rw\n40 22 8:35 / /media/m/BACKOTTER rw - vfat /dev/sdc3 rw\n""#,
                r#"Own /proc/self: mountinfo="22 1 259:1 / / rw,relatime - ext4 /dev/nvme0n1p1 rw\n40 22 8:35 / /run/bko-backup/stick rw - vfat /dev/sdc3 rw\n""#,
                r#"SystemMounted /proc/1: mountinfo="612 29 8:35 / /media/m/BACKOTTER rw,nosuid,nodev - vfat /dev/sdc3 rw\n""#,
                r"Holder /sys/block/sdc/sdc3/holders: dm-3/",
                r#"Holder /sys/block/sdc/sdc3: dev="8:35\n" partition="3\n" size="32768\n""#,
                r#"Swap /proc: swaps="Filename\tType\tSize\tUsed\tPriority\n/dev/sdc2\tpartition\t524284\t0\t-2\n""#,
                r#"Zfs /run/udev/data: b8:32="E:ID_SERIAL_SHORT=AA0001\n" b8:34="E:ID_FS_TYPE=zfs_member\n""#,
            ]
        );
        // A use is added to those the system's table has.
        let mut fx = stick(Usb);
        fx.busy("sdc", SystemMounted);
        fx.busy("sdc", SystemMounted);
        let table = String::from_utf8(device(&fx, "/proc/1/mountinfo")).unwrap();
        assert_eq!(table.lines().count(), 2);
    }

    #[test]
    fn a_config_partition_unlike_the_images() {
        // autorewritten
        let other = NO_ID.replace(IMAGE_ID, BABBAGE);
        for (bad, want) in [
            (BadFat::Serial, image(0x1234_5678, LABEL, Some(NO_ID))),
            (BadFat::Label, image(SERIAL, "NO NAME", Some(NO_ID))),
            (BadFat::NoStickJson, image(SERIAL, LABEL, None)),
            (BadFat::OtherImage, image(SERIAL, LABEL, Some(&other))),
            (BadFat::NotFat, vec![0; 4096]),
        ] {
            let mut fx = stick(Usb);
            fx.bad_fat("sdc", bad);
            assert!(device(&fx, P3) == want, "{bad:?}");
        }
    }

    #[test]
    fn a_config_partitions_life() {
        // autorewritten
        let mut fx = stick(Usb);
        let made = device(&fx, P3);
        let at = fx.mount(P3, true).unwrap();
        assert_eq!((fx.mounted(), fx.free(&at)), (Some(P3), Some(200 << 20)));
        std::fs::write(at.join("new"), "written").unwrap();
        assert!(device(&fx, P3) == made, "packed before the unmount");
        // The closure sees the image packed, and can still make it fail.
        fx.after_unmount = Some(Box::new(|fx| {
            assert_eq!(fx.files("sdc")["new"], b"written");
            assert_eq!(fx.mounted(), None);
            fx.unmount_fails = true;
        }));
        assert_eq!(fx.unmount(), Err("umount: target is busy".into()));
        assert!(fx.after_unmount.is_none());

        // SERIAL is no number: the files are gone, the image is as it was.
        let packed = device(&fx, P3);
        let bad = fx.mkfs(P3, "NEW", "3F2A-9C71");
        assert_eq!(bad, Err("invalid digit found in string".into()));
        assert!(!at.exists() && device(&fx, P3) == packed);
        // So are its serial and label, when it is made again.
        fx.put("sdc", "a", b"");
        fx.remove("sdc", "a");
        assert!(device(&fx, P3) == fat16(32768, SERIAL, LABEL, &[]));

        // What was no FAT is one again, and empty.
        fx.bad_fat("sdc", BadFat::NotFat);
        assert_eq!(fx.mkfs(P3, "NEW", "0000BEEF"), Ok(()));
        assert!(device(&fx, P3) == fat16(32768, 0xbeef, "NEW", &[]));
        let at = fx.mount(P3, false).unwrap();
        assert!(listing(&at, "").is_empty());
        assert_eq!(fx.mounts(), ["/dev/sdc3 rw", "/dev/sdc3 ro"]);
        let made = ["/dev/sdc3 NEW 3F2A-9C71", "/dev/sdc3 NEW 0000BEEF"];
        assert_eq!(fx.mkfs_log, made);
    }

    #[test]
    fn what_is_asked_of_the_machine() {
        // autorewritten
        let mut fx = stick(Usb);
        assert_eq!(fx.fsck, (0, 0));
        fx.fsck = (1, 4);
        assert_eq!((fx.fsck(P3, false), fx.fsck(P3, true)), (Ok(4), Ok(1)));
        assert_eq!(fx.fsck_log, ["-n /dev/sdc3", "-a /dev/sdc3"]);

        fx.marker_text("/dev/sdc1", "other");
        assert_eq!(fx.marker("/dev/sdc1"), Ok(Some("other".into())));
        fx.no_marker("/dev/sdc1");
        assert_eq!(fx.marker("/dev/sdc1"), Ok(None));
        assert_eq!(fx.marker("/dev/sdx1"), Ok(None));
        assert_eq!(fx.markers_read(), ["/dev/sdc1", "/dev/sdc1", "/dev/sdx1"]);

        let id = "5e1f7a2b-3c4d-4e5f-8a6b-7c8d9e0f1a2b";
        assert_eq!((fx.new_uuid(), fx.uuids_made()), (Ok(id.into()), 1));

        // The closure comes after the prompt and before the answer, once.
        fx.at_confirm = Some(Box::new(|fx| fx.yes = fx.asked == ["Sure?"]));
        assert!(fx.confirm("Sure?", "YES"));
        fx.yes = false;
        assert!(!fx.confirm("Again?", "YES"));
        assert_eq!(fx.asked, ["Sure?", "Again?"]);
    }

    #[test]
    fn the_steps_of_a_stick_json_write() {
        // autorewritten
        use StickJsonStep::{New, Rename};
        let mut fx = stick(Usb);
        fx.stick_json_fails = Some((Rename, std::io::ErrorKind::StorageFull));
        let at = fx.mount(P3, true).unwrap();
        let first = fx.files("sdc");
        assert!(fx.stick_json_step(New).is_ok());
        std::fs::write(at.join("backotter/new"), "new").unwrap();
        for _ in 0..2 {
            let e = fx.stick_json_step(Rename).unwrap_err();
            assert_eq!(e.kind(), std::io::ErrorKind::StorageFull);
        }
        let mut then = first.clone();
        then.insert("backotter/new".into(), b"new".to_vec());
        let want = [(New, first), (Rename, then.clone()), (Rename, then)];
        assert!(fx.stick_json_steps == want);
    }

    #[test]
    fn a_test_changes_the_stick() {
        // autorewritten
        let mut fx = stick(Removable);
        for (id, text) in [
            (Some(NEW_ID), format!("\"{NEW_ID}\"")),
            (None, "null".into()),
        ] {
            fx.set_stick_id("sdc", id);
            let want = NO_ID.replace("null", &text);
            assert_eq!(fx.files("sdc")[STICK_JSON], want.as_bytes());
            assert_eq!(fx.the_stick().stick_id.as_deref(), id);
        }

        fx.put("sdc", "a/b/c", b"1");
        fx.put("sdc", "d", b"2");
        fx.remove("sdc", "a/b");
        fx.remove("sdc", "README.txt");
        let names: Vec<_> = fx.files("sdc").into_keys().collect();
        assert_eq!(names, ["backotter/settings.json", STICK_JSON, "d"]);

        // Folders left empty stay.
        let files = BTreeMap::from([("d".into(), vec![3; 5000]), ("e/f/g".into(), vec![b'4'])]);
        fx.set_files("sdc", &files);
        assert_eq!(fx.files("sdc"), files);
        let left = [
            "/backotter: machines/",
            r#"/e/f: g="4""#,
            ": a/ d=5000 bytes",
        ];
        assert_eq!(listing(&fx.mount(P3, false).unwrap(), ""), left);

        let new = new_lines(&mut fx, |fx| {
            fx.set_serial("sdc", "ZZ9999");
            fx.resize_config_partition("sdc", 5);
        });
        assert_eq!(
            new,
            [
                r#"/run/udev/data: b8:32="E:ID_SERIAL_SHORT=ZZ9999\n""#,
                r#"/sys/block/sdc/sdc3: dev="8:35\n" holders/ partition="3\n" size="5\n""#,
            ]
        );
        fx.drop_config_partition("sdc");
        assert!(!fx.tree.p("/sys/block/sdc/sdc3").exists() && fx.tree.p(P3).exists());
    }

    #[test]
    fn what_fails_and_how() {
        // autorewritten
        let mut fx = stick(Usb);
        assert_eq!(fx.unmount(), Err("nothing mounted".into()));
        let e = fx.mount("/dev/sdc2", true).unwrap_err();
        assert_eq!(e, "/dev/sdc2: no such partition");
        let e = fx.mkfs("/dev/sdc2", "A", "1").unwrap_err();
        assert_eq!((e.as_str(), fx.mkfs_log.len()), ("no such partition", 1));
        let text = panic_text(|| fx.stick_json_step(StickJsonStep::New));
        assert_eq!(text, "written while mounted");

        fx.bad_fat("sdc", BadFat::NotFat);
        let e = fx.mount(P3, true).unwrap_err();
        assert_eq!(e, "/dev/sdc3: wrong fs type, bad superblock");
        assert_eq!((fx.mounted(), fx.mounts().len()), (None, 0));
        let text = panic_text(|| fx.the_stick());
        assert!(text.starts_with("no one stick: None Finding {"), "{text}");
        assert_eq!(fx.the_stick_at(Level::Repair).config_dev, P3);

        assert_eq!(fx.mkfs(P3, LABEL, "3F2A9C71"), Ok(()));
        fx.mount(P3, true).unwrap();
        assert_eq!(panic_text(|| fx.mount(P3, true)), "one mount at a time");
    }
}
