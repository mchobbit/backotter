//! Finding the rescue stick plugged into the running system
//! (stick-config.md, "Finding the stick at backup time"; bko-backup.md,
//! "Stick update" step 1).  A stick is a whole disk that passes all of:
//!
//! 1. its partition 1 is an ISO 9660 (udev's `ID_FS_TYPE`, or the volume
//!    descriptor's `CD001`) holding a readable `/.disk/backotter.json`,
//!    the image marker (mounted read-only, `nosuid,nodev,noexec`, in the
//!    tool's namespace: `Media::marker`);
//! 2. partition `config_partition.number` is there with exactly the
//!    recorded size, is FAT with the recorded label and serial, and holds
//!    `backotter/stick.json` whose `image_id` is the marker's (read off its
//!    device by bko-holt's FAT reader: nothing is mounted for it);
//! 3. nothing on the disk is in use: no partition mounted (but by the tool
//!    itself, under `/run/bko-backup`), no holders in sysfs (md, LVM,
//!    LUKS, device-mapper), no swap, no ZFS member;
//! 4. it is removable or on USB, else `--allow-fixed-disk /dev/X` names
//!    exactly that disk;
//! 5. exactly one disk passes, else they are listed and `--stick ID`
//!    chooses (`choose`).  None is ever picked by its kernel name alone.
//!
//! A marker with no partition of its number: "written with a file-copying
//! tool, write the image raw"; a partition that's there but different:
//! "repartitioned or reformatted since writing".  Only Linux images are
//! looked for (their partition 1 is the ISO 9660); one whose marker names
//! another platform is refused (it can't restore this machine).
//!
//! `stick repair` (`Level::Repair`) takes a stick whose config partition
//! has the marker's number and size, whatever its file system holds;
//! `BadConfig::stick_json_only` says when `stick.json` is all it must
//! write again.

use super::{DIR, Media, SMALL_MAX, STICK_JSON};
use crate::exit::{Exit, Stop};
use bko_holt::bytes::ByteSource;
use bko_holt::fatfs::Volume;
use bko_holt::json::Value;
use bko_holt::mounts::{Mount, parse_mountinfo};
use bko_holt::stick::Marker;
use bko_holt::sys::Sys;
use std::path::Path;

/// The command line's choice of stick.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ask {
    /// `--stick ID`: a stick's `stick_id`, its disk's kernel name (`sdc`,
    /// `/dev/sdc`), or its serial.
    pub stick: Option<String>,
    /// `--allow-fixed-disk /dev/X`.
    pub allow_fixed: Option<String>,
}

/// What a stick must pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// All five conditions: a stick to write.
    Write,
    /// The config partition's number and size only, not its file system
    /// (`stick repair`, stick-config.md "Repairing the config partition").
    Repair,
}

/// A partition of a disk, as sysfs has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub number: u32,
    pub name: String,
    pub devno: String,
    pub bytes: u64,
}

/// A whole disk, as sysfs, udev and the mount table have it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Disk {
    pub name: String,
    pub devno: String,
    pub bytes: u64,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub removable: bool,
    pub usb: bool,
    pub parts: Vec<Part>,
    /// Why it is in use (condition 3), one phrase each; none: it isn't.
    pub in_use: Vec<String>,
    /// Where it is mounted: the places of the first phrases of `in_use`, in
    /// their order.
    pub mounted: Vec<String>,
}

impl Disk {
    /// How a person tells it apart: `/dev/sdc (SanDisk Cruzer, 16.0 GB,
    /// serial 4C53...)`.
    pub fn words(&self) -> String {
        let model = self.model.as_deref().unwrap_or("no model");
        #[allow(clippy::cast_precision_loss, reason = "a size to one decimal")]
        let gb = self.bytes as f64 / 1e9;
        let serial = match &self.serial {
            Some(serial) => format!(", serial {serial}"),
            None => String::new(),
        };
        format!("/dev/{} ({model}, {gb:.1} GB{serial})", self.name)
    }
}

/// Why a stick isn't written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// `not_linux`, `file_copied`, `repartitioned`, `reformatted`,
    /// `unreadable`, `in_use` or `fixed_disk`.
    pub code: &'static str,
    pub why: String,
}

/// The refusal CODE, said as WHY.
fn no(code: &'static str, why: impl Into<String>) -> Refusal {
    Refusal {
        code,
        why: why.into(),
    }
}

/// A disk carrying a `BackOtter` image marker, and whether it passes.
#[derive(Debug, Clone)]
pub struct Stick {
    pub disk: Disk,
    pub marker: Marker,
    /// The marker as a document (its `kernel` and `zfs`, for good.rs).
    pub marker_doc: Value,
    /// The config partition's device (`/dev/sdc3`); empty when the disk
    /// has no partition of the marker's number.
    pub config_dev: String,
    /// `stick.json`'s `stick_id`, when it could be read and is a UUID.
    pub stick_id: Option<String>,
    /// None: it passes.
    pub refused: Option<Refusal>,
}

impl Stick {
    /// The disk's words, and its `stick_id` when it has one.
    pub fn words(&self) -> String {
        let disk = self.disk.words();
        match &self.stick_id {
            Some(id) => format!("{disk}, stick {id}"),
            None => disk,
        }
    }
}

/// Every disk carrying a marker, and the lines about disks whose
/// partition 1 or marker couldn't be read.
#[derive(Debug, Clone, Default)]
pub struct Finding {
    pub sticks: Vec<Stick>,
    pub unreadable: Vec<String>,
}

/// KEY in udev's record of the block device DEVNO (`/run/udev/data/bM:N`,
/// its `E:KEY=VALUE` lines, as lsblk reads them).
fn udev(sys: &Sys, devno: &str, key: &str) -> Option<String> {
    let record = sys.read(&format!("/run/udev/data/b{devno}"))?;
    let start = format!("E:{key}=");
    let value = record.lines().find_map(|line| line.strip_prefix(&start))?;
    (!value.is_empty()).then(|| value.to_string())
}

/// The tool's own mounts (`Media`'s, the run's target): under its
/// namespace's folder.
fn own_mount(target: &str) -> bool {
    target
        .strip_prefix(crate::ns::RUN_DIR)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Every whole disk with hardware behind it (`/sys/block/NAME/device`),
/// and ALSO (a kernel name, `loop0`) whatever it is: the disk
/// `--allow-fixed-disk` names, a loop device in a test.
///
/// In use counts the mounts of the tool's own namespace (but its own,
/// under `/run/bko-backup`) and those of the system's (init's,
/// `/proc/1/mountinfo`): the namespace is private from the run's start, so
/// a stick plugged in and mounted by the desktop later shows only there.
pub fn disks(sys: &Sys, also: Option<&str>) -> Vec<Disk> {
    // autorewritten
    let mounts = mounts_that_count(sys);
    let swaps = swap_devices(sys);
    let mut names = sys.list("/sys/block");
    names.sort();
    names
        .into_iter()
        .filter(|name| {
            sys.exists(&format!("/sys/block/{name}/device")) || also == Some(name.as_str())
        })
        .filter_map(|name| disk(sys, name, &mounts, &swaps))
        .collect()
}

/// The mounts that put a disk in use: the tool's namespace's but its own,
/// and all of the system's when that is another namespace.
fn mounts_that_count(sys: &Sys) -> Vec<Mount> {
    // autorewritten
    let ours = sys.readlink("/proc/self/ns/mnt");
    let the_systems = sys.readlink("/proc/1/ns/mnt");
    let table = |path| parse_mountinfo(&sys.read(path).unwrap_or_default());
    let mut mounts = table("/proc/self/mountinfo");
    mounts.retain(|m| !own_mount(&m.target));
    // Not known to be the same: the system's table is read too.
    if ours.is_none() || ours != the_systems {
        mounts.extend(table("/proc/1/mountinfo"));
    }
    mounts
}

/// The devices swapped to, as `/proc/swaps` names them below its header.
fn swap_devices(sys: &Sys) -> Vec<String> {
    sys.read("/proc/swaps")
        .unwrap_or_default()
        .lines()
        .skip(1)
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// The disk NAME; None when sysfs has no device number for it.
fn disk(sys: &Sys, name: String, mounts: &[Mount], swaps: &[String]) -> Option<Disk> {
    // autorewritten
    let base = format!("/sys/block/{name}");
    let devno = sys.read_trim(&format!("{base}/dev"))?;
    let parts = partitions(sys, &base);
    let node = |its_name: &str, devno| Node {
        dev: format!("/dev/{its_name}"),
        devno,
        sysfs: if its_name == name {
            base.clone()
        } else {
            format!("{base}/{its_name}")
        },
    };
    let mut nodes = vec![node(&name, &devno)];
    nodes.extend(parts.iter().map(|p| node(&p.name, &p.devno)));
    let (in_use, mounted) = uses(sys, &nodes, mounts, swaps);
    let udev_trimmed = |key| {
        udev(sys, &devno, key)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let usb = sys.readlink(&base).is_some_and(|to| to.contains("/usb"))
        || udev(sys, &devno, "ID_BUS").as_deref() == Some("usb");
    Some(Disk {
        // In 512-byte units, whatever the disk's sectors are.
        bytes: sys.read_u64(&format!("{base}/size")).unwrap_or(0) * 512,
        model: sys
            .read_trim(&format!("{base}/device/model"))
            .or_else(|| udev_trimmed("ID_MODEL")),
        serial: udev_trimmed("ID_SERIAL_SHORT")
            .or_else(|| sys.read_trim(&format!("{base}/device/serial")))
            .or_else(|| usb_serial(sys, &base)),
        removable: sys.read_u64(&format!("{base}/removable")) == Some(1),
        usb,
        parts,
        in_use,
        mounted,
        devno,
        name,
    })
}

/// The serial of the USB device that the disk at BASE is on, for a system
/// without udev.
fn usb_serial(sys: &Sys, base: &str) -> Option<String> {
    let link = sys.readlink(base)?;
    let disk = Path::new("/sys").join(link.trim_start_matches("../"));
    // Only the first one up: above it are its hub and the USB controller.
    let device = disk
        .ancestors()
        .map(|p| p.display().to_string())
        .find(|p| sys.exists(&format!("{p}/idVendor")))?;
    let serial = sys.read_trim(&format!("{device}/serial"))?;
    // The device's own words, which go to the terminal: as udev, no white space or controls.
    let plain = |c: char| {
        if c.is_whitespace() || c.is_control() {
            '_'
        } else {
            c
        }
    };
    Some(serial.chars().map(plain).collect())
}

/// The partitions of the disk at BASE in sysfs, by number.
fn partitions(sys: &Sys, base: &str) -> Vec<Part> {
    // autorewritten
    // Most of what a disk's folder holds is no partition: no `partition`.
    let part = |name: String| {
        let at = format!("{base}/{name}");
        Some(Part {
            number: u32::try_from(sys.read_u64(&format!("{at}/partition"))?).ok()?,
            devno: sys.read_trim(&format!("{at}/dev"))?,
            bytes: sys.read_u64(&format!("{at}/size"))? * 512,
            name,
        })
    };
    let mut parts: Vec<Part> = sys.list(base).into_iter().filter_map(part).collect();
    parts.sort_by_key(|p| p.number);
    parts
}

/// A disk or one of its partitions, by all the names its users know it by.
struct Node<'a> {
    /// `/dev/sdc3`.
    dev: String,
    devno: &'a str,
    /// Its folder in sysfs.
    sysfs: String,
}

/// Why the disk of NODES (itself, then its partitions) is in use, one
/// phrase each (condition 3), and the places where it is mounted, whose
/// phrases come first.
fn uses(
    sys: &Sys,
    nodes: &[Node<'_>],
    mounts: &[Mount],
    swaps: &[String],
) -> (Vec<String>, Vec<String>) {
    // autorewritten
    let mut why = Vec::new();
    let mut places = Vec::new();
    for m in mounts {
        // By its source too: a btrfs mount has a device number of its own.
        let mounted = nodes
            .iter()
            .find(|n| m.devno == n.devno || m.source == n.dev);
        if let Some(Node { dev, .. }) = mounted {
            let phrase = format!("{dev} is mounted at {}", m.target);
            // A mount older than the tool's namespace is in both tables.
            if !why.contains(&phrase) {
                why.push(phrase);
                places.push(m.target.clone());
            }
        }
    }
    for Node { dev, sysfs, .. } in nodes {
        let holders = sys.list(&format!("{sysfs}/holders"));
        why.extend(holders.iter().map(|h| format!("{dev} is held by {h}")));
        if swaps.contains(dev) {
            why.push(format!("{dev} is swap in use"));
        }
    }
    for Node { dev, devno, .. } in nodes {
        if udev(sys, devno, "ID_FS_TYPE").as_deref() == Some("zfs_member") {
            why.push(format!("{dev} is part of a ZFS pool"));
        }
    }
    // Two holders' names that aren't UTF-8 can read the same.
    why.dedup();
    (why, places)
}

/// The ISO 9660 primary volume descriptor's signature, 32769 bytes in.
const ISO_MAGIC: &[u8] = b"CD001";

/// D's partition 1 when it is an ISO 9660: its device.  It is opened only
/// when udev doesn't say so already.
fn iso_partition(sys: &Sys, d: &Disk) -> Option<String> {
    let p1 = d.parts.iter().find(|p| p.number == 1)?;
    let dev = format!("/dev/{}", p1.name);
    if udev(sys, &p1.devno, "ID_FS_TYPE").as_deref() == Some("iso9660") {
        return Some(dev);
    }
    let magic = sys.open_dev(&dev)?.read_exact_at(32769, ISO_MAGIC.len())?;
    (magic == ISO_MAGIC).then_some(dev)
}

/// The sticks plugged in, each judged at LEVEL; ASK's `allow_fixed`
/// (resolved by the media) is the one fixed disk that may pass.
pub fn find(m: &mut dyn Media, ask: &Ask, level: Level) -> Finding {
    // autorewritten
    let allow = ask.allow_fixed.as_deref().map(|dev| m.resolve(dev));
    let also = allow.as_deref().and_then(|dev| dev.strip_prefix("/dev/"));
    // Every disk is looked at before the first marker is mounted.
    let isos: Vec<(Disk, String)> = disks(m.sys(), also)
        .into_iter()
        .filter_map(|disk| {
            let p1 = iso_partition(m.sys(), &disk)?;
            Some((disk, p1))
        })
        .collect();
    let mut found = Finding::default();
    for (disk, p1) in isos {
        match marker_on(m, &p1) {
            Ok(Some((marker, doc))) => {
                let stick = judge(m.sys(), disk, marker, doc, allow.as_deref(), level);
                found.sticks.push(stick);
            }
            // Some other image's stick (an installer's).
            Ok(None) => {}
            Err(why) => found.unreadable.push(format!("{}: {why}", disk.words())),
        }
    }
    found
}

/// The image marker of the disk D; None: it has none.
///
/// # Errors
///
/// As `marker_on`'s.
pub(super) fn marker_of(m: &mut dyn Media, d: &Disk) -> Result<Option<Marker>, String> {
    let Some(p1) = iso_partition(m.sys(), d) else {
        return Ok(None);
    };
    Ok(marker_on(m, &p1)?.map(|(marker, _)| marker))
}

/// The image marker on the ISO 9660 of P1, and the same as a document;
/// None when there is none.
///
/// # Errors
///
/// Why it can't be read, in words to go after the disk's.
fn marker_on(m: &mut dyn Media, p1: &str) -> Result<Option<(Marker, Value)>, String> {
    // autorewritten
    let text = m
        .marker(p1)
        .map_err(|e| format!("its partition 1 can't be read: {e}"))?;
    let Some(text) = text else {
        return Ok(None);
    };
    let bad = |why: String| format!("its image marker (/.disk/backotter.json) {why}");
    let doc = bko_holt::json::parse(&text).map_err(|e| bad(format!("isn't JSON ({e:?})")))?;
    let marker = bko_holt::stick::parse_marker(&text).map_err(bad)?;
    Ok(Some((marker, doc)))
}

/// Conditions 2 to 4 for the disk D whose marker is MARKER.
pub fn judge(
    sys: &Sys,
    d: Disk,
    marker: Marker,
    doc: Value,
    allow: Option<&str>,
    level: Level,
) -> Stick {
    // autorewritten
    let mut s = Stick {
        disk: d,
        marker,
        marker_doc: doc,
        config_dev: String::new(),
        stick_id: None,
        refused: None,
    };
    s.refused = refusal(sys, &mut s, allow, level);
    s
}

/// The first of the conditions S fails.  S's `config_dev` and `stick_id`
/// are filled in on the way, as far as it gets.
fn refusal(sys: &Sys, s: &mut Stick, allow: Option<&str>, level: Level) -> Option<Refusal> {
    // autorewritten
    let disk = s.disk.words();
    if let Some(other) = s.marker.platform.as_deref().filter(|p| *p != "linux") {
        return Some(no(
            "not_linux",
            format!("{disk}: its image restores {other} systems, not this Linux one"),
        ));
    }

    // Condition 2: the config partition is there, is the image's size, and
    // holds what the image put there.
    let number = s.marker.number;
    let Some(part) = s.disk.parts.iter().find(|p| p.number == number) else {
        return Some(no(
            "file_copied",
            format!(
                "{disk} has the image's files but no partition {number}: it was written with a file-copying tool (Rufus in ISO mode, Ventoy); write the image raw (dd, Etcher, GNOME Disks)"
            ),
        ));
    };
    s.config_dev = format!("/dev/{}", part.name);
    let bytes = part.bytes;
    // The marker isn't trusted: its sectors may be too many to multiply.
    let want = s.marker.sectors.saturating_mul(512);
    if bytes != want {
        return Some(no(
            "repartitioned",
            format!(
                "{disk}: partition {number} is {bytes} bytes and the image made it {want}: the stick was repartitioned or reformatted since writing; write the image again"
            ),
        ));
    }
    let config = read_config(sys, &s.config_dev, &s.marker);
    s.stick_id = match &config {
        Ok(id) => id.clone(),
        // For `stick repair`, which keeps it when it can still be read.
        Err(_) => any_stick_id(sys, &s.config_dev),
    };
    if let (Level::Write, Err(bad)) = (level, config) {
        let code = if bad.text.starts_with("can't") {
            "unreadable"
        } else {
            "reformatted"
        };
        return Some(no(code, format!("{disk}: {} {}", s.config_dev, bad.text)));
    }

    // Condition 3.
    let stick = s.words();
    if !s.disk.in_use.is_empty() {
        return Some(no(
            "in_use",
            format!(
                "{stick} is in use ({}): unmount its partitions (or close what holds them) first",
                s.disk.in_use.join("; ")
            ),
        ));
    }

    // Condition 4.
    let dev = format!("/dev/{}", s.disk.name);
    if !(s.disk.removable || s.disk.usb || allow == Some(dev.as_str())) {
        return Some(no(
            "fixed_disk",
            format!(
                "{stick} is neither removable nor on USB: to write it, name it, `bko-backup stick --allow-fixed-disk {dev}`"
            ),
        ));
    }
    None
}

/// S (`find`'s, passed at LEVEL) looked for again, just before its config
/// partition is mounted, checked or formatted: a stick can be pulled
/// while the tool works (the repository, a person at a prompt), and
/// another disk given its kernel name.  The same disk (its device number,
/// serial, removable and USB), the same config partition (device number
/// and size), the same marker on partition 1, all of S's conditions passed
/// again with the same `stick_id`, and the partition opened exclusively
/// (`Media::claim`: no mount or holder in any namespace, the device node
/// still that partition).
///
/// # Errors
///
/// `stick_changed` (3), with what differs; `in_use` (3).
pub fn again(m: &mut dyn Media, s: &Stick, level: Level) -> Result<(), Stop> {
    // autorewritten
    let changed = |what: String| {
        Stop::new(
            Exit::Refused,
            "stick_changed",
            format!(
                "{}: {what} since it was found: unplugged, or another disk took its name; nothing was written (plug it in again and run `bko-backup stick`)",
                s.words()
            ),
        )
    };

    let name = s.disk.name.as_str();
    let disk = disks(m.sys(), Some(name))
        .into_iter()
        .find(|d| d.name == name)
        .ok_or_else(|| changed(format!("/dev/{name} is gone")))?;
    let same_disk = disk.devno == s.disk.devno
        && disk.serial == s.disk.serial
        && disk.removable == s.disk.removable
        && disk.usb == s.disk.usb;
    if !same_disk {
        return Err(changed(format!(
            "/dev/{name} is another disk now ({})",
            disk.words()
        )));
    }

    let number = s.marker.number;
    let config_part = |d: &Disk| {
        let part = d.parts.iter().find(|p| p.number == number)?;
        Some((part.devno.clone(), part.bytes))
    };
    let config_devno = match (config_part(&s.disk), config_part(&disk)) {
        (Some(found), Some(now)) if found == now => now.0,
        _ => {
            return Err(changed(format!(
                "its partition {number} isn't the one found"
            )));
        }
    };

    let marker = iso_partition(m.sys(), &disk)
        .and_then(|p1| m.marker(&p1).ok().flatten())
        .and_then(|text| bko_holt::stick::parse_marker(&text).ok());
    if marker.as_ref() != Some(&s.marker) {
        return Err(changed("its image marker isn't the one found".into()));
    }

    // A fixed disk passed because it was named: it still is.
    let fixed = !(s.disk.removable || s.disk.usb);
    let allow = fixed.then(|| format!("/dev/{name}"));
    let now = judge(
        m.sys(),
        disk,
        s.marker.clone(),
        s.marker_doc.clone(),
        allow.as_deref(),
        level,
    );
    if let Some(refused) = now.refused {
        return Err(Stop::new(Exit::Refused, refused.code, refused.why));
    }
    // At repair, fsck may just have made a stick.json readable again.
    let same_id = level == Level::Repair || now.stick_id == s.stick_id;
    if now.config_dev != s.config_dev || !same_id {
        return Err(changed(format!(
            "its {STICK_JSON} names stick {}",
            now.stick_id.as_deref().unwrap_or("(none yet)")
        )));
    }

    m.claim(&s.config_dev, &config_devno).map_err(|e| {
        Stop::new(
            Exit::Refused,
            "in_use",
            format!(
                "{}: {} {e}: unmount it (or close what holds it) first",
                s.words(),
                s.config_dev
            ),
        )
    })
}

/// Why a config partition isn't the image's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadConfig {
    /// In words, to go after the partition's name.
    pub text: String,
    /// Its serial and label are the marker's and its `backotter/` is
    /// there: only `stick.json`, a file (or none) in it, is bad.  `stick
    /// repair` then writes that file alone again.
    pub stick_json_only: bool,
}

/// The config partition DEV read by bko-holt's FAT reader: its serial and
/// label the marker's, its `stick.json` a `backotter-stick` for the
/// marker's image.  Its `stick_id` when it is a UUID (null until the first
/// write).
///
/// # Errors
///
/// Why it isn't the image's partition, in words ("can't ..." when it
/// couldn't be read at all).
pub fn read_config(sys: &Sys, dev: &str, m: &Marker) -> Result<Option<String>, BadConfig> {
    // autorewritten
    let whole = |text: String| BadConfig {
        text,
        stick_json_only: false,
    };
    let src = sys
        .open_dev(dev)
        .ok_or_else(|| whole("can't be opened for reading".into()))?;
    config_on(&src, m)
}

/// `read_config` of the config partition SRC.
///
/// # Errors
///
/// As `read_config`'s.
pub(super) fn config_on(src: &dyn ByteSource, m: &Marker) -> Result<Option<String>, BadConfig> {
    let vol = image_volume(src, m).map_err(|text| BadConfig {
        text,
        stick_json_only: false,
    })?;
    stick_json_of(&vol, m)
}

/// The FAT on SRC, its serial and label the marker M's.
///
/// # Errors
///
/// As `read_config`'s, in words.
fn image_volume<'a>(src: &'a dyn ByteSource, m: &Marker) -> Result<Volume<'a>, String> {
    // autorewritten
    let not_ours = |what: String| {
        format!(
            "{what}: repartitioned or reformatted since writing (`bko-backup stick repair` makes it again)"
        )
    };
    let vol = Volume::open(src)
        .map_err(|e| not_ours(format!("isn't a FAT file system this can read ({e})")))?;
    let serial = vol.serial_text();
    let serial = serial.as_deref();
    if !serial.is_some_and(|s| s.eq_ignore_ascii_case(&m.fat_serial)) {
        return Err(not_ours(format!(
            "has FAT serial {}, not the image's {}",
            serial.unwrap_or("(none)"),
            m.fat_serial
        )));
    }
    // Either will do: the boot sector's label, or the root directory's.
    let labels = [vol.boot_label.clone(), vol.dir_label()];
    if !labels
        .iter()
        .flatten()
        .any(|l| l.eq_ignore_ascii_case(&m.label))
    {
        return Err(not_ours(format!("isn't labelled {}", m.label)));
    }
    Ok(vol)
}

/// The `stick_id` of VOL's `stick.json`, a `backotter-stick` of the marker
/// M's image.
///
/// # Errors
///
/// What is wrong with it.
fn stick_json_of(vol: &Volume<'_>, m: &Marker) -> Result<Option<String>, BadConfig> {
    // autorewritten
    let damaged = |stick_json_only: bool, what: String| BadConfig {
        text: format!(
            "{what}: damaged, or reformatted since writing (`bko-backup stick repair` writes it again)"
        ),
        stick_json_only,
    };
    // Written again alone only as a file in a `backotter/` that is there.
    let folder = matches!(vol.find(DIR), Ok(Some(d)) if d.dir);
    let file = vol
        .find(STICK_JSON)
        .map_err(|e| damaged(false, format!("can't be read ({e})")))?;
    let Some(file) = file else {
        return Err(damaged(folder, format!("has no {STICK_JSON}")));
    };
    if file.dir {
        return Err(damaged(
            false,
            format!("has a folder in place of {STICK_JSON}"),
        ));
    }

    let bad = |what: String| damaged(folder, format!("has a {STICK_JSON} {what}"));
    let bytes = vol
        .read_file(&file, SMALL_MAX)
        .map_err(|e| bad(format!("that can't be read ({e})")))?;
    let doc = stick_document(&bytes)
        .ok_or_else(|| bad("that isn't a backotter-stick document".into()))?;
    let image = doc.get_str("image_id");
    if image != Some(m.image_id.as_str()) {
        return Err(bad(format!(
            "of image {}, and the marker's is {}",
            image.unwrap_or("(none)"),
            m.image_id
        )));
    }
    Ok(uuid_in(&doc))
}

/// The `stick_id` in DEV's `backotter/stick.json`, whatever the rest of
/// the partition is like: a FAT this can read, a `backotter-stick`
/// document, a UUID.
pub fn any_stick_id(sys: &Sys, dev: &str) -> Option<String> {
    let src = sys.open_dev(dev)?;
    stick_id_on(&Volume::open(&src).ok()?)
}

/// `any_stick_id` of the config partition VOL.
pub(super) fn stick_id_on(vol: &Volume<'_>) -> Option<String> {
    let file = vol.find(STICK_JSON).ok()??;
    let bytes = vol.read_file(&file, SMALL_MAX).ok()?;
    uuid_in(&stick_document(&bytes)?)
}

/// A `stick.json`'s BYTES as the `backotter-stick` document they must be.
fn stick_document(bytes: &[u8]) -> Option<Value> {
    let text = std::str::from_utf8(bytes).ok()?;
    let doc = bko_holt::json::parse(text).ok()?;
    (doc.get_str("format") == Some("backotter-stick")).then_some(doc)
}

/// DOC's `stick_id`, in lower case; None when it isn't a UUID.
fn uuid_in(doc: &Value) -> Option<String> {
    let id = doc.get_str("stick_id")?;
    crate::installid::is_uuid(id).then(|| id.to_ascii_lowercase())
}

/// Which stick to use.
#[derive(Debug)]
pub enum Choice<'a> {
    /// None passes (each refused one is in the finding).
    None,
    /// This one: it passes, or `--stick` named it and its refusal is said.
    One(&'a Stick),
    /// Several pass, and `--stick` named none of them, or named several.
    Several(Vec<&'a Stick>),
    /// `--stick` named no stick plugged in.
    Unnamed,
}

/// Whether WANT (`--stick`) names S: its `stick_id`, its disk's kernel
/// name or `/dev` path, or its serial.
fn names(s: &Stick, want: &str) -> bool {
    let want = want.trim();
    let is_id = |id: &str| id.eq_ignore_ascii_case(want);
    s.stick_id.as_deref().is_some_and(is_id)
        || want == s.disk.name
        || want.strip_prefix("/dev/") == Some(s.disk.name.as_str())
        || s.disk.serial.as_deref() == Some(want)
}

/// Condition 5: the stick F leaves, WANT (`--stick`) choosing among them
/// all (a refused one named is One, its refusal said by the caller).
pub fn choose<'a>(f: &'a Finding, want: Option<&str>) -> Choice<'a> {
    // autorewritten
    let left: Vec<&Stick> = f
        .sticks
        .iter()
        .filter(|s| match want {
            Some(want) => names(s, want),
            None => s.refused.is_none(),
        })
        .collect();
    match left.as_slice() {
        [] if want.is_some() => Choice::Unnamed,
        [] => Choice::None,
        [one] => Choice::One(one),
        _ => Choice::Several(left),
    }
}

/// The list of SEVERAL said when `--stick` must choose (condition 5):
/// each stick's `stick_id` (or "no stick ID yet"), disk, size and serial.
pub fn listed(several: &[&Stick]) -> String {
    let one = |s: &&Stick| {
        let id = s.stick_id.as_deref().unwrap_or("no stick ID yet");
        format!("{} [{id}]", s.disk.words())
    };
    several.iter().map(one).collect::<Vec<_>>().join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stick::StickJsonStep;
    use crate::stick::fixture::{self, BadFat, Busy, Fixture, StickKind};
    use bko_holt::bytes::MemSource;
    use bko_holt::fatfs::Kind;
    use bko_holt::fatfs::testimg::{Geometry, Node, dir, fat, file};
    use bko_holt::testutil::Tree;
    use std::cell::Cell;
    use std::path::PathBuf;

    /// The fixture's first stick as said, plugged in as sdc.
    const SDC: &str = "/dev/sdc (Cruzer Blade, 0.0 GB, serial AA0001)";

    fn usb_stick() -> Fixture {
        Fixture::with_stick("sdc", StickKind::Usb)
    }

    fn naming(dev: &str) -> Ask {
        Ask {
            stick: None,
            allow_fixed: Some(dev.into()),
        }
    }

    /// The sticks to write, with no option given.
    fn to_write(m: &mut dyn Media) -> Finding {
        find(m, &Ask::default(), Level::Write)
    }

    fn to_repair(m: &mut dyn Media) -> Finding {
        find(m, &Ask::default(), Level::Repair)
    }

    /// Each stick's disk, and its refusal's code or "ok".
    fn codes(f: &Finding) -> Vec<(&str, &'static str)> {
        let code = |s: &Stick| s.refused.as_ref().map_or("ok", |r| r.code);
        f.sticks
            .iter()
            .map(|s| (s.disk.name.as_str(), code(s)))
            .collect()
    }

    /// Why the first stick is refused.
    fn why(f: &Finding) -> &str {
        &f.sticks[0].refused.as_ref().expect("refused").why
    }

    /// A `Fixture` whose marker may fail to be read, that follows one link,
    /// and that keeps the device number each claim gives.
    struct Rig {
        fx: Fixture,
        marker_fails: bool,
        claims: Vec<(String, String)>,
    }

    impl Rig {
        const LINK: &str = "/dev/disk/by-id/ata-disk";

        fn new(kind: StickKind) -> Self {
            Rig {
                fx: Fixture::with_stick("sdc", kind),
                marker_fails: false,
                claims: Vec::new(),
            }
        }
    }

    impl Media for Rig {
        fn sys(&self) -> &Sys {
            self.fx.sys()
        }
        fn marker(&mut self, dev: &str) -> Result<Option<String>, String> {
            if self.marker_fails {
                return Err("wrong fs type".into());
            }
            self.fx.marker(dev)
        }
        fn resolve(&self, dev: &str) -> String {
            if dev == Self::LINK { "/dev/sdc" } else { dev }.into()
        }
        fn claim(&mut self, dev: &str, devno: &str) -> Result<(), String> {
            self.claims.push((dev.into(), devno.into()));
            self.fx.claim(dev, devno)
        }
        // Finding a stick writes nothing and asks for none of these.
        fn mount(&mut self, dev: &str, _rw: bool) -> Result<PathBuf, String> {
            panic!("mount {dev}")
        }
        fn unmount(&mut self) -> Result<(), String> {
            panic!("unmount")
        }
        fn free(&self, _at: &Path) -> Option<u64> {
            panic!("free")
        }
        fn fsck(&mut self, dev: &str, _fix: bool) -> Result<i32, String> {
            panic!("fsck {dev}")
        }
        fn mkfs(&mut self, dev: &str, _label: &str, _serial: &str) -> Result<(), String> {
            panic!("mkfs {dev}")
        }
        fn confirm(&mut self, prompt: &str, _word: &str) -> bool {
            panic!("confirm {prompt}")
        }
        fn new_uuid(&mut self) -> Result<String, String> {
            panic!("new_uuid")
        }
        fn stick_json_step(&mut self, step: StickJsonStep) -> std::io::Result<()> {
            panic!("{step:?}")
        }
    }

    // -- disks: a sysfs of their own, with no stick in it

    /// A machine with the disk sdb (8:16), its partitions sdb1 (8:17) and
    /// sdb2 (8:18), in use by nothing.
    fn sdb() -> (Tree, Sys) {
        let tree = Tree::new("bko-backup-find");
        plug(&tree, "sdb", "8:16");
        partition_of(&tree, "sdb", "sdb1", (1, "8:17"));
        partition_of(&tree, "sdb", "sdb2", (2, "8:18"));
        let sys = Sys::sysroot(tree.root(), true);
        (tree, sys)
    }

    fn plug(tree: &Tree, name: &str, devno: &str) {
        tree.dir(&format!("/sys/block/{name}/device"))
            .file(&format!("/sys/block/{name}/dev"), format!("{devno}\n"));
    }

    fn partition_of(tree: &Tree, disk: &str, name: &str, (number, devno): (u64, &str)) {
        let base = format!("/sys/block/{disk}/{name}");
        tree.file(&format!("{base}/partition"), format!("{number}\n"))
            .file(&format!("{base}/dev"), format!("{devno}\n"))
            .file(&format!("{base}/size"), "8\n");
    }

    /// The one disk there is.
    fn the_disk(sys: &Sys) -> Disk {
        let mut all = disks(sys, None);
        assert_eq!(all.len(), 1, "{all:?}");
        all.remove(0)
    }

    #[test]
    fn disks_in_order_with_their_partitions() {
        // autorewritten
        let (tree, sys) = sdb();
        for (name, devno) in [("sdaa", "65:160"), ("sr10", "11:10"), ("sr2", "11:2")] {
            plug(&tree, name, devno);
        }
        tree.file("/sys/block/sdb/size", "31250000\n")
            .file("/sys/block/loop0/dev", "7:0\n")
            // No device number: no disk to speak of, even when named.
            .dir("/sys/block/sde/device");
        let names =
            |also| -> Vec<String> { disks(&sys, also).into_iter().map(|d| d.name).collect() };
        // Byte by byte, not as numbers.
        let hardware = ["sdaa", "sdb", "sr10", "sr2"];
        assert_eq!(names(None), hardware);
        assert_eq!(names(Some("sde")), hardware);
        assert_eq!(names(Some("loop0"))[0], "loop0");
        assert_eq!(names(Some("loop0"))[1..], hardware);

        // By number, whatever their names; one that sysfs says too little
        // of is left out.
        partition_of(&tree, "sdb", "sdb0", (10, "8:26"));
        partition_of(&tree, "sdb", "sdb3", (1 << 32, "8:19"));
        for (name, lacks) in [("sdb4", "partition"), ("sdb5", "dev"), ("sdb6", "size")] {
            partition_of(&tree, "sdb", name, (4, "8:20"));
            std::fs::remove_file(tree.p(&format!("/sys/block/sdb/{name}/{lacks}"))).unwrap();
        }
        let all = disks(&sys, None);
        let part = |number, name: &str, devno: &str| Part {
            number,
            name: name.into(),
            devno: devno.into(),
            bytes: 4096,
        };
        assert_eq!(
            all[1].parts,
            [
                part(1, "sdb1", "8:17"),
                part(2, "sdb2", "8:18"),
                part(10, "sdb0", "8:26")
            ]
        );
        assert_eq!(
            (all[1].devno.as_str(), all[1].bytes),
            ("8:16", 16_000_000_000)
        );
        // sdaa: no size in sysfs, no partitions.
        assert_eq!((all[0].bytes, all[0].parts.len()), (0, 0));
    }

    #[test]
    fn a_disks_model_serial_and_bus() {
        // autorewritten
        let (tree, sys) = sdb();
        let known = || {
            let d = the_disk(&sys);
            (d.model, d.serial)
        };
        let both = |model: &str, serial: &str| (Some(model.into()), Some(serial.into()));
        assert_eq!(known(), (None, None));
        // The model is sysfs's first, the serial udev's.
        tree.file("/sys/block/sdb/device/model", " Cruzer \n")
            .file("/sys/block/sdb/device/serial", " sysfs-1 \n");
        assert_eq!(known(), both("Cruzer", "sysfs-1"));
        tree.file(
            "/run/udev/data/b8:16",
            "E:ID_MODEL= udev model \nE:ID_SERIAL_SHORT= udev-1 \n",
        );
        assert_eq!(known(), both("Cruzer", "udev-1"));
        // A blank one is none.
        tree.file("/sys/block/sdb/device/model", " \n");
        assert_eq!(known(), both("udev model", "udev-1"));
        tree.file(
            "/run/udev/data/b8:16",
            "E:ID_MODEL= \nE:ID_SERIAL_SHORT= \n",
        );
        assert_eq!(known(), (None, Some("sysfs-1".into())));

        for (text, removable) in [("1\n", true), ("0\n", false), ("2\n", false), ("", false)] {
            tree.file("/sys/block/sdb/removable", text);
            assert_eq!(the_disk(&sys).removable, removable, "{text:?}");
        }
        for (bus, usb) in [("usb", true), ("usb-c", false), ("ata", false)] {
            tree.file("/run/udev/data/b8:16", format!("E:ID_BUS={bus}\n"));
            assert_eq!(the_disk(&sys).usb, usb, "{bus}");
        }
    }

    /// Alpine's: no udev, and `device/serial` can't be read.
    #[test]
    fn a_usb_disks_serial_without_udev() {
        let tree = Tree::new("bko-backup-serial");
        let sys = Sys::sysroot(tree.root(), true);
        let controller = "/sys/devices/pci0000:00/0000:00:1c.0/usb2";
        let device = format!("{controller}/2-1");
        let disk = format!("{device}/2-1:1.0/host6/target6:0:0/6:0:0:0/block/sdb");
        tree.file(&format!("{disk}/dev"), "8:16\n")
            // (A folder: it can't be read.)
            .dir(&format!("{disk}/device/serial"))
            .file(&format!("{controller}/idVendor"), "1d6b\n")
            .file(&format!("{controller}/serial"), "0000:00:1c.0\n")
            .file(&format!("{device}/idVendor"), "46f4\n")
            .symlink("/sys/block/sdb", &disk.replacen("/sys", "..", 1));
        let serial = || the_disk(&sys).serial;
        assert_eq!(serial(), None, "not the controller's");
        for (text, want) in [
            (" \n", None),
            ("BLANK1\n", Some("BLANK1")),
            (" A\x1b[2J \u{e9}\n", Some("A_[2J_\u{e9}")),
        ] {
            tree.file(&format!("{device}/serial"), text);
            assert_eq!(serial().as_deref(), want, "{text:?}");
        }
        tree.file("/run/udev/data/b8:16", "E:ID_SERIAL_SHORT=udev-1\n");
        assert_eq!(serial().as_deref(), Some("udev-1"), "udev's first");
    }

    #[test]
    fn udevs_first_line_of_a_key_decides() {
        // autorewritten
        let (tree, sys) = sdb();
        assert_eq!(udev(&sys, "8:16", "ID_BUS"), None);
        tree.file(
            "/run/udev/data/b8:16",
            "S:disk\nE:ID_BUS_TWO=no\nE:ID_BUS= usb \nE:ID_BUS=ata\nE:EMPTY=\nE:EMPTY=later\n",
        );
        assert_eq!(udev(&sys, "8:16", "ID_BUS").as_deref(), Some(" usb "));
        assert_eq!(udev(&sys, "8:16", "EMPTY"), None);
        assert_eq!(udev(&sys, "8:16", "BUS"), None);
    }

    #[test]
    fn every_reason_a_disk_is_in_use_in_order() {
        // autorewritten
        let (tree, sys) = sdb();
        partition_of(&tree, "sdb", "sdb10", (10, "8:26"));
        assert_eq!(the_disk(&sys).in_use, [""; 0]);
        tree.file(
            "/proc/self/mountinfo",
            // By its number alone, and by its name alone (btrfs).
            "40 1 8:18 / /by\\040number rw - vfat /dev/disk/by-label/X rw\n\
             41 1 0:50 / /by-name rw - btrfs /dev/sdb1 rw\n\
             42 1 8:18 / /run/bko-backup/stick rw - vfat /dev/sdb2 rw\n\
             43 1 8:1 / / rw - ext4 /dev/sda1 rw\n",
        )
        .file(
            "/proc/1/mountinfo",
            "50 1 8:18 / /by\\040number rw - vfat /dev/sdb2 rw\n\
             51 1 8:16 / /whole rw - vfat /dev/sdb rw\n",
        )
        .file(
            "/proc/swaps",
            "Filename Type\n/dev/sdb2 partition\n/dev/sdb partition\n/dev/sdb100 partition\n",
        )
        .file("/run/udev/data/b8:16", "E:ID_FS_TYPE=zfs_member\n")
        .file("/run/udev/data/b8:18", "E:ID_FS_TYPE=zfs_member\n")
        .dir("/sys/block/sdb/holders/dm-10")
        .dir("/sys/block/sdb/holders/dm-9")
        .dir("/sys/block/sdb/sdb1/holders/md0");
        assert_eq!(
            the_disk(&sys).in_use,
            [
                "/dev/sdb2 is mounted at /by number",
                "/dev/sdb1 is mounted at /by-name",
                "/dev/sdb is mounted at /whole",
                "/dev/sdb is held by dm-9",
                "/dev/sdb is held by dm-10",
                "/dev/sdb is swap in use",
                "/dev/sdb1 is held by md0",
                "/dev/sdb2 is swap in use",
                "/dev/sdb is part of a ZFS pool",
                "/dev/sdb2 is part of a ZFS pool",
            ]
        );
        assert_eq!(the_disk(&sys).mounted, ["/by number", "/by-name", "/whole"]);
    }

    #[test]
    fn a_partition_with_its_disks_name() {
        // autorewritten
        let (tree, sys) = sdb();
        partition_of(&tree, "sdb", "sdb", (3, "8:19"));
        // The same reason twice running is said once.
        tree.file("/proc/swaps", "Filename Type\n/dev/sdb partition\n");
        assert_eq!(the_disk(&sys).in_use, ["/dev/sdb is swap in use"]);
        // The folder looked in for its holders is the disk's.
        tree.dir("/sys/block/sdb/holders/dm-9")
            .dir("/sys/block/sdb/sdb/holders/md0");
        let (held, swap) = ("/dev/sdb is held by dm-9", "/dev/sdb is swap in use");
        assert_eq!(the_disk(&sys).in_use, [held, swap, held, swap]);
    }

    #[test]
    fn only_the_tools_own_mounts_are_no_use() {
        // autorewritten
        for (target, own) in [
            ("/run/bko-backup", true),
            ("/run/bko-backup/stick", true),
            ("/run/bko-backup2", false),
            ("/run", false),
            ("/media/run/bko-backup", false),
        ] {
            assert_eq!(own_mount(target), own, "{target}");
        }
    }

    #[test]
    fn the_systems_mounts_only_when_another_namespace() {
        // autorewritten
        let (tree, sys) = sdb();
        // The desktop's automount after the namespace was made.  One under
        // /run/bko-backup in the system's table is no mount of this tool's.
        tree.file(
            "/proc/1/mountinfo",
            "70 1 8:17 / /media/m/BACKOTTER rw - vfat /dev/sdb1 rw\n\
             71 1 8:18 / /run/bko-backup/stick rw - vfat /dev/sdb2 rw\n",
        );
        let in_use = || !the_disk(&sys).in_use.is_empty();
        // Which namespaces they are can't be read: the table is, to be safe.
        assert!(in_use());
        tree.symlink("/proc/1/ns/mnt", "mnt:[4026531841]");
        assert!(in_use());
        // The system's own namespace (none made): its table is the tool's.
        tree.symlink("/proc/self/ns/mnt", "mnt:[4026531841]");
        assert!(!in_use());
        tree.symlink("/proc/self/ns/mnt", "mnt:[4026532999]");
        assert_eq!(
            the_disk(&sys).in_use,
            [
                "/dev/sdb1 is mounted at /media/m/BACKOTTER",
                "/dev/sdb2 is mounted at /run/bko-backup/stick"
            ]
        );
    }

    // -- find and judge

    #[test]
    fn one_usb_stick_passes() {
        // autorewritten
        let mut fx = usb_stick();
        let f = to_write(&mut fx);
        assert_eq!(codes(&f), [("sdc", "ok")]);
        let s = &f.sticks[0];
        assert_eq!(s.config_dev, "/dev/sdc3");
        assert_eq!(s.stick_id, None);
        assert_eq!(s.marker_doc.get_str("kernel"), Some("7.0.0-30-generic"));
        assert!(s.disk.usb && !s.disk.removable);
        assert_eq!(s.disk.serial.as_deref(), Some("AA0001"));
        assert_eq!(s.words(), SDC);
        assert!(matches!(choose(&f, None), Choice::One(_)));
        // The system's own disk has no ISO 9660: never looked at further.
        assert_eq!(fx.markers_read(), ["/dev/sdc1"]);

        // The marker's FAT serial may be in lower case.
        let marker = fixture::marker().replace("3F2A-9C71", "3f2a-9c71");
        fx.marker_text("/dev/sdc1", &marker);
        assert_eq!(codes(&to_write(&mut fx)), [("sdc", "ok")]);
    }

    #[test]
    fn a_fixed_disk_needs_naming() {
        // autorewritten
        let mut fx = Fixture::with_stick("sdc", StickKind::Removable);
        assert_eq!(codes(&to_write(&mut fx)), [("sdc", "ok")]);

        let mut rig = Rig::new(StickKind::Fixed);
        let f = to_write(&mut rig);
        assert_eq!(codes(&f), [("sdc", "fixed_disk")]);
        assert_eq!(
            why(&f),
            format!(
                "{SDC} is neither removable nor on USB: to write it, name it, `bko-backup stick --allow-fixed-disk /dev/sdc`"
            )
        );
        assert!(matches!(choose(&f, None), Choice::None));
        for (named, code) in [
            ("/dev/sdc", "ok"),
            (Rig::LINK, "ok"),
            ("/dev/sdd", "fixed_disk"),
            ("/dev/sdc1", "fixed_disk"),
            ("sdc", "fixed_disk"),
        ] {
            let f = find(&mut rig, &naming(named), Level::Write);
            assert_eq!(codes(&f), [("sdc", code)], "{named}");
        }
    }

    #[test]
    fn a_loop_device_only_when_named() {
        let mut fx = Fixture::with_stick("loop7", StickKind::Loop);
        assert!(to_write(&mut fx).sticks.is_empty());
        let f = find(&mut fx, &naming("loop7"), Level::Write);
        assert!(f.sticks.is_empty());
        let f = find(&mut fx, &naming("/dev/loop7"), Level::Write);
        assert_eq!(codes(&f), [("loop7", "ok")]);
    }

    #[test]
    fn an_iso_by_udevs_word_or_its_descriptor() {
        // autorewritten
        // udev's word is enough: the device isn't opened.
        let mut fx = usb_stick();
        std::fs::remove_file(fx.tree.p("/dev/sdc1")).unwrap();
        assert_eq!(codes(&to_write(&mut fx)), [("sdc", "ok")]);
        assert_eq!(fx.sys().warnings(), [""; 0]);
        // Any other word isn't: the descriptor says.
        fx.tree.file("/run/udev/data/b8:33", "E:ID_FS_TYPE=vfat\n");
        for (at, sticks) in [(32769, 1), (32768, 0)] {
            let mut device = vec![0; at];
            device.extend(b"CD001 and more");
            fx.tree.file("/dev/sdc1", device);
            assert_eq!(to_write(&mut fx).sticks.len(), sticks, "at {at}");
        }
        // One that ends before it.
        fx.tree.file("/dev/sdc1", vec![0; 32769]);
        assert!(to_write(&mut fx).sticks.is_empty());
    }

    #[test]
    fn markers_none_and_broken_ones() {
        // autorewritten
        // An ISO 9660 stick without a marker (an installer): not a stick.
        let mut rig = Rig::new(StickKind::Usb);
        rig.fx.no_marker("/dev/sdc1");
        let f = to_write(&mut rig);
        assert!(f.sticks.is_empty() && f.unreadable.is_empty());

        let not_json = bko_holt::json::parse("{").unwrap_err();
        for (text, said) in [
            ("{", format!("isn't JSON ({not_json:?})")),
            ("{}", "its format isn't backotter-image".into()),
            (
                "{\"format\": \"backotter-image\"}",
                "it has no config_partition".into(),
            ),
        ] {
            rig.fx.marker_text("/dev/sdc1", text);
            let f = to_write(&mut rig);
            assert!(f.sticks.is_empty(), "{text}");
            assert_eq!(
                f.unreadable,
                [format!(
                    "{SDC}: its image marker (/.disk/backotter.json) {said}"
                )]
            );
        }
        rig.marker_fails = true;
        assert_eq!(
            to_write(&mut rig).unreadable,
            [format!(
                "{SDC}: its partition 1 can't be read: wrong fs type"
            )]
        );
    }

    #[test]
    fn another_platforms_image_or_no_config_partition() {
        // autorewritten
        let mut fx = usb_stick();
        // A marker that names no platform is a Linux one.
        let linux = fixture::marker();
        fx.marker_text("/dev/sdc1", &linux.replace("\"platform\"", "\"was\""));
        assert_eq!(codes(&to_write(&mut fx)), [("sdc", "ok")]);

        fx.drop_config_partition("sdc");
        let f = to_write(&mut fx);
        assert_eq!(codes(&f), [("sdc", "file_copied")]);
        assert_eq!(
            why(&f),
            format!(
                "{SDC} has the image's files but no partition 3: it was written with a file-copying tool (Rufus in ISO mode, Ventoy); write the image raw (dd, Etcher, GNOME Disks)"
            )
        );
        assert_eq!(f.sticks[0].config_dev, "");
        // The platform is said first.
        fx.marker_text("/dev/sdc1", &linux.replace("\"linux\"", "\"freebsd\""));
        let f = to_write(&mut fx);
        assert_eq!(codes(&f), [("sdc", "not_linux")]);
        assert_eq!(
            why(&f),
            format!("{SDC}: its image restores freebsd systems, not this Linux one")
        );
        assert_eq!(f.sticks[0].config_dev, "");
    }

    #[test]
    fn repartitioned_at_either_level() {
        // autorewritten
        let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
        fx.add_stick("sdc", StickKind::Usb, Some(fixture::STICK_B));
        fx.no_marker("/dev/sdb1");
        fx.resize_config_partition("sdc", 16384);
        for level in [Level::Write, Level::Repair] {
            let f = find(&mut fx, &Ask::default(), level);
            assert_eq!(codes(&f), [("sdc", "repartitioned")]);
            assert_eq!(
                why(&f),
                "/dev/sdc (Cruzer Blade, 0.0 GB, serial BB0001): partition 3 is 8388608 bytes and the image made it 16777216: the stick was repartitioned or reformatted since writing; write the image again"
            );
            // Its config partition is known, and never opened.
            let s = &f.sticks[0];
            assert_eq!((s.config_dev.as_str(), &s.stick_id), ("/dev/sdc3", &None));
        }
        // Bigger is as wrong as smaller.
        fx.resize_config_partition("sdc", 65536);
        assert_eq!(codes(&to_write(&mut fx)), [("sdc", "repartitioned")]);
        // The right size, but for a marker whose bytes are past 64 bits.
        fx.resize_config_partition("sdc", fixture::SECTORS);
        let huge = (1 << 55) + fixture::SECTORS;
        let marker = fixture::marker().replace("32768", &huge.to_string());
        fx.marker_text("/dev/sdc1", &marker);
        assert_eq!(codes(&to_write(&mut fx)), [("sdc", "repartitioned")]);
    }

    #[test]
    fn reformatted_is_for_repair() {
        // autorewritten
        for bad in [
            BadFat::Serial,
            BadFat::Label,
            BadFat::NoStickJson,
            BadFat::OtherImage,
            BadFat::NotFat,
        ] {
            let mut fx = usb_stick();
            fx.bad_fat("sdc", bad);
            let f = to_write(&mut fx);
            assert_eq!(codes(&f), [("sdc", "reformatted")], "{bad:?}");
            assert!(why(&f).starts_with(&format!("{SDC}: /dev/sdc3 ")), "{f:?}");
            assert!(why(&f).contains("reformatted since writing"), "{bad:?}");
            // Repair takes it: the number and size are the image's.
            assert_eq!(codes(&to_repair(&mut fx)), [("sdc", "ok")], "{bad:?}");
        }
    }

    #[test]
    fn a_stick_json_too_big_is_reformatted() {
        // The partition can be read, though its stick.json can't.
        let mut fx = usb_stick();
        fx.put("sdc", STICK_JSON, &vec![b' '; 65537]);
        let f = to_write(&mut fx);
        assert_eq!(codes(&f), [("sdc", "reformatted")]);
        assert!(why(&f).contains("that can't be read ("), "{f:?}");
    }

    #[test]
    fn a_bad_config_partition_keeps_its_stick_id() {
        // autorewritten
        let mut fx = usb_stick();
        fx.set_stick_id("sdc", Some(fixture::STICK_B));
        fx.bad_fat("sdc", BadFat::Label);
        for f in [to_write(&mut fx), to_repair(&mut fx)] {
            assert_eq!(f.sticks[0].stick_id.as_deref(), Some(fixture::STICK_B));
        }
        // It comes before being in use, but not for repair.
        fx.busy("sdc", Busy::Mounted);
        let f = to_write(&mut fx);
        assert_eq!(codes(&f), [("sdc", "reformatted")]);
        assert!(why(&f).starts_with(&format!("{SDC}: ")), "{f:?}");
        assert_eq!(codes(&to_repair(&mut fx)), [("sdc", "in_use")]);

        // One that can't be read at all may be the image's still.
        std::fs::remove_file(fx.tree.p("/dev/sdc3")).unwrap();
        let f = to_write(&mut fx);
        assert_eq!(codes(&f), [("sdc", "unreadable")]);
        assert_eq!(
            why(&f),
            format!("{SDC}: /dev/sdc3 can't be opened for reading")
        );
    }

    #[test]
    fn in_use_refused_at_either_level() {
        // autorewritten
        for (how, said) in [
            (Busy::Mounted, "/dev/sdc3 is mounted at /media/m/BACKOTTER"),
            (
                Busy::SystemMounted,
                "/dev/sdc3 is mounted at /media/m/BACKOTTER",
            ),
            (Busy::Holder, "/dev/sdc3 is held by dm-3"),
            (Busy::Swap, "/dev/sdc2 is swap in use"),
            (Busy::Zfs, "/dev/sdc2 is part of a ZFS pool"),
        ] {
            let mut fx = usb_stick();
            fx.busy("sdc", how);
            for f in [to_write(&mut fx), to_repair(&mut fx)] {
                assert_eq!(codes(&f), [("sdc", "in_use")], "{how:?}");
                assert_eq!(
                    why(&f),
                    format!(
                        "{SDC} is in use ({said}): unmount its partitions (or close what holds them) first"
                    )
                );
            }
        }
        // The tool's own mount (the run's target on the stick) is no use.
        let mut fx = usb_stick();
        fx.busy("sdc", Busy::Own);
        assert_eq!(codes(&to_write(&mut fx)), [("sdc", "ok")]);

        // Said before a fixed disk's want of a name, with the stick ID and
        // every reason.
        let mut fx = Fixture::with_stick("sdc", StickKind::Fixed);
        fx.set_stick_id("sdc", Some(fixture::STICK_B));
        fx.busy("sdc", Busy::Swap);
        fx.busy("sdc", Busy::Holder);
        let f = to_write(&mut fx);
        assert_eq!(codes(&f), [("sdc", "in_use")]);
        assert!(
            why(&f).starts_with(&format!(
                "{SDC}, stick {} is in use (/dev/sdc2 is swap in use; /dev/sdc3 is held by dm-3): ",
                fixture::STICK_B
            )),
            "{}",
            why(&f)
        );
    }

    // -- again

    /// `again`'s refusal: its code and text, the exit status Refused.
    fn stopped(m: &mut dyn Media, s: &Stick, level: Level) -> (&'static str, String) {
        let e = again(m, s, level).unwrap_err();
        assert_eq!(e.exit, Exit::Refused);
        (e.code, e.text)
    }

    /// What `again` says of a stick, as SDC, that WHAT happened to.
    fn changed(what: &str) -> (&'static str, String) {
        (
            "stick_changed",
            format!(
                "{SDC}: {what} since it was found: unplugged, or another disk took its name; nothing was written (plug it in again and run `bko-backup stick`)"
            ),
        )
    }

    #[test]
    fn found_again_and_claimed() {
        // autorewritten
        let mut rig = Rig::new(StickKind::Usb);
        let s = rig.fx.the_stick();
        // Its model and size, and the marker's kernel, don't tell it apart.
        rig.fx
            .tree
            .file("/sys/block/sdc/device/model", "Other\n")
            .file("/sys/block/sdc/size", "1\n");
        let marker = fixture::marker().replace("7.0.0-30", "7.0.0-31");
        rig.fx.marker_text("/dev/sdc1", &marker);
        again(&mut rig, &s, Level::Write).unwrap();
        // The partition's device number, not the disk's.
        assert_eq!(rig.claims, [("/dev/sdc3".into(), "8:35".into())]);

        // Claimed in a namespace no table shows: the exclusive open fails.
        rig.fx.busy("sdc", Busy::Claimed);
        assert_eq!(
            stopped(&mut rig, &s, Level::Write),
            (
                "in_use",
                format!(
                    "{SDC}: /dev/sdc3 is in use: mounted or held: unmount it (or close what holds it) first"
                )
            )
        );

        // A fixed disk named passes again as it passed, a loop device too.
        for (name, kind) in [("sdc", StickKind::Fixed), ("loop7", StickKind::Loop)] {
            let mut fx = Fixture::with_stick(name, kind);
            let f = find(&mut fx, &naming(&format!("/dev/{name}")), Level::Write);
            let Choice::One(s) = choose(&f, None) else {
                panic!("one");
            };
            again(&mut fx, s, Level::Write).unwrap();
        }
    }

    #[test]
    fn another_disk_or_partition_in_its_place() {
        // autorewritten
        // Neither on USB nor so by udev: each fact below changes alone.
        let mut rig = Rig::new(StickKind::Removable);
        let s = rig.fx.the_stick();
        let udev = "E:ID_SERIAL_SHORT=AA0001\n";
        rig.fx.tree.file("/run/udev/data/b8:96", udev);
        let other = "/dev/sdc is another disk now (/dev/sdc (Cruzer Blade, 0.0 GB, serial";
        let part = "its partition 3 isn't the one found";
        for (path, text, what) in [
            ("/sys/block/sdc/dev", "8:96\n", format!("{other} AA0001))")),
            (
                "/run/udev/data/b8:32",
                "E:ID_SERIAL_SHORT=ZZ9999\n",
                format!("{other} ZZ9999))"),
            ),
            (
                "/run/udev/data/b8:32",
                "E:ID_SERIAL_SHORT=AA0001\nE:ID_BUS=usb\n",
                format!("{other} AA0001))"),
            ),
            (
                "/sys/block/sdc/removable",
                "0\n",
                format!("{other} AA0001))"),
            ),
            ("/sys/block/sdc/sdc3/dev", "8:99\n", part.into()),
            ("/sys/block/sdc/sdc3/size", "100\n", part.into()),
            ("/sys/block/sdc/sdc3/partition", "4\n", part.into()),
        ] {
            let was = rig.sys().read(path).unwrap();
            rig.fx.tree.file(path, text);
            assert_eq!(
                stopped(&mut rig, &s, Level::Write),
                changed(&what),
                "{path}"
            );
            rig.fx.tree.file(path, was);
        }
        again(&mut rig, &s, Level::Write).unwrap();
        assert_eq!(rig.claims.len(), 1, "claimed only when all is the same");

        // The disk is looked at before its partitions.
        rig.fx.drop_config_partition("sdc");
        assert_eq!(stopped(&mut rig, &s, Level::Write), changed(part));
        rig.fx.set_serial("sdc", "ZZ9999");
        assert_eq!(
            stopped(&mut rig, &s, Level::Write),
            changed(&format!("{other} ZZ9999))"))
        );
        std::fs::remove_dir_all(rig.fx.tree.p("/sys/block/sdc")).unwrap();
        assert_eq!(
            stopped(&mut rig, &s, Level::Write),
            changed("/dev/sdc is gone")
        );
    }

    #[test]
    fn another_image_in_its_place() {
        // autorewritten
        let mut rig = Rig::new(StickKind::Removable);
        let s = rig.fx.the_stick();
        let other = changed("its image marker isn't the one found");
        // The marker is looked at before anything's use.
        rig.fx.busy("sdc", Busy::SystemMounted);
        for text in [
            fixture::marker().replace(fixture::IMAGE_ID, fixture::BABBAGE),
            "{".into(),
        ] {
            rig.fx.marker_text("/dev/sdc1", &text);
            assert_eq!(stopped(&mut rig, &s, Level::Write), other);
        }
        rig.fx.no_marker("/dev/sdc1");
        assert_eq!(stopped(&mut rig, &s, Level::Write), other);
        rig.fx.marker_text("/dev/sdc1", &fixture::marker());
        rig.marker_fails = true;
        assert_eq!(stopped(&mut rig, &s, Level::Write), other);
        rig.marker_fails = false;
        // Mounted since, in `judge`'s words.
        let (code, text) = stopped(&mut rig, &s, Level::Write);
        assert_eq!(code, "in_use");
        assert!(text.starts_with(&format!("{SDC} is in use (")), "{text}");
        // No ISO 9660 any more.
        rig.fx.tree.file("/dev/sdc1", "");
        assert_eq!(stopped(&mut rig, &s, Level::Write), other);
        assert_eq!(rig.claims, []);
    }

    #[test]
    fn another_stick_of_the_same_image() {
        // autorewritten
        let mut rig = Rig::new(StickKind::Usb);
        let new = rig.fx.the_stick();
        rig.fx.set_stick_id("sdc", Some(fixture::STICK_B));
        assert_eq!(
            stopped(&mut rig, &new, Level::Write),
            changed(&format!(
                "its backotter/stick.json names stick {}",
                fixture::STICK_B
            ))
        );
        let used = rig.fx.the_stick_at(Level::Repair);
        rig.fx.set_stick_id("sdc", None);
        let (code, text) = stopped(&mut rig, &used, Level::Write);
        assert_eq!(code, "stick_changed");
        assert!(
            text.contains(": its backotter/stick.json names stick (none yet) since"),
            "{text}"
        );
        assert_eq!(rig.claims, []);
        // ... which repair doesn't mind (fsck may have mended it).
        again(&mut rig, &used, Level::Repair).unwrap();
        assert_eq!(rig.claims.len(), 1);
    }

    // -- the config partition: images of its own, much smaller than a stick's

    /// What `read_config` and `any_stick_id` make of IMAGE, the marker the
    /// fixture's.
    fn config(image: &[u8]) -> (Result<Option<String>, BadConfig>, Option<String>) {
        let tree = Tree::new("bko-backup-config");
        tree.file("/dev/sdc3", image);
        let sys = Sys::sysroot(tree.root(), true);
        let marker = bko_holt::stick::parse_marker(&fixture::marker()).unwrap();
        (
            read_config(&sys, "/dev/sdc3", &marker),
            any_stick_id(&sys, "/dev/sdc3"),
        )
    }

    fn image(serial: u32, label: &str, nodes: &[Node]) -> Vec<u8> {
        // autorewritten
        let small = Geometry {
            kind: Kind::Fat12,
            total: 600,
            spc: 4,
            reserved: 4,
            fatsz: 4,
            root_entries: 512,
            first: 2,
        };
        fat(small, serial, label, nodes)
    }

    /// A config partition's image, its `stick.json` JSON.
    fn holding(json: &[u8]) -> Vec<u8> {
        let folder = dir("backotter", vec![file("stick.json", json)]);
        image(fixture::SERIAL, fixture::LABEL, &[folder])
    }

    /// The fixture's `stick.json`, its `stick_id` ID.
    fn stick_json(id: &str) -> String {
        bko_holt::stick::sample::stick_json().replace("9d8c7b6a-0000-4000-8000-000000000001", id)
    }

    fn bad(text: &str, stick_json_only: bool) -> Result<Option<String>, BadConfig> {
        Err(BadConfig {
            text: text.into(),
            stick_json_only,
        })
    }

    #[test]
    fn the_partitions_serial_and_label() {
        // autorewritten
        let id = Some(fixture::STICK_B.to_string());
        let folder = || {
            [dir(
                "backotter",
                vec![file("stick.json", stick_json(fixture::STICK_B))],
            )]
        };
        let good = image(fixture::SERIAL, "backotter", &folder());
        assert_eq!(config(&good), (Ok(id.clone()), id.clone()));

        // Either label will do: the boot sector's, the root directory's.
        let label = b"backotter  ";
        let at: Vec<usize> = (0..good.len() - label.len())
            .filter(|&i| good[i..].starts_with(label))
            .collect();
        assert_eq!((at.len(), at[0]), (2, 43));
        let relabelled = |places: &[usize]| {
            let mut image = good.clone();
            for &i in places {
                image[i..i + label.len()].copy_from_slice(b"NO NAME    ");
            }
            config(&image)
        };
        assert_eq!(relabelled(&at[..1]).0, Ok(id.clone()));
        assert_eq!(relabelled(&at[1..]).0, Ok(id.clone()));
        // Neither, or another serial, or no FAT: the whole partition must be
        // made again.  Its stick ID is still read where there is one.
        assert_eq!(
            relabelled(&at),
            (
                bad(
                    "isn't labelled BACKOTTER: repartitioned or reformatted since writing (`bko-backup stick repair` makes it again)",
                    false
                ),
                id.clone()
            )
        );
        assert_eq!(
            config(&image(0x1234_5678, "NO NAME", &folder())),
            (
                bad(
                    "has FAT serial 1234-5678, not the image's 3F2A-9C71: repartitioned or reformatted since writing (`bko-backup stick repair` makes it again)",
                    false
                ),
                id
            )
        );
        assert_eq!(
            config(&[0; 512]),
            (
                bad(
                    "isn't a FAT file system this can read (no FAT boot sector): repartitioned or reformatted since writing (`bko-backup stick repair` makes it again)",
                    false
                ),
                None
            )
        );
    }

    #[test]
    fn stick_json_alone_or_the_whole_partition_bad() {
        // autorewritten
        let damaged = |what: &str| {
            format!(
                "{what}: damaged, or reformatted since writing (`bko-backup stick repair` writes it again)"
            )
        };
        let ours = |nodes: &[Node]| config(&image(fixture::SERIAL, fixture::LABEL, nodes)).0;
        // Written again alone only as a file in a `backotter/` that is there.
        let none = damaged("has no backotter/stick.json");
        assert_eq!(ours(&[]), bad(&none, false));
        assert_eq!(ours(&[file("backotter", "")]), bad(&none, false));
        assert_eq!(ours(&[dir("backotter", vec![])]), bad(&none, true));
        assert_eq!(
            ours(&[dir("backotter", vec![dir("stick.json", vec![])])]),
            bad(
                &damaged("has a folder in place of backotter/stick.json"),
                false
            )
        );

        let good = stick_json(fixture::STICK_B);
        let not_one = damaged("has a backotter/stick.json that isn't a backotter-stick document");
        for json in [
            &b"\xff"[..],
            &good.as_bytes()[..good.trim_end().len() - 1],
            good.replace("backotter-stick", "backotter-image")
                .as_bytes(),
        ] {
            assert_eq!(config(&holding(json)), (bad(&not_one, true), None));
        }
        // Another image's keeps its stick ID.
        for (json, image) in [
            (
                good.replace(fixture::IMAGE_ID, fixture::BABBAGE),
                fixture::BABBAGE,
            ),
            (good.replace("\"image_id\"", "\"was\""), "(none)"),
        ] {
            let what = damaged(&format!(
                "has a backotter/stick.json of image {image}, and the marker's is {}",
                fixture::IMAGE_ID
            ));
            assert_eq!(
                config(&holding(json.as_bytes())),
                (bad(&what, true), Some(fixture::STICK_B.into()))
            );
        }
    }

    /// A device that can fail to give its next read, and only that one.
    struct Flaky {
        image: MemSource,
        fails_next: Cell<bool>,
    }

    impl ByteSource for Flaky {
        fn size(&self) -> u64 {
            self.image.size()
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            if self.fails_next.take() {
                return Vec::new();
            }
            self.image.read_at(offset, len)
        }
    }

    #[test]
    fn the_folder_is_looked_for_before_stick_json() {
        // autorewritten
        let device = Flaky {
            image: MemSource(holding(b"{}")),
            fails_next: Cell::new(false),
        };
        let vol = Volume::open(&device).unwrap();
        let marker = bko_holt::stick::parse_marker(&fixture::marker()).unwrap();
        let look = || stick_json_of(&vol, &marker).unwrap_err();
        assert!(look().stick_json_only);
        // Not known to be there, though its stick.json is read a moment later.
        device.fails_next.set(true);
        let e = look();
        assert!(!e.stick_json_only);
        assert!(e.text.contains("isn't a backotter-stick document"), "{e:?}");
    }

    #[test]
    fn stick_json_up_to_its_limit() {
        // autorewritten
        let mut json = stick_json(fixture::STICK_B).into_bytes();
        json.resize(65536, b' ');
        let id = Some(fixture::STICK_B.to_string());
        assert_eq!(config(&holding(&json)), (Ok(id.clone()), id));
        json.push(b' ');
        let (read, id) = config(&holding(&json));
        let e = read.unwrap_err();
        assert!(e.stick_json_only);
        assert!(
            e.text
                .starts_with("has a backotter/stick.json that can't be read ("),
            "{}",
            e.text
        );
        assert_eq!(id, None);
    }

    #[test]
    fn a_stick_id_is_a_uuid_in_lower_case() {
        // autorewritten
        for (written, id) in [
            (
                "ABCDEF00-0000-4000-8000-00000000000A",
                Some("abcdef00-0000-4000-8000-00000000000a"),
            ),
            ("my stick", None),
            ("", None),
        ] {
            let id = id.map(str::to_string);
            assert_eq!(
                config(&holding(stick_json(written).as_bytes())),
                (Ok(id.clone()), id),
                "{written:?}"
            );
        }
    }

    // -- choosing

    /// A stick that passes, on the disk NAME.
    fn stick(name: &str, serial: Option<&str>, id: Option<&str>) -> Stick {
        // autorewritten
        Stick {
            disk: Disk {
                name: name.into(),
                devno: "8:32".into(),
                bytes: 16_008_609_792,
                model: None,
                serial: serial.map(Into::into),
                removable: true,
                usb: true,
                parts: Vec::new(),
                in_use: Vec::new(),
                mounted: Vec::new(),
            },
            marker: bko_holt::stick::parse_marker(&fixture::marker()).unwrap(),
            marker_doc: Value::Null,
            config_dev: String::new(),
            stick_id: id.map(Into::into),
            refused: None,
        }
    }

    #[test]
    fn sticks_in_words() {
        // autorewritten
        let mut new = stick("sdc", None, None);
        assert_eq!(new.words(), "/dev/sdc (no model, 16.0 GB)");
        new.disk.model = Some("Cruzer".into());
        let used = stick("sdd", Some("BB0001"), Some(fixture::STICK_B));
        assert_eq!(
            used.words(),
            format!(
                "/dev/sdd (no model, 16.0 GB, serial BB0001), stick {}",
                fixture::STICK_B
            )
        );
        assert_eq!(
            listed(&[&new, &used]),
            format!(
                "/dev/sdc (Cruzer, 16.0 GB) [no stick ID yet]; /dev/sdd (no model, 16.0 GB, serial BB0001) [{}]",
                fixture::STICK_B
            )
        );
        assert_eq!(listed(&[]), "");
    }

    #[test]
    fn what_names_a_stick() {
        // autorewritten
        let id = "9d8c7b6a-0000-4000-8000-00000000000f";
        let s = stick("sdd", Some("BB0001"), Some(id));
        for want in [
            id,
            "9D8C7B6A-0000-4000-8000-00000000000F",
            "sdd",
            "/dev/sdd",
            "BB0001",
            " sdd\n",
        ] {
            assert!(names(&s, want), "{want:?}");
        }
        // The disk's name and serial are as they are, and whole.
        for want in [
            "SDD", "/dev/SDD", "dev/sdd", "sd", "bb0001", "BB", "9d8c7b6a", "",
        ] {
            assert!(!names(&s, want), "{want:?}");
        }
        assert!(!names(&stick("sdd", None, None), ""));
        // Even a name that itself begins with /dev/.
        let odd = stick("/dev/sdd", None, None);
        assert!(names(&odd, "/dev/sdd") && names(&odd, "/dev//dev/sdd"));
        assert!(!names(&odd, "sdd"));
    }

    #[test]
    fn two_sticks_need_naming() {
        // autorewritten
        let mut fx = usb_stick();
        fx.add_stick("sdd", StickKind::Removable, Some(fixture::STICK_B));
        let f = to_write(&mut fx);
        assert_eq!(codes(&f), [("sdc", "ok"), ("sdd", "ok")]);
        assert_eq!(f.sticks[1].stick_id.as_deref(), Some(fixture::STICK_B));
        let Choice::Several(both) = choose(&f, None) else {
            panic!("several");
        };
        let disks: Vec<&str> = both.iter().map(|s| s.disk.name.as_str()).collect();
        assert_eq!(disks, ["sdc", "sdd"]);
        for want in [fixture::STICK_B, "sdd", "/dev/sdd", "BB0001"] {
            let Choice::One(one) = choose(&f, Some(want)) else {
                panic!("{want}");
            };
            assert_eq!(one.disk.name, "sdd");
        }
        assert!(matches!(choose(&f, Some("sdz")), Choice::Unnamed));

        // One of the two refused: the other is the one.
        fx.busy("sdd", Busy::Mounted);
        let f = to_write(&mut fx);
        let Choice::One(one) = choose(&f, None) else {
            panic!("one");
        };
        assert_eq!(one.disk.name, "sdc");
        // Named, a refused one is still the one (its refusal said).
        let Choice::One(one) = choose(&f, Some("sdd")) else {
            panic!("named");
        };
        assert_eq!(one.refused.as_ref().unwrap().code, "in_use");
    }

    #[test]
    fn a_name_of_several_or_a_finding_of_none() {
        // autorewritten
        // Cheap sticks can share a serial.
        let twins = Finding {
            sticks: vec![
                stick("sdc", Some("0001"), None),
                stick("sdd", Some("0001"), None),
                stick("sde", Some("0002"), None),
            ],
            unreadable: Vec::new(),
        };
        let Choice::Several(named) = choose(&twins, Some("0001")) else {
            panic!("several");
        };
        assert_eq!(named.len(), 2);
        let empty = Finding::default();
        assert!(matches!(choose(&empty, None), Choice::None));
        assert!(matches!(choose(&empty, Some("sdc")), Choice::Unnamed));
    }
}
