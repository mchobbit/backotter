//! bko-holt on systems other than Linux: FreeBSD (and `HardenedBSD`,
//! `GhostBSD` and `MidnightBSD`, which are FreeBSD underneath), NetBSD, OpenBSD, `DragonFly`,
//! illumos and Haiku.  None has /sys, /proc or udev: the disks come from the
//! system's own tools (kern.disks, hw.disknames, diskinfo, ...), and the
//! partition tables and superblocks are read off the raw disk devices with
//! the same parsers as on Linux.  What only the system's own tools know
//! (newfs's parameters, disklabels, the boot blocks' names) is kept as they
//! print it, for `load` to give back to the same tools.
//!
//! The report has the Linux report's shape where the two overlap (os,
//! storage.disks with `partition_table` and partitions, mounts, fstab, swaps,
//! zfs; boot.loader), and `os.family` says which system it's from.

pub mod bsdlabel;
pub mod dfly;
mod dflynewfs;
pub(crate) mod flags;
pub mod freebsd;
pub mod geli;
pub(crate) mod geom;
pub mod haiku;
pub mod illumos;
pub mod labelled;
pub mod load;
pub mod offline;
pub mod softraid;

use crate::bytes::{ByteSource, FileSource, OffsetSource};
use crate::json::{Obj, Value};
use crate::mounts;
use crate::parttable::{self, Table};
use crate::probe::{self, Content};
use crate::sys::Sys;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    FreeBsd,
    NetBsd,
    OpenBsd,
    DragonFly,
    Illumos,
    Haiku,
    /// Read off the disks from Linux (offline.rs), and rebuilt from Linux.
    Redox,
    Genode,
}

impl Family {
    /// The system this binary was built for, unless it's Linux.
    pub fn current() -> Option<Self> {
        Self::from_name(std::env::consts::OS).filter(|f| !f.on_linux())
    }

    /// From Rust's name for the system (`std::env::consts::OS`), which is
    /// also what a report's os.family says.
    pub fn from_name(os: &str) -> Option<Self> {
        Some(match os {
            "freebsd" => Self::FreeBsd,
            "netbsd" => Self::NetBsd,
            "openbsd" => Self::OpenBsd,
            "dragonfly" => Self::DragonFly,
            "illumos" | "solaris" => Self::Illumos,
            "haiku" => Self::Haiku,
            "redox" => Self::Redox,
            "genode" => Self::Genode,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::FreeBsd => "freebsd",
            Self::NetBsd => "netbsd",
            Self::OpenBsd => "openbsd",
            Self::DragonFly => "dragonfly",
            Self::Illumos => "illumos",
            Self::Haiku => "haiku",
            Self::Redox => "redox",
            Self::Genode => "genode",
        }
    }

    /// Whether load rebuilds it from Linux (its layout was read off the
    /// disks there): Linux's tools then, but this module's stages.
    pub fn on_linux(self) -> bool {
        matches!(self, Self::Redox | Self::Genode)
    }

    /// `mount -o`'s word for no options of its own on FAM: a BSD's mount
    /// knows no "defaults" ("mount option <defaults> is unknown").
    pub(crate) fn no_mount_options(fam: Option<Self>) -> &'static str {
        match fam {
            Some(Self::FreeBsd | Self::NetBsd | Self::OpenBsd | Self::DragonFly) => "rw",
            _ => "defaults",
        }
    }

    /// A report's family: os.family, absent from Linux's.
    pub fn of_layout(v: &Value) -> Option<Self> {
        v.at(&["os", "family"])
            .and_then(Value::as_str)
            .and_then(Self::from_name)
    }
}

/// A whole disk as the system names it, and the device to read it through.
#[derive(Debug, Clone, PartialEq)]
pub struct RawDisk {
    pub name: String,
    /// The device that reads the whole disk (/dev/vtbd0, /dev/rsd0c).
    pub path: String,
    pub size: u64,
    pub sector: u64,
    pub model: Option<String>,
    pub serial: Option<String>,
}

/// A partition (GPT entry, MBR slice) found on a disk, with what's on it.
#[derive(Debug, Clone)]
pub struct Found {
    /// Its device name on this system (vtbd0p2, vtbd0s1).
    pub name: String,
    pub number: u32,
    pub start: u64,
    pub size: u64,
    pub json: Obj,
    pub contents: Vec<Content>,
}

impl Found {
    /// One of its table JSON's string fields ("type", "partlabel").
    pub fn field(&self, key: &str) -> Option<&str> {
        self.json
            .0
            .iter()
            .find(|(k, _)| k == key)
            .and_then(|(_, v)| v.as_str())
    }
}

/// A disk's report object up to its size: name, path, `kind`, the keys of
/// `after_kind` (OpenBSD's softraid), then `size_bytes`, size and
/// `logical_sector_size`, for each family's report to go on from.
pub fn disk_obj(d: &RawDisk, kind: &str, after_kind: Obj) -> Obj {
    let mut o = Obj::new()
        .set("name", d.name.as_str())
        .set("path", d.path.as_str())
        .set("kind", kind);
    o.0.extend(after_kind.0);
    o.set("size_bytes", d.size)
        .set("size", crate::report::human(d.size))
        .set("logical_sector_size", d.sector)
}

/// A disk report's `partition_table`: the table's header JSON, or null.
pub fn table_json(t: Option<&Table>, d: &RawDisk) -> Value {
    t.map_or(Value::Null, |t| {
        t.header_json(d.sector, d.size / d.sector.max(1))
    })
}

/// A disk report's `boot_code`: the MBR's boot code, named by `kind`; with
/// `error` where there is no CODE at all, not even zeros: LBA 0 couldn't be
/// read (`read_table`), for load to refuse (load/bootarea.rs).
pub fn boot_code_obj(code: &[u8], kind: &str) -> Obj {
    Obj::new()
        .set("kind", kind)
        .set(
            "first_bytes",
            crate::bytes::hex(crate::bytes::sub(code, 0, 16)),
        )
        .set(
            "code_b64",
            (!crate::bytes::is_zero(code))
                .then(|| crate::bytes::base64(crate::bytes::sub(code, 0, 440))),
        )
        .set_some(
            "error",
            code.is_empty()
                .then_some("reading stopped at byte 0 of 512"),
        )
}

/// `boot_code_obj`, named as `bootcode::identify` names it.
pub fn boot_code_json(t: &Table) -> Obj {
    let code = t.boot_code();
    boot_code_obj(code, crate::bootcode::identify(code).kind.as_str())
}

/// `swapctl -l`'s devices and their sizes in bytes (NetBSD, OpenBSD,
/// DragonFly): the header's second column ("512-blocks", "1024-blocks")
/// names the unit, 512 when it isn't a number of bytes ("1K-blocks", as
/// BLOCKSIZE=1K prints it, isn't read).
pub fn swapctl_list(text: &str) -> Vec<(&str, u64)> {
    let unit: u64 = text
        .lines()
        .next()
        .and_then(|h| h.split_whitespace().nth(1))
        .and_then(|w| w.split('-').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(512);
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let n: u64 = f.get(1)?.parse().ok()?;
            Some((f[0], n * unit))
        })
        .collect()
}

/// A name from the layout made one file-name word for load's files under
/// `RUN_DIR`: anything but ASCII letters, digits, '-', '_' and '.' becomes
/// '_', and a word of dots only (or none) is `fallback` ("disk", "prov",
/// "vol"), so it can't name a directory.
pub(crate) fn safe_run_token(s: &str, fallback: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if out.is_empty() || out.trim_matches('.').is_empty() {
        fallback.into()
    } else {
        out
    }
}

/// "VALUE # description" lines, as FreeBSD's diskinfo -v prints them.
pub fn parse_diskinfo_v(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (v, d) = l.split_once('#')?;
            Some((d.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

/// "pairs of name and value" from a `NAME: value` listing.
pub fn colon_pairs(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect()
}

/// The os section: os-release where the system has one (FreeBSD, `GhostBSD`,
/// `HardenedBSD`, `MidnightBSD`, illumos), else uname's name and release.
pub fn os_json(sys: &Sys, fam: Family, os: Option<&crate::osrel::OsRelease>) -> Value {
    let g = |k: &str| os.and_then(|o| o.get(k)).map(str::to_string);
    let uname = |a: &str| sys.run("uname", &[a]).map(|s| s.trim().to_string());
    Obj::new()
        .set("family", fam.name())
        .set("id", g("ID"))
        .set("version_id", g("VERSION_ID"))
        .set("pretty_name", g("PRETTY_NAME"))
        .set("kernel_name", uname("-s"))
        .set("kernel_release", uname("-r"))
        .set("kernel_version", uname("-v"))
        .set("architecture", std::env::consts::ARCH)
        .build()
}

/// os-release, or one made from uname for a system without the file:
/// ID is the lower-case system name, `VERSION_ID` its release's leading
/// number ("11.0" of NetBSD's "11.0", "7.8" of OpenBSD's).
pub fn os_release(sys: &Sys) -> Option<crate::osrel::OsRelease> {
    if let Some(o) = crate::osrel::read(sys) {
        return Some(o);
    }
    let name = sys.run("uname", &["-s"])?.trim().to_string();
    let rel = sys
        .run("uname", &["-r"])
        .unwrap_or_default()
        .trim()
        .to_string();
    let ver: String = rel
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    let id = name.to_ascii_lowercase();
    Some(crate::osrel::parse(&format!(
        "ID={id}\nVERSION_ID=\"{ver}\"\nPRETTY_NAME=\"{name} {rel}\"\n"
    )))
}

/// The names sysctl KEY (kern.disks, hw.disknames) gives this system's
/// disks, asked twice; no answer isn't "none" (`Sys::no_disks`).
pub fn sysctl_disks(sys: &Sys, key: &str) -> String {
    sys.ask("sysctl", &["-n", key]).unwrap_or_else(|| {
        sys.no_disks(format!("`sysctl -n {key}` gives no answer"));
        String::new()
    })
}

/// What PROG ARGS lists for a dump, asked twice; without an answer the dump
/// goes on and its warnings say what it LACKS.
pub fn listed(sys: &Sys, prog: &str, args: &[&str], lacks: &str) -> String {
    sys.ask(prog, args).unwrap_or_else(|| {
        let cmd = [&[prog], args].concat().join(" ");
        sys.warn(format!("`{cmd}` gives no answer: {lacks}"));
        String::new()
    })
}

/// What `diskinfo ARGS` says of the disk NAME, as `listed`; None for a drive
/// with no medium in it (an empty card reader's), which can't be opened
/// (ENXIO, 6 on every BSD) and isn't missed.
pub fn diskinfo(sys: &Sys, args: &[&str], name: &str) -> Option<String> {
    let no_medium = || {
        std::fs::File::open(sys.p(&format!("/dev/{name}")))
            .is_err_and(|e| e.raw_os_error() == Some(6))
    };
    let asked = std::time::Instant::now();
    sys.run("diskinfo", args).or_else(|| {
        // (A disk that hangs diskinfo would hang the open here too.)
        let hangs = asked.elapsed().as_secs() >= 5;
        (hangs || !no_medium()).then(|| listed(sys, "diskinfo", args, NO_DISK))
    })
}

/// The active swap, `swapctl -l`'s list (illumos: `swap -l`'s, whose lines
/// begin with the device or file too), asked twice; None without an answer.
/// FreeBSD's says "no swap" with its header alone; others may fail to say
/// it: illumos' swap says so on standard error and exits 1, and exits 2
/// when it can't tell.
pub fn swapctl(fam: Family, sys: &Sys) -> Option<String> {
    if fam == Family::Illumos {
        return sys.twice("swap", || match sys.run_code("swap", &["-l"])? {
            (list, 0) => Some(list),
            (_, 1) => Some(String::new()),
            _ => None,
        });
    }
    if fam == Family::FreeBsd {
        return sys.ask("swapctl", &["-l"]);
    }
    sys.ask_any("swapctl", &["-l"])
}

/// The active swap for a dump, as `listed` (its warning only where swapctl
/// is installed).
pub fn swaps_listed(fam: Family, sys: &Sys) -> String {
    swapctl(fam, sys).unwrap_or_else(|| {
        if sys.installed("swapctl") {
            sys.warn("`swapctl -l` gives no answer: this dump doesn't say what swap is active");
        }
        String::new()
    })
}

/// What a listed disk that gives no answer means (`listed`).
pub const NO_DISK: &str =
    "this disk is left out (an empty card reader or drive, or a disk that is failing)";

/// What a dump whose list of mounts gives no answer lacks (`listed`).
pub const NO_MOUNTS: &str = "this dump doesn't say what is mounted, so make a new one";

/// A disk's or partition's size in bytes, from the system's own tools: its
/// raw device doesn't seek to its end.
pub fn dev_size(sys: &Sys, path: &str) -> Option<u64> {
    match Family::current()? {
        Family::FreeBsd => sys
            .run("diskinfo", &[path])?
            .split_whitespace()
            .nth(2)?
            .parse()
            .ok(),
        Family::DragonFly => dfly::parse_diskinfo(&sys.run("diskinfo", &[path])?).map(|(_, n)| n),
        // A disklabel partition's or the whole disk's size, from disklabel.
        Family::NetBsd | Family::OpenBsd => {
            let name = path.trim_start_matches("/dev/").trim_start_matches('r');
            let (disk, letter) = name.split_at(name.len().checked_sub(1)?);
            let l = bsdlabel::parse(&sys.run_any("disklabel", &[disk])?);
            let p = l.parts.iter().find(|p| p.letter.to_string() == letter)?;
            Some(p.size * l.bytes_per_sector.max(512))
        }
        Family::Haiku | Family::Illumos => haiku::probe_size(&sys.p(path)),
        Family::Redox | Family::Genode => None,
    }
}

/// A node load names as NAME=WEDGE (NetBSD's GPT partitions) as the device
/// that is that wedge now (/dev/dkN), or by DUID (OpenBSD's softraid
/// volumes' partitions) as the disk with that DUID now; any other as it is.
pub fn node_path(sys: &Sys, node: &str) -> String {
    if let Some(p) = softraid::duid_path(sys, node) {
        return p;
    }
    let Some(name) = node.strip_prefix("NAME=") else {
        return node.to_string();
    };
    for (d, _) in labelled::disk_names(
        Family::NetBsd,
        &sys.run("sysctl", &["-n", "hw.disknames"])
            .unwrap_or_default(),
    ) {
        for (dk, n, _) in
            labelled::parse_wedges(&sys.run("dkctl", &[&d, "listwedges"]).unwrap_or_default())
        {
            if n == name {
                return format!("/dev/{dk}");
            }
        }
    }
    node.to_string()
}

/// What a restored tree has once the restore is done: /etc/fstab, or
/// Haiku's system directory (Haiku has no fstab), illumos' vfstab, or on
/// ostree the repository's config (the physical root has no etc), or on
/// `ABRoot` the present root's abimage.abr (load/abroot.rs), or on Ubuntu
/// Core ubuntu-data's modeenv (load/snapcore.rs), or on KDE Linux the
/// installer's @system/etc/machine-id under the btrfs top level
/// (load/kdelinux.rs), or on GNOME OS the root's etc/machine-id
/// (load/gnomeos.rs), or on `SteamOS` the image's manifest.json
/// (load/steamos.rs), or on Tiny Hat TINYHAT's squashfs (load/tinyhat.rs),
/// or on Puppy the frugal install's initrd.gz (load/puppy.rs), or on
/// `ZimaOS` p7's upper_etc or p8's .log (load/zimaos.rs), or on
/// EasyOS the working directory's initrd (load/easyos.rs), or on deepin
/// status.list on `/persistent` (load/deepin.rs: its raw `/` has the
/// etc/fstab, but not the rest), or on a `FreeBSD` without an fstab /etc/rc.
pub fn restored_marker(layout: &Value) -> &'static str {
    if crate::load::deepin::of(layout).is_some() {
        return crate::load::deepin::MARKER;
    }
    if crate::load::ostree::of(layout).is_some() {
        return crate::load::ostree::MARKER;
    }
    if crate::load::snapcore::of(layout).is_some() {
        return crate::load::snapcore::MARKER;
    }
    if crate::load::abroot::of(layout).is_some() {
        return crate::load::abroot::marker(layout);
    }
    if crate::load::kdelinux::of(layout).is_some() {
        return crate::load::kdelinux::MARKER;
    }
    if crate::load::gnomeos::of(layout).is_some() {
        return crate::load::gnomeos::MARKER;
    }
    if crate::load::steamos::of(layout).is_some() {
        return crate::load::steamos::MARKER;
    }
    if crate::load::tinyhat::of(layout).is_some() {
        return crate::load::tinyhat::MARKER;
    }
    if crate::load::puppy::of(layout).is_some() {
        return crate::load::puppy::marker(layout);
    }
    if crate::load::zimaos::of(layout).is_some() {
        return crate::load::zimaos::marker(layout);
    }
    if crate::load::easyos::of(layout).is_some() {
        return crate::load::easyos::marker(layout);
    }
    match Family::of_layout(layout) {
        Some(Family::Haiku) => "system",
        Some(Family::Illumos) => "etc/vfstab",
        Some(Family::Redox) => "etc/hostname",
        Some(Family::Genode) => "boot",
        // (One that says in loader.conf where / is may have no fstab: rc(8)'s
        // own script, which every FreeBSD has.)
        Some(Family::FreeBsd) if layout.arr_at(&["storage", "fstab"]).is_empty() => "etc/rc",
        _ => "etc/fstab",
    }
}

/// Opens a whole disk for reading.
pub fn open(sys: &Sys, d: &RawDisk) -> Option<FileSource> {
    try_open(sys, d)?.ok()
}

/// `open`, with the error of a disk that can't be opened.  None when not
/// privileged.
pub fn try_open(sys: &Sys, d: &RawDisk) -> Option<std::io::Result<FileSource>> {
    sys.privileged
        .then(|| FileSource::open_sized(&sys.p(&d.path), d.size))
}

/// Everything on a whole disk: its table's JSON, and each partition with
/// its contents, named by `name_of(number, table)`.
pub fn read_disk(
    src: &dyn ByteSource,
    d: &RawDisk,
    name_of: &dyn Fn(u32, &Table) -> String,
) -> (Option<Table>, Vec<Found>) {
    let Some(table) = parttable::read_table(src, d.sector) else {
        return (None, Vec::new());
    };
    let mut out = Vec::new();
    for (n, start, sectors) in table.extents() {
        let Some(json) = table.partition_json(n, d.sector) else {
            continue;
        };
        // A GPT entry's LBAs come off the disk as they are: one past
        // u64::MAX / sector (a crafted table's) has no byte offset, so its
        // extent saturates, as its JSON's start_bytes does, and nothing is
        // probed there rather than at a wrapped offset.
        let (start_b, size_b) = (start.checked_mul(d.sector), sectors.checked_mul(d.sector));
        let in_range = start_b.is_some() && size_b.is_some();
        let (start_b, size_b) = (start_b.unwrap_or(u64::MAX), size_b.unwrap_or(u64::MAX));
        let is_ext = json
            .0
            .iter()
            .any(|(k, v)| k == "extended" && *v == Value::Bool(true));
        let contents = if is_ext || !in_range {
            Vec::new()
        } else {
            probe::probe_all(&OffsetSource {
                inner: src,
                start: start_b,
                len: size_b,
            })
        };
        out.push(Found {
            name: name_of(n, &table),
            number: n,
            start: start_b,
            size: size_b,
            json,
            contents,
        });
    }
    (Some(table), out)
}

/// FreeBSD's GEOM label (glabel), in a provider's last sector: its name
/// shows as /dev/label/NAME.  A 4Kn disk's is found as GELI's metadata is
/// (`probe::geli::read`), by the provider's size after the name.
pub fn glabel(src: &dyn ByteSource) -> Option<String> {
    let size = src.size();
    let at = |sector: u64| {
        src.read_exact_at(size.checked_sub(sector)?, 512)
            .filter(|b| b.starts_with(b"GEOM::LABEL\0"))
    };
    let b = at(512).or_else(|| at(4096).filter(|b| crate::bytes::le64(b, 36) == size))?;
    crate::bytes::label(crate::bytes::sub(&b, 20, 16))
}

/// A boot area, remembering where a read of it first fell short: `read_at`
/// ends one at a bad sector as it does at the end, and what it then lacks
/// must not be kept as zeros.
struct Whole<'a> {
    area: &'a dyn ByteSource,
    short: std::cell::Cell<Option<u64>>,
}

impl<'a> Whole<'a> {
    fn new(area: &'a dyn ByteSource) -> Self {
        Self {
            area,
            short: std::cell::Cell::new(None),
        }
    }

    /// Why what was read of it can't be kept, once a read fell short.
    fn error(&self) -> Option<String> {
        self.short
            .get()
            .map(|at| format!("reading stopped at byte {at} of {}", self.size()))
    }
}

impl ByteSource for Whole<'_> {
    fn size(&self) -> u64 {
        self.area.size()
    }
    fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
        let b = self.area.read_at(offset, len);
        let got = b.len() as u64;
        if got < (len as u64).min(self.size().saturating_sub(offset)) && self.short.get().is_none()
        {
            self.short.set(Some(offset + got));
        }
        b
    }
}

/// A boot area's bytes up to its last non-zero 512-byte sector, base64:
/// what load writes back where they were.  At most 2 MiB.  Err: a read of
/// it fell short, and where.
pub fn image_b64(src: &dyn ByteSource) -> Result<String, String> {
    let src = Whole::new(src);
    let b = src.read_at(0, src.size().min(2 << 20) as usize);
    if let Some(e) = src.error() {
        return Err(e);
    }
    let end = b
        .chunks(512)
        .rposition(|c| !crate::bytes::is_zero(c))
        .map_or(0, |i| (i + 1) * 512);
    Ok(crate::bytes::base64(&b[..end.min(b.len())]))
}

/// A boot partition's `boot_code`: its KIND and `image_b64`; where a read of
/// it fell short, kind "unread", no image and why (`error`), for load to
/// refuse (load/bootarea.rs).
pub fn boot_partition_obj(kind: &str, image: Result<String, String>) -> Obj {
    match image {
        Ok(b) => Obj::new().set("kind", kind).set("image_b64", b),
        Err(e) => Obj::new()
            .set("kind", "unread")
            .set("image_b64", Value::Null)
            .set("error", e),
    }
}

/// The most raw bytes of one unmounted ESP a dump keeps (`esp_image`):
/// the bytes stored, its FAT's metadata and allocated clusters (or, not a
/// FAT bko-holt reads, all of it), not the partition's size.
pub const ESP_IMAGE_MAX: usize = 64 << 20;

/// The biggest ESP `esp_image` reads (write-table's `ESP_ZERO_MAX`).
pub const ESP_SIZE_MAX: u64 = 4 << 30;

/// The version of `esp_image_format` this bko-holt writes and the only one
/// write-table takes.  A dump without one (before 2026-12-18) has an image
/// of the whole partition's non-zero runs and no checksum, and loads as it
/// did.
pub const ESP_IMAGE_VERSION: u64 = 2;

// A layout with ten ESP images at the cap, as base64 with each chunk's
// JSON around it, still loads (crate::LAYOUT_MAX).
const _: () = assert!(10 * (ESP_IMAGE_MAX as u64) * 3 / 2 < crate::LAYOUT_MAX);

/// CRC with an `esp_image` chunk's bytes B at OFF in the partition: its
/// offset and length (64-bit little-endian), then B.  The image's checksum
/// is this over its chunks in offset order, from 0 (`esp_image_format`'s
/// `crc32`, write-table's check).
pub fn esp_crc_update(crc: u32, off: u64, b: &[u8]) -> u32 {
    let crc = crate::bytes::crc32_update(crc, &off.to_le_bytes());
    let crc = crate::bytes::crc32_update(crc, &(b.len() as u64).to_le_bytes());
    crate::bytes::crc32_update(crc, b)
}

/// An EFI system partition that isn't mounted (so isn't in the backup):
/// its bytes, as (offset, base64) chunks of non-zero 512-byte runs, for
/// load to write back as they were onto a zeroed span (`esp_image`), and
/// what they are (`esp_image_format`).  Of a FAT12/16/32 only its metadata
/// (reserved sectors, FATs, FAT12/16's root directory) and the clusters a
/// FAT has in use are kept (`fatfs::used`): a free cluster's old bytes
/// (an earlier install's files) come back as zeros (kind `fat`).  Anything
/// else, or a FAT whose chains are damaged, is kept whole (kind `raw`,
/// with why).  At most `ESP_IMAGE_MAX` bytes stored, else
/// `esp_image_too_big` (its `esp_image_format` says of what; none for a
/// partition over 4 GiB, which isn't read).  Where a read of what is to be
/// kept falls short, no image either, but why (`esp_image_error`); load
/// asks before it goes on without either (load/bootarea.rs).
pub fn esp_image(disk: &dyn ByteSource, f: &Found, mounted_at: &[String], extra: &mut Obj) {
    let ty = f.field("type").unwrap_or("").to_ascii_lowercase();
    if !mounted_at.is_empty() || !(ty == parttable::ESP || ty == "0xef") {
        return;
    }
    if f.size > ESP_SIZE_MAX {
        extra.put("esp_image_too_big", true);
        return;
    }
    let part = OffsetSource {
        inner: disk,
        start: f.start,
        len: f.size,
    };
    let src = Whole::new(&part);
    let used = crate::fatfs::used::used(&src);
    if let Some(e) = src.error() {
        extra.put("esp_image_error", e);
        return;
    }
    let (spans, fmt) = match used {
        Ok(u) => (
            u.spans,
            Obj::new()
                .set("version", ESP_IMAGE_VERSION)
                .set("kind", "fat")
                .set(
                    "fat",
                    match u.kind {
                        crate::fatfs::Kind::Fat12 => "FAT12",
                        crate::fatfs::Kind::Fat16 => "FAT16",
                        crate::fatfs::Kind::Fat32 => "FAT32",
                    },
                )
                .set("cluster_bytes", u.cluster_bytes)
                .set("clusters", u.clusters)
                .set("allocated_clusters", u.allocated)
                .set("bad_clusters", u.bad),
        ),
        Err(why) => (
            vec![(0, f.size)],
            Obj::new()
                .set("version", ESP_IMAGE_VERSION)
                .set("kind", "raw")
                .set("why", why),
        ),
    };
    let mut chunks: Vec<Value> = Vec::new();
    let mut total = 0usize;
    let mut crc = 0u32;
    let step = 1u64 << 20;
    for (at, len) in spans {
        let end = at.saturating_add(len).min(f.size);
        let mut off = at;
        while off < end {
            let n = step.min(end - off);
            let b = src.read_at(off, n as usize);
            if let Some(e) = src.error() {
                extra.put("esp_image_error", e);
                return;
            }
            let mut i = 0;
            while i < b.len() {
                if crate::bytes::is_zero(&b[i..(i + 512).min(b.len())]) {
                    i += 512;
                    continue;
                }
                let start = i;
                while i < b.len() && !crate::bytes::is_zero(&b[i..(i + 512).min(b.len())]) {
                    i += 512;
                }
                let run = &b[start..i.min(b.len())];
                total += run.len();
                crc = esp_crc_update(crc, off + start as u64, run);
                chunks.push(
                    Obj::new()
                        .set("offset", off + start as u64)
                        .set("b64", crate::bytes::base64(run))
                        .build(),
                );
            }
            off += n;
            if total > ESP_IMAGE_MAX {
                extra.put("esp_image_too_big", true);
                extra.put("esp_image_format", fmt.set("stored_bytes_over", ESP_IMAGE_MAX).build());
                return;
            }
        }
    }
    extra.put("esp_image", chunks);
    extra.put(
        "esp_image_format",
        fmt.set("stored_bytes", total).set("crc32", crc).build(),
    );
}

/// The fstab-format lines of `mount -p` as mount entries.
pub fn mounts_from_p(text: &str) -> Vec<mounts::FstabEntry> {
    mounts::parse_fstab(text)
}

/// File systems whose figures say nothing of a disk's space: kernel views,
/// memory, another mount's directory again (nullfs, NetBSD's and
/// `DragonFly`'s null, lofs), the automounter's trigger points (autofs: a
/// df there answers zeros, or mounts a share during the dump) and Haiku's
/// package views.  Their mounts get no `size_bytes`, `used_bytes` or
/// `available_bytes` (RT10m), as Linux's `mounts::PSEUDO` leaves its own
/// out of the dump.
pub const NO_USAGE: [&str; 23] = [
    "devfs",
    "fdescfs",
    "procfs",
    "linprocfs",
    "linsysfs",
    "kernfs",
    "ptyfs",
    "tmpfs",
    "mfs",
    "nullfs",
    "null",
    "lofs",
    "autofs",
    "mqueuefs",
    "proc",
    "mntfs",
    "ctfs",
    "objfs",
    "sharefs",
    "fd",
    "dev",
    "bootfs",
    "packagefs",
];

/// Gives each of MOUNTS (the dump's `storage.mounts`, each with `target` and
/// `fstype`) `size_bytes`, `used_bytes` and `available_bytes`, as Linux's
/// have them (holt-json.md, "Mount sizes everywhere"; RT10m): USAGE's
/// size, free and available bytes for its mount point.  None for a file
/// system in `NO_USAGE`, for one a later mount at the same point hides (a
/// lookup by path would get that one's), or where USAGE has no answer.
pub fn add_usage(mounts: &mut [Value], usage: impl Fn(&str) -> Option<(u64, u64, u64)>) {
    for i in 0..mounts.len() {
        let (Some(target), Some(fstype)) = (mounts[i].get_str("target"), mounts[i].get_str("fstype"))
        else {
            continue;
        };
        if NO_USAGE.contains(&fstype)
            || mounts[i + 1..]
                .iter()
                .any(|m| m.get_str("target") == Some(target))
        {
            continue;
        }
        if let Some((total, free, avail)) = usage(target) {
            let m = &mut mounts[i];
            m.put("size_bytes", total);
            m.put("used_bytes", total.saturating_sub(free));
            m.put("available_bytes", avail);
        }
    }
}

/// The report's partition JSON: the table's view, the name, the contents.
pub fn found_json(f: &Found, mounted_at: Vec<String>, extra: Obj) -> Value {
    let mut o = Obj::new().set("name", f.name.as_str());
    for (k, v) in &f.json.0 {
        o.put(k, v.clone());
    }
    o.put("content", probe::content_json(&f.contents));
    for (k, v) in extra.0 {
        o.put(&k, v);
    }
    o.put("mounted_at", mounted_at);
    o.build()
}

/// `bko-holt dump` on this system.
/// `only` (--only-disk) leaves out every whole disk not in it; FreeBSD's
/// only (`crate::dump_with` refuses it elsewhere).
pub fn dump(sys: &Sys, fam: Family, generated: &str, only: &[String]) -> Result<Value, String> {
    let os = os_release(sys);
    crate::osrel::check_supported(os.as_ref())?;
    let report = match fam {
        Family::FreeBsd => Ok(freebsd::report_only(sys, fam, os.as_ref(), generated, only)),
        Family::NetBsd | Family::OpenBsd => Ok(labelled::report(sys, fam, os.as_ref(), generated)),
        Family::DragonFly => Ok(dfly::report(sys, fam, os.as_ref(), generated)),
        Family::Haiku => Ok(haiku::report(sys, fam, os.as_ref(), generated)),
        Family::Illumos => Ok(illumos::report(sys, fam, os.as_ref(), generated)),
        Family::Redox | Family::Genode => {
            Err("bko-holt dump --disk reads this system, from Linux".into())
        }
    };
    if let Some(why) = sys.disks_unlisted() {
        return Err(format!("{why}, so this system's disks can't be listed, and a backup without their layout can't be restored: try again, or restart first"));
    }
    report
}

/// The firmware mode when the dump can't tell UEFI from BIOS: "unknown",
/// with a warning saying why (WHAT, PROG's command, said ANSWER; None: PROG
/// isn't installed or failed).  Never "bios" for want of an answer: load
/// takes anything but "uefi" for BIOS (`Layout::uefi`), so it refuses
/// "unknown" (`commands::build`) rather than install the wrong boot code.
pub fn firmware_unknown(sys: &Sys, prog: &str, what: &str, answer: Option<&str>) -> &'static str {
    let why = match answer {
        Some(a) => format!("{what} says {a:?}"),
        None if !sys.installed(prog) => format!("{prog} isn't installed"),
        None => format!("{what} failed"),
    };
    sys.warn_refused(format!("the firmware mode (UEFI or BIOS) can't be told: {why}; the dump says unknown, and bko-holt load refuses it"), None);
    "unknown"
}

/// The report's frame around a family's sections.
pub fn frame(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
    hostname: Option<String>,
    firmware: &str,
    storage: Obj,
    boot: Obj,
) -> Value {
    // The keyboard and the time zone (crate::keyboard, crate::tz; RT10l).
    let storage = Value::from(storage);
    let keyboard = crate::keyboard::json(
        sys,
        &crate::keyboard::Input {
            fam: Some(fam),
            generator: None,
            storage: &storage,
        },
    );
    let time = crate::tz::json(sys, Some(fam), generated);
    let mut out = Obj::new()
        .set("format", crate::report::FORMAT)
        .set("schema", crate::report::SCHEMA)
        .set(
            "tool",
            Obj::new()
                .set("name", "bko-holt")
                .set("version", env!("CARGO_PKG_VERSION")),
        )
        .set("generated", generated)
        .set("privileged", sys.privileged)
        .set("host", Obj::new().set("hostname", hostname))
        .set("os", os_json(sys, fam, os))
        .set("firmware", Obj::new().set("mode", firmware))
        .set("storage", storage)
        .set("boot", boot)
        .set("keyboard", keyboard)
        .set("time", time)
        .build();
    for w in crate::load::unrecognised::dump_warnings(&out) {
        sys.warn_refused(w.0, w.1);
    }
    geom::warn_unknown(sys, &out);
    crate::load::bootarea::warn(sys, &out);
    crate::load::sizes::warn(sys, &out);
    // A number load refuses the layout for (report.rs build_with).
    if let Some(w) = crate::load::layout::impossible_numbers(&out) {
        sys.warn_refused(format!("{w}; bko-holt load refuses this layout"), None);
    }
    crate::report::idle_pool_warnings(sys, Some(fam), &out);
    out.put("warnings", sys.warnings());
    if let Some(r) = sys.restore_refused() {
        out.put("restore_refused", r);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CRC-valid GPT whose entry starts past `u64::MAX` / 512 sectors
    /// (`RustAudit1` H9-06): read without overflow, its extent saturated and
    /// not probed; the entry before it read as ever.
    #[test]
    fn read_disk_gpt_lba_past_u64_bytes() {
        use crate::parttable::build::{GptSpec, write_gpt};
        let mut img = vec![0u8; 512 * 2048];
        let huge = u64::MAX / 512 + 1;
        let spec = GptSpec {
            disk_guid: "11111111-2222-3333-4444-555555555555",
            parts: vec![
                (
                    parttable::ESP,
                    "aaaaaaaa-0000-0000-0000-000000000001",
                    40,
                    1000,
                    0,
                    "esp",
                ),
                (
                    parttable::ESP,
                    "aaaaaaaa-0000-0000-0000-000000000002",
                    huge,
                    huge + 10,
                    0,
                    "far",
                ),
                (
                    parttable::ESP,
                    "aaaaaaaa-0000-0000-0000-000000000003",
                    0,
                    u64::MAX,
                    0,
                    "all",
                ),
            ],
        };
        write_gpt(&mut img, 512, &spec);
        let src = crate::bytes::MemSource(img);
        let d = RawDisk {
            name: "vtbd0".into(),
            path: "/dev/vtbd0".into(),
            size: 512 * 2048,
            sector: 512,
            model: None,
            serial: None,
        };
        let (table, found) = read_disk(&src, &d, &|n, _| format!("vtbd0p{n}"));
        assert!(table.is_some());
        assert_eq!(found.len(), 3);
        assert_eq!((found[0].start, found[0].size), (40 * 512, 961 * 512));
        assert_eq!((found[1].start, found[1].size), (u64::MAX, 11 * 512));
        assert!(found[1].contents.is_empty());
        assert_eq!((found[2].start, found[2].size), (0, u64::MAX));
        assert!(found[2].contents.is_empty());
        let get = |f: &Found, k: &str| {
            f.json
                .0
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(get(&found[1], "start_bytes"), Some(Value::from(u64::MAX)));
        assert_eq!(get(&found[2], "sectors"), Some(Value::from(u64::MAX)));
        assert_eq!(get(&found[2], "size_bytes"), Some(Value::from(u64::MAX)));
    }

    /// The shared report pieces (`RustAudit1` H9-14) keep each family's key
    /// order and units.
    #[test]
    fn shared_disk_pieces() {
        let d = RawDisk {
            name: "sd0".into(),
            path: "/dev/rsd0c".into(),
            size: 1 << 30,
            sector: 512,
            model: None,
            serial: None,
        };
        let keys = |o: &Obj| o.0.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        assert_eq!(
            keys(&disk_obj(&d, "disk", Obj::new())),
            [
                "name",
                "path",
                "kind",
                "size_bytes",
                "size",
                "logical_sector_size"
            ]
        );
        assert_eq!(
            keys(&disk_obj(&d, "softraid", Obj::new().set("softraid", 1))),
            [
                "name",
                "path",
                "kind",
                "softraid",
                "size_bytes",
                "size",
                "logical_sector_size"
            ]
        );
        assert_eq!(table_json(None, &d), Value::Null);
        let b = boot_code_obj(&[0u8; 512], "none");
        assert_eq!(keys(&b), ["kind", "first_bytes", "code_b64"]);
        assert_eq!(b.0[2].1, Value::Null);
        let nb = "Device      512-blocks     Used    Avail Capacity  Priority\n/dev/wd0b       2097152        0  2097152     0%    0\n";
        assert_eq!(swapctl_list(nb), vec![("/dev/wd0b", 2_097_152 * 512)]);
        assert_eq!(
            swapctl_list("Device\n/dev/sd0b 1000 0 1000 0% 0\nbad line\n"),
            vec![("/dev/sd0b", 1000 * 512)]
        );
        assert_eq!(
            swapctl_list("Device 1024-blocks\n/dev/vbd0s1b 8 0\n"),
            vec![("/dev/vbd0s1b", 8 * 1024)]
        );
    }

    /// One `safe_run_token` for load, geli and softraid (`RustAudit1` HD3-06).
    #[test]
    fn run_tokens() {
        assert_eq!(safe_run_token("vtbd0p3", "prov"), "vtbd0p3");
        assert_eq!(safe_run_token("gpt/zfs 0", "prov"), "gpt_zfs_0");
        assert_eq!(safe_run_token("..", "disk"), "disk");
        assert_eq!(safe_run_token("", "vol"), "vol");
        assert_eq!(safe_run_token("../x", "vol"), ".._x");
    }

    #[test]
    fn families() {
        for f in [
            Family::FreeBsd,
            Family::NetBsd,
            Family::OpenBsd,
            Family::DragonFly,
            Family::Illumos,
            Family::Haiku,
        ] {
            assert_eq!(Family::from_name(f.name()), Some(f));
        }
        assert_eq!(Family::from_name("linux"), None);
        assert_eq!(Family::from_name("solaris"), Some(Family::Illumos));
        let v = crate::json::parse(r#"{"os": {"family": "openbsd"}}"#).unwrap();
        assert_eq!(Family::of_layout(&v), Some(Family::OpenBsd));
        assert_eq!(
            Family::of_layout(&crate::json::parse(r#"{"os": {"id": "debian"}}"#).unwrap()),
            None
        );
    }

    #[test]
    fn diskinfo() {
        let t = "vtbd0\n\t512         \t# sectorsize\n\t17179869184 \t# mediasize in bytes (16G)\n\t            \t# Disk descr.\n\tBHYVE-1234  \t# Disk ident.\n";
        let p = parse_diskinfo_v(t);
        assert!(p.contains(&("sectorsize".into(), "512".into())));
        assert!(p.contains(&("mediasize in bytes (16G)".into(), "17179869184".into())));
        assert!(p.contains(&("Disk ident.".into(), "BHYVE-1234".into())));
    }

    /// A device whose sector BAD can't be read: a read that comes to it ends
    /// there, as `FileSource`'s does.
    struct Bad(crate::bytes::MemSource, u64);

    impl ByteSource for Bad {
        fn size(&self) -> u64 {
            self.0.size()
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            let at = self.1 * 512;
            if (at..at + 512).contains(&offset) {
                return Vec::new();
            }
            let n = if offset < at {
                len.min((at - offset) as usize)
            } else {
                len
            };
            self.0.read_at(offset, n)
        }
    }

    const NONE_BAD: u64 = u64::MAX / 1024;

    /// A boot area read whole is kept to its last non-zero sector, one of
    /// zeros as "", and one with a bad sector not at all: not even where
    /// everything read before it, or past it, is zeros.
    #[test]
    fn a_boot_area_read_short_is_no_image() {
        // autorewritten
        let mut code = vec![0u8; 64 * 512];
        code[..512].fill(0xa5);
        code[9 * 512] = 1;
        let image = |b: &[u8], bad: u64| image_b64(&Bad(crate::bytes::MemSource(b.to_vec()), bad));
        let kept = crate::bytes::base64(&code[..10 * 512]);
        assert_eq!(image(&code, NONE_BAD).as_ref(), Ok(&kept));
        assert_eq!(image(&[0u8; 4096], NONE_BAD), Ok(String::new()));
        assert_eq!(image(&[], NONE_BAD), Ok(String::new()));
        for bad in [0, 5, 40] {
            let why = format!("reading stopped at byte {} of 32768", bad * 512);
            assert_eq!(image(&code, bad), Err(why));
        }
        assert!(image(&[0u8; 4096], 3).is_err());

        let boot_code = |kind, bad| {
            boot_partition_obj(kind, image(&code, bad))
                .build()
                .compact()
        };
        assert_eq!(
            boot_code("gptboot", NONE_BAD),
            format!(r#"{{"kind":"gptboot","image_b64":"{kept}"}}"#)
        );
        assert_eq!(
            boot_code("empty", 0),
            r#"{"kind":"unread","image_b64":null,"error":"reading stopped at byte 0 of 32768"}"#
        );
    }

    /// A GPT disk whose first sector can't be read is read by its backup
    /// GPT: its MBR's boot code is unread, not none.  One of zeros, or with
    /// no signature, has none, as it had.
    #[test]
    fn an_unread_first_sector_is_said() {
        use crate::parttable::build::{GptSpec, write_gpt};
        let mut img = vec![0u8; 1 << 20];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "11111111-2222-3333-4444-555555555555",
                parts: vec![(
                    freebsd::FREEBSD_BOOT,
                    "aaaaaaaa-0000-0000-0000-000000000001",
                    40,
                    1063,
                    0,
                    "gptboot0",
                )],
            },
        );
        let code = |img: &[u8], bad: u64| {
            let src = Bad(crate::bytes::MemSource(img.to_vec()), bad);
            let t = crate::parttable::read_table(&src, 512).unwrap();
            assert_eq!(t.extents(), [(1, 40, 1024)]);
            boot_code_json(&t).build()
        };
        let o = code(&img, 0);
        assert_eq!(
            o.str_at(&["error"]),
            Some("reading stopped at byte 0 of 512")
        );
        assert_eq!(o.get("code_b64"), Some(&Value::Null));
        assert_eq!(code(&img, NONE_BAD).get("error"), None);
        img[..512].fill(0);
        assert_eq!(code(&img, NONE_BAD).get("error"), None);
    }

    /// An unmounted ESP with a bad sector in what is kept of it (its FAT, a
    /// file, the whole of one that is no FAT) gets no image but why; a bad
    /// sector in a free cluster changes nothing.
    #[test]
    fn an_esp_read_short_is_no_image() {
        use crate::fatfs::Kind;
        use crate::fatfs::testimg::{Geometry, dir, fat, file};
        let g = Geometry {
            kind: Kind::Fat12,
            total: 5088,
            spc: 4,
            reserved: 1,
            fatsz: 4,
            root_entries: 512,
            first: 2,
        };
        let esp = fat(
            g,
            1,
            "EFI",
            &[dir("efi", vec![dir("boot", vec![file("bootx64.efi", "MZ")])])],
        );
        let start = 100 * 512;
        let run = |esp: &[u8], bad: u64| {
            let mut img = vec![0u8; start];
            img.extend(esp);
            let f = Found {
                name: "vdb2".into(),
                number: 2,
                start: start as u64,
                size: esp.len() as u64,
                json: Obj::new().set("type", parttable::ESP),
                contents: Vec::new(),
            };
            let mut o = Obj::new();
            esp_image(&Bad(crate::bytes::MemSource(img), bad), &f, &[], &mut o);
            o.build()
        };
        let whole = run(&esp, NONE_BAD);
        assert!(whole.get("esp_image").is_some() && whole.get("esp_image_error").is_none());
        let used: Vec<u64> = whole
            .get("esp_image")
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|c| c.get("offset").and_then(Value::as_u64).unwrap() / 512)
            .collect();
        for bad in [0, 1, *used.last().unwrap()] {
            let v = run(&esp, 100 + bad);
            assert!(
                v.get("esp_image").is_none() && v.get("esp_image_format").is_none(),
                "{bad}: {}",
                v.pretty()
            );
            let e = v.str_at(&["esp_image_error"]).unwrap();
            assert!(e.starts_with("reading stopped at byte "), "{e}");
        }
        // The last cluster (sectors 5081-5084) holds nothing; what is past
        // it is in none, and kept.
        assert_eq!(run(&esp, 100 + 5084), whole);
        assert!(run(&esp, 100 + 5087).get("esp_image_error").is_some());
        // No FAT: kept whole, so every sector counts.
        let raw = vec![0xa5u8; 64 * 512];
        assert!(run(&raw, NONE_BAD).get("esp_image").is_some());
        let v = run(&raw, 100 + 63);
        assert!(v.get("esp_image").is_none(), "{}", v.pretty());
        assert_eq!(
            v.str_at(&["esp_image_error"]),
            Some("reading stopped at byte 32256 of 32768")
        );
    }

    #[test]
    fn glabels() {
        let mut img = vec![0u8; 8192];
        img[8192 - 512..8192 - 512 + 12].copy_from_slice(b"GEOM::LABEL\0");
        img[8192 - 512 + 20..8192 - 512 + 27].copy_from_slice(b"rootfs0");
        assert_eq!(
            glabel(&crate::bytes::MemSource(img)).as_deref(),
            Some("rootfs0")
        );
        assert_eq!(glabel(&crate::bytes::MemSource(vec![0u8; 8192])), None);
    }

    /// On a 4Kn disk the label starts the last 4096 bytes.  With 512-byte
    /// sectors that's the provider's data, so there it must be of a provider
    /// of this very size.
    #[test]
    fn glabels_with_4096_byte_sectors() {
        let labelled = |provsize: u64| {
            let mut img = vec![0u8; 16384];
            let s = &mut img[16384 - 4096..];
            s[..12].copy_from_slice(b"GEOM::LABEL\0");
            s[16] = 2;
            s[20..25].copy_from_slice(b"swap0");
            s[36..44].copy_from_slice(&provsize.to_le_bytes());
            glabel(&crate::bytes::MemSource(img))
        };
        assert_eq!(labelled(16384).as_deref(), Some("swap0"));
        assert_eq!(labelled(16384 - 4096), None);
    }

    /// The system's os-release when it has one; else one made from uname:
    /// the lower-case system name, the release's leading number as
    /// `VERSION_ID`, and both whole as `PRETTY_NAME`.  No uname -s, no
    /// os-release at all.
    #[test]
    fn os_release_from_uname() {
        let t = crate::testutil::Tree::new("other-osrel");
        let sys = Sys::new(
            t.root(),
            Box::new(
                crate::sys::FakeRunner::default()
                    .with("uname -s", "NetBSD\n")
                    .with("uname -r", "11.0_STABLE\n"),
            ),
            true,
        );
        let o = os_release(&sys).unwrap();
        assert_eq!(o.get("ID"), Some("netbsd"));
        assert_eq!(o.get("VERSION_ID"), Some("11.0"));
        assert_eq!(o.get("PRETTY_NAME"), Some("NetBSD 11.0_STABLE"));
        let no_release = Sys::new(
            t.root(),
            Box::new(crate::sys::FakeRunner::default().with("uname -s", "Haiku\n")),
            true,
        );
        let o = os_release(&no_release).unwrap();
        assert_eq!(o.get("ID"), Some("haiku"));
        assert_eq!(o.get("VERSION_ID"), Some(""));
        assert_eq!(o.get("PRETTY_NAME"), Some("Haiku "));
        assert!(
            os_release(&Sys::new(
                t.root(),
                Box::new(crate::sys::FakeRunner::default()),
                true
            ))
            .is_none()
        );
        // MidnightBSD's kernel gives its own name, not FreeBSD's.
        let midnight = Sys::new(
            t.root(),
            Box::new(
                crate::sys::FakeRunner::default()
                    .with("uname -s", "MidnightBSD\n")
                    .with("uname -r", "4.1.0\n"),
            ),
            true,
        );
        let o = os_release(&midnight).unwrap();
        assert_eq!(o.get("ID"), Some("midnightbsd"));
        assert_eq!(o.get("VERSION_ID"), Some("4.1.0"));
        assert_eq!(o.get("PRETTY_NAME"), Some("MidnightBSD 4.1.0"));
        assert!(crate::osrel::check_supported(Some(&o)).is_ok());
        t.file("/usr/lib/os-release", "ID=omnios\nVERSION_ID=r151058\n");
        let o = os_release(&sys).unwrap();
        assert_eq!(o.get("ID"), Some("omnios"));
        assert_eq!(o.get("VERSION_ID"), Some("r151058"));
    }

    /// RT10m: each mount gets its size, space used and space available from
    /// the answer for its mount point, but a kernel or memory file system,
    /// one a later mount at the same point hides, and one with no answer.
    #[test]
    fn mount_usage() {
        let m = |t: &str, ty: &str| Obj::new().set("target", t).set("fstype", ty).build();
        let mut ms = vec![
            m("/", "ufs"),
            m("/dev", "devfs"),
            m("/tmp", "zfs"),
            m("/tmp", "tmpfs"),
            m("/home", "zfs"),
            m("/var", "ufs"),
            m("/net", "autofs"),
            m("/mnt/again", "null"),
            m("/dev/mqueue", "mqueuefs"),
        ];
        let asked = std::cell::RefCell::new(Vec::new());
        add_usage(&mut ms, |t| {
            asked.borrow_mut().push(t.to_string());
            match t {
                "/" => Some((1000, 400, 300)),
                "/tmp" | "/dev" | "/net" | "/mnt/again" | "/dev/mqueue" => Some((5, 5, 5)),
                "/home" => Some((2000, 2000, 1900)),
                _ => None,
            }
        });
        // Never asked about an automounter's point (a df there could mount
        // a share), a kernel view or another mount again.
        assert_eq!(asked.into_inner(), ["/", "/home", "/var"]);
        let f = |i: usize| {
            ["size_bytes", "used_bytes", "available_bytes"].map(|k| ms[i].get(k).and_then(Value::as_u64))
        };
        assert_eq!(f(0), [Some(1000), Some(600), Some(300)]);
        assert_eq!(f(1), [None; 3]);
        assert_eq!(f(2), [None; 3]);
        assert_eq!(f(3), [None; 3]);
        assert_eq!(f(4), [Some(2000), Some(0), Some(1900)]);
        assert_eq!(f(5), [None; 3]);
        for i in 6..9 {
            assert_eq!(f(i), [None; 3], "{}", ms[i].compact());
        }
    }
}
