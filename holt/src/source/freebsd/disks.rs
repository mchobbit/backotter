//! The PC's disks as the rescue stick sees them: which of them are the PC's
//! own, and what each partition holds.  Reading only; everything that the
//! opener doesn't take is refused here, by name, before anything is opened.

use super::super::open::{R, Refusal, refuse, refuse_dev};
use crate::bytes::{ByteSource, OffsetSource, le32};
use crate::other::freebsd::{FREEBSD_BOOT, bsdlabel_parts};
use crate::other::{Found, RawDisk};
use crate::parttable::{self, Table};
use crate::probe::Content;

/// Where a disk is, from `diskinfo -v`'s attachment and description.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Place {
    /// In the PC: `SATA`, `NVMe`, `SAS`, a virtual machine's, soldered `eMMC`.
    Internal,
    Usb,
    Sd,
    /// An `eMMC` chip's small extra areas (boot code of the firmware's).
    EmmcArea,
}

impl Place {
    /// Why a disk there isn't the PC's own.
    pub(super) fn why(self) -> &'static str {
        match self {
            Self::Internal => "",
            Self::Usb => "a USB disk",
            Self::Sd => "a memory card",
            Self::EmmcArea => "a small extra area of a built-in memory chip",
        }
    }
}

/// Where disk NAME is.  What isn't known to be USB or a card counts as the
/// PC's own: a disk that then holds something else is refused by name, never
/// left out in silence.
pub(super) fn place(name: &str, attachment: Option<&str>, descr: Option<&str>) -> Place {
    if attachment.is_some_and(|a| a.starts_with("umass")) {
        return Place::Usb;
    }
    if let Some(rest) = name.strip_prefix("mmcsd") {
        let unit = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        if !unit.is_empty() {
            return Place::EmmcArea;
        }
        // mmcsd(4) names the card first: "MMCHC ..." is a chip, "SDHC ...",
        // "SDXC ..." a card.
        if !descr.is_some_and(|d| d.starts_with("MMC")) {
            return Place::Sd;
        }
    }
    Place::Internal
}

/// What a partition (or a whole disk without a partition table) holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Holds {
    /// Boot code or swap: nothing for a backup of files.
    Nothing,
    /// An EFI partition: the dump keeps one that isn't mounted as an image.
    Esp,
    Ufs,
    /// A ZFS pool's device.
    Zfs,
    /// A file system or a member of something, by its name.
    Other(String),
    /// Data that isn't of a kind bko-holt knows.
    Unknown,
    /// Only zeros at its start.
    Empty,
}

const FREEBSD_UFS: &str = "516e7cb6-6ecf-11d6-8ff8-00022d09712b";
const FREEBSD_SWAP: &str = "516e7cb5-6ecf-11d6-8ff8-00022d09712b";
/// A partition with a BSD label inside ("freebsd" in gpart's words).
const FREEBSD_DATA: &str = "516e7cb4-6ecf-11d6-8ff8-00022d09712b";
const MS_RESERVED: &str = "e3c9e316-0b5c-4db8-817d-f92df00215ae";
const LINUX_KINDS: &[&str] = &[
    "ext2",
    "ext3",
    "ext4",
    "ext4dev",
    "jbd",
    "xfs",
    "xfs_external_log",
    "btrfs",
    "f2fs",
    "jfs",
    "nilfs2",
    "bcache",
    "bcachefs",
    "erofs",
    "squashfs",
    "crypto_LUKS",
    "LVM2_member",
    "linux_raid_member",
    "DM_verity_hash",
];
/// Names of other systems in `parttable`'s list of GPT types.
const OTHER_SYSTEMS: &[&str] = &[
    "OpenBSD", "NetBSD", "Solaris", "Apple", "Haiku", "QNX", "VMware",
];

const FIRST_VERSION: &str = "this version backs up a PC with one FreeBSD, GhostBSD or HardenedBSD";

fn linux<T>(dev: &str, what: &str) -> R<T> {
    refuse_dev(
        "linux",
        dev,
        format!(
            "{dev} belongs to Linux ({what}): {FIRST_VERSION} and nothing else.  For a PC with only Linux, use the Linux rescue stick"
        ),
    )
}

fn windows<T>(dev: &str, what: &str) -> R<T> {
    refuse_dev(
        "windows",
        dev,
        format!("{dev} belongs to Windows ({what}): {FIRST_VERSION} and nothing else"),
    )
}

/// The GEOM class whose metadata is in SRC's last sector: `mirror` for
/// `GEOM::MIRROR`.  Not a plain label's (glabel).
fn geom_metadata(src: &dyn ByteSource) -> Option<String> {
    let size = src.size();
    // (A disk with 4096-byte sectors has it 4096 bytes before its end.)
    [512u64, 4096].into_iter().find_map(|sector| {
        let b = src.read_exact_at(size.checked_sub(sector)?, 512)?;
        let name: Vec<u8> = b
            .strip_prefix(b"GEOM::")?
            .iter()
            .copied()
            .take(10)
            .take_while(u8::is_ascii_alphanumeric)
            .collect();
        let name = String::from_utf8(name).ok()?.to_ascii_lowercase();
        (!name.is_empty() && name != "label" && name != "eli").then_some(name)
    })
}

/// The maker of the firmware RAID whose metadata is at the end of disk SRC.
/// The rescue system doesn't put such sets together (its loader.conf turns
/// graid off), so they are found here.
fn firmware_raid(src: &dyn ByteSource, sector: u64) -> Option<&'static str> {
    let sector = sector.max(512);
    let from_end = |n: u64| src.read_exact_at(src.size().checked_sub(n.checked_mul(sector)?)?, 512);
    if from_end(2).is_some_and(|b| b.starts_with(b"Intel Raid ISM Cfg Sig. ")) {
        return Some("Intel");
    }
    if from_end(2).is_some_and(|b| b.starts_with(b"NVIDIA")) {
        return Some("NVIDIA");
    }
    if from_end(1).is_some_and(|b| b.starts_with(&[0xde, 0x11, 0xde, 0x11])) {
        return Some("DDF");
    }
    if from_end(63).is_some_and(|b| b.starts_with(b"Promise Technology, Inc.")) {
        return Some("Promise or AMD");
    }
    None
}

/// Refuses metadata of the GEOM classes (gmirror and the like) and of
/// firmware RAID on SRC, the disk or partition DEV.
fn no_geom(dev: &str, src: &dyn ByteSource, disk_sector: Option<u64>) -> R<()> {
    if let Some(class) = geom_metadata(src) {
        return refuse_dev(
            "geom_class",
            dev,
            format!(
                "{dev} is part of a GEOM {class} set (g{class}): this version doesn't back up disks that are put together so"
            ),
        );
    }
    if let Some(maker) = disk_sector.and_then(|s| firmware_raid(src, s)) {
        return refuse_dev(
            "firmware_raid",
            dev,
            format!(
                "{dev} is part of a RAID set of the PC's firmware ({maker}): this version doesn't back up such disks"
            ),
        );
    }
    Ok(())
}

/// Refuses a UFS that wasn't unmounted, or that wants a check.  What
/// superblock SRC has at OFFSET says so (struct fs: `fs_clean`, `fs_flags`).
fn ufs_clean(dev: &str, src: &dyn ByteSource, offset: u64) -> R<()> {
    const FS_UNCLEAN: u32 = 0x01;
    const FS_NEEDSFSCK: u32 = 0x04;
    let Some(b) = src.read_exact_at(offset, 1536) else {
        return refuse_dev(
            "disk_unreadable",
            dev,
            format!("{dev}: its file system can't be read"),
        );
    };
    if b.get(209) == Some(&1) && le32(&b, 1312) & (FS_UNCLEAN | FS_NEEDSFSCK) == 0 {
        return Ok(());
    }
    refuse_dev(
        "unclean",
        dev,
        format!(
            "the file system on {dev} wasn't shut down properly.  Start this PC normally, shut it down properly, and try again"
        ),
    )
}

/// How many UFS snapshots the file system at OFFSET of SRC has
/// (`fs_snapinum`).
pub(super) fn ufs_snapshots(src: &dyn ByteSource, offset: u64) -> usize {
    let b = src.read_exact_at(offset, 1536).unwrap_or_default();
    b.get(1116..1196)
        .unwrap_or_default()
        .chunks_exact(4)
        .take_while(|c| **c != [0; 4])
        .count()
}

pub(super) fn superblock(c: &Content) -> u64 {
    c.details
        .0
        .iter()
        .find(|(k, _)| k == "superblock_offset")
        .and_then(|(_, v)| v.as_u64())
        .unwrap_or(65536)
}

/// What is on DEV, its bytes SRC, with the partition type TY (none: a whole
/// disk) and the signatures CONTENTS.
///
/// # Errors
///
/// What this version doesn't take: encryption, RAID, another system.
fn holds(dev: &str, src: &dyn ByteSource, ty: Option<&str>, contents: &[Content]) -> R<Holds> {
    let has = |k: &str| contents.iter().find(|c| c.kind == k);
    if has("geli").is_some() {
        return refuse_dev(
            "encrypted",
            dev,
            format!("{dev} is encrypted (GELI): this version doesn't back up encrypted disks"),
        );
    }
    no_geom(dev, src, None)?;
    let t = ty.unwrap_or("");
    if t == FREEBSD_BOOT || t == parttable::BIOS_BOOT || t == FREEBSD_SWAP {
        return Ok(Holds::Nothing);
    }
    if t == parttable::ESP {
        return Ok(Holds::Esp);
    }
    if t == FREEBSD_DATA || !bsdlabel_parts(src).is_empty() {
        return refuse_dev(
            "bsd_label",
            dev,
            format!(
                "{dev} is divided by a BSD label (an older way to divide a disk): this version backs up only disks with a GPT"
            ),
        );
    }
    // Each of the two leaves the other's signature behind when it is made in
    // its place; the partition's type then says which is in use.
    if let Some(u) = has("ufs").filter(|_| t == FREEBSD_UFS || has("zfs_member").is_none()) {
        if ty.is_none() || !t.contains('-') {
            return refuse_dev(
                "no_gpt",
                dev,
                format!(
                    "{dev} has a UFS file system on a disk without a GPT: this version backs up only disks with a GPT"
                ),
            );
        }
        ufs_clean(dev, src, superblock(u))?;
        return Ok(Holds::Ufs);
    }
    if has("zfs_member").is_some() {
        return Ok(Holds::Zfs);
    }
    let kind = contents.first().map_or("", |c| c.kind.as_str());
    let type_name = parttable::gpt_type_name(t).unwrap_or("");
    if LINUX_KINDS.contains(&kind) {
        return linux(dev, kind);
    }
    if type_name.starts_with("Linux") || type_name.starts_with("ChromeOS") {
        return linux(dev, type_name);
    }
    if matches!(t, "0x82" | "0x83" | "0x8e" | "0xfd") {
        return linux(dev, &format!("partition type {t}"));
    }
    if src.read_at(3, 8) == b"-FVE-FS-" {
        return windows(dev, "BitLocker");
    }
    if kind == "ntfs" {
        return windows(dev, "NTFS");
    }
    if t == MS_RESERVED
        || type_name.starts_with("Microsoft") && t != parttable::MS_BASIC_DATA
        || type_name.starts_with("Windows")
    {
        return windows(dev, type_name);
    }
    if let Some(o) = OTHER_SYSTEMS.iter().find(|o| type_name.starts_with(**o)) {
        return refuse_dev(
            "other_system",
            dev,
            format!("{dev} belongs to another system ({o}): {FIRST_VERSION} and nothing else"),
        );
    }
    if kind == "swap" {
        return Ok(Holds::Nothing);
    }
    if !kind.is_empty() {
        return Ok(Holds::Other(kind.to_string()));
    }
    if matches!(t, "0x05" | "0x0f" | "0x85") {
        return Ok(Holds::Nothing);
    }
    let zeros = src.read_at(0, 1 << 20).iter().all(|b| *b == 0);
    Ok(if zeros { Holds::Empty } else { Holds::Unknown })
}

/// What disk D (its bytes SRC, its TABLE and partitions FOUND, or the
/// signatures WHOLE of one without a table) holds: each device with it.
///
/// # Errors
///
/// What this version doesn't take, by name.
pub(super) fn look(
    d: &RawDisk,
    src: &dyn ByteSource,
    table: Option<&Table>,
    found: &[Found],
    whole: &[Content],
) -> R<Vec<(String, Holds)>> {
    no_geom(&d.path, src, Some(d.sector))?;
    let Some(table) = table else {
        return Ok(vec![(d.name.clone(), holds(&d.path, src, None, whole)?)]);
    };
    let mut out = Vec::new();
    for f in found {
        let dev = format!("/dev/{}", f.name);
        let part = OffsetSource {
            inner: src,
            start: f.start,
            len: f.size,
        };
        let ty = f.field("type").unwrap_or("").to_ascii_lowercase();
        if matches!(table, Table::Mbr(_)) && ty == "0xa5" {
            return refuse_dev(
                "bsd_label",
                &d.path,
                format!(
                    "{} has an MBR partition table with a BSD label in {dev} (an older way to divide a disk): this version backs up only disks with a GPT",
                    d.path
                ),
            );
        }
        out.push((f.name.clone(), holds(&dev, &part, Some(&ty), &f.contents)?));
    }
    Ok(out)
}

/// A GEOM class over one of DISKS that isn't one every disk has: (class,
/// provider, disk), from `sysctl kern.geom.conftxt`.
pub(super) fn strange_class(conftxt: &str, disks: &[String]) -> Option<(String, String, String)> {
    let mut on = "";
    for l in conftxt.lines() {
        let mut w = l.split_whitespace();
        let (Some(depth), Some(class), Some(name)) = (w.next(), w.next(), w.next()) else {
            continue;
        };
        if depth == "0" {
            on = name;
        } else if !matches!(class, "PART" | "LABEL") && disks.iter().any(|d| d == on) {
            return Some((class.to_string(), name.to_string(), on.to_string()));
        }
    }
    None
}

/// One pool of `zpool import`'s list: its name, ID, state, and all it says.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Listed {
    pub name: String,
    pub id: String,
    pub state: String,
    pub text: String,
}

/// `zpool import`'s list, each pool with all of its lines.
pub(super) fn listed(text: &str) -> Vec<Listed> {
    let mut out: Vec<Listed> = Vec::new();
    for l in text.lines() {
        let (key, v) = l.trim_start().split_once(':').unwrap_or(("", ""));
        if key == "pool" {
            out.push(Listed {
                name: v.strip_prefix(' ').unwrap_or(v).to_string(),
                ..Listed::default()
            });
        }
        let Some(p) = out.last_mut() else { continue };
        match key {
            "id" if p.id.is_empty() => p.id = v.trim().to_string(),
            "state" if p.state.is_empty() => p.state = v.trim().to_string(),
            _ => {}
        }
        p.text.push_str(l);
        p.text.push('\n');
    }
    out
}

impl Listed {
    /// Its lines with single spaces, as one line.
    fn words(&self) -> String {
        self.text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The features it has that this ZFS doesn't know (`org.x:name`), when it
    /// says so; "" when it names none.
    fn unknown_features(&self) -> Option<String> {
        let words = self.words();
        if ![
            "not supported on this system",
            "unsupported feature",
            "unsupported version",
            "newer version",
        ]
        .iter()
        .any(|s| words.contains(s))
        {
            return None;
        }
        let names: Vec<&str> = words
            .split(' ')
            .filter(|w| {
                w.split_once(':').is_some_and(|(org, name)| {
                    org.contains('.') && !name.is_empty() && !name.starts_with("//")
                })
            })
            .collect();
        Some(names.join(", "))
    }

    /// The devices it lists in another state than ONLINE, the pool's own line
    /// left out.
    fn missing(&self) -> Vec<String> {
        self.text
            .lines()
            .filter_map(|l| {
                let mut w = l.split_whitespace();
                let (dev, state) = (w.next()?, w.next()?);
                let bad = ["UNAVAIL", "REMOVED", "FAULTED", "OFFLINE", "DEGRADED"].contains(&state);
                (bad && dev != self.name && dev != "state:").then(|| dev.to_string())
            })
            .collect()
    }

    /// Refuses a pool that ZFS can't open, or whose features this ZFS
    /// doesn't know.  One that lacks a disk but not its data (DEGRADED) is
    /// taken.
    pub(super) fn check(&self) -> R<()> {
        let name = &self.name;
        if !crate::sys::safe_pool_name(name) || !crate::sys::is_pool_id(&self.id) {
            return refuse(
                "name_unsafe",
                format!(
                    "a ZFS pool here has a name or ID that ZFS wouldn't give: {name:?}, {:?}",
                    self.id
                ),
            );
        }
        if let Some(f) = self.unknown_features() {
            return refuse_dev(
                "pool_features",
                name,
                format!(
                    "the ZFS pool {name} uses features that this rescue stick's ZFS doesn't know{}: use a newer rescue stick",
                    if f.is_empty() {
                        String::new()
                    } else {
                        format!(" ({f})")
                    }
                ),
            );
        }
        let missing = self.missing();
        if self.state != "ONLINE" && self.state != "DEGRADED" {
            return refuse_dev(
                "missing_disk",
                name,
                format!(
                    "the ZFS pool {name} can't be opened (its state is {}{}): a disk that it needs is missing or damaged.  Connect it, or repair the pool on the PC itself first",
                    self.state,
                    if missing.is_empty() {
                        String::new()
                    } else {
                        format!("; not in order: {}", missing.join(", "))
                    }
                ),
            );
        }
        Ok(())
    }
}

/// What a ZFS label says of its pool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Member {
    /// The partition it is on (`nda0p4`).
    pub part: String,
    pub pool: Option<String>,
    pub pool_id: Option<String>,
    pub vdev_id: Option<String>,
    /// active, exported, destroyed, spare, l2cache.
    pub state: String,
    /// The path the pool itself has for this device.
    pub path: Option<String>,
}

impl Member {
    pub(super) fn of(part: &str, c: &Content) -> Self {
        fn path_of(v: &crate::json::Value, guid: u64) -> Option<String> {
            if v.get_u64("guid") == Some(guid) {
                if let Some(p) = v.get_str("path") {
                    return Some(p.to_string());
                }
            }
            v.arr_at(&["children"])
                .iter()
                .find_map(|c| path_of(c, guid))
        }
        let s = |k: &str| {
            let v = c.details.0.iter().find(|(n, _)| n == k).map(|(_, v)| v);
            v.and_then(|v| v.as_str().map(str::to_string))
        };
        let path = c
            .extra
            .as_ref()
            .and_then(|l| path_of(l.get("vdev_tree")?, l.get_u64("guid")?));
        Self {
            part: part.to_string(),
            pool: s("pool_name"),
            pool_id: s("pool_guid"),
            vdev_id: s("vdev_guid"),
            state: s("pool_state").unwrap_or_default(),
            path,
        }
    }
}

/// The pools a `zpool.cache` (its bytes B) names.
pub(super) fn cached_pools(b: &[u8]) -> Vec<String> {
    let v = crate::probe::zfs::unpack(b).ok();
    v.as_ref()
        .and_then(|v| v.as_object())
        .map(|o| o.iter().map(|(k, _)| k.clone()).collect())
        .unwrap_or_default()
}

/// A refusal's text for a command that failed, WHAT it was for.
pub(super) fn failed(code: &'static str, what: &str, why: &str) -> Refusal {
    Refusal {
        code,
        text: format!("{what}: {why}"),
        dev: None,
    }
}
