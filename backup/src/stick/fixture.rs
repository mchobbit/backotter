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

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::missing_panics_doc,
    reason = "test fixtures: a setup failure fails the test"
)]

use super::find::{Ask, Level, Stick};
use super::{Media, StickJsonStep};
use bko_holt::bytes::MemSource;
use bko_holt::fatfs::testimg::{Node, dir, fat16, file};
use bko_holt::fatfs::{Entry, Volume};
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

/// The machine: a `Media` whose sticks a test plugs in, damages and looks at.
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
        };
        fx.add_stick(disk, kind, None);
        fx
    }

    /// Another stick, DISK, attached as KIND, with `stick_id` ID (null when
    /// None).  The first stick's serial is AA0001, every later one's BB0001;
    /// a loop device has none.
    pub fn add_stick(&mut self, disk: &str, kind: StickKind, id: Option<&str>) {
        // autorewritten
        let major = if kind == StickKind::Loop { 7 } else { 8 };
        let minor = self.next_devno;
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
            .dir(&format!("{base}/holders"))
            .file(&format!("/dev/{disk}"), "");
        if kind != StickKind::Loop {
            let serial = if self.parts.is_empty() {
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

    fn stick_json_step(&mut self, step: StickJsonStep) -> std::io::Result<()> {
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

    fn confirm(&mut self, prompt: &str) -> bool {
        self.asked.push(prompt.into());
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
