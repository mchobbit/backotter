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
    let table = |path| parse_mountinfo(&sys.read(path).unwrap_or_default());
    let mut mounts = table("/proc/self/mountinfo");
    mounts.retain(|m| !own_mount(&m.target));
    let ours = sys.readlink("/proc/self/ns/mnt");
    // Not known to be the same: the system's table is read too.
    if ours.is_none() || ours != sys.readlink("/proc/1/ns/mnt") {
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
    let mut nodes = vec![Node {
        dev: format!("/dev/{name}"),
        devno: &devno,
        sysfs: base.clone(),
    }];
    nodes.extend(parts.iter().map(|p| Node {
        dev: format!("/dev/{}", p.name),
        devno: &p.devno,
        sysfs: format!("{base}/{}", p.name),
    }));
    let in_use = uses(sys, &nodes, mounts, swaps);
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
            .or_else(|| sys.read_trim(&format!("{base}/device/serial"))),
        removable: sys.read_u64(&format!("{base}/removable")) == Some(1),
        usb,
        parts,
        in_use,
        devno,
        name,
    })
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
/// phrase each (condition 3).
fn uses(sys: &Sys, nodes: &[Node<'_>], mounts: &[Mount], swaps: &[String]) -> Vec<String> {
    // autorewritten
    let mut why = Vec::new();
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
    why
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
    let vol = image_volume(&src, m).map_err(whole)?;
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
    let file = vol
        .find(STICK_JSON)
        .map_err(|e| damaged(false, format!("can't be read ({e})")))?;
    let Some(file) = file else {
        // Written again alone only into a `backotter/` that is there.
        let folder = matches!(vol.find(DIR), Ok(Some(d)) if d.dir);
        return Err(damaged(folder, format!("has no {STICK_JSON}")));
    };
    if file.dir {
        return Err(damaged(
            false,
            format!("has a folder in place of {STICK_JSON}"),
        ));
    }

    // A file, so its folder is there: from here on it alone is bad.
    let bad = |what: String| damaged(true, format!("has a {STICK_JSON} {what}"));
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
    let vol = Volume::open(&src).ok()?;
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
    let w = want.trim();
    s.stick_id
        .as_deref()
        .is_some_and(|i| i.eq_ignore_ascii_case(w))
        || w == s.disk.name
        || w.strip_prefix("/dev/") == Some(s.disk.name.as_str())
        || s.disk.serial.as_deref() == Some(w)
}

/// Condition 5: the stick F leaves, WANT (`--stick`) choosing among them
/// all (a refused one named is One, its refusal said by the caller).
pub fn choose<'a>(f: &'a Finding, want: Option<&str>) -> Choice<'a> {
    if let Some(w) = want {
        let named: Vec<&Stick> = f.sticks.iter().filter(|s| names(s, w)).collect();
        return match named.as_slice() {
            [] => Choice::Unnamed,
            [one] => Choice::One(one),
            _ => Choice::Several(named),
        };
    }
    let ok: Vec<&Stick> = f.sticks.iter().filter(|s| s.refused.is_none()).collect();
    match ok.as_slice() {
        [] => Choice::None,
        [one] => Choice::One(one),
        _ => Choice::Several(ok),
    }
}

/// The list of SEVERAL said when `--stick` must choose (condition 5):
/// each stick's `stick_id` (or "no stick ID yet"), disk, size and serial.
pub fn listed(several: &[&Stick]) -> String {
    several
        .iter()
        .map(|s| {
            format!(
                "{} [{}]",
                s.disk.words(),
                s.stick_id.as_deref().unwrap_or("no stick ID yet")
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stick::fixture::{self, Fixture};

    fn found(fx: &mut Fixture, ask: &Ask, level: Level) -> Finding {
        find(fx, ask, level)
    }

    fn refused(f: &Finding) -> Vec<(&str, &'static str)> {
        f.sticks
            .iter()
            .map(|s| {
                (
                    s.disk.name.as_str(),
                    s.refused.as_ref().map_or("ok", |r| r.code),
                )
            })
            .collect()
    }

    #[test]
    fn one_usb_stick_passes() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let f = found(&mut fx, &Ask::default(), Level::Write);
        assert_eq!(refused(&f), [("sdc", "ok")]);
        let s = &f.sticks[0];
        assert_eq!(s.config_dev, "/dev/sdc3");
        assert_eq!(s.stick_id, None);
        assert!(s.disk.usb && !s.disk.removable);
        assert_eq!(s.disk.serial.as_deref(), Some("AA0001"));
        assert!(matches!(choose(&f, None), Choice::One(_)));
        // The system's own disk has no ISO 9660: never looked at further.
        assert_eq!(fx.markers_read(), ["/dev/sdc1"]);
    }

    #[test]
    fn removable_passes_fixed_needs_naming() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Removable);
        assert_eq!(
            refused(&found(&mut fx, &Ask::default(), Level::Write)),
            [("sdc", "ok")]
        );
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Fixed);
        let f = found(&mut fx, &Ask::default(), Level::Write);
        assert_eq!(refused(&f), [("sdc", "fixed_disk")]);
        assert!(
            f.sticks[0]
                .refused
                .as_ref()
                .unwrap()
                .why
                .contains("--allow-fixed-disk /dev/sdc")
        );
        assert!(matches!(choose(&f, None), Choice::None));
        let ask = Ask {
            stick: None,
            allow_fixed: Some("/dev/sdc".into()),
        };
        assert_eq!(
            refused(&found(&mut fx, &ask, Level::Write)),
            [("sdc", "ok")]
        );
        // Another disk named: still refused.
        let ask = Ask {
            stick: None,
            allow_fixed: Some("/dev/sdd".into()),
        };
        assert_eq!(
            refused(&found(&mut fx, &ask, Level::Write)),
            [("sdc", "fixed_disk")]
        );
    }

    #[test]
    fn a_loop_device_only_when_named() {
        let mut fx = Fixture::with_stick("loop7", fixture::StickKind::Loop);
        assert!(
            found(&mut fx, &Ask::default(), Level::Write)
                .sticks
                .is_empty()
        );
        let ask = Ask {
            stick: None,
            allow_fixed: Some("/dev/loop7".into()),
        };
        assert_eq!(
            refused(&found(&mut fx, &ask, Level::Write)),
            [("loop7", "ok")]
        );
    }

    #[test]
    fn in_use_refused() {
        for (how, said) in [
            (fixture::Busy::Mounted, "is mounted at /media/m/BACKOTTER"),
            // The desktop's automount after the namespace was made: only
            // in the system's mount table.
            (
                fixture::Busy::SystemMounted,
                "is mounted at /media/m/BACKOTTER",
            ),
            (fixture::Busy::Holder, "is held by dm-3"),
            (fixture::Busy::Swap, "is swap in use"),
            (fixture::Busy::Zfs, "part of a ZFS pool"),
        ] {
            let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
            fx.busy("sdc", how);
            let f = found(&mut fx, &Ask::default(), Level::Write);
            assert_eq!(refused(&f), [("sdc", "in_use")], "{how:?}");
            let why = &f.sticks[0].refused.as_ref().unwrap().why;
            assert!(why.contains(said), "{why}");
            // Repair needs it unused too.
            let f = found(&mut fx, &Ask::default(), Level::Repair);
            assert_eq!(refused(&f), [("sdc", "in_use")], "{how:?}");
        }
        // The tool's own mount (the run's target on the stick) is no use.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.busy("sdc", fixture::Busy::Own);
        assert_eq!(
            refused(&found(&mut fx, &Ask::default(), Level::Write)),
            [("sdc", "ok")]
        );
    }

    #[test]
    fn the_systems_mounts_only_when_another_namespace() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.busy("sdc", fixture::Busy::SystemMounted);
        // In the system's own namespace (no namespace made), its table is
        // the tool's: read once, and an own mount there would be the tool's.
        fx.tree
            .symlink("/proc/self/ns/mnt", "mnt:[4026531841]")
            .symlink("/proc/1/ns/mnt", "mnt:[4026531841]");
        assert_eq!(
            refused(&found(&mut fx, &Ask::default(), Level::Write)),
            [("sdc", "ok")]
        );
        fx.tree.symlink("/proc/self/ns/mnt", "mnt:[4026532999]");
        assert_eq!(
            refused(&found(&mut fx, &Ask::default(), Level::Write)),
            [("sdc", "in_use")]
        );
        // A mount under /run/bko-backup in the system's table is no own
        // mount of this tool's namespace.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let devno = fx.sys().read_trim("/sys/block/sdc/sdc3/dev").unwrap();
        fx.tree.file(
            "/proc/1/mountinfo",
            format!("70 1 {devno} / /run/bko-backup/stick rw - vfat /dev/sdc3 rw\n"),
        );
        assert_eq!(
            refused(&found(&mut fx, &Ask::default(), Level::Write)),
            [("sdc", "in_use")]
        );
    }

    #[test]
    fn found_again_or_changed() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let s = fx.the_stick();
        again(&mut fx, &s, Level::Write).unwrap();
        assert_eq!(fx.claims, ["/dev/sdc3"]);
        // Another disk with its name and device number.
        fx.set_serial("sdc", "ZZ9999");
        let e = again(&mut fx, &s, Level::Write).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "stick_changed"));
        assert!(e.text.contains("another disk"), "{}", e.text);
        // Another image's stick.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let s = fx.the_stick();
        fx.marker_text(
            "/dev/sdc1",
            &fixture::marker().replace(fixture::IMAGE_ID, fixture::BABBAGE),
        );
        assert_eq!(
            again(&mut fx, &s, Level::Write).unwrap_err().code,
            "stick_changed"
        );
        // Another stick of the same image (its own stick_id).
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let s = fx.the_stick();
        fx.set_stick_id("sdc", Some(fixture::STICK_B));
        assert_eq!(
            again(&mut fx, &s, Level::Write).unwrap_err().code,
            "stick_changed"
        );
        // ... which repair doesn't mind (fsck may have mended it).
        let r = fx.the_stick_at(Level::Repair);
        fx.set_stick_id("sdc", None);
        again(&mut fx, &r, Level::Repair).unwrap();
        // Repartitioned, gone, or mounted since.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let s = fx.the_stick();
        fx.resize_config_partition("sdc", 100);
        assert_eq!(
            again(&mut fx, &s, Level::Write).unwrap_err().code,
            "stick_changed"
        );
        fx.drop_config_partition("sdc");
        assert_eq!(
            again(&mut fx, &s, Level::Write).unwrap_err().code,
            "stick_changed"
        );
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let s = fx.the_stick();
        fx.busy("sdc", fixture::Busy::SystemMounted);
        assert_eq!(again(&mut fx, &s, Level::Write).unwrap_err().code, "in_use");
        // Claimed in a namespace no table shows: the exclusive open fails.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        let s = fx.the_stick();
        fx.busy("sdc", fixture::Busy::Claimed);
        let e = again(&mut fx, &s, Level::Write).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "in_use"));
        // A fixed disk named passes again as it passed.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Fixed);
        let ask = Ask {
            stick: None,
            allow_fixed: Some("/dev/sdc".into()),
        };
        let f = found(&mut fx, &ask, Level::Write);
        let Choice::One(s) = choose(&f, None) else {
            panic!("one");
        };
        let s = s.clone();
        again(&mut fx, &s, Level::Write).unwrap();
    }

    #[test]
    fn copied_repartitioned_reformatted() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.drop_config_partition("sdc");
        let f = found(&mut fx, &Ask::default(), Level::Write);
        assert_eq!(refused(&f), [("sdc", "file_copied")]);
        assert!(
            f.sticks[0]
                .refused
                .as_ref()
                .unwrap()
                .why
                .contains("write the image raw")
        );

        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.resize_config_partition("sdc", 16384);
        let f = found(&mut fx, &Ask::default(), Level::Write);
        assert_eq!(refused(&f), [("sdc", "repartitioned")]);
        assert_eq!(
            refused(&found(&mut fx, &Ask::default(), Level::Repair)),
            [("sdc", "repartitioned")]
        );

        for bad in [
            fixture::BadFat::Serial,
            fixture::BadFat::Label,
            fixture::BadFat::NoStickJson,
            fixture::BadFat::OtherImage,
            fixture::BadFat::NotFat,
        ] {
            let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
            fx.bad_fat("sdc", bad);
            let f = found(&mut fx, &Ask::default(), Level::Write);
            assert_eq!(refused(&f), [("sdc", "reformatted")], "{bad:?}");
            assert!(
                f.sticks[0]
                    .refused
                    .as_ref()
                    .unwrap()
                    .why
                    .contains("reformatted since writing"),
                "{bad:?}"
            );
            // Repair takes it: the number and size are the image's.
            assert_eq!(
                refused(&found(&mut fx, &Ask::default(), Level::Repair)),
                [("sdc", "ok")],
                "{bad:?}"
            );
        }
    }

    #[test]
    fn markers_of_other_platforms_and_broken_ones() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.marker_text(
            "/dev/sdc1",
            &fixture::marker().replace("\"linux\"", "\"freebsd\""),
        );
        let f = found(&mut fx, &Ask::default(), Level::Write);
        assert_eq!(refused(&f), [("sdc", "not_linux")]);

        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.marker_text("/dev/sdc1", "{\"format\": \"backotter-image\"}");
        let f = found(&mut fx, &Ask::default(), Level::Write);
        assert!(f.sticks.is_empty());
        assert!(
            f.unreadable[0].contains("config_partition"),
            "{:?}",
            f.unreadable
        );

        // An ISO 9660 stick without a marker (an installer): not a stick.
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.no_marker("/dev/sdc1");
        let f = found(&mut fx, &Ask::default(), Level::Write);
        assert!(f.sticks.is_empty() && f.unreadable.is_empty());
    }

    #[test]
    fn two_sticks_need_naming() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.add_stick("sdd", fixture::StickKind::Removable, Some(fixture::STICK_B));
        let f = found(&mut fx, &Ask::default(), Level::Write);
        assert_eq!(refused(&f), [("sdc", "ok"), ("sdd", "ok")]);
        let Choice::Several(s) = choose(&f, None) else {
            panic!("several");
        };
        let l = listed(&s);
        assert!(
            l.contains("/dev/sdc") && l.contains(fixture::STICK_B),
            "{l}"
        );
        assert!(l.contains("no stick ID yet"), "{l}");
        for want in [fixture::STICK_B, "sdd", "/dev/sdd", "BB0001"] {
            let Choice::One(one) = choose(&f, Some(want)) else {
                panic!("{want}");
            };
            assert_eq!(one.disk.name, "sdd");
        }
        assert!(matches!(choose(&f, Some("sdz")), Choice::Unnamed));
        // One of the two refused: the other is the one.
        fx.busy("sdd", fixture::Busy::Mounted);
        let f = found(&mut fx, &Ask::default(), Level::Write);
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
    fn the_stick_id_is_read() {
        let mut fx = Fixture::with_stick("sdc", fixture::StickKind::Usb);
        fx.add_stick("sdd", fixture::StickKind::Usb, Some(fixture::STICK_B));
        let f = found(&mut fx, &Ask::default(), Level::Write);
        assert_eq!(f.sticks[1].stick_id.as_deref(), Some(fixture::STICK_B));
        assert!(
            f.sticks[1]
                .words()
                .ends_with(&format!("stick {}", fixture::STICK_B))
        );
    }
}
