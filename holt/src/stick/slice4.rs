//! Slice 4 of the FreeBSD rescue stick, where backups of this PC go
//! (docs/design/freebsd-stick-backup.md, sections 2 and 3).  The image has
//! three slices; only this program adds the fourth, at a fixed 4 GiB, with a
//! UFS2 named `BKOBACKUP` without soft updates in it.
//!
//! The order is the caller's safety:
//!
//! 1. `BootStick::find`: the disk the mounted root is on, held to the
//!    image's marker, table, root label and config partition.  Any doubt, or
//!    a second `BackOtter` stick, is a refusal.
//! 2. `BootStick::look`: what is in slice 4's place (`State`), and what will
//!    be done about it (`Plan::says`, for the confirm screen).
//! 3. After the person's YES, `Plan::carry_out`: it looks again, and does it.
//!    It gives the mounted `Store`, or a `Repair` when `fsck_ffs -p` gives up
//!    or the file system's main superblock is damaged.
//! 4. After a YES of its own, `Repair::run`: `fsck_ffs -y`.  Its `Repaired`
//!    gives the `Store` only once the caller has checked the older backups
//!    (`Repaired::check`).
//!
//! `guarded` holds the stop signals back around 3, 4 and the backup, and
//! unmounts slice 4 whatever happened.
//!
//! 1 and 2 write nothing.  The only commands that write a disk are `Write`'s,
//! and `BootStick::write` alone runs them: it takes no device from its
//! caller, only the stick's own, and asks before each one whether the root is
//! still on that disk.  No other disk is ever opened but for reading.
//!
//! Sector 0 is never written through the disk's own device.  FreeBSD refuses
//! that while the stick is mounted, and with `kern.geom.debugflags=16` it
//! works but takes the mounted root away, and the running system with it
//! (seen in QEMU on 15.1).  So a table that isn't as it should be after
//! `gpart add` is put back with `gpart delete`, and checked.
//!
//! Nothing here is FreeBSD's by `cfg`: the tests run it on a made-up stick.

mod tasks;
#[cfg(test)]
mod tests;

use super::{Marker, SMALL_MAX, check_identity, not_ok, read_marker};
use crate::bytes::{ByteSource, FileSource, OffsetSource, le32, le64};
use crate::fatfs::Volume;
use crate::json::{Obj, Value};
use crate::load::jsonout;
use crate::other::freebsd::{bsdlabel_parts, geom_disks};
use crate::other::{Family, RawDisk};
use crate::parttable;
use crate::probe;
use crate::sys::Sys;

pub use tasks::{Failed, Free, Opened, Repair, Repaired, Store, guarded};

/// Where slice 4 starts, in sectors: 4 GiB, whatever the image's size, so
/// that a newer image written over the stick doesn't reach the backups.
pub const START: u64 = 4 << 21;
/// The stick's sector size; any other is refused.
pub const SECTOR: u64 = 512;
/// Slice 4 is a multiple of this many sectors (1 MiB), as `gpart -a 1m`'s.
const ALIGN: u64 = 2048;
/// The smallest slice 4 made, in sectors: 4 GiB.  A first backup needs 4 GiB
/// beside the PC's own used space.
pub const MIN_SECTORS: u64 = 4 << 21;
/// The volume label of slice 4's file system.
pub const NAME: &str = "BKOBACKUP";
/// The marker at its top, first of all files on it.
pub const MARK: &str = "backotter-backup.json";
pub const MARK_FORMAT: &str = "backotter-stick-backup";
/// Where it is mounted: under the stick's /mnt, which is in memory.
pub const AT: &str = "/mnt/bko-stick";
/// Its own folder on slice 3, as on Linux: one folder a run in it, with what
/// was there before.
const SAVED_DIR: &str = "backotter/stick-backup";
/// In it, while older backups are being taken over by a new image's stick:
/// the `stick_id` their marker is about to get.
const KEEP: &str = "keep-backups.json";
const KEEP_FORMAT: &str = "backotter-stick-keep";
pub const WIPE_FLAG: &str = "--wipe-old-backups";

const T_EFI: u8 = 0xef;
const T_FREEBSD: u8 = 0xa5;
const T_FAT16: u8 = 0x06;
/// Entry 4's place in sector 0.
const ENTRY4: std::ops::Range<usize> = 494..510;

/// Why nothing was done: nothing has been written.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub code: &'static str,
    pub why: String,
}

fn refuse<T>(code: &'static str, why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal {
        code,
        why: why.into(),
    })
}

/// The stick this system was started from.  Made by `find` alone, so a
/// device to write to can't be given to this module.
#[derive(Debug, Clone)]
pub struct BootStick {
    disk: RawDisk,
    /// The root's device without /dev/: `ufs/BACKOTTER-1a2b3c4d`.
    root: String,
    marker: Marker,
    /// Sector 0 as it was read.
    sector0: Vec<u8>,
    /// Slice 3's first sector and length.
    config: (u64, u64),
    /// Slice 3's backotter/stick.json, and its `stick_id`.
    stick_json: Value,
    stick_id: Option<String>,
    /// stick.json itself is good; false when only stick.json.new is.
    json_whole: bool,
    /// The `stick_id` older backups are being given (`KEEP`).
    keeping: Option<String>,
    /// Disks that couldn't be looked at for a second stick.
    notes: Vec<String>,
}

/// What is in slice 4's place.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    /// No slice 4, and nothing known where it would be.
    None,
    /// This stick's backups.
    Ours,
    /// A run stopped after it added the slice and before the marker was
    /// written: nothing is in it.
    Stopped,
    /// Backups made before a new image was written over the stick (or a run
    /// that was taking them over was stopped): they are kept.
    Older,
    /// `BackOtter` backups in a file system that is damaged at its start, so
    /// that it can't be opened as it is.
    Damaged(Damage),
    /// This stick's slice 4 has a `BKOBACKUP` that can't be opened or read,
    /// and why: `fsck_ffs -p` hasn't been asked yet.
    Unread(String),
    /// Something else, which `WIPE_FLAG` lets this overwrite.
    Foreign(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Damage {
    /// What is wrong, in words.
    pub what: String,
    /// The sector of a good copy of the superblock, for `fsck_ffs -b`; None
    /// when no repair is known.
    copy: Option<u64>,
}

impl State {
    pub fn name(&self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Ours => "ours",
            Self::Stopped => "stopped",
            Self::Older => "older",
            Self::Damaged(_) => "damaged",
            Self::Unread(_) => "unread",
            Self::Foreign(_) => "foreign",
        }
    }
}

/// What will be done, once the person has said YES.
#[derive(Debug, Clone)]
pub struct Plan {
    stick: BootStick,
    state: State,
    /// Whether sector 0 has the entry already.
    entry: bool,
    /// Slice 4's length in sectors.
    sectors: u64,
    /// Whether soft updates or a journal are on in the file system there.
    soft: bool,
    /// The free inodes of the file system there.
    inodes: Option<u64>,
    wipe: bool,
}

/// What a read of slice 4's place found.
enum Held {
    Nothing,
    Backups(Ufs),
    Damaged(Damage),
    Other(String),
}

/// What this needs of a UFS2 superblock.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ufs {
    /// The file system's length in bytes.
    size: u64,
    free_inodes: u64,
    soft_updates: bool,
    journal: bool,
    /// Every inode was prepared by newfs (`tasks::GROUP`): it prepares two
    /// blocks of them in each group.
    inodes_ready: bool,
}

/// The parts of struct fs used here, at their FreeBSD offsets.
fn ufs_of(src: &dyn ByteSource) -> Option<Ufs> {
    const FS_DOSOFTDEP: u32 = 0x02;
    const FS_SUJ: u32 = 0x08;
    const FS_GJOURNAL: u32 = 0x40;
    let b = src.read_exact_at(65536, 1536)?;
    let flags = le32(&b, 1312);
    Some(Ufs {
        free_inodes: le64(&b, 1024),
        size: le64(&b, 1080).checked_mul(u64::from(le32(&b, 52)))?,
        soft_updates: flags & FS_DOSOFTDEP != 0,
        journal: flags & (FS_SUJ | FS_GJOURNAL) != 0,
        // (An inode is 256 bytes.)
        inodes_ready: le32(&b, 184) <= le32(&b, 48) / 128,
    })
}

/// "ext4 labelled \"data\"".
fn content_words(c: &probe::Content) -> String {
    match c.label.as_deref().filter(|l| !l.is_empty()) {
        Some(l) => format!("{} labelled {l:?}", c.kind),
        None => c.kind.clone(),
    }
}

/// A copy of a `BKOBACKUP`'s superblock in SRC, slice 4's place, as (its
/// sector, whether that file system fits); None without one.
///
/// newfs puts a copy into each group, 96 KiB from the group's start (the
/// first one's is at sector 192, as newfs prints).  The groups are 128 MiB
/// (`tasks::GROUP`), or 625.2 MiB when newfs chose.  Seen on 15.1.
fn superblock_copy(src: &dyn ByteSource) -> Option<(u64, bool)> {
    const FIRST: u64 = 96 << 10;
    const UFS2_MAGIC: u32 = 0x1954_0119;
    let mut unfit = None;
    for group in [128 << 20, 655_589_376u64] {
        for at in (0..256).map(|n| FIRST + n * group) {
            if at + 1536 > src.size() {
                break;
            }
            let Some(b) = src.read_exact_at(at, 1536) else {
                continue;
            };
            let fsize = u64::from(le32(&b, 52));
            // Its own geometry must put it here: file data can be anything.
            let own = u64::from(le32(&b, 188)) * fsize;
            let first = u64::from(le32(&b, 8)) * fsize;
            let mine = le32(&b, 1372) == UFS2_MAGIC
                && crate::bytes::label(crate::bytes::sub(&b, 680, 32)).as_deref() == Some(NAME)
                && own != 0
                && at.checked_sub(first).is_some_and(|x| x % own == 0);
            if !mine {
                continue;
            }
            let fits = le64(&b, 1080)
                .checked_mul(fsize)
                .is_some_and(|n| n <= src.size());
            if fits {
                return Some((at / SECTOR, true));
            }
            unfit = unfit.or(Some((at / SECTOR, false)));
        }
    }
    unfit
}

/// Whether newfs was stopped here: it marks the superblock so before it
/// writes anything else, and the last thing it does is to take that away.
fn unfinished(src: &dyn ByteSource) -> bool {
    const FS_BAD_MAGIC: u32 = 0x1996_0408;
    src.read_exact_at(65536, 1536)
        .is_some_and(|b| le32(&b, 1372) == FS_BAD_MAGIC)
}

/// What SRC, slice 4's place, holds.
fn held(src: &dyn ByteSource) -> Held {
    let damaged = |what: String, copy| Held::Damaged(Damage { what, copy });
    let larger = |size: Option<u64>| {
        format!(
            "it is a larger stick's{}, and there is room for {}",
            size.map(|s| format!(" ({})", gib(s))).unwrap_or_default(),
            gib(src.size())
        )
    };
    let found = probe::probe_all(src);
    if found.is_empty() {
        // Never "nothing" while a copy says that backups were here.
        return match superblock_copy(src) {
            _ if unfinished(src) => Held::Nothing,
            None => Held::Nothing,
            Some((at, true)) => damaged(
                "its main superblock can't be read, and a copy of it can".into(),
                Some(at),
            ),
            Some((_, false)) => damaged(
                format!("its main superblock can't be read, and {}", larger(None)),
                None,
            ),
        };
    }
    let (ours, others): (Vec<_>, Vec<_>) = found.iter().partition(|c| {
        c.kind == "ufs" && c.version.as_deref() == Some("2") && c.label.as_deref() == Some(NAME)
    });
    let words = |c: &[&probe::Content]| {
        c.iter()
            .map(|c| content_words(c))
            .collect::<Vec<_>>()
            .join(" and ")
    };
    match ufs_of(src).filter(|_| !ours.is_empty()) {
        None => Held::Other(words(&found.iter().collect::<Vec<_>>())),
        Some(_) if !others.is_empty() => {
            damaged(format!("{} is there as well", words(&others)), None)
        }
        Some(u) if u.size > src.size() => damaged(larger(Some(u.size)), None),
        Some(u) => Held::Backups(u),
    }
}

fn gib(bytes: u64) -> String {
    // Rounded down: a promise of room is kept.
    let tenths = (u128::from(bytes) * 10) >> 30;
    format!("{}.{} GiB", tenths / 10, tenths % 10)
}

/// The most sectors slice 4 can have on a disk of TOTAL: to its end, or to
/// 2 TiB, where the MBR's 32-bit sector numbers end.
fn room(total: u64) -> u64 {
    total.min(u64::from(u32::MAX)).saturating_sub(START) / ALIGN * ALIGN
}

/// The `mount -p` lines of now.
fn mounts(sys: &Sys) -> Option<Vec<crate::mounts::FstabEntry>> {
    Some(crate::mounts::parse_fstab(&sys.ask("mount", &["-p"])?))
}

fn conftxt(sys: &Sys) -> Option<String> {
    sys.ask("sysctl", &["-n", "kern.geom.conftxt"])
}

/// The whole disks the GEOM provider NAME stands on.
fn disks_under(conftxt: &str, name: &str) -> Vec<String> {
    geom_disks(conftxt)
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, d)| d)
        .unwrap_or_default()
}

/// The kernel's slice NAME on DISK, as (first sector, sectors).
fn kernel_slice(conftxt: &str, disk: &str, name: &str) -> Option<(u64, u64)> {
    let mut on = false;
    for l in conftxt.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w[..] {
            ["0", class, n, ..] => on = class == "DISK" && n == disk,
            ["1", "PART", n, size, ..] if on && n == name => {
                let off = w
                    .iter()
                    .position(|x| *x == "o")
                    .and_then(|i| w.get(i + 1))?;
                let n = |s: &str| s.parse::<u64>().ok().map(|b| b / SECTOR);
                return Some((n(off)?, n(size)?));
            }
            _ => {}
        }
    }
    None
}

/// Slices 1 to 3 as the image has them, before 4 GiB; slice 4 as its raw 16
/// bytes.  Else why it isn't the image's table.
fn check_table(sector0: &[u8], m: &Marker) -> Result<(u64, u64), String> {
    let t = parttable::parse_mbr(sector0).ok_or("it has no partition table")?;
    if let Some(p) = t.problems.first() {
        return Err(p.clone());
    }
    let mut end = 1;
    for (n, ptype, what) in [
        (1, T_EFI, "an EFI partition"),
        (2, T_FREEBSD, "the FreeBSD root"),
        (3, T_FAT16, "the BACKOTTER partition"),
    ] {
        let p = t
            .parts
            .iter()
            .find(|p| p.number == n)
            .ok_or_else(|| format!("it has no partition {n} ({what})"))?;
        if p.ptype != ptype {
            return Err(format!(
                "partition {n} has type 0x{:02x}, and the image makes it 0x{ptype:02x} ({what})",
                p.ptype
            ));
        }
        if (p.boot_flag == 0x80) != (n == 2) {
            return Err(format!(
                "partition {n}'s active flag isn't as the image makes it"
            ));
        }
        if p.start < end || p.start + p.sectors > START {
            return Err(format!("partition {n} isn't where the image puts it"));
        }
        end = p.start + p.sectors;
    }
    let c = t
        .parts
        .iter()
        .find(|p| p.number == 3)
        .ok_or("no partition 3")?;
    if m.number != 3 || c.sectors != m.sectors {
        return Err(format!(
            "partition 3 is {} sectors, and the image makes partition {} of {}",
            c.sectors, m.number, m.sectors
        ));
    }
    Ok((c.start, c.sectors))
}

/// Entry 4 of SECTOR0: None when all its 16 bytes are 0.
fn entry4(sector0: &[u8]) -> Option<(u8, u8, u64, u64)> {
    let e = &sector0[ENTRY4];
    (!crate::bytes::is_zero(e)).then(|| (e[0], e[4], u64::from(le32(e, 8)), u64::from(le32(e, 12))))
}

/// Whether the disk D holds a `BackOtter` stick's image: a partition that is
/// the FAT file system the images call LABEL, or a root named as theirs.
fn is_a_stick(src: &dyn ByteSource, d: &RawDisk, label: &str) -> bool {
    let Some(t) = parttable::read_table(src, d.sector) else {
        return false;
    };
    t.extents().into_iter().any(|(_, start, sectors)| {
        let part = OffsetSource {
            inner: src,
            start: start.saturating_mul(d.sector),
            len: sectors.saturating_mul(d.sector),
        };
        let fat = part
            .read_exact_at(0, 512)
            .and_then(|b| crate::fatfs::boot_ids(&b).1)
            .is_some_and(|l| l.trim_end().eq_ignore_ascii_case(label));
        fat || bsdlabel_parts(&part).into_iter().any(|(_, at, len)| {
            let a = OffsetSource {
                inner: &part,
                start: at,
                len,
            };
            root_label(&a).is_some_and(|l| l.starts_with("BACKOTTER-"))
        })
    })
}

fn root_label(src: &dyn ByteSource) -> Option<String> {
    probe::probe_all(src)
        .into_iter()
        .find(|c| c.kind == "ufs")
        .and_then(|c| c.label)
}

/// A file of the config partition VOL, if it is there.
fn config_file(vol: &Volume<'_>, path: &str) -> Result<Option<Vec<u8>>, String> {
    match vol.find(path)? {
        Some(e) if !e.dir => vol.read_file(&e, SMALL_MAX).map(Some),
        _ => Ok(None),
    }
}

fn json_of(bytes: &[u8]) -> Option<Value> {
    crate::json::parse(std::str::from_utf8(bytes).ok()?).ok()
}

impl BootStick {
    /// The stick this system was started from.
    ///
    /// # Errors
    ///
    /// The refusal, when it isn't one `BackOtter` image's stick beyond doubt,
    /// or a second `BackOtter` stick is plugged in.
    pub fn find(sys: &Sys) -> Result<Self, Refusal> {
        const FAM: Option<Family> = Some(Family::FreeBsd);
        if !sys.privileged {
            return refuse(
                "not_root",
                "the stick is read off its device: run this as root",
            );
        }
        let marker = read_marker(sys, FAM).or_else(|n| refuse("no_stick", n.why))?;
        if marker.platform.as_deref() != Some("freebsd") {
            return refuse("no_stick", "the image's marker isn't a FreeBSD image's");
        }
        let root = mounts(sys)
            .unwrap_or_default()
            .into_iter()
            .find(|m| m.file == "/")
            .filter(|m| m.vfstype == "ufs" && m.options.split(',').any(|o| o == "ro"))
            .and_then(|m| m.spec.strip_prefix("/dev/").map(str::to_string));
        let Some(root) = root else {
            return refuse(
                "no_stick",
                "/ isn't the rescue stick's read-only file system",
            );
        };
        let geom = conftxt(sys).unwrap_or_default();
        let on = disks_under(&geom, &root);
        let [name] = &on[..] else {
            return refuse(
                "no_stick",
                format!(
                    "can't tell which one disk / ({root}) is on: {}",
                    or_none(&on)
                ),
            );
        };
        let disks = crate::other::freebsd::disks(sys);
        let Some(disk) = disks.iter().find(|d| d.name == *name).cloned() else {
            return refuse(
                "no_stick",
                format!("/ is on {name}, which isn't in kern.disks"),
            );
        };
        if disk.sector != SECTOR {
            return refuse(
                "table",
                format!(
                    "{name} has sectors of {} bytes: only sticks with 512 can be used",
                    disk.sector
                ),
            );
        }
        let src = open(sys, &disk)?;
        let sector0 =
            read_sector0(&src).or_else(|why| refuse("unreadable", format!("{name}: {why}")))?;
        let config = check_table(&sector0, &marker).or_else(|why| {
            refuse("table", format!("the partition table of {name}, the stick, isn't as the image made it: {why}.  Nothing was written"))
        })?;
        check_root(&src, &sector0, &marker, &disk, &root)?;
        let mut s = Self {
            disk,
            root,
            marker,
            sector0,
            config,
            stick_json: Value::Null,
            stick_id: None,
            json_whole: false,
            keeping: None,
            notes: Vec::new(),
        };
        s.read_config(&src)?;
        s.other_sticks(sys, &disks)?;
        Ok(s)
    }

    /// stick.json and `KEEP`, off slice 3.
    fn read_config(&mut self, src: &dyn ByteSource) -> Result<(), Refusal> {
        let part = OffsetSource {
            inner: src,
            start: self.config.0 * SECTOR,
            len: self.config.1 * SECTOR,
        };
        let read = || -> Result<(Value, bool, Option<Value>), super::NotOk> {
            let damaged = |e: String| not_ok("damaged", e);
            let vol = Volume::open(&part).map_err(damaged)?;
            check_identity(&vol, &self.marker).map_err(damaged)?;
            // (.new alone: a run stopped between FAT's two halves of a
            // rename.)
            let good = |b: Vec<u8>| {
                json_of(&b).filter(|v| {
                    v.get_str("format") == Some("backotter-stick")
                        && v.get_str("image_id") == Some(&self.marker.image_id)
                })
            };
            let mut json = config_file(&vol, "backotter/stick.json")
                .map_err(damaged)?
                .and_then(good);
            let whole = json.is_some();
            if !whole {
                json = config_file(&vol, "backotter/stick.json.new")
                    .map_err(damaged)?
                    .and_then(good);
            }
            let json =
                json.ok_or_else(|| damaged("backotter/stick.json isn't this image's".into()))?;
            let keep = config_file(&vol, &format!("{SAVED_DIR}/{KEEP}"))
                .map_err(damaged)?
                .and_then(|b| json_of(&b))
                .filter(|v| v.get_str("format") == Some(KEEP_FORMAT));
            Ok((json, whole, keep))
        };
        let (json, whole, keep) = read().or_else(|n| {
            refuse(
                "config",
                format!("the stick's BACKOTTER partition can't be used: {}", n.why),
            )
        })?;
        self.stick_id = json
            .get_str("stick_id")
            .filter(|i| super::is_uuid(i))
            .map(str::to_string);
        self.keeping = keep.and_then(|v| v.get_str("stick_id").map(str::to_string));
        self.stick_json = json;
        self.json_whole = whole;
        Ok(())
    }

    /// Refuses a second `BackOtter` stick among DISKS.
    fn other_sticks(&mut self, sys: &Sys, disks: &[RawDisk]) -> Result<(), Refusal> {
        for d in disks.iter().filter(|d| d.name != self.disk.name) {
            let Some(src) = crate::other::open(sys, d) else {
                self.notes.push(format!(
                    "{} can't be opened, so whether it is a second BackOtter stick isn't known",
                    d.name
                ));
                continue;
            };
            if is_a_stick(&src, d, &self.marker.label) {
                return refuse(
                    "two_sticks",
                    format!(
                        "two BackOtter sticks are plugged in: this system runs from {}, and {} is another.  Take the other one out and start again.  Nothing was written",
                        disk_words(&self.disk),
                        disk_words(d)
                    ),
                );
            }
            if let Some(e) = src.read_error() {
                self.notes.push(format!(
                    "{} {e}, so whether it is a second BackOtter stick isn't known",
                    d.name
                ));
            }
        }
        Ok(())
    }

    /// The stick's name now: da0.
    pub fn node(&self) -> &str {
        &self.disk.name
    }

    pub fn stick_id(&self) -> Option<&str> {
        self.stick_id.as_deref()
    }

    /// Slice N's name: da0s4.
    fn slice(&self, n: u32) -> String {
        format!("{}s{n}", self.disk.name)
    }

    /// Slice 4's place on the disk SRC, SECTORS long.
    fn place(src: &dyn ByteSource, sectors: u64) -> OffsetSource<'_> {
        OffsetSource {
            inner: src,
            start: START * SECTOR,
            len: sectors * SECTOR,
        }
    }

    /// What is in slice 4's place, and what will be done about it.  WIPE:
    /// `WIPE_FLAG` was given.  Writes nothing; slice 4 may be mounted
    /// read-only for a moment.
    ///
    /// # Errors
    ///
    /// The refusal, when slice 4 isn't provably ours to write.
    pub fn look(self, sys: &Sys, wipe: bool) -> Result<Plan, Refusal> {
        let (total, s4) = (self.disk.size / SECTOR, self.slice(4));
        let src = open(sys, &self.disk)?;
        let entry = entry4(&self.sector0);
        let geom = conftxt(sys).unwrap_or_default();
        self.not_mounted(sys, &geom)?;
        let seen = kernel_slice(&geom, &self.disk.name, &s4);
        let sectors = match entry {
            None => room(total),
            Some((flag, T_FREEBSD, START, n)) if flag == 0 && n >= ALIGN && START + n <= total => n,
            Some((_, t, start, n)) => {
                return refuse(
                    "foreign",
                    format!(
                        "the stick's partition 4 (type 0x{t:02x}, from sector {start}, {n} sectors) isn't one BackOtter made: this leaves it alone.  Nothing was written"
                    ),
                );
            }
        };
        if seen != entry.map(|e| (e.2, e.3)) {
            return refuse(
                "table",
                format!(
                    "FreeBSD's own list of the stick's partitions isn't what the stick has for {s4}: reboot from the stick and try again"
                ),
            );
        }
        if entry.is_none() && sectors < MIN_SECTORS {
            return refuse(
                "too_small",
                format!(
                    "this stick is too small for backups: it is {}, the first 4 GiB are the rescue system's, and partition 4 needs at least {}.  Use a 16 GB stick or larger.  Nothing was written",
                    gib(self.disk.size),
                    gib(MIN_SECTORS * SECTOR)
                ),
            );
        }
        let place = Self::place(&src, sectors);
        let (mut soft, mut inodes) = (false, None);
        let what = match (held(&place), entry.is_some()) {
            (Held::Nothing, false) => linux_backups(&src).map_or(State::None, State::Foreign),
            (Held::Nothing, true) => State::Stopped,
            (Held::Other(w), _) => State::Foreign(w),
            (Held::Damaged(d), _) => State::Damaged(d),
            (Held::Backups(u), has) => {
                soft = u.soft_updates || u.journal;
                inodes = Some(u.free_inodes);
                match has.then(|| self.whose(sys)) {
                    None => State::Older,
                    Some(Err(r)) if r.code == "unreadable" => State::Unread(r.why),
                    Some(Err(r)) => {
                        return refuse(r.code, format!("{}.  Nothing was written", r.why));
                    }
                    Some(Ok(s)) => s,
                }
            }
        };
        if let Some(e) = src.read_error() {
            return refuse("unreadable", format!("the stick {e}: it may be failing"));
        }
        if let (State::Foreign(w), false) = (&what, wipe) {
            return refuse(
                "foreign",
                format!(
                    "the stick holds something else where partition 4 goes: {w}.  This won't write over it.  To lose it for good, run this again with {WIPE_FLAG}.  Nothing was written"
                ),
            );
        }
        if let (State::Damaged(Damage { what, copy: None }), false) = (&what, wipe) {
            return refuse(
                "damaged",
                format!(
                    "the stick has BackOtter backups where partition 4 goes, and this can't use them: {what}.  It leaves them alone.  To lose them for good, run this again with {WIPE_FLAG}.  Nothing was written"
                ),
            );
        }
        Ok(Plan {
            stick: self,
            inodes,
            state: what,
            entry: entry.is_some(),
            sectors,
            soft,
            wipe,
        })
    }

    /// Refuses while slice 3 or 4 is mounted.
    fn not_mounted(&self, sys: &Sys, geom: &str) -> Result<(), Refusal> {
        let Some(all) = mounts(sys) else {
            return refuse("mounted", "`mount -p` gives no answer");
        };
        for n in [3, 4] {
            let s = self.slice(n);
            let named = |spec: &str| {
                spec.strip_prefix("/dev/").is_some_and(|p| {
                    p == s
                        || matches!(
                            (n, p.split_once('/')),
                            (3, Some(("msdosfs", _))) | (4, Some(("ufs", NAME)))
                        ) && disks_under(geom, p).contains(&self.disk.name)
                })
            };
            if let Some(m) = all.iter().find(|m| named(&m.spec)) {
                return refuse(
                    "mounted",
                    format!(
                        "the stick's partition {n} is mounted at {f}: run `umount {f}` first",
                        f = m.file
                    ),
                );
            }
        }
        Ok(())
    }

    /// Whose the file system on slice 4 is, by its marker.
    fn whose(&self, sys: &Sys) -> Result<State, Refusal> {
        let (names, mark) = self.names_and_mark(sys)?;
        let mine = self.stick_id.as_deref();
        self.owner(
            &names,
            mark,
            mine.is_some() && self.keeping.as_deref() == mine,
        )
    }

    fn names_and_mark(&self, sys: &Sys) -> Result<(Vec<String>, Option<String>), Refusal> {
        self.look_inside(sys, |top| Ok((tasks::names(top)?, tasks::marker_of(top)?)))
    }

    /// The same, of what is at its top.  `TAKES_OVER`: backups with any
    /// stick's marker are this one's now, because a new image was written
    /// over them.
    fn owner(
        &self,
        names: &[String],
        mark: Option<String>,
        takes_over: bool,
    ) -> Result<State, Refusal> {
        let mine = self.stick_id.as_deref();
        match mark {
            None if names.is_empty() => Ok(State::Stopped),
            None => refuse(
                "foreign",
                format!(
                    "the stick's {NAME} has files but no /{MARK}: it isn't provably BackOtter's, so this leaves it alone"
                ),
            ),
            Some(id) if mine == Some(id.as_str()) => Ok(State::Ours),
            Some(_) if takes_over => Ok(State::Older),
            Some(id) => refuse(
                "other_stick",
                format!(
                    "the stick's partition 4 belongs to stick {id}, and this one is {}: was its BACKOTTER partition rewritten?  This leaves it alone",
                    mine.unwrap_or("not numbered yet")
                ),
            ),
        }
    }

    /// F on slice 4's top folder, mounted read-only for it.
    fn look_inside<R>(
        &self,
        sys: &Sys,
        f: impl FnOnce(&std::path::Path) -> Result<R, String>,
    ) -> Result<R, Refusal> {
        let dev = format!("/dev/{}", self.slice(4));
        let words = crate::sys::RoMountWords {
            cant_make: format!("{AT} can't be made"),
            mount_failed: format!("{dev} can't be mounted read-only"),
            still_mounted: format!("{dev} is still mounted at {AT}: run `umount {AT}`"),
        };
        let before = sys.warnings().len();
        let r = sys.with_ro_mount("ufs", "ro,noatime", &dev, AT, &words, |at| f(&sys.p(at)));
        let said = sys.warnings().get(before..).unwrap_or_default().join("; ");
        match r {
            Some(Ok(v)) if said.is_empty() => Ok(v),
            Some(Err(e)) => refuse("unreadable", format!("the stick's {NAME}: {e}")),
            _ => refuse("unreadable", format!("the stick's {NAME}: {said}")),
        }
    }
}

/// The backups of a Linux `BackOtter` stick this FreeBSD image was written
/// over: the backup GPT at the stick's end still names them.
fn linux_backups(src: &dyn ByteSource) -> Option<String> {
    let gpt = parttable::read_gpt(src, SECTOR)?;
    let p = gpt.parts.iter().find(|p| p.name == NAME)?;
    let part = OffsetSource {
        inner: src,
        start: p.first_lba.checked_mul(SECTOR)?,
        len: p.last_lba.checked_sub(p.first_lba)?.checked_mul(SECTOR)?,
    };
    let c = probe::probe_all(&part).into_iter().next()?;
    Some(format!(
        "a Linux BackOtter stick's backups ({}, {})",
        content_words(&c),
        gib(part.len)
    ))
}

/// Refuses unless / is partition a of slice 2, the image's root by its name.
fn check_root(
    src: &dyn ByteSource,
    sector0: &[u8],
    m: &Marker,
    d: &RawDisk,
    root: &str,
) -> Result<(), Refusal> {
    let want = format!("BACKOTTER-{}", m.image_id.get(..8).unwrap_or("?"));
    let slice = parttable::parse_mbr(sector0)
        .and_then(|t| t.parts.into_iter().find(|p| p.number == 2))
        .map(|p| OffsetSource {
            inner: src,
            start: p.start * SECTOR,
            len: p.sectors * SECTOR,
        });
    let label = slice.as_ref().and_then(|s| {
        let (_, start, len) = bsdlabel_parts(s).into_iter().find(|p| p.0 == 'a')?;
        root_label(&OffsetSource {
            inner: s,
            start,
            len,
        })
    });
    let named = root == format!("ufs/{want}") || root == format!("{}s2a", d.name);
    if label.as_deref() == Some(want.as_str()) && named {
        return Ok(());
    }
    refuse(
        "no_stick",
        format!(
            "/ is {root}, and the root on {} is {}: this image's is {want}",
            d.name,
            label.as_deref().unwrap_or("not readable")
        ),
    )
}

fn or_none(names: &[String]) -> String {
    if names.is_empty() {
        "none found".into()
    } else {
        names.join(", ")
    }
}

/// "da0 (`SanDisk` Ultra, 57.3 GiB)".
fn disk_words(d: &RawDisk) -> String {
    let model = d
        .model
        .as_deref()
        .map(|m| format!("{}, ", m.split_whitespace().collect::<Vec<_>>().join(" ")));
    format!("{} ({}{})", d.name, model.unwrap_or_default(), gib(d.size))
}

fn open(sys: &Sys, d: &RawDisk) -> Result<FileSource, Refusal> {
    crate::other::open(sys, d).map_or_else(
        || {
            refuse(
                "unreadable",
                format!("{} can't be opened for reading", d.path),
            )
        },
        Ok,
    )
}

fn read_sector0(src: &dyn ByteSource) -> Result<Vec<u8>, String> {
    src.read_exact_at(0, 512)
        .ok_or_else(|| "its first sector can't be read".into())
}

impl Plan {
    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn stick(&self) -> &BootStick {
        &self.stick
    }

    /// Slice 4's length in bytes, once this is carried out.
    pub fn slice_bytes(&self) -> u64 {
        self.sectors * SECTOR
    }

    /// Whether what is in slice 4's place will be lost: `WIPE_FLAG` was given,
    /// and it is something that flag is for.
    fn wipes(&self) -> bool {
        self.wipe && matches!(self.state, State::Foreign(_) | State::Damaged(_))
    }

    /// How many more files slice 4 has room for, whatever their size: a
    /// backup must not start without enough.  None while that can't be read.
    pub fn free_inodes(&self) -> Option<u64> {
        match self.state {
            State::Ours | State::Older => self.inodes,
            State::None | State::Stopped => Some(tasks::new_inodes(self.slice_bytes())),
            _ if self.wipes() => Some(tasks::new_inodes(self.slice_bytes())),
            _ => None,
        }
    }

    /// What will happen to the stick, a line each, for the confirm screen.
    pub fn says(&self) -> Vec<String> {
        let s = &self.stick;
        let mut out = vec![format!("The stick: {}.", disk_words(&s.disk))];
        let size = gib(self.slice_bytes());
        let make = format!(
            "Partition 4 will be added to the stick for the backups ({size}).  Partitions 1 to 3 stay as they are."
        );
        let lost = |w: &str| {
            let w = format!(
                "WARNING ({WIPE_FLAG}): the stick holds {w} where partition 4 goes.  It will be LOST."
            );
            let then = if self.entry {
                format!("Partition 4 ({size}) will be formatted for the backups.")
            } else {
                make.clone()
            };
            [w, then]
        };
        let back = "Partition 4 is put back into the stick's table first.";
        match &self.state {
            State::None => out.push(make),
            State::Foreign(w) => out.extend(lost(w)),
            State::Damaged(d) if self.wipe => {
                out.extend(lost(&format!("BackOtter backups, damaged ({}),", d.what)));
            }
            State::Damaged(d) => {
                out.push(format!("This stick has BackOtter backups, but their file system is damaged: {}.  A repair will be offered, and this asks again before it.", d.what));
                if !self.entry {
                    out.push(back.into());
                }
            }
            State::Unread(w) => out.push(format!("Partition 4 ({size}) can't be read as it is ({w}).  It will be checked, and if the quick check can't put it right, a repair will be offered.")),
            State::Stopped => out.push(format!("Partition 4 ({size}) was left unfinished by a run that was stopped.  It holds nothing; it will be formatted.")),
            State::Older => out.push(format!("This stick has older backups.  They will be kept (partition 4, {size}).")),
            State::Ours => out.push(format!("Partition 4 ({size}) is this stick's.  The backups on it are kept.")),
        }
        if self.soft && matches!(self.state, State::Ours | State::Older | State::Unread(_)) {
            out.push("Its soft updates will be turned off: with them a power cut can lose files that were already saved.".into());
        }
        if self.wipe && !self.wipes() {
            out.push(format!(
                "{WIPE_FLAG}: there is nothing to wipe.  It isn't for BackOtter's own backups, unless their file system is damaged at its start."
            ));
        }
        if s.stick_id.is_none() {
            out.push(
                "The stick gets a number of its own (stick_id), kept on its BACKOTTER partition."
                    .into(),
            );
        }
        if !self.entry {
            out.push(format!("The partition table as it is now is saved on the BACKOTTER partition ({SAVED_DIR}/)."));
        }
        out.extend(s.notes.iter().map(|n| format!("Note: {n}.")));
        out
    }

    /// The same for a program.
    pub fn document(&self) -> Obj {
        let d = &self.stick.disk;
        jsonout::header("bko-holt-stick-slice")
            .set("state", self.state.name())
            .set(
                "stick",
                Obj::new()
                    .set("node", d.name.as_str())
                    .set("model", d.model.clone())
                    .set("serial", d.serial.clone())
                    .set("size_bytes", d.size)
                    .set("stick_id", self.stick.stick_id.clone())
                    .set("image_id", self.stick.marker.image_id.as_str())
                    .build(),
            )
            .set(
                "slice",
                Obj::new()
                    .set("dev", format!("/dev/{}", self.stick.slice(4)))
                    .set("there", self.entry)
                    .set("start_sector", START)
                    .set("size_bytes", self.slice_bytes())
                    .set("free_inodes", self.free_inodes())
                    .build(),
            )
            .set("says", self.says())
    }
}

/// `bko-holt stick-slice look|open|close`: not in the usage.  The backup
/// command calls this module itself; this is for its tests and for a person
/// repairing a stick.
pub fn main(args: &[String]) -> u8 {
    const USAGE: &str = "Usage: bko-holt stick-slice look [--wipe-old-backups] [--json]
       bko-holt stick-slice open --yes [--repair] [--wipe-old-backups] [--json]
       bko-holt stick-slice close

FreeBSD's rescue stick: look says what is in partition 4's place on the stick
this system was started from and what open would do, and writes nothing; open
does it and leaves partition 4 mounted at /mnt/bko-stick; close unmounts it.
--repair also runs the deeper repair of partition 4 (fsck_ffs -y), if the
quick one isn't enough, and then reads every file on it.
";
    let (mut json, mut yes, mut wipe, mut repair) = (false, false, false, false);
    let verb = args.first().map(String::as_str);
    for a in args.iter().skip(1) {
        match a.as_str() {
            "--json" => json = true,
            "--yes" if verb == Some("open") => yes = true,
            "--repair" if verb == Some("open") => repair = true,
            WIPE_FLAG => wipe = true,
            _ => {
                eprint!("bko-holt stick-slice: unknown argument {a:?}\n\n{USAGE}");
                return 2;
            }
        }
    }
    if !matches!(verb, Some("look" | "open" | "close")) || (verb == Some("open") && !yes) {
        eprint!("{USAGE}");
        return 2;
    }
    let say = |doc: Obj, lines: &[String]| {
        if json {
            jsonout::write_stdout(&jsonout::line(&doc.build()));
        } else {
            for l in lines {
                println!("{l}");
            }
        }
    };
    let fail = |code: &str, why: &str| -> u8 {
        if json {
            let doc = jsonout::header("bko-holt-stick-slice")
                .set("error", code)
                .set("why", why);
            jsonout::write_stdout(&jsonout::line(&doc.build()));
        }
        eprintln!("bko-holt stick-slice: {why}");
        1
    };
    if Family::current() != Some(Family::FreeBsd) {
        return fail("not_freebsd", "this is for the FreeBSD rescue stick only");
    }
    let sys = Sys::host();
    if verb == Some("close") {
        return match tasks::umount(&sys, AT) {
            Ok(()) => 0,
            Err(e) => fail("mounted", &e),
        };
    }
    let plan = match BootStick::find(&sys).and_then(|s| s.look(&sys, wipe)) {
        Ok(p) => p,
        Err(r) => return fail(r.code, &r.why),
    };
    if verb == Some("look") {
        say(plan.document(), &plan.says());
        return 0;
    }
    if !json {
        plan.says().iter().for_each(|l| println!("{l}"));
    }
    let mut doc = plan.document();
    match open_for_main(&sys, plan, repair, &mut doc) {
        Ok(st) => {
            say(
                doc.set("mounted_at", AT).set("stick_id", st.stick_id()),
                &[format!("Mounted at {AT}.")],
            );
            0
        }
        Err((code, why)) => fail(code, &why),
    }
}

/// `open`: slice 4 stays mounted when this gives a store.
fn open_for_main(
    sys: &Sys,
    plan: Plan,
    repair: bool,
    doc: &mut Obj,
) -> Result<Store, (&'static str, String)> {
    let failed = |e: Failed| ("failed", e.why);
    let all = |lines: Vec<String>| {
        for l in lines {
            eprintln!("{l}");
        }
    };
    let mut out = |l: &str| eprintln!("{l}");
    let _held = sys.hold_signals();
    let st = match plan.carry_out(sys, &mut out).map_err(failed)? {
        Opened::Ready(st) => st,
        Opened::NeedsRepair(r) => {
            all(r.says());
            if !repair {
                return Err(("needs_repair", r.declined()));
            }
            let done = r.run(sys, &mut out).map_err(failed)?;
            all(done.says());
            doc.put("repaired", true);
            doc.put("lost_found", done.lost_found());
            let (st, bad) = done
                .check(sys, |top| Ok(tasks::unreadable(top)))
                .map_err(failed)?;
            all(bad.iter().map(|b| format!("can't be read: {b}")).collect());
            doc.put("unreadable", bad);
            st
        }
    };
    if let Some(sig) = sys.stopped() {
        st.close(sys).map_err(failed)?;
        let name = crate::sys::signal_name(sig);
        return Err(("failed", format!("stopped by {name}")));
    }
    Ok(st)
}
